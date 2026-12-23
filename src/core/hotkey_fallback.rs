//! Hotkeys while a game has turned them off. Some games read the keyboard
//! in a way that stops Windows' registered hotkeys from firing while they
//! are in front. Fader also hears each key press (only listening: the
//! press still reaches the game), and when a press of a hotkey's keys
//! isn't followed by the hotkey itself within a moment, Fader does that
//! hotkey's action anyway. Every press counts once, whichever way it
//! arrives.
//!
//! Only presses of the keys that hotkeys use are looked at here; every
//! other key is ignored before it reaches this module, and nothing is kept
//! once a key is let go.

use std::time::{Duration, Instant};

/// How long a press waits for its hotkey before Fader acts on it itself.
pub const WAIT: Duration = Duration::from_millis(60);
/// How long a hotkey that came first waits to be matched with its press.
const PAIR: Duration = Duration::from_millis(250);
/// Windows repeats a held key at least this often, so a key "down" again
/// after longer was let go and pressed again, even if its release was
/// missed.
const REPEAT_GAP: Duration = Duration::from_millis(1200);

/// A press of a hotkey's keys, as heard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Press {
    /// The hotkey these keys belong to.
    pub id: i32,
    /// Whether that hotkey repeats while its key is held (volume steps
    /// do; toggles fire once per press).
    pub repeats: bool,
}

#[derive(Debug, Default)]
pub struct HotkeyFallback {
    /// Presses waiting for their hotkey, oldest first.
    waiting: Vec<(i32, Instant)>,
    /// Hotkeys that came before their press was heard.
    ahead: Vec<(i32, Instant)>,
    /// Hotkey keys held down now, and when each was last heard.
    held: Vec<(u32, Instant)>,
}

impl HotkeyFallback {
    /// A hotkey's key went down (or repeated, while held) with exactly
    /// that hotkey's modifiers. Returns whether this press is the first to
    /// wait, so the platform starts its timer: only then, since starting a
    /// running timer again would restart its countdown, and a held key
    /// repeats faster than the wait.
    pub fn key_down(&mut self, vk: u32, press: Press, now: Instant) -> bool {
        let repeat = self.hold(vk, now);
        if repeat && !press.repeats {
            return false;
        }
        self.prune(now);
        if let Some(i) = self.ahead.iter().position(|(id, _)| *id == press.id) {
            // Its hotkey already came: nothing more to do.
            self.ahead.remove(i);
            return false;
        }
        let first = self.waiting.is_empty();
        self.waiting.push((press.id, now));
        first
    }

    /// A hotkey's key went up.
    pub fn key_up(&mut self, vk: u32) {
        self.held.retain(|(k, _)| *k != vk);
    }

    /// Windows delivered hotkey `id`: it's acted on as usual, and its press
    /// no longer waits.
    pub fn hotkey(&mut self, id: i32, now: Instant) {
        self.prune(now);
        match self.waiting.iter().position(|(w, _)| *w == id) {
            Some(i) => {
                self.waiting.remove(i);
            }
            None => self.ahead.push((id, now)),
        }
    }

    /// The hotkeys whose presses waited long enough without them: Fader
    /// acts on these itself.
    pub fn due(&mut self, now: Instant) -> Vec<i32> {
        let (due, waiting) = self
            .waiting
            .iter()
            .partition(|(_, at)| now.saturating_duration_since(*at) >= WAIT);
        self.waiting = waiting;
        due.into_iter().map(|(id, _)| id).collect()
    }

    /// Whether a press still waits, so the platform keeps its timer.
    pub fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Forgets everything, as when hotkeys are taken out to record a key.
    pub fn clear(&mut self) {
        *self = HotkeyFallback::default();
    }

    /// Notes `vk` as held. Returns whether it already was: a repeat.
    fn hold(&mut self, vk: u32, now: Instant) -> bool {
        match self.held.iter_mut().find(|(k, _)| *k == vk) {
            Some((_, at)) => {
                let repeat = now.saturating_duration_since(*at) < REPEAT_GAP;
                *at = now;
                repeat
            }
            None => {
                self.held.push((vk, now));
                false
            }
        }
    }

    fn prune(&mut self, now: Instant) {
        self.ahead
            .retain(|(_, at)| now.saturating_duration_since(*at) < PAIR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F8: u32 = 0x77;
    const STEP: Press = Press {
        id: 1,
        repeats: true,
    };
    const MUTE: Press = Press {
        id: 2,
        repeats: false,
    };

    fn ms(start: Instant, n: u64) -> Instant {
        start + Duration::from_millis(n)
    }

    #[test]
    fn a_press_its_hotkey_follows_counts_once() {
        let t = Instant::now();
        let mut f = HotkeyFallback::default();
        f.key_down(F8, STEP, t);
        f.hotkey(1, ms(t, 2));
        assert!(!f.waiting());
        assert!(f.due(ms(t, 200)).is_empty());
    }

    #[test]
    fn a_hotkey_that_comes_first_counts_once() {
        let t = Instant::now();
        let mut f = HotkeyFallback::default();
        f.hotkey(1, t);
        f.key_down(F8, STEP, ms(t, 1));
        assert!(f.due(ms(t, 200)).is_empty());
    }

    #[test]
    fn a_press_the_game_kept_from_windows_is_done_by_fader() {
        let t = Instant::now();
        let mut f = HotkeyFallback::default();
        f.key_down(F8, STEP, t);
        assert!(f.due(ms(t, 10)).is_empty(), "too soon");
        assert_eq!(f.due(ms(t, 61)), vec![1]);
        assert!(!f.waiting());
        // A hotkey long after doesn't count against a later press.
        f.hotkey(1, ms(t, 100));
        f.key_up(F8);
        f.key_down(F8, STEP, ms(t, 500));
        assert_eq!(f.due(ms(t, 600)), vec![1]);
    }

    #[test]
    fn held_keys_repeat_only_for_hotkeys_that_repeat() {
        let t = Instant::now();
        let mut f = HotkeyFallback::default();
        f.key_down(F8, STEP, t);
        f.key_down(F8, STEP, ms(t, 500));
        f.key_down(F8, STEP, ms(t, 533));
        assert_eq!(f.due(ms(t, 700)).len(), 3);
        let mut f = HotkeyFallback::default();
        f.key_down(F8, MUTE, t);
        f.key_down(F8, MUTE, ms(t, 500));
        assert_eq!(f.due(ms(t, 700)), vec![2]);
        // Let go and pressed again: it fires again.
        f.key_up(F8);
        f.key_down(F8, MUTE, ms(t, 800));
        assert_eq!(f.due(ms(t, 900)), vec![2]);
        // A release that was missed: a press long after is a new one.
        f.key_down(F8, MUTE, ms(t, 3000));
        assert_eq!(f.due(ms(t, 3100)), vec![2]);
    }

    /// A held volume key in a game that keeps hotkeys from Fader: Windows
    /// repeats it every 33 ms, and the platform's timer ticks every 65 ms
    /// from when it's started. Steps must come while the key is held, not
    /// all at once when it's let go.
    #[test]
    fn a_held_key_steps_while_it_is_held() {
        let t = Instant::now();
        let mut f = HotkeyFallback::default();
        let mut timer: Option<u64> = None;
        let mut fired = Vec::new();
        let mut next_repeat = 0;
        for now in 0..=600u64 {
            if now == next_repeat && now <= 500 {
                if f.key_down(F8, STEP, ms(t, now)) {
                    timer = Some(now);
                }
                next_repeat += 33;
            }
            if let Some(started) = timer {
                if now > started && (now - started) % 65 == 0 {
                    fired.extend(f.due(ms(t, now)).into_iter().map(|_| now));
                    if !f.waiting() {
                        timer = None;
                    }
                }
            }
        }
        f.key_up(F8);
        assert_eq!(fired.len(), 16, "{fired:?}");
        assert!(
            fired.iter().filter(|&&at| at <= 260).count() >= 6,
            "{fired:?}"
        );
        assert!(fired.iter().all(|&at| at <= 600));
    }

    #[test]
    fn only_the_first_waiting_press_starts_the_timer() {
        let t = Instant::now();
        let mut f = HotkeyFallback::default();
        assert!(f.key_down(F8, STEP, t));
        assert!(!f.key_down(F8, STEP, ms(t, 33)));
        f.due(ms(t, 200));
        f.key_up(F8);
        assert!(f.key_down(F8, STEP, ms(t, 300)));
    }

    #[test]
    fn clearing_forgets_waiting_presses() {
        let t = Instant::now();
        let mut f = HotkeyFallback::default();
        f.key_down(F8, STEP, t);
        f.clear();
        assert!(f.due(ms(t, 100)).is_empty());
    }
}
