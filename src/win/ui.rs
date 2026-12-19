//! The tray icon, its menu, the level popup and the icon itself, in plain
//! Win32 so the whole app stays a few hundred KB.

use crate::win::util::{pcwstr, wide};
use std::cell::RefCell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateBitmap, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DeleteObject, DrawTextW, EndPaint, FillRect, GetMonitorInfoW, InvalidateRect,
    MonitorFromWindow, RoundRect, SelectObject, SetBkMode, SetTextColor, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DIB_RGB_COLORS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_SEMIBOLD,
    HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PS_NULL, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, KillTimer, PostMessageW, RegisterClassW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow,
    TrackPopupMenu, HICON, HMENU, HWND_TOPMOST, ICONINFO, LWA_ALPHA, MF_CHECKED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, SM_CXSCREEN, SM_CXSMICON, SM_CYSCREEN, SWP_NOACTIVATE,
    SW_HIDE, SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE,
    WM_NULL, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

pub const WM_TRAY: u32 = 0x8000 + 1; // WM_APP + 1

pub fn instance() -> HINSTANCE {
    unsafe {
        GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    }
}

fn scale(px: i32) -> i32 {
    let dpi = unsafe { GetDpiForSystem() }.max(96) as i32;
    px * dpi / 96
}

/// Draws the tray icon: three mixer faders at different heights.
pub fn make_icon() -> HICON {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let mut px = vec![0u32; (size * size) as usize];
    let teal = 0xFF_3D_C8_A8u32; // ARGB
    let s = size as f32;
    let track_w = (s / 16.0).max(1.0) as i32;
    let knob_w = (s * 0.22) as i32;
    let knob_h = (s * 0.16).max(3.0) as i32;
    for (i, knob_y) in [(0.25f32, 0.62f32), (0.5, 0.30), (0.75, 0.50)] {
        let cx = (s * i) as i32;
        for y in (s * 0.08) as i32..(s * 0.92) as i32 {
            for x in cx - track_w / 2..cx - track_w / 2 + track_w {
                px[(y * size + x) as usize] = 0xB0_3D_C8_A8;
            }
        }
        let ky = (s * knob_y) as i32;
        for y in ky - knob_h / 2..ky - knob_h / 2 + knob_h {
            for x in cx - knob_w / 2..cx - knob_w / 2 + knob_w {
                if (0..size).contains(&x) && (0..size).contains(&y) {
                    px[(y * size + x) as usize] = teal;
                }
            }
        }
    }
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color: HBITMAP = match CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        {
            Ok(b) => b,
            Err(_) => return HICON::default(),
        };
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
        let mask_bits = vec![0u8; ((size + 15) / 16 * 2 * size) as usize];
        let mask = CreateBitmap(size, size, 1, 1, Some(mask_bits.as_ptr() as *const _));
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon
    }
}

fn copy_into<const N: usize>(dst: &mut [u16; N], s: &str) {
    let mut i = 0;
    for u in s.encode_utf16() {
        if i + 1 >= N {
            break;
        }
        dst[i] = u;
        i += 1;
    }
    dst[i] = 0;
}

pub struct Tray {
    data: NOTIFYICONDATAW,
}

impl Tray {
    pub fn new(hwnd: HWND, icon: HICON) -> Tray {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon,
            ..Default::default()
        };
        copy_into(&mut data.szTip, "Fader");
        let t = Tray { data };
        t.add();
        t
    }

    /// Also used after Explorer restarts, when every tray icon is lost.
    pub fn add(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.data);
        }
    }

    pub fn set_tip(&mut self, tip: &str) {
        copy_into(&mut self.data.szTip, tip);
        self.data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data);
        }
    }

    /// A Windows notification from the tray icon, for things you need to read.
    pub fn notify(&mut self, title: &str, body: &str, warning: bool) {
        let mut d = self.data;
        d.uFlags = NIF_INFO;
        copy_into(&mut d.szInfoTitle, title);
        copy_into(&mut d.szInfo, body);
        d.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    pub fn remove(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
        }
    }
}

pub enum MenuItem {
    Item {
        id: u32,
        text: String,
        checked: bool,
        enabled: bool,
    },
    Sub {
        text: String,
        items: Vec<MenuItem>,
    },
    Separator,
}

fn build(menu: HMENU, items: &[MenuItem]) {
    unsafe {
        for it in items {
            match it {
                MenuItem::Item {
                    id,
                    text,
                    checked,
                    enabled,
                } => {
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED;
                    }
                    let w = wide(text);
                    let _ = AppendMenuW(menu, flags, *id as usize, pcwstr(&w));
                }
                MenuItem::Sub { text, items } => {
                    if let Ok(sub) = CreatePopupMenu() {
                        build(sub, items);
                        let w = wide(text);
                        let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, pcwstr(&w));
                    }
                }
                MenuItem::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
            }
        }
    }
}

/// Shows the menu at the mouse and returns the chosen id, or 0.
pub fn show_menu(hwnd: HWND, items: &[MenuItem]) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        build(menu, items);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    }
}

/// The Windows "open file" box, for picking an app's exe.
pub fn choose_exe(owner: HWND) -> Option<String> {
    file_dialog(
        owner,
        "Apps (*.exe)\0*.exe\0",
        "Choose an app for this group",
        None,
    )
}

/// The Windows "open file" (or, with `save_as`, "save as") box.
pub fn file_dialog(
    owner: HWND,
    filter: &str,
    title: &str,
    save_as: Option<&str>,
) -> Option<String> {
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
        OFN_OVERWRITEPROMPT, OPENFILENAMEW,
    };
    let filter = wide(filter);
    let title = wide(title);
    let ext = wide("toml");
    let mut buf = vec![0u16; 1024];
    if let Some(name) = save_as {
        for (i, u) in name.encode_utf16().take(1000).enumerate() {
            buf[i] = u;
        }
    }
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: pcwstr(&filter),
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: pcwstr(&title),
        lpstrDefExt: if save_as.is_some() {
            pcwstr(&ext)
        } else {
            PCWSTR::null()
        },
        Flags: OFN_NOCHANGEDIR
            | if save_as.is_some() {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    let ok = unsafe {
        if save_as.is_some() {
            GetSaveFileNameW(&mut ofn).as_bool()
        } else {
            GetOpenFileNameW(&mut ofn).as_bool()
        }
    };
    if !ok {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

// ---------------------------------------------------------------------------
// Level popup. Shows over borderless/windowed games; exclusive fullscreen
// games draw over everything, so there it simply isn't seen.

#[derive(Clone)]
pub struct OsdRow {
    pub label: String,
    pub value: String,
    /// 0.0–1.0 for a bar, or None for a plain message.
    pub level: Option<f32>,
    pub muted: bool,
}

thread_local! {
    static OSD_ROWS: RefCell<Vec<OsdRow>> = const { RefCell::new(Vec::new()) };
}

const OSD_TIMER: usize = 77;

pub struct Osd {
    hwnd: HWND,
}

impl Osd {
    pub fn new() -> Option<Osd> {
        unsafe {
            let class = w!("FaderOsd");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(osd_proc),
                hInstance: instance(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let ex: WINDOW_EX_STYLE = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE;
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
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA);
            Some(Osd { hwnd })
        }
    }

    pub fn show(&self, rows: Vec<OsdRow>) {
        if rows.is_empty() {
            return;
        }
        let n = rows.len().min(4) as i32;
        OSD_ROWS.with(|r| *r.borrow_mut() = rows.into_iter().take(4).collect());
        unsafe {
            let w = scale(300);
            let h = scale(16) + n * scale(46);
            // On the screen you're playing on, not always the main one.
            let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let screen = if GetMonitorInfoW(mon, &mut mi).as_bool() {
                mi.rcMonitor
            } else {
                RECT {
                    left: 0,
                    top: 0,
                    right: GetSystemMetrics(SM_CXSCREEN),
                    bottom: GetSystemMetrics(SM_CYSCREEN),
                }
            };
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                screen.left + (screen.right - screen.left - w) / 2,
                screen.bottom - h - scale(140),
                w,
                h,
                SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(Some(self.hwnd), None, true);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = KillTimer(Some(self.hwnd), OSD_TIMER);
            SetTimer(Some(self.hwnd), OSD_TIMER, 1400, None);
        }
    }
}

unsafe fn text(
    hdc: HDC,
    s: &str,
    rect: &mut RECT,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let mut w: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(hdc, &mut w, rect, flags | DT_SINGLELINE | DT_VCENTER);
}

unsafe extern "system" fn osd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == OSD_TIMER => {
            let _ = KillTimer(Some(hwnd), OSD_TIMER);
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
            let bg = CreateSolidBrush(COLORREF(0x00_20_1C_1C));
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(HGDIOBJ(bg.0));
            let font = CreateFontW(
                -scale(17),
                0,
                0,
                0,
                FW_SEMIBOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                FF_DONTCARE.0 as u32,
                w!("Segoe UI"),
            );
            let old = SelectObject(hdc, HGDIOBJ(font.0));
            SetBkMode(hdc, TRANSPARENT);
            let pad = scale(16);
            let row_h = scale(46);
            OSD_ROWS.with(|rows| {
                for (i, row) in rows.borrow().iter().enumerate() {
                    let top = scale(8) + i as i32 * row_h;
                    SetTextColor(
                        hdc,
                        COLORREF(if row.muted {
                            0x00_80_80_80
                        } else {
                            0x00_F0_F0_F0
                        }),
                    );
                    let mut r = RECT {
                        left: pad,
                        top,
                        right: rc.right - pad,
                        bottom: top + scale(26),
                    };
                    text(hdc, &row.label, &mut r, DT_LEFT);
                    let mut r = RECT {
                        left: pad,
                        top,
                        right: rc.right - pad,
                        bottom: top + scale(26),
                    };
                    text(hdc, &row.value, &mut r, DT_RIGHT);
                    if let Some(level) = row.level {
                        let y = top + scale(30);
                        let full = RECT {
                            left: pad,
                            top: y,
                            right: rc.right - pad,
                            bottom: y + scale(6),
                        };
                        let track = CreateSolidBrush(COLORREF(0x00_48_44_44));
                        FillRect(hdc, &full, track);
                        let _ = DeleteObject(HGDIOBJ(track.0));
                        let width =
                            ((full.right - full.left) as f32 * level.clamp(0.0, 1.0)) as i32;
                        let fill_color = if row.muted {
                            0x00_70_70_70
                        } else {
                            0x00_A8_C8_3D
                        }; // BGR teal
                        let fill = CreateSolidBrush(COLORREF(fill_color));
                        let pen = CreatePen(PS_NULL, 0, COLORREF(0));
                        let op = SelectObject(hdc, HGDIOBJ(pen.0));
                        let ob = SelectObject(hdc, HGDIOBJ(fill.0));
                        if width > 0 {
                            let _ = RoundRect(
                                hdc,
                                full.left,
                                full.top,
                                full.left + width + 1,
                                full.bottom + 1,
                                scale(6),
                                scale(6),
                            );
                        }
                        SelectObject(hdc, ob);
                        SelectObject(hdc, op);
                        let _ = DeleteObject(HGDIOBJ(fill.0));
                        let _ = DeleteObject(HGDIOBJ(pen.0));
                    }
                }
            });
            SelectObject(hdc, old);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
