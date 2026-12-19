//! The mixer window: a small panel that opens above the tray, drawn with
//! Direct2D from the platform-free layout in `core::view`. It's made the
//! first time you open it and hidden (not destroyed) when you click away, so
//! opening it again is instant.

use crate::core::hotkey::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use crate::core::view::{self, Align, Color, Icon, Layout, Measure, Prim, Screen, Slot, Theme};
use crate::win::ui::instance;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ScreenToClient,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, IsWindowVisible, LoadCursorW, RegisterClassW,
    SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, CS_DROPSHADOW, HTCLIENT,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    WINDOW_EX_STYLE, WM_ACTIVATE, WM_CHAR, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SYSCHAR, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::core::controller::{Controller, Cursor, Out};
pub use crate::core::controller::{Page, UiCmd};

const WM_MOUSELEAVE: u32 = 0x02A3;

type Handler = Box<dyn FnMut(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>>;

thread_local! {
    /// Only for the window procedure to forward messages; set by the app.
    pub static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

pub fn is_light_theme() -> bool {
    let mut v = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut size),
        )
        .is_ok()
            && v != 0
    }
}

fn colorf(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: c.a as f32 / 255.0,
    }
}

fn rectf(r: view::Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

struct Gfx {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    formats: RefCell<HashMap<(u32, bool, u8, bool), IDWriteTextFormat>>,
    ui_font: HSTRING,
    icon_font: HSTRING,
}

fn font_exists(dw: &IDWriteFactory, name: &str) -> bool {
    unsafe {
        let mut coll = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let mut idx = 0u32;
        let mut exists = windows::core::BOOL(0);
        coll.FindFamilyName(&HSTRING::from(name), &mut idx, &mut exists)
            .is_ok()
            && exists.as_bool()
    }
}

impl Gfx {
    fn new() -> windows::core::Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            // Windows 11's fonts, with Windows 10's as the fallback.
            let ui_font = if font_exists(&dw, "Segoe UI Variable Text") {
                "Segoe UI Variable Text"
            } else {
                "Segoe UI"
            };
            let icon_font = if font_exists(&dw, "Segoe Fluent Icons") {
                "Segoe Fluent Icons"
            } else {
                "Segoe MDL2 Assets"
            };
            Ok(Gfx {
                d2d,
                dw,
                rt: None,
                brush: None,
                formats: RefCell::new(HashMap::new()),
                ui_font: ui_font.into(),
                icon_font: icon_font.into(),
            })
        }
    }

    fn format(&self, size: f32, bold: bool, align: Align, icon: bool) -> Option<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, bold, align as u8, icon);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        unsafe {
            let family = if icon { &self.icon_font } else { &self.ui_font };
            let weight = if bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            let f = self
                .dw
                .CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )
                .ok()?;
            let _ = f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            });
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if !icon {
                if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(&f) {
                    let trim = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    let _ = f.SetTrimming(&trim, &sign);
                }
            }
            self.formats.borrow_mut().insert(key, f.clone());
            Some(f)
        }
    }

    fn ensure_target(
        &mut self,
        hwnd: HWND,
        w: u32,
        h: u32,
        dpi: f32,
    ) -> Option<ID2D1HwndRenderTarget> {
        if self.rt.is_none() {
            unsafe {
                let props = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    usage: D2D1_RENDER_TARGET_USAGE_NONE,
                    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
                };
                let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd,
                    pixelSize: D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                };
                let rt = self.d2d.CreateHwndRenderTarget(&props, &hprops).ok()?;
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                self.brush = rt.CreateSolidColorBrush(&colorf(Color::hex(0)), None).ok();
                self.rt = Some(rt);
            }
        }
        let rt = self.rt.clone()?;
        unsafe {
            let size = rt.GetPixelSize();
            if size.width != w || size.height != h {
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: w,
                    height: h,
                });
            }
            rt.SetDpi(dpi, dpi);
        }
        Some(rt)
    }

    fn draw(&mut self, hwnd: HWND, l: &Layout, px_w: u32, px_h: u32, dpi: f32) {
        let Some(rt) = self.ensure_target(hwnd, px_w, px_h, dpi) else {
            return;
        };
        let Some(brush) = self.brush.clone() else {
            return;
        };
        unsafe {
            rt.BeginDraw();
            for p in &l.prims {
                match p {
                    Prim::Rect {
                        r,
                        radius,
                        fill,
                        stroke,
                    } => {
                        brush.SetColor(&colorf(*fill));
                        let rr = D2D1_ROUNDED_RECT {
                            rect: rectf(*r),
                            radiusX: *radius,
                            radiusY: *radius,
                        };
                        if *radius > 0.0 {
                            rt.FillRoundedRectangle(&rr, &brush);
                        } else {
                            rt.FillRectangle(&rr.rect, &brush);
                        }
                        if let Some(s) = stroke {
                            brush.SetColor(&colorf(*s));
                            // Half-pixel inset keeps a 1 px border crisp.
                            let inset = D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F {
                                    left: r.x + 0.5,
                                    top: r.y + 0.5,
                                    right: r.x + r.w - 0.5,
                                    bottom: r.y + r.h - 0.5,
                                },
                                radiusX: (*radius - 0.5).max(0.0),
                                radiusY: (*radius - 0.5).max(0.0),
                            };
                            rt.DrawRoundedRectangle(&inset, &brush, 1.0, None);
                        }
                    }
                    Prim::Circle {
                        cx,
                        cy,
                        radius,
                        fill,
                        stroke,
                    } => {
                        let e = D2D1_ELLIPSE {
                            point: windows_numerics::Vector2 { X: *cx, Y: *cy },
                            radiusX: *radius,
                            radiusY: *radius,
                        };
                        brush.SetColor(&colorf(*fill));
                        rt.FillEllipse(&e, &brush);
                        if let Some(s) = stroke {
                            brush.SetColor(&colorf(*s));
                            let e = D2D1_ELLIPSE {
                                radiusX: radius - 0.5,
                                radiusY: radius - 0.5,
                                ..e
                            };
                            rt.DrawEllipse(&e, &brush, 1.0, None);
                        }
                    }
                    Prim::Text {
                        r,
                        text,
                        size,
                        bold,
                        color,
                        align,
                    } => {
                        if let Some(f) = self.format(*size, *bold, *align, false) {
                            brush.SetColor(&colorf(*color));
                            let t: Vec<u16> = text.encode_utf16().collect();
                            rt.DrawText(
                                &t,
                                &f,
                                &rectf(*r),
                                &brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                    Prim::Icon {
                        icon,
                        cx,
                        cy,
                        size,
                        color,
                    } => {
                        if let Some(f) = self.format(*size, false, Align::Center, true) {
                            brush.SetColor(&colorf(*color));
                            let t = [glyph(*icon)];
                            let r = D2D_RECT_F {
                                left: cx - size,
                                top: cy - size,
                                right: cx + size,
                                bottom: cy + size,
                            };
                            rt.DrawText(
                                &t,
                                &f,
                                &r,
                                &brush,
                                Default::default(),
                                DWRITE_MEASURING_MODE_NATURAL,
                            );
                        }
                    }
                    Prim::Caret { x, y, h, color } => {
                        brush.SetColor(&colorf(*color));
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: *x,
                                top: *y,
                                right: x + 1.5,
                                bottom: y + h,
                            },
                            &brush,
                        );
                    }
                }
            }
            if rt.EndDraw(None, None).is_err() {
                // The graphics device was lost (driver update, sleep): start over next paint.
                self.rt = None;
                self.brush = None;
            }
        }
    }
}

impl Measure for Gfx {
    fn width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let Some(f) = self.format(size, bold, Align::Left, false) else {
            return view::Approx.width(text, size, bold);
        };
        let t: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let Ok(layout) = self.dw.CreateTextLayout(&t, &f, 10_000.0, 100.0) else {
                return view::Approx.width(text, size, bold);
            };
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_ok() {
                m.widthIncludingTrailingWhitespace
            } else {
                view::Approx.width(text, size, bold)
            }
        }
    }
}

/// Glyphs from Windows' own icon font (Segoe Fluent Icons / MDL2 Assets).
fn glyph(i: Icon) -> u16 {
    match i {
        Icon::Volume => 0xE767,
        Icon::Muted => 0xE74F,
        Icon::Headphones => 0xE7F6,
        Icon::Speakers => 0xE7F5,
        Icon::Gear => 0xE713,
        Icon::Chevron => 0xE70D,
        Icon::ChevronRight => 0xE76C,
        Icon::Back => 0xE72B,
        Icon::Plus => 0xE710,
        Icon::Close => 0xE711,
        Icon::Trash => 0xE74D,
        Icon::Pencil => 0xE70F,
    }
}

pub struct Flyout {
    pub hwnd: HWND,
    gfx: Gfx,
    /// What the window shows and how it reacts, shared with Linux.
    pub ctl: Controller,
    dpi: f32,
    /// The screen area the panel sits in, fixed when it opens.
    work: RECT,
    tracking_leave: bool,
    high_surrogate: Option<u16>,
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = HANDLER.with(|h| match h.try_borrow_mut() {
        Ok(mut h) => h.as_mut().and_then(|f| f(hwnd, msg, wp, lp)),
        Err(_) => None,
    });
    handled.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp))
}

fn mods_now() -> u32 {
    let down = |vk: u16| unsafe { GetKeyState(vk as i32) } < 0;
    let mut m = 0;
    if down(VK_CONTROL.0) {
        m |= MOD_CONTROL;
    }
    if down(VK_MENU.0) {
        m |= MOD_ALT;
    }
    if down(VK_SHIFT.0) {
        m |= MOD_SHIFT;
    }
    if down(VK_LWIN.0) || down(VK_RWIN.0) {
        m |= MOD_WIN;
    }
    m
}

impl Flyout {
    pub fn new() -> Option<Flyout> {
        let gfx = Gfx::new().ok()?;
        unsafe {
            let class = w!("FaderFlyout");
            let wc = WNDCLASSW {
                style: CS_DROPSHADOW,
                lpfnWndProc: Some(proc),
                hInstance: instance(),
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let ex: WINDOW_EX_STYLE = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
            let hwnd = CreateWindowExW(
                ex,
                class,
                w!("Fader"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(instance()),
                None,
            )
            .ok()?;
            let pref = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as *const _,
                std::mem::size_of_val(&pref) as u32,
            );
            Some(Flyout {
                hwnd,
                gfx,
                ctl: Controller::new(Theme::DARK),
                dpi: 96.0,
                work: RECT::default(),
                tracking_leave: false,
                high_surrogate: None,
            })
        }
    }

    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn is_dragging(&self) -> bool {
        self.ctl.drag.is_some()
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// Shows a new screen, resizing the window to fit it.
    pub fn set_screen(&mut self, screen: Screen) {
        self.ctl.set_screen(screen, &self.gfx);
        self.fit();
        self.invalidate();
    }

    pub fn patch_level(&mut self, slot: Slot, v: f32) {
        self.ctl.patch_level(slot, v, &self.gfx);
        self.invalidate();
    }

    fn px(&self, dip: f32) -> i32 {
        (dip * self.dpi / 96.0).round() as i32
    }

    /// Sizes the window to the layout and pins it above the tray.
    fn fit(&mut self) {
        let Some((lw, lh)) = self.ctl.size() else {
            return;
        };
        let (w, h) = (self.px(lw), self.px(lh));
        let work = self.work;
        let margin = self.px(12.0);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                work.right - w - margin,
                work.bottom - h - margin,
                w,
                h,
                SWP_NOACTIVATE,
            );
        }
    }

    pub fn show(&mut self, screen: Screen) {
        self.ctl.theme = if is_light_theme() {
            Theme::LIGHT
        } else {
            Theme::DARK
        };
        unsafe {
            // Place on the right monitor first so the DPI we read is that monitor's.
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(mon, &mut mi);
            self.work = mi.rcWork;
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                mi.rcWork.right - 20,
                mi.rcWork.bottom - 20,
                10,
                10,
                SWP_NOACTIVATE,
            );
            self.dpi = GetDpiForWindow(self.hwnd).max(96) as f32;
            let b = self.ctl.theme.border;
            let bc = u32::from(b.r) | (u32::from(b.g) << 8) | (u32::from(b.b) << 16);
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_BORDER_COLOR,
                &bc as *const _ as *const _,
                4,
            );
        }
        self.ctl.ui = Default::default();
        self.set_screen(screen);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE,
            );
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.hwnd));
        }
    }

    pub fn hide(&mut self) -> Vec<UiCmd> {
        if self.ctl.drag.is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        let cmds = self.ctl.close();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        cmds
    }

    fn point(&self, lp: LPARAM) -> (f32, f32) {
        let x = (lp.0 & 0xFFFF) as i16 as f32;
        let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
        (x * 96.0 / self.dpi, y * 96.0 / self.dpi)
    }

    /// Carries out the platform side of a controller result.
    fn apply(&mut self, out: Out) -> Vec<UiCmd> {
        if out.redraw {
            self.invalidate();
        }
        match out.capture {
            Some(true) => unsafe {
                SetCapture(self.hwnd);
            },
            Some(false) => unsafe {
                let _ = ReleaseCapture();
            },
            None => {}
        }
        let mut cmds = out.cmds;
        if out.close {
            cmds.extend(self.hide());
        }
        cmds
    }

    /// Handles a window message. Returns the result (None for default
    /// handling) and what the app should do.
    pub fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> (Option<LRESULT>, Vec<UiCmd>) {
        match msg {
            WM_PAINT => {
                unsafe {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(self.hwnd, &mut ps);
                    if let Some(l) = &self.ctl.layout {
                        let (w, h) = (self.px(l.width) as u32, self.px(l.height) as u32);
                        self.gfx.draw(self.hwnd, l, w, h, self.dpi);
                    }
                    let _ = EndPaint(self.hwnd, &ps);
                }
                (Some(LRESULT(0)), Vec::new())
            }
            WM_ACTIVATE => {
                // Clicking anywhere else closes the panel, like the Windows volume flyout.
                let cmds = if (wp.0 & 0xFFFF) == 0 {
                    self.hide()
                } else {
                    Vec::new()
                };
                (Some(LRESULT(0)), cmds)
            }
            WM_MOUSEMOVE => {
                if !self.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    self.tracking_leave = true;
                }
                let (x, y) = self.point(lp);
                let out = self.ctl.mouse_move(x, y, &self.gfx);
                (Some(LRESULT(0)), self.apply(out))
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                let out = self.ctl.mouse_leave(&self.gfx);
                (Some(LRESULT(0)), self.apply(out))
            }
            WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
                let cursor = match self.ctl.cursor() {
                    Cursor::Text => IDC_IBEAM,
                    Cursor::Hand => IDC_HAND,
                    Cursor::Arrow => IDC_ARROW,
                };
                unsafe {
                    if let Ok(c) = LoadCursorW(None, cursor) {
                        SetCursor(Some(c));
                    }
                }
                (Some(LRESULT(1)), Vec::new())
            }
            WM_LBUTTONDOWN => {
                let (x, y) = self.point(lp);
                let out = self.ctl.mouse_down(x, y);
                (Some(LRESULT(0)), self.apply(out))
            }
            WM_LBUTTONUP => {
                let out = self.ctl.mouse_up();
                (Some(LRESULT(0)), self.apply(out))
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut pt = POINT {
                    x: (lp.0 & 0xFFFF) as i16 as i32,
                    y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                unsafe {
                    let _ = ScreenToClient(self.hwnd, &mut pt);
                }
                let (x, y) = (pt.x as f32 * 96.0 / self.dpi, pt.y as f32 * 96.0 / self.dpi);
                let out = self.ctl.wheel(x, y, delta);
                (Some(LRESULT(0)), self.apply(out))
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let out = self.ctl.key(wp.0 as u32, mods_now());
                let handled = out.handled;
                let cmds = self.apply(out);
                (handled.then_some(LRESULT(0)), cmds)
            }
            // Alt+key while recording would otherwise make Windows beep.
            WM_SYSCHAR if self.ctl.recording.is_some() => (Some(LRESULT(0)), Vec::new()),
            WM_CHAR if self.ctl.editing_name.is_some() => {
                let unit = wp.0 as u16;
                // Emoji and other characters beyond U+FFFF come in two halves.
                let c = if (0xD800..0xDC00).contains(&unit) {
                    self.high_surrogate = Some(unit);
                    None
                } else if let Some(hi) = self
                    .high_surrogate
                    .take()
                    .filter(|_| (0xDC00..0xE000).contains(&unit))
                {
                    char::decode_utf16([hi, unit]).next().and_then(|r| r.ok())
                } else {
                    char::from_u32(unit as u32)
                };
                let cmds = match c {
                    Some(c) => {
                        let out = self.ctl.char(c);
                        self.apply(out)
                    }
                    None => Vec::new(),
                };
                (Some(LRESULT(0)), cmds)
            }
            _ => (None, Vec::new()),
        }
    }
}

impl Drop for Flyout {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.hwnd);
        }
    }
}
