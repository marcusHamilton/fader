//! Starting with Windows: Fader's value under the user's Run key.

use crate::win::registry::Key;
use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::{KEY_READ, KEY_SET_VALUE};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Fader");
/// Starts Fader in the tray without opening its window.
pub(super) const BACKGROUND: &str = "--background";

pub(super) fn startup_enabled() -> bool {
    Key::open(RUN_KEY, KEY_READ).is_some_and(|key| key.has(RUN_VALUE))
}

pub(super) fn set_startup(on: bool) {
    let Some(key) = Key::open(RUN_KEY, KEY_SET_VALUE) else {
        return;
    };
    if !on {
        key.delete(RUN_VALUE);
    } else if let Ok(exe) = std::env::current_exe() {
        // Started at sign-in, Fader waits in the tray without opening.
        key.set_string(RUN_VALUE, &format!("\"{}\" {BACKGROUND}", exe.display()));
    }
}
