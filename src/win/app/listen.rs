//! Hearing presses of hotkey keys that a game in front keeps from Windows'
//! hotkeys. Fader only listens: the key still reaches the app in front, and
//! Fader never reads, opens or sends anything to it. Keys that no hotkey
//! uses are dropped as soon as they're heard, and none is logged or kept.

use super::*;
use crate::core::hotkey::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use crate::core::hotkey_fallback::{Press, WAIT};
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD,
};
use windows::Win32::UI::Shell::IsUserAnAdmin;
use windows::Win32::UI::WindowsAndMessaging::RI_KEY_BREAK;

/// The timer that acts on presses whose hotkey didn't come.
pub(super) const FALLBACK_TIMER: usize = 3;

/// Asks Windows for key presses even while Fader isn't in front.
fn listen_to_keys(hwnd: HWND) -> windows::core::Result<()> {
    let keyboard = RAWINPUTDEVICE {
        usUsagePage: 0x01,
        usUsage: 0x06,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    };
    // SAFETY: one device entry for Fader's own live window, and its size.
    unsafe { RegisterRawInputDevices(&[keyboard], std::mem::size_of::<RAWINPUTDEVICE>() as u32) }
}

/// The key in a WM_INPUT message: its virtual-key code, and whether it
/// went down (or repeated) rather than up.
pub(super) fn key_in(lp: LPARAM) -> Option<(u32, bool)> {
    let mut raw = RAWINPUT::default();
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    // SAFETY: `lp` is the handle WM_INPUT came with; `raw` is a whole
    // RAWINPUT, big enough for a keyboard's, and `size` says so.
    let got = unsafe {
        GetRawInputData(
            HRAWINPUT(lp.0 as _),
            RID_INPUT,
            Some(&mut raw as *mut RAWINPUT as *mut std::ffi::c_void),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if got == u32::MAX || raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return None;
    }
    // SAFETY: the header says this is keyboard input.
    let key = unsafe { raw.data.keyboard };
    Some((
        u32::from(key.VKey),
        u32::from(key.Flags) & RI_KEY_BREAK == 0,
    ))
}

/// The modifiers held now, as hotkeys name them.
fn modifiers_held() -> u32 {
    // SAFETY: plain key codes; the call only reads key state.
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000 != 0;
    let mut mods = 0;
    if down(VK_CONTROL.0) {
        mods |= MOD_CONTROL;
    }
    if down(VK_MENU.0) {
        mods |= MOD_ALT;
    }
    if down(VK_SHIFT.0) {
        mods |= MOD_SHIFT;
    }
    if down(VK_LWIN.0) || down(VK_RWIN.0) {
        mods |= MOD_WIN;
    }
    mods
}

impl App {
    /// Starts listening for hotkey keys, and says in the log whether Fader
    /// runs as administrator: a game that does, and Fader doesn't, keeps
    /// every key from Fader while it's in front.
    pub(super) fn start_listening(&mut self) {
        // SAFETY: no arguments; it only reads this process's token.
        let admin = unsafe { IsUserAnAdmin() }.as_bool();
        match listen_to_keys(self.hwnd) {
            Ok(()) => log(format!(
                "Hotkeys: also listening for their keys, for games that turn hotkeys off ({})",
                if admin {
                    "Fader runs as administrator"
                } else {
                    "Fader runs without administrator rights"
                }
            )),
            Err(e) => log(format!("Hotkeys: couldn't listen for their keys: {e}")),
        }
    }

    /// A key went down or up. Only the keys of registered hotkeys go
    /// further; everything else is dropped here.
    pub(super) fn on_key(&mut self, vk: u32, down: bool) {
        let bindings = &self.settings.config.bindings;
        let registered = || {
            self.hotkeys
                .iter()
                .filter_map(|&id| Some((id, bindings.get((id - 1) as usize)?)))
        };
        if !registered().any(|(_, b)| b.hotkey.vk == vk) {
            return;
        }
        if !down {
            self.fallback.key_up(vk);
            return;
        }
        let mods = modifiers_held();
        let press = registered()
            .find(|(_, b)| b.hotkey.vk == vk && b.hotkey.mods == mods)
            .map(|(id, b)| Press {
                id,
                repeats: b.actions.iter().all(Action::repeats),
            });
        let Some(press) = press else {
            return;
        };
        if self.fallback.key_down(vk, press, Instant::now()) {
            self.start_timer(FALLBACK_TIMER, WAIT.as_millis() as u32 + 5);
        }
    }

    /// Does the hotkeys whose presses waited without them, as a game in
    /// front kept them from Windows.
    pub(super) fn fallback_tick(&mut self) {
        let due = self.fallback.due(Instant::now());
        if !self.fallback.waiting() {
            self.stop_timer(FALLBACK_TIMER);
        }
        for id in due {
            let front = self.front.clone().unwrap_or_else(|| "an app".into());
            if self.fallback_logged.insert(front.clone()) {
                log(format!(
                    "Hotkeys: {front} keeps Windows' hotkeys from Fader while it's in front, so Fader acts on the key presses it hears"
                ));
            }
            self.run_hotkey(id);
        }
    }
}
