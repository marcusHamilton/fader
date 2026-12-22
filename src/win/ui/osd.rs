//! The level popup a hotkey shows near the bottom of the screen. It shows
//! over borderless and windowed games; exclusive fullscreen games draw over
//! everything, so there it simply isn't seen.

use super::{instance, scale};
use crate::core::view::{group_color, Color};
use crate::win::gdi::{Canvas, Owned};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromWindow, DT_LEFT, DT_RIGHT, FW_NORMAL, FW_SEMIBOLD,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetForegroundWindow, GetSystemMetrics, KillTimer,
    RegisterClassW, SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST,
    LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WM_PAINT,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

/// One line of the popup: a group and its level, or a plain message.
#[derive(Clone)]
pub struct OsdRow {
    pub label: String,
    pub value: String,
    /// 0.0–1.0 for a bar, or None for a plain message.
    pub level: Option<f32>,
    pub muted: bool,
    /// The bar's colour: the group's own, as in the window.
    pub accent: Color,
}

impl OsdRow {
    /// A row with words only, no level bar. Greyed out when `dim`.
    pub fn message(label: &str, value: impl Into<String>, dim: bool) -> OsdRow {
        OsdRow {
            label: label.into(),
            value: value.into(),
            level: None,
            muted: dim,
            accent: group_color("", 0),
        }
    }
}

/// A colour as GDI wants it: 0x00BBGGRR.
fn gdi(c: Color) -> u32 {
    (c.b as u32) << 16 | (c.g as u32) << 8 | c.r as u32
}

const MAX_ROWS: usize = 4;
const HIDE_TIMER: usize = 77;
const SHOWN_MS: u32 = 1400;
const OPACITY: u8 = 235;

// Colours are 0x00BBGGRR, as GDI wants them. The popup is always dark, the
// same dark as the window's.
const BACKGROUND: u32 = 0x00_1E_1C_1C;
const TEXT: u32 = 0x00_F7_F5_F5;
const TEXT_MUTED: u32 = 0x00_AD_A8_A8;
const TRACK: u32 = 0x00_50_4A_4A;
const FILL_MUTED: u32 = 0x00_73_6E_6E;

thread_local! {
    /// What the popup shows, read when Windows asks it to paint.
    static ROWS: RefCell<Vec<OsdRow>> = const { RefCell::new(Vec::new()) };
}

/// The popup window. Hidden until `show`, and again after a moment.
pub struct Osd {
    hwnd: HWND,
}

impl Osd {
    pub fn new() -> Option<Osd> {
        let class = w!("FaderOsd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(osd_proc),
            hInstance: instance(),
            lpszClassName: class,
            ..Default::default()
        };
        // SAFETY: `wc` names a static class string and a window procedure
        // that lives for the whole program. Registering twice just fails.
        unsafe { RegisterClassW(&wc) };
        let style =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        // SAFETY: the class was registered above; all strings are static.
        let hwnd = unsafe {
            CreateWindowExW(
                style,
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
        .ok()?;
        // SAFETY: `hwnd` is the layered window just created, and `round`
        // is a live value of exactly the size passed.
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), OPACITY, LWA_ALPHA);
            // Rounded corners like the window's, on Windows 11.
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const round).cast(),
                std::mem::size_of_val(&round) as u32,
            );
        }
        Some(Osd { hwnd })
    }

    /// Shows up to four rows for a moment, on the screen you're playing on.
    pub fn show(&self, rows: Vec<OsdRow>) {
        if rows.is_empty() {
            return;
        }
        let count = rows.len().min(MAX_ROWS) as i32;
        ROWS.with(|r| *r.borrow_mut() = rows.into_iter().take(MAX_ROWS).collect());
        let width = scale(300);
        let height = scale(16) + count * scale(46);
        let screen = playing_screen();
        let left = screen.left + (screen.right - screen.left - width) / 2;
        let top = screen.bottom - height - scale(140);
        // SAFETY: `self.hwnd` is the popup this value created, and it lives
        // as long as the program. The rest are plain values.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                left,
                top,
                width,
                height,
                SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(Some(self.hwnd), None, true);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = KillTimer(Some(self.hwnd), HIDE_TIMER);
            SetTimer(Some(self.hwnd), HIDE_TIMER, SHOWN_MS, None);
        }
    }
}

/// The screen the window in front is on, or the main screen.
fn playing_screen() -> RECT {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: MonitorFromWindow accepts any window, even none, and always
    // returns a monitor with DEFAULTTOPRIMARY. `info` is writable, sized.
    let found = unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    };
    if found {
        return info.rcMonitor;
    }
    // SAFETY: takes constants and returns numbers.
    let (right, bottom) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    RECT {
        left: 0,
        top: 0,
        right,
        bottom,
    }
}

unsafe extern "system" fn osd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp.0 == HIDE_TIMER => {
            // SAFETY: Windows passes the popup's own, live window handle.
            unsafe {
                let _ = KillTimer(Some(hwnd), HIDE_TIMER);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            ROWS.with(|rows| paint(&Canvas::begin(hwnd), &rows.borrow()));
            LRESULT(0)
        }
        // SAFETY: passing Windows' own arguments straight back.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn paint(canvas: &Canvas, rows: &[OsdRow]) {
    let bounds = canvas.bounds();
    canvas.fill(&bounds, &Owned::brush(BACKGROUND));
    let fonts = (
        Owned::font(scale(17), FW_NORMAL),
        Owned::font(scale(17), FW_SEMIBOLD),
    );
    let pad = scale(16);
    for (i, row) in rows.iter().enumerate() {
        let top = scale(8) + i as i32 * scale(46);
        let line = RECT {
            left: pad,
            top,
            right: bounds.right - pad,
            bottom: top + scale(26),
        };
        paint_row(canvas, row, line, &fonts);
    }
}

/// A row's label and, in bold, its value on one line, with its level bar
/// under them. `fonts` are the regular and bold faces.
fn paint_row(canvas: &Canvas, row: &OsdRow, line: RECT, (regular, bold): &(Owned, Owned)) {
    let color = if row.muted { TEXT_MUTED } else { TEXT };
    {
        let _font = canvas.select(regular);
        canvas.text(&row.label, line, color, DT_LEFT);
    }
    {
        let _font = canvas.select(bold);
        canvas.text(&row.value, line, color, DT_RIGHT);
    }
    let Some(level) = row.level else {
        return;
    };
    let y = line.bottom + scale(4);
    let track = RECT {
        top: y,
        bottom: y + scale(6) + 1,
        right: line.right + 1,
        ..line
    };
    let pen = Owned::no_pen();
    let _pen = canvas.select(&pen);
    let track_brush = Owned::brush(TRACK);
    {
        let _brush = canvas.select(&track_brush);
        canvas.round_rect(&track, scale(6));
    }
    let filled = ((line.right - line.left) as f32 * level.clamp(0.0, 1.0)) as i32;
    if filled <= 0 {
        return;
    }
    let fill = if row.muted {
        FILL_MUTED
    } else {
        gdi(row.accent)
    };
    let brush = Owned::brush(fill);
    let _brush = canvas.select(&brush);
    let bar = RECT {
        right: track.left + filled + 1,
        ..track
    };
    canvas.round_rect(&bar, scale(6));
}
