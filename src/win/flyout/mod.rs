//! The mixer window: a small panel that opens above the tray, drawn with
//! Direct2D from the platform-free layout in `core::view`. It's made the
//! first time you open it and hidden (not destroyed) when you click away, so
//! opening it again is instant.

mod gfx;
mod input;

use crate::core::controller::{Controller, Cursor, Out};
pub use crate::core::controller::{Page, UiCmd};
use crate::core::view::{Screen, Slot, Theme};
use crate::win::ui::instance;
use gfx::Gfx;
use input::{low_word, modifiers_now, point_of, wheel_delta, CharJoiner};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ScreenToClient,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, IsWindowVisible, LoadCursorW,
    RegisterClassW, SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, CS_DBLCLKS,
    CS_DROPSHADOW, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_IBEAM, SET_WINDOW_POS_FLAGS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, WM_ACTIVATE, WM_CHAR,
    WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETCURSOR, WM_SYSCHAR, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsWindow, WM_CAPTURECHANGED, WM_CLOSE,
};

const WM_MOUSELEAVE: u32 = 0x02A3;

/// Gap between the panel and the screen edges, in DIP.
const MARGIN: f32 = 12.0;

type Handler = Box<dyn FnMut(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>>;

thread_local! {
    /// Only for the window procedure to forward messages; set by the app.
    pub static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// What a message did: the result for Windows (None for its default
/// handling) and what the app should do next.
type Handled = (Option<LRESULT>, Vec<UiCmd>);

fn done(cmds: Vec<UiCmd>) -> Handled {
    (Some(LRESULT(0)), cmds)
}

/// Whether Windows is set to light mode for apps.
pub fn is_light_theme() -> bool {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `value` is a writable u32 and `size` says so; the key and value
    // names are static wide strings.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && value != 0
}

/// The mixer window and the controller that decides what it shows.
pub struct Flyout {
    pub hwnd: HWND,
    gfx: Gfx,
    /// What the window shows and how it reacts, shared with Linux.
    pub ctl: Controller,
    dpi: f32,
    /// The screen area the panel sits in, fixed when it opens.
    work: RECT,
    tracking_leave: bool,
    typed: CharJoiner,
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // A message that arrives while the handler is already running (Windows
    // sends some from inside other calls) gets default handling.
    let handled = HANDLER.with(|h| match h.try_borrow_mut() {
        Ok(mut h) => h.as_mut().and_then(|f| f(hwnd, msg, wp, lp)),
        Err(_) => None,
    });
    // SAFETY: passing Windows' own arguments straight back.
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

impl Flyout {
    pub fn new() -> Option<Flyout> {
        let gfx = Gfx::new().ok()?;
        let hwnd = create_window()?;
        set_window_attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND);
        Some(Flyout {
            hwnd,
            gfx,
            ctl: Controller::new(Theme::DARK),
            dpi: 96.0,
            work: RECT::default(),
            tracking_leave: false,
            typed: CharJoiner::default(),
        })
    }

    /// Whether the window still exists. Windows can destroy it on shutdown.
    pub fn alive(&self) -> bool {
        // SAFETY: IsWindow accepts any handle value, live or not.
        unsafe { IsWindow(Some(self.hwnd)).as_bool() }
    }

    /// Whether the window is the one the user is working in.
    pub fn in_front(&self) -> bool {
        // SAFETY: takes no arguments; only reads which window is in front.
        unsafe { GetForegroundWindow() == self.hwnd }
    }

    pub fn visible(&self) -> bool {
        // SAFETY: `self.hwnd` is this window, alive until `self` drops.
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn is_dragging(&self) -> bool {
        self.ctl.drag.is_some()
    }

    /// Shows a new screen, resizing the window to fit it.
    pub fn set_screen(&mut self, screen: Screen) {
        if !self.ctl.set_screen(screen, &self.gfx) {
            return;
        }
        self.fit();
        self.invalidate();
    }

    pub fn patch_level(&mut self, slot: Slot, v: f32) {
        self.ctl.patch_level(slot, v, &self.gfx);
        self.invalidate();
    }

    /// Opens the panel on the screen with the pointer, in the system theme.
    pub fn show(&mut self, screen: Screen) {
        self.ctl.set_theme(if is_light_theme() {
            Theme::LIGHT
        } else {
            Theme::DARK
        });
        self.move_to_pointer_screen();
        self.set_border(self.ctl.theme.border);
        self.ctl.ui = Default::default();
        self.set_screen(screen);
        // Sized again even when the screen is unchanged, since moving to the
        // pointer's screen shrank it and its DPI may differ.
        self.fit();
        self.invalidate();
        self.position(0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE);
        // SAFETY: `self.hwnd` is this live window.
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.hwnd));
        }
    }

    pub fn hide(&mut self) -> Vec<UiCmd> {
        if self.ctl.drag.is_some() {
            release_capture();
        }
        let cmds = self.ctl.close();
        // SAFETY: `self.hwnd` is this live window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        cmds
    }

    /// Handles a window message. Returns the result (None for default
    /// handling) and what the app should do.
    pub fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Handled {
        match msg {
            WM_PAINT => self.on_paint(),
            // Clicking anywhere else closes the panel, like Windows' own volume flyout.
            WM_ACTIVATE if low_word(wp.0) == 0 => done(self.hide()),
            WM_ACTIVATE => done(Vec::new()),
            // Alt+F4 hides the panel like Esc does; it must never destroy it.
            WM_CLOSE => done(self.hide()),
            // Another window took the mouse mid-drag: end the drag there.
            WM_CAPTURECHANGED if self.ctl.drag.is_some() => {
                let out = self.ctl.mouse_up();
                done(self.apply(out))
            }
            WM_MOUSEMOVE => self.on_mouse_move(lp),
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                let out = self.ctl.mouse_leave(&self.gfx);
                done(self.apply(out))
            }
            WM_SETCURSOR if low_word(lp.0 as usize) == HTCLIENT => self.on_set_cursor(),
            WM_LBUTTONDOWN => {
                let (x, y) = self.dip(point_of(lp));
                let out = self.ctl.mouse_down(x, y);
                done(self.apply(out))
            }
            // With CS_DBLCLKS, Windows sends this in place of the second
            // press, at the user's own double-click speed.
            WM_LBUTTONDBLCLK => {
                let (x, y) = self.dip(point_of(lp));
                let mut out = self.ctl.mouse_down(x, y);
                out.cmds.extend(self.ctl.double_click(x, y).cmds);
                done(self.apply(out))
            }
            WM_LBUTTONUP => {
                let out = self.ctl.mouse_up();
                done(self.apply(out))
            }
            WM_MOUSEWHEEL => self.on_wheel(wp, lp),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let out = self.ctl.key(wp.0 as u32, modifiers_now());
                let handled = out.handled;
                (handled.then_some(LRESULT(0)), self.apply(out))
            }
            // Alt+key while recording would otherwise make Windows beep.
            WM_SYSCHAR if self.ctl.recording.is_some() => done(Vec::new()),
            WM_CHAR if self.ctl.typing() => self.on_char(wp),
            _ => (None, Vec::new()),
        }
    }

    fn on_paint(&mut self) -> Handled {
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: called for WM_PAINT on this window; `paint` is a writable
        // local passed back to EndPaint below.
        unsafe { BeginPaint(self.hwnd, &mut paint) };
        if let Some(layout) = &self.ctl.layout {
            let (w, h) = (self.px(layout.width), self.px(layout.height));
            self.gfx.draw(
                self.hwnd,
                layout,
                w.max(1) as u32,
                h.max(1) as u32,
                self.dpi,
            );
        }
        // SAFETY: the PAINTSTRUCT BeginPaint filled above.
        unsafe {
            let _ = EndPaint(self.hwnd, &paint);
        }
        done(Vec::new())
    }

    fn on_mouse_move(&mut self, lp: LPARAM) -> Handled {
        if !self.tracking_leave {
            self.tracking_leave = self.ask_for_mouse_leave();
        }
        let (x, y) = self.dip(point_of(lp));
        let out = self.ctl.mouse_move(x, y, &self.gfx);
        done(self.apply(out))
    }

    /// Asks Windows for WM_MOUSELEAVE, so hover ends when the pointer leaves.
    fn ask_for_mouse_leave(&self) -> bool {
        let mut track = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: `track` is a sized, writable local naming this window.
        unsafe { TrackMouseEvent(&mut track) }.is_ok()
    }

    fn on_set_cursor(&self) -> Handled {
        let shape = match self.ctl.cursor() {
            Cursor::Text => IDC_IBEAM,
            Cursor::Hand => IDC_HAND,
            Cursor::Arrow => IDC_ARROW,
        };
        // SAFETY: loads one of Windows' shared cursors, which are never freed.
        unsafe {
            if let Ok(cursor) = LoadCursorW(None, shape) {
                SetCursor(Some(cursor));
            }
        }
        (Some(LRESULT(1)), Vec::new())
    }

    fn on_wheel(&mut self, wp: WPARAM, lp: LPARAM) -> Handled {
        // Wheel messages carry screen coordinates, unlike other mouse messages.
        let (x, y) = point_of(lp);
        let mut pt = POINT { x, y };
        // SAFETY: `pt` is a writable local; `self.hwnd` is this window.
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut pt);
        }
        let (x, y) = self.dip((pt.x, pt.y));
        let out = self.ctl.wheel(x, y, wheel_delta(wp));
        done(self.apply(out))
    }

    fn on_char(&mut self, wp: WPARAM) -> Handled {
        let Some(c) = self.typed.push(wp.0 as u16) else {
            return done(Vec::new());
        };
        let out = self.ctl.char(c);
        done(self.apply(out))
    }

    /// Carries out the platform side of a controller result.
    fn apply(&mut self, out: Out) -> Vec<UiCmd> {
        if out.redraw {
            self.invalidate();
        }
        match out.capture {
            // SAFETY: `self.hwnd` is this live window.
            Some(true) => unsafe {
                SetCapture(self.hwnd);
            },
            Some(false) => release_capture(),
            None => {}
        }
        let mut cmds = out.cmds;
        if out.close {
            cmds.extend(self.hide());
        }
        cmds
    }

    fn invalidate(&self) {
        // SAFETY: `self.hwnd` is this live window.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn px(&self, dip: f32) -> i32 {
        (dip * self.dpi / 96.0).round() as i32
    }

    /// Window pixels to DIP.
    fn dip(&self, (x, y): (i32, i32)) -> (f32, f32) {
        (x as f32 * 96.0 / self.dpi, y as f32 * 96.0 / self.dpi)
    }

    /// Sizes the window to the layout and pins it above the tray.
    fn fit(&mut self) {
        let Some((lw, lh)) = self.ctl.size() else {
            return;
        };
        let (w, h) = (self.px(lw), self.px(lh));
        let margin = self.px(MARGIN);
        let (right, bottom) = (self.work.right, self.work.bottom);
        self.position(
            right - w - margin,
            bottom - h - margin,
            w,
            h,
            SWP_NOACTIVATE,
        );
    }

    /// Moves the (still tiny) window onto the screen with the pointer first,
    /// so the DPI read afterwards is that screen's.
    fn move_to_pointer_screen(&mut self) {
        let mut pt = POINT::default();
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `pt` and `info` are writable locals; DEFAULTTOPRIMARY
        // always yields a monitor.
        unsafe {
            let _ = GetCursorPos(&mut pt);
            let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
            let _ = GetMonitorInfoW(monitor, &mut info);
        }
        self.work = info.rcWork;
        self.position(
            self.work.right - 20,
            self.work.bottom - 20,
            10,
            10,
            SWP_NOACTIVATE,
        );
        // SAFETY: `self.hwnd` is this live window.
        self.dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32;
    }

    fn set_border(&self, color: crate::core::view::Color) {
        let bgr = u32::from(color.r) | (u32::from(color.g) << 8) | (u32::from(color.b) << 16);
        set_window_attribute(self.hwnd, DWMWA_BORDER_COLOR, &bgr);
    }

    fn position(&self, x: i32, y: i32, w: i32, h: i32, flags: SET_WINDOW_POS_FLAGS) {
        // SAFETY: `self.hwnd` is this live window; the rest are plain values.
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, flags);
        }
    }
}

impl Drop for Flyout {
    fn drop(&mut self) {
        if !self.alive() {
            return;
        }
        // SAFETY: the window was created by `Flyout::new`, is still alive and
        // is destroyed only here.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn create_window() -> Option<HWND> {
    let class = w!("FaderFlyout");
    // SAFETY: loads Windows' shared arrow cursor, which is never freed.
    let arrow = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let wc = WNDCLASSW {
        style: CS_DROPSHADOW | CS_DBLCLKS,
        lpfnWndProc: Some(proc),
        hInstance: instance(),
        lpszClassName: class,
        hCursor: arrow,
        ..Default::default()
    };
    // SAFETY: `wc` names a static class string and a window procedure that
    // lives for the whole program; all window strings are static too.
    unsafe {
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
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
    }
    .ok()
}

/// Sets a DWM window attribute whose value is a plain `T`. Older Windows
/// versions ignore attributes they don't know, which is fine here.
fn set_window_attribute<T: Copy>(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: &T) {
    // SAFETY: `value` points to a live `T` of exactly the size passed.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            (value as *const T).cast(),
            std::mem::size_of::<T>() as u32,
        );
    }
}

fn release_capture() {
    // SAFETY: takes nothing; harmless if nothing was captured.
    unsafe {
        let _ = ReleaseCapture();
    }
}
