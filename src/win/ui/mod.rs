//! The small pieces of plain Win32 interface around the flyout window: the
//! tray icon and its menu, the level popup, the file boxes and the icon.
//! Plain Win32 keeps the whole app a little over a megabyte.

mod dialog;
mod icon;
mod osd;
mod tray;

pub use dialog::{choose_exe, file_dialog};
pub use icon::make_icon;
pub use osd::{Osd, OsdRow};
pub use tray::{show_menu, MenuItem, Tray, WM_TRAY};

use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;

/// This program's module handle, for registering window classes.
pub fn instance() -> HINSTANCE {
    // SAFETY: with no name, GetModuleHandleW returns the running exe's own
    // handle, which stays valid for the life of the process.
    let module = unsafe { GetModuleHandleW(None) };
    module.map(|m| HINSTANCE(m.0)).unwrap_or_default()
}

/// `px` at 96 DPI, scaled to the screen's DPI.
fn scale(px: i32) -> i32 {
    // SAFETY: takes nothing and returns a number.
    let dpi = unsafe { GetDpiForSystem() }.max(96) as i32;
    px * dpi / 96
}
