//! Making sure only one Fader runs, and handing over to it.

use super::WM_OPEN_WINDOW;
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};

/// How long a freshly updated Fader waits for the old one to exit.
const HANDOVER_TRIES: u32 = 50;
const HANDOVER_STEP: Duration = Duration::from_millis(200);

/// Held for as long as this is the one running Fader.
pub struct OnlyCopy(HANDLE);

impl Drop for OnlyCopy {
    fn drop(&mut self) {
        // SAFETY: the mutex handle was created for this value; closing it
        // lets the next Fader start.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Opens (and maybe creates) Fader's named mutex; true if another Fader
/// already had it.
fn open_mutex() -> Option<(HANDLE, bool)> {
    // SAFETY: a static name and no security attributes. GetLastError is read
    // straight after, before any other call can change it.
    unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\FaderAudioMixer")).ok()?;
        Some((handle, GetLastError() == ERROR_ALREADY_EXISTS))
    }
}

/// Becomes the one running Fader, or None if one is already running.
pub fn claim() -> Option<OnlyCopy> {
    let (handle, taken) = open_mutex()?;
    let copy = OnlyCopy(handle);
    (!taken).then_some(copy)
}

/// Started by an update: waits (up to 10 s) for the old copy to exit.
pub fn wait_for_old_copy() {
    for _ in 0..HANDOVER_TRIES {
        match open_mutex() {
            Some((handle, true)) => drop(OnlyCopy(handle)),
            Some((handle, false)) => {
                drop(OnlyCopy(handle));
                return;
            }
            None => return,
        }
        std::thread::sleep(HANDOVER_STEP);
    }
}

/// Asks the running Fader to open its window, as the Start menu shortcut
/// expects. Windows lets a program bring itself to the front only when the
/// one in front allows it, so this copy (just started by the user) does.
pub fn open_running_copy() {
    for _ in 0..10 {
        // SAFETY: a static class name; the message carries no pointers, and
        // the process id is written to a local.
        unsafe {
            if let Ok(window) = FindWindowW(w!("FaderMain"), None) {
                let mut pid = 0u32;
                GetWindowThreadProcessId(window, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let _ = PostMessageW(Some(window), WM_OPEN_WINDOW, WPARAM(0), LPARAM(0));
                return;
            }
        }
        // The running copy may still be starting up.
        std::thread::sleep(HANDOVER_STEP);
    }
}

/// Asks the running Fader to close. False if none is running.
pub fn close_running_copy() -> bool {
    // SAFETY: a static class name; the message carries no pointers.
    unsafe {
        match FindWindowW(w!("FaderMain"), None) {
            Ok(window) => {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
                true
            }
            Err(_) => false,
        }
    }
}
