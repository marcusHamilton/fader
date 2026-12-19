//! Every parser that reads text from outside Fader (the settings file,
//! hotkeys, hotkey actions, the update manifest) must turn garbage into an
//! error, never a crash. These tests throw thousands of broken inputs at
//! them, from a fixed seed so a failure always repeats.

// Test code: a failed expect is a failed test, which is what it should be.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use fader::core::config::{parse_actions, Config, DEFAULT_CONFIG};
use fader::core::hotkey::Hotkey;
use fader::core::update::Manifest;

/// A small, seeded random number generator (xorshift64), so the inputs are
/// the same on every run and every machine.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// A string of up to `max` characters drawn from `alphabet`.
    fn text(&mut self, alphabet: &[char], max: usize) -> String {
        let len = self.below(max + 1);
        (0..len)
            .map(|_| alphabet[self.below(alphabet.len())])
            .collect()
    }

    /// `base` with a few characters deleted, repeated or replaced.
    fn mangle(&mut self, base: &str, alphabet: &[char]) -> String {
        let mut chars: Vec<char> = base.chars().collect();
        for _ in 0..1 + self.below(8) {
            if chars.is_empty() {
                break;
            }
            let at = self.below(chars.len());
            match self.below(3) {
                0 => {
                    chars.remove(at);
                }
                1 => chars.insert(at, chars[at]),
                _ => chars[at] = alphabet[self.below(alphabet.len())],
            }
        }
        chars.into_iter().collect()
    }
}

const ROUNDS: usize = 3_000;

fn alphabet(extra: &str) -> Vec<char> {
    let mut chars: Vec<char> = "abcAZ019 _-+;=\"'[]{}#\n\t.@/\\%".chars().collect();
    chars.extend(extra.chars());
    chars.extend(['é', '🎮', '\u{0}', '\u{FFFF}']);
    chars
}

#[test]
fn broken_settings_files_are_refused_not_crashed_on() {
    let mut dice = Dice(0x5EED_F00D);
    let chars = alphabet("");
    for _ in 0..ROUNDS {
        let text = if dice.below(2) == 0 {
            dice.mangle(DEFAULT_CONFIG, &chars)
        } else {
            dice.text(&chars, 200)
        };
        let _ = Config::parse(&text);
    }
}

#[test]
fn any_text_as_a_hotkey_is_read_or_refused() {
    let mut dice = Dice(0xC0FFEE);
    let chars = alphabet("CtrlAltShiftWinF7");
    for _ in 0..ROUNDS {
        let text = dice.text(&chars, 30);
        if let Ok(hotkey) = Hotkey::parse(&text) {
            // A key Fader reads, it can also write back and read again.
            let again = Hotkey::parse(&hotkey.to_string());
            assert_eq!(again.ok(), Some(hotkey), "{text:?}");
        }
    }
}

#[test]
fn any_text_as_hotkey_actions_is_read_or_refused() {
    let config = Config::parse(DEFAULT_CONFIG).expect("the default settings are valid");
    let mut dice = Dice(0xBADC0DE);
    let chars = alphabet("updownmutesetmirroroutputnextreloadEverythingDiscord");
    for _ in 0..ROUNDS {
        let text = dice.text(&chars, 60);
        let _ = parse_actions(&text, &config.groups);
    }
}

#[test]
fn broken_update_manifests_are_refused_not_crashed_on() {
    let good = r#"{"build": 9, "version": "0.1.0", "commit": "abc", "notes": "x",
        "assets": [{"platform": "windows-x64", "name": "fader.exe", "size": 10,
        "sha256": "00"}]}"#;
    let mut dice = Dice(0xFACADE);
    let chars = alphabet(":,0123456789");
    for _ in 0..ROUNDS {
        let _ = Manifest::parse(&dice.mangle(good, &chars));
    }
}
