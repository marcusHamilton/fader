//! Follow headphones as a whole: the follower that picks the main output,
//! and the watch that asks known headsets whether they're on, kept in step.

use super::{for_following, phones_score, HeadsetWatch, Opener, UsbId};
use crate::core::devices::{DeviceInfo, HeadphoneFollower};

pub struct FollowHeadphones {
    follower: HeadphoneFollower,
    watch: HeadsetWatch,
}

/// What one look came to.
#[derive(Debug, Default)]
pub struct Look {
    /// The output to make the main one, when it should change.
    pub switch_to: Option<DeviceInfo>,
    /// Lines for Fader's log.
    pub log: Vec<String>,
}

impl FollowHeadphones {
    /// `open` opens a known headset's dongle on this platform.
    pub fn new(open: Opener) -> FollowHeadphones {
        FollowHeadphones {
            follower: HeadphoneFollower::default(),
            watch: HeadsetWatch::new(open),
        }
    }

    /// Follow headphones is off: stops asking headsets, and starts fresh
    /// when it's turned on, so it learns what's plugged in first.
    pub fn off(&mut self) {
        self.follower = HeadphoneFollower::default();
        self.watch.want(Vec::new());
    }

    /// Takes a look at the outputs listed, with the USB device each plays
    /// on when the system says, and at the main output.
    pub fn look(&mut self, outputs: Vec<(DeviceInfo, Option<UsbId>)>, main: Option<&str>) -> Look {
        let seen = for_following(&mut self.watch, outputs);
        let mut log = self.watch.take_log();
        self.follower.already_there(&seen.quiet);
        self.follower.back_again(&seen.woke);
        let score = |d: &DeviceInfo| phones_score(&seen.headsets, d);
        let switch_to = self.follower.next_main(&seen.present, main, score).cloned();
        if let Some(d) = &switch_to {
            log.push(format!("Follow headphones: switching to {}", d.name));
        }
        Look { switch_to, log }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::headset::{Dongle, Model};
    use std::time::{Duration, Instant};

    /// A dongle whose headset is always off.
    struct Off;

    impl Dongle for Off {
        fn ask(&mut self, _: &Model) -> Result<Option<Vec<u8>>, String> {
            let mut reply = vec![0u8; 64];
            reply[0] = 0xb0;
            reply[1] = 0x02;
            Ok(Some(reply))
        }
    }

    fn open(_: &Model) -> Result<Option<Box<dyn Dongle>>, String> {
        Ok(Some(Box::new(Off)))
    }

    fn out(id: &str, name: &str) -> (DeviceInfo, Option<UsbId>) {
        (
            DeviceInfo {
                id: id.into(),
                name: name.into(),
            },
            None,
        )
    }

    /// Marcus's case end to end: the Arctis Nova 5 was already playing when
    /// Fader started, and switching it off goes back to the speakers once
    /// two answers from its dongle agree.
    #[test]
    fn switching_a_known_headset_off_goes_back_to_the_speakers() {
        let mut follow = FollowHeadphones::new(open);
        let outputs = || {
            vec![
                out("spk", "Speakers (Realtek Audio)"),
                out("nova", "Speakers (SteelSeries Arctis Nova 5)"),
            ]
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut said = Vec::new();
        let to = loop {
            let look = follow.look(outputs(), Some("nova"));
            said.extend(look.log);
            if let Some(d) = look.switch_to {
                break d;
            }
            assert!(Instant::now() < deadline, "never switched: {said:#?}");
            std::thread::sleep(Duration::from_millis(200));
        };
        assert_eq!(to.id, "spk");
        assert!(said.iter().any(|l| l.contains("treats the headset as off")));
        follow.off();
    }
}
