//! The level popup a hotkey shows near the bottom of the screen. It shows
//! over borderless and windowed games; exclusive fullscreen games draw over
//! everything, so there it simply isn't seen.

use super::{instance, scale};
use crate::win::gdi::{Canvas, Owned};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromWindow, DT_LEFT, DT_RIGHT, FW_SEMIBOLD,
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
}

impl OsdRow {
    /// A row with words only, no level bar. Greyed out when `dim`.
    pub fn message(label: &str, value: impl Into<String>, dim: bool) -> OsdRow {
        OsdRow {
            label: label.into(),
            value: value.into(),
            level: None,
            muted: dim,
        }
    }
}

const MAX_ROWS: usize = 4;
const HIDE_TIMER: usize = 77;
const SHOWN_MS: u32 = 1400;
const OPACITY: u8 = 235;

// Colours are 0x00BBGGRR, as GDI wants them.
const BACKGROUND: u32 = 0x00_20_1C_1C;
const TEXT: u32 = 0x00_F0_F0_F0;
const TEXT_MUTED: u32 = 0x00_80_80_80;
const TRACK: u32 = 0x00_48_44_44;
const FILL: u32 = 0x00_A8_C8_3D; // teal
const FILL_MUTED: u32 = 0x00_70_70_70;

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
        // SAFETY: `hwnd` is the layered window just created.
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), OPACITY, LWA_ALPHA);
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
    let font = Owned::font(scale(17), FW_SEMIBOLD);
    let _font = canvas.select(&font);
    let pad = scale(16);
    for (i, row) in rows.iter().enumerate() {
        let top = scale(8) + i as i32 * scale(46);
        let line = RECT {
            left: pad,
            top,
            right: bounds.right - pad,
            bottom: top + scale(26),
        };
        paint_row(canvas, row, line);
    }
}

/// A row's label and value on one line, with its level bar under them.
fn paint_row(canvas: &Canvas, row: &OsdRow, line: RECT) {
    let color = if row.muted { TEXT_MUTED } else { TEXT };
    canvas.text(&row.label, line, color, DT_LEFT);
    canvas.text(&row.value, line, color, DT_RIGHT);
    let Some(level) = row.level else {
        return;
    };
    let y = line.bottom + scale(4);
    let track = RECT {
        top: y,
        bottom: y + scale(6),
        ..line
    };
    canvas.fill(&track, &Owned::brush(TRACK));
    let filled = ((track.right - track.left) as f32 * level.clamp(0.0, 1.0)) as i32;
    if filled <= 0 {
        return;
    }
    let brush = Owned::brush(if row.muted { FILL_MUTED } else { FILL });
    let pen = Owned::no_pen();
    let _pen = canvas.select(&pen);
    let _brush = canvas.select(&brush);
    let bar = RECT {
        right: track.left + filled + 1,
        bottom: track.bottom + 1,
        ..track
    };
    canvas.round_rect(&bar, scale(6));
}
