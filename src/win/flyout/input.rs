//! Turning raw Windows message values into what the controller understands.

use crate::core::hotkey::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};

/// The signed x and y packed into a mouse message's LPARAM.
pub fn point_of(lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 & 0xFFFF) as u16 as i16;
    let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i16;
    (i32::from(x), i32::from(y))
}

/// How far the wheel turned, in WHEEL_DELTA units of 120 per notch.
pub fn wheel_delta(wp: WPARAM) -> i32 {
    i32::from(((wp.0 >> 16) & 0xFFFF) as u16 as i16)
}

/// The low word of a WPARAM or LPARAM, e.g. WM_ACTIVATE's state.
pub fn low_word(value: usize) -> u32 {
    (value & 0xFFFF) as u32
}

/// Which modifier keys are held right now, as hotkey flags.
pub fn modifiers_now() -> u32 {
    let held = |key: VIRTUAL_KEY| {
        // SAFETY: GetKeyState takes a key code and returns a number.
        unsafe { GetKeyState(i32::from(key.0)) < 0 }
    };
    let mut mods = 0;
    if held(VK_CONTROL) {
        mods |= MOD_CONTROL;
    }
    if held(VK_MENU) {
        mods |= MOD_ALT;
    }
    if held(VK_SHIFT) {
        mods |= MOD_SHIFT;
    }
    if held(VK_LWIN) || held(VK_RWIN) {
        mods |= MOD_WIN;
    }
    mods
}

/// Joins the UTF-16 units WM_CHAR delivers one at a time back into
/// characters. Emoji and other characters past U+FFFF come in two halves.
#[derive(Default)]
pub struct CharJoiner {
    high: Option<u16>,
}

impl CharJoiner {
    /// The character `unit` completes, if any.
    pub fn push(&mut self, unit: u16) -> Option<char> {
        if (0xD800..0xDC00).contains(&unit) {
            self.high = Some(unit);
            return None;
        }
        match self.high.take() {
            Some(high) if (0xDC00..0xE000).contains(&unit) => {
                char::decode_utf16([high, unit]).next()?.ok()
            }
            _ => char::from_u32(u32::from(unit)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_coordinates_from_other_screens_stay_negative() {
        let packed = ((-5i16 as u16 as isize) << 16) | (-20i16 as u16 as isize);
        assert_eq!(point_of(LPARAM(packed)), (-20, -5));
    }

    #[test]
    fn wheel_down_is_negative() {
        let down = (-120i16 as u16 as usize) << 16;
        assert_eq!(wheel_delta(WPARAM(down)), -120);
    }

    #[test]
    fn emoji_arrive_in_two_halves_and_come_out_whole() {
        let mut joiner = CharJoiner::default();
        let halves: Vec<u16> = "🎮".encode_utf16().collect();
        assert_eq!(joiner.push(halves[0]), None);
        assert_eq!(joiner.push(halves[1]), Some('🎮'));
        assert_eq!(joiner.push(u16::from(b'a')), Some('a'));
    }

    #[test]
    fn a_lone_half_is_dropped() {
        let mut joiner = CharJoiner::default();
        assert_eq!(joiner.push(0xDC00), None);
        assert_eq!(joiner.push(0xD800), None);
        assert_eq!(joiner.push(u16::from(b'b')), Some('b'));
    }
}
