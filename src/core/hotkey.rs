//! Parsing of hotkey strings such as `Ctrl+Alt+Up` into the modifier flags and
//! virtual-key code that Windows' `RegisterHotKey` takes. Kept free of any
//! Windows types so it can be tested anywhere.

use std::fmt;

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyError(pub String);

impl fmt::Display for HotkeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Hotkey {
    pub fn parse(s: &str) -> Result<Hotkey, HotkeyError> {
        let parts: Vec<&str> = s.split('+').map(str::trim).collect();
        if parts.iter().any(|p| p.is_empty()) {
            return Err(HotkeyError(format!(
                "\"{s}\" has an empty part; write keys like Ctrl+Alt+Up"
            )));
        }
        let Some((key, mods)) = parts.split_last() else {
            return Err(HotkeyError("A hotkey can't be empty".into()));
        };
        let mut flags = 0;
        for m in mods {
            let bit = match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => MOD_CONTROL,
                "alt" => MOD_ALT,
                "shift" => MOD_SHIFT,
                "win" | "super" | "meta" => MOD_WIN,
                other => {
                    return Err(HotkeyError(format!(
                        "\"{other}\" in \"{s}\" is not a modifier (use Ctrl, Alt, Shift or Win)"
                    )))
                }
            };
            if flags & bit != 0 {
                return Err(HotkeyError(format!("\"{s}\" repeats a modifier")));
            }
            flags |= bit;
        }
        let vk = vk_from_name(key)
            .ok_or_else(|| HotkeyError(format!("\"{key}\" in \"{s}\" is not a key name I know")))?;
        Ok(Hotkey { mods: flags, vk })
    }
}

impl Hotkey {
    /// A key pressed in the hotkey recorder, if it's one the settings file
    /// can name (so it reads back the same).
    pub fn from_parts(mods: u32, vk: u32) -> Option<Hotkey> {
        let h = Hotkey {
            mods: mods & (MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN),
            vk,
        };
        (Hotkey::parse(&h.to_string()).ok() == Some(h)).then_some(h)
    }

    /// Whether this key can be taken from every app without getting in the
    /// way of typing. Letters, digits and the like need Ctrl, Alt or Win.
    pub fn safe_to_take(&self) -> bool {
        if self.mods & (MOD_CONTROL | MOD_ALT | MOD_WIN) != 0 {
            return true;
        }
        matches!(self.vk, 0x70..=0x87 | 0x13 | 0x91 | 0xAD..=0xB3)
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (bit, name) in [
            (MOD_CONTROL, "Ctrl"),
            (MOD_ALT, "Alt"),
            (MOD_SHIFT, "Shift"),
            (MOD_WIN, "Win"),
        ] {
            if self.mods & bit != 0 {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&name_from_vk(self.vk))
    }
}

const NAMED: &[(&str, u32)] = &[
    ("backspace", 0x08),
    ("tab", 0x09),
    ("enter", 0x0D),
    ("return", 0x0D),
    ("pause", 0x13),
    ("capslock", 0x14),
    ("esc", 0x1B),
    ("escape", 0x1B),
    ("space", 0x20),
    ("pageup", 0x21),
    ("pgup", 0x21),
    ("pagedown", 0x22),
    ("pgdn", 0x22),
    ("end", 0x23),
    ("home", 0x24),
    ("left", 0x25),
    ("up", 0x26),
    ("right", 0x27),
    ("down", 0x28),
    ("printscreen", 0x2C),
    ("insert", 0x2D),
    ("ins", 0x2D),
    ("delete", 0x2E),
    ("del", 0x2E),
    ("num0", 0x60),
    ("num1", 0x61),
    ("num2", 0x62),
    ("num3", 0x63),
    ("num4", 0x64),
    ("num5", 0x65),
    ("num6", 0x66),
    ("num7", 0x67),
    ("num8", 0x68),
    ("num9", 0x69),
    ("nummul", 0x6A),
    ("numadd", 0x6B),
    ("numplus", 0x6B),
    ("numsub", 0x6D),
    ("numminus", 0x6D),
    ("numdecimal", 0x6E),
    ("numdiv", 0x6F),
    ("numlock", 0x90),
    ("scrolllock", 0x91),
    ("volumemute", 0xAD),
    ("volumedown", 0xAE),
    ("volumeup", 0xAF),
    ("medianext", 0xB0),
    ("mediaprev", 0xB1),
    ("mediastop", 0xB2),
    ("mediaplaypause", 0xB3),
    ("semicolon", 0xBA),
    ("equals", 0xBB),
    ("plus", 0xBB),
    ("comma", 0xBC),
    ("minus", 0xBD),
    ("period", 0xBE),
    ("slash", 0xBF),
    ("backtick", 0xC0),
    ("tilde", 0xC0),
    ("leftbracket", 0xDB),
    ("backslash", 0xDC),
    ("rightbracket", 0xDD),
    ("quote", 0xDE),
];

pub fn vk_from_name(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    if lower.len() == 1 {
        let c = lower.as_bytes()[0];
        if c.is_ascii_lowercase() {
            return Some(c.to_ascii_uppercase() as u32);
        }
        if c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|d| d.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
    }
    NAMED.iter().find(|(n, _)| *n == lower).map(|&(_, vk)| vk)
}

pub fn name_from_vk(vk: u32) -> String {
    match vk {
        0x41..=0x5A | 0x30..=0x39 => (vk as u8 as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => NAMED
            .iter()
            .find(|&&(_, v)| v == vk)
            .map(|(n, _)| {
                let mut c = n.chars();
                c.next()
                    .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                    .unwrap_or_default()
            })
            .unwrap_or_else(|| format!("0x{vk:02X}")),
    }
}

/// The X11 keysym for a Windows virtual-key code, for grabbing hotkeys on Linux.
pub fn x11_keysym(vk: u32) -> Option<u32> {
    Some(match vk {
        0x41..=0x5A => vk + 0x20, // letters: lowercase keysyms
        0x30..=0x39 => vk,
        0x70..=0x87 => 0xFFBE + (vk - 0x70), // F1..F24
        0x60..=0x69 => 0xFFB0 + (vk - 0x60), // keypad digits
        0x6A => 0xFFAA,
        0x6B => 0xFFAB,
        0x6D => 0xFFAD,
        0x6E => 0xFFAE,
        0x6F => 0xFFAF,
        0x08 => 0xFF08,
        0x09 => 0xFF09,
        0x0D => 0xFF0D,
        0x13 => 0xFF13,
        0x14 => 0xFFE5,
        0x1B => 0xFF1B,
        0x20 => 0x20,
        0x21 => 0xFF55,
        0x22 => 0xFF56,
        0x23 => 0xFF57,
        0x24 => 0xFF50,
        0x25 => 0xFF51,
        0x26 => 0xFF52,
        0x27 => 0xFF53,
        0x28 => 0xFF54,
        0x2C => 0xFF61,
        0x2D => 0xFF63,
        0x2E => 0xFFFF,
        0x90 => 0xFF7F,
        0x91 => 0xFF14,
        0xAD => 0x1008FF12,
        0xAE => 0x1008FF11,
        0xAF => 0x1008FF13,
        0xB0 => 0x1008FF17,
        0xB1 => 0x1008FF16,
        0xB2 => 0x1008FF15,
        0xB3 => 0x1008FF14,
        0xBA => 0x3B,
        0xBB => 0x3D,
        0xBC => 0x2C,
        0xBD => 0x2D,
        0xBE => 0x2E,
        0xBF => 0x2F,
        0xC0 => 0x60,
        0xDB => 0x5B,
        0xDC => 0x5C,
        0xDD => 0x5D,
        0xDE => 0x27,
        _ => return None,
    })
}

/// A hotkey as the desktop's global shortcuts portal takes it: modifiers
/// in capitals and the key by its keysym name, as in "CTRL+SHIFT+F7".
/// `None` for a key it has no name for.
pub fn portal_trigger(h: &Hotkey) -> Option<String> {
    let key = match h.vk {
        0x41..=0x5A => ((h.vk as u8) as char).to_ascii_lowercase().to_string(),
        0x30..=0x39 => ((h.vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", h.vk - 0x6F),
        0x60..=0x69 => format!("KP_{}", h.vk - 0x60),
        _ => KEYSYM_NAMES
            .iter()
            .find(|&&(vk, _)| vk == h.vk)?
            .1
            .to_string(),
    };
    let mut out = String::new();
    for (bit, name) in [
        (MOD_CONTROL, "CTRL"),
        (MOD_ALT, "ALT"),
        (MOD_SHIFT, "SHIFT"),
        (MOD_WIN, "LOGO"),
    ] {
        if h.mods & bit != 0 {
            out.push_str(name);
            out.push('+');
        }
    }
    out.push_str(&key);
    Some(out)
}

/// Keysym names for the keys that aren't letters, digits or F keys.
const KEYSYM_NAMES: &[(u32, &str)] = &[
    (0x08, "BackSpace"),
    (0x09, "Tab"),
    (0x0D, "Return"),
    (0x13, "Pause"),
    (0x14, "Caps_Lock"),
    (0x1B, "Escape"),
    (0x20, "space"),
    (0x21, "Page_Up"),
    (0x22, "Page_Down"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2C, "Print"),
    (0x2D, "Insert"),
    (0x2E, "Delete"),
    (0x6A, "KP_Multiply"),
    (0x6B, "KP_Add"),
    (0x6D, "KP_Subtract"),
    (0x6E, "KP_Decimal"),
    (0x6F, "KP_Divide"),
    (0x90, "Num_Lock"),
    (0x91, "Scroll_Lock"),
    (0xAD, "XF86AudioMute"),
    (0xAE, "XF86AudioLowerVolume"),
    (0xAF, "XF86AudioRaiseVolume"),
    (0xB0, "XF86AudioNext"),
    (0xB1, "XF86AudioPrev"),
    (0xB2, "XF86AudioStop"),
    (0xB3, "XF86AudioPlay"),
    (0xBA, "semicolon"),
    (0xBB, "equal"),
    (0xBC, "comma"),
    (0xBD, "minus"),
    (0xBE, "period"),
    (0xBF, "slash"),
    (0xC0, "grave"),
    (0xDB, "bracketleft"),
    (0xDC, "backslash"),
    (0xDD, "bracketright"),
    (0xDE, "apostrophe"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_triggers_name_keys_by_keysym() {
        let t = |s: &str| Hotkey::parse(s).ok().and_then(|h| portal_trigger(&h));
        assert_eq!(t("F7").as_deref(), Some("F7"));
        assert_eq!(t("Shift+F8").as_deref(), Some("SHIFT+F8"));
        assert_eq!(t("Ctrl+Alt+Left").as_deref(), Some("CTRL+ALT+Left"));
        assert_eq!(t("Ctrl+Alt+D").as_deref(), Some("CTRL+ALT+d"));
        assert_eq!(t("Win+Num5").as_deref(), Some("LOGO+KP_5"));
        assert_eq!(t("VolumeUp").as_deref(), Some("XF86AudioRaiseVolume"));
        assert_eq!(portal_trigger(&Hotkey { mods: 0, vk: 0xFE }), None);
        // Every named key has a keysym name, so none is left out.
        for &(_, vk) in NAMED {
            assert!(
                portal_trigger(&Hotkey { mods: 0, vk }).is_some(),
                "0x{vk:02X}"
            );
        }
    }

    #[test]
    fn parses_modifiers_and_arrow() {
        assert_eq!(
            Hotkey::parse("Ctrl+Alt+Up").unwrap(),
            Hotkey {
                mods: MOD_CONTROL | MOD_ALT,
                vk: 0x26
            }
        );
    }

    #[test]
    fn is_case_and_space_insensitive() {
        assert_eq!(
            Hotkey::parse(" ctrl + SHIFT + pagedown ").unwrap(),
            Hotkey {
                mods: MOD_CONTROL | MOD_SHIFT,
                vk: 0x22
            }
        );
    }

    #[test]
    fn bare_function_and_numpad_keys() {
        assert_eq!(Hotkey::parse("F13").unwrap(), Hotkey { mods: 0, vk: 0x7C });
        assert_eq!(Hotkey::parse("F24").unwrap().vk, 0x87);
        assert_eq!(
            Hotkey::parse("Alt+NumAdd").unwrap(),
            Hotkey {
                mods: MOD_ALT,
                vk: 0x6B
            }
        );
    }

    #[test]
    fn letters_and_digits() {
        assert_eq!(
            Hotkey::parse("Win+m").unwrap(),
            Hotkey {
                mods: MOD_WIN,
                vk: b'M' as u32
            }
        );
        assert_eq!(Hotkey::parse("Ctrl+7").unwrap().vk, b'7' as u32);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Hotkey::parse("Ctrl+").is_err());
        assert!(Hotkey::parse("Hyper+A").is_err());
        assert!(Hotkey::parse("Ctrl+Ctrl+A").is_err());
        assert!(Hotkey::parse("Ctrl+F25").is_err());
        assert!(Hotkey::parse("Ctrl+Banana").is_err());
    }

    #[test]
    fn recorder_keys() {
        assert_eq!(
            Hotkey::from_parts(MOD_SHIFT, 0x77),
            Hotkey::parse("Shift+F8").ok()
        );
        assert_eq!(Hotkey::from_parts(MOD_CONTROL, 0x07), None, "unnamed key");
        assert!(Hotkey::parse("F8").unwrap().safe_to_take());
        assert!(Hotkey::parse("Shift+F8").unwrap().safe_to_take());
        assert!(Hotkey::parse("Ctrl+M").unwrap().safe_to_take());
        assert!(
            !Hotkey::parse("M").unwrap().safe_to_take(),
            "would stop you typing m"
        );
        assert!(
            !Hotkey::parse("Shift+M").unwrap().safe_to_take(),
            "would stop you typing M"
        );
        assert!(!Hotkey::parse("Space").unwrap().safe_to_take());
        assert!(Hotkey::parse("VolumeUp").unwrap().safe_to_take());
    }

    #[test]
    fn every_named_key_has_an_x11_keysym() {
        for (name, vk) in NAMED {
            assert!(x11_keysym(*vk).is_some(), "{name}");
        }
        assert_eq!(x11_keysym(Hotkey::parse("F8").unwrap().vk), Some(0xFFC5));
        assert_eq!(x11_keysym(b'M' as u32), Some(b'm' as u32));
        assert_eq!(x11_keysym(0x07), None);
    }

    #[test]
    fn display_round_trips() {
        for s in [
            "Ctrl+Alt+Up",
            "Shift+F13",
            "Win+M",
            "Ctrl+Numadd",
            "Ctrl+Alt+Shift+Win+Pagedown",
        ] {
            let k = Hotkey::parse(s).unwrap();
            assert_eq!(Hotkey::parse(&k.to_string()).unwrap(), k, "{s} -> {k}");
        }
        assert_eq!(
            Hotkey::parse("ctrl+alt+up").unwrap().to_string(),
            "Ctrl+Alt+Up"
        );
    }
}
