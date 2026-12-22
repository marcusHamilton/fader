//! Picking an output device from a short name in the config, like "Speakers"
//! or "Arctis", against the full names the system uses.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

/// `default` means the system's current default output. Otherwise an exact name wins,
/// then the first name that contains the text, ignoring case.
pub fn pick_device<'a>(
    devices: &'a [DeviceInfo],
    wanted: &str,
    default_id: Option<&str>,
) -> Option<&'a DeviceInfo> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return None;
    }
    if wanted.eq_ignore_ascii_case("default") {
        return default_id.and_then(|id| devices.iter().find(|d| d.id == id));
    }
    let w = wanted.to_lowercase();
    devices
        .iter()
        .find(|d| d.name.to_lowercase() == w)
        .or_else(|| devices.iter().find(|d| d.name.to_lowercase().contains(&w)))
}

/// Dual output's second device after the main output moves from `old_main`
/// to `new_main`. When the main output lands on the device dual output was
/// copying to, dual output takes the old main instead, so it never copies
/// sound onto the device that's already playing it. Any other move leaves
/// the choice alone, as does dual output that copies from a set device
/// rather than from the main output. `None` means no change.
pub fn mirror_after_switch(
    devices: &[DeviceInfo],
    (from, to): (&str, &str),
    old_main: Option<&DeviceInfo>,
    new_main: &DeviceInfo,
) -> Option<String> {
    if !from.trim().eq_ignore_ascii_case("default") {
        return None;
    }
    let old = old_main.filter(|o| o.id != new_main.id)?;
    let target = pick_device(devices, to, None)?;
    (target.id == new_main.id).then(|| old.name.clone())
}

/// The next device in a cycle list after the current default, wrapping round.
pub fn next_in_cycle<'a>(
    devices: &'a [DeviceInfo],
    cycle: &[String],
    default_id: Option<&str>,
) -> Option<&'a DeviceInfo> {
    let mut resolved: Vec<&DeviceInfo> = Vec::new();
    for d in cycle.iter().filter_map(|c| pick_device(devices, c, None)) {
        // Two names for the same device would leave "next" stuck on it.
        if !resolved.iter().any(|r| r.id == d.id) {
            resolved.push(d);
        }
    }
    if resolved.is_empty() {
        return None;
    }
    let pos = default_id.and_then(|id| resolved.iter().position(|d| d.id == id));
    Some(match pos {
        Some(i) => resolved[(i + 1) % resolved.len()],
        None => resolved[0],
    })
}

/// How much a device's name sounds like headphones: 0 for not at all. A
/// Bluetooth pair shows up twice, as stereo headphones and as a hands-free
/// headset for calls, and the stereo one should win.
pub fn headphones_score(name: &str) -> u8 {
    let name = name.to_lowercase();
    let score = if name.contains("headphone") {
        3
    } else if ["earphone", "earbud", "buds", "airpods"]
        .iter()
        .any(|w| name.contains(w))
    {
        2
    } else if name.contains("headset") {
        1
    } else {
        0
    };
    if score > 1 && name.contains("hands-free") {
        1
    } else {
        score
    }
}

/// Follow headphones: makes headphones the main output when they're plugged
/// in, and goes back to the device before when they're unplugged. It looks
/// at the plugged-in outputs every so often and says what to switch to.
#[derive(Debug, Default)]
pub struct HeadphoneFollower {
    /// The outputs at the last look; None before the first look.
    known: Option<Vec<String>>,
    /// The main output at the last look.
    last_main: Option<String>,
    /// The headphones switched to, and the main output before them.
    followed: Option<(String, Option<String>)>,
}

impl HeadphoneFollower {
    /// Takes a look at what's plugged in. Returns the device that should
    /// become the main output, when it should change.
    pub fn next_main<'a>(
        &mut self,
        devices: &'a [DeviceInfo],
        main: Option<&str>,
    ) -> Option<&'a DeviceInfo> {
        let was_main = std::mem::replace(&mut self.last_main, main.map(str::to_string));
        let ids = devices.iter().map(|d| d.id.clone()).collect();
        // The first look only learns what's there: nothing was plugged in.
        let known = self.known.replace(ids)?;
        if let Some((phones, before)) = self.followed.take() {
            if !devices.iter().any(|d| d.id == phones) {
                return Self::back_to(devices, main, was_main.as_deref(), &phones, before);
            }
            self.followed = Some((phones, before));
        }
        let plugged = devices
            .iter()
            .filter(|d| !known.contains(&d.id) && headphones_score(&d.name) > 0)
            .max_by_key(|d| headphones_score(&d.name))?;
        self.followed = Some((plugged.id.clone(), was_main));
        (Some(plugged.id.as_str()) != main).then_some(plugged)
    }

    /// The headphones were unplugged: back to the device before them, if
    /// they were still the main output and that device is still here.
    fn back_to<'a>(
        devices: &'a [DeviceInfo],
        main: Option<&str>,
        was_main: Option<&str>,
        phones: &str,
        before: Option<String>,
    ) -> Option<&'a DeviceInfo> {
        if was_main != Some(phones) {
            // You'd already moved to another output; leave that alone.
            return None;
        }
        let before = before?;
        devices
            .iter()
            .find(|d| d.id == before)
            .filter(|d| Some(d.id.as_str()) != main)
    }
}

/// The device id form that Windows' per-app output setting takes.
pub fn per_app_device_id(endpoint_id: &str) -> String {
    format!(r"\\?\SWD#MMDEVAPI#{endpoint_id}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}")
}

/// Whether the default for calls (Windows' "communications" device, which
/// Discord's "Default" output plays on) should move with the main output.
/// It does when it was on the same device, or there was none, so switching
/// to headphones takes Discord along; a headset set apart for calls stays.
pub fn communications_follow(main: Option<&str>, calls: Option<&str>) -> bool {
    calls.is_none() || calls == main
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_output_swaps_only_when_the_main_lands_on_it() {
        let devs = vec![dev("1", "Speakers"), dev("2", "Headphones"), dev("3", "TV")];
        let ends = ("default", "Headphones");
        // Main goes onto the second device: they swap.
        assert_eq!(
            mirror_after_switch(&devs, ends, Some(&devs[0]), &devs[1]),
            Some("Speakers".to_string())
        );
        // Main goes somewhere else: the choice stays.
        assert_eq!(
            mirror_after_switch(&devs, ends, Some(&devs[0]), &devs[2]),
            None
        );
        // Nothing to swap with.
        assert_eq!(mirror_after_switch(&devs, ends, None, &devs[1]), None);
        assert_eq!(
            mirror_after_switch(&devs, ends, Some(&devs[1]), &devs[1]),
            None
        );
        // Copying from a set device isn't about the main output.
        assert_eq!(
            mirror_after_switch(&devs, ("Speakers", "Headphones"), Some(&devs[0]), &devs[1]),
            None
        );
        // Short names in the settings still match.
        assert_eq!(
            mirror_after_switch(&devs, ("Default", "headph"), Some(&devs[0]), &devs[1]),
            Some("Speakers".to_string())
        );
    }

    #[test]
    fn calls_move_with_the_main_output_unless_set_apart() {
        assert!(communications_follow(Some("spk"), Some("spk")));
        assert!(communications_follow(Some("spk"), None));
        assert!(communications_follow(None, None));
        assert!(!communications_follow(Some("spk"), Some("headset")));
    }

    fn dev(id: &str, name: &str) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn plugging_in_headphones_makes_them_main_and_unplugging_goes_back() {
        let speakers = dev("spk", "Speakers (Realtek Audio)");
        let phones = dev("hp", "Headphones (WH-1000XM4 Stereo)");
        let mut f = HeadphoneFollower::default();
        assert_eq!(
            f.next_main(std::slice::from_ref(&speakers), Some("spk")),
            None,
            "first look"
        );
        let both = [speakers.clone(), phones.clone()];
        assert_eq!(f.next_main(&both, Some("spk")), Some(&phones));
        assert_eq!(f.next_main(&both, Some("hp")), None, "already there");
        // Unplugged: the system fell back to something; Fader goes back.
        let after = [speakers.clone(), dev("tv", "LG TV (NVIDIA)")];
        assert_eq!(f.next_main(&after, Some("tv")), Some(&speakers));
    }

    #[test]
    fn headphones_the_system_already_switched_to_still_go_back() {
        let speakers = dev("spk", "Speakers");
        let phones = dev("hp", "Headphones");
        let mut f = HeadphoneFollower::default();
        f.next_main(std::slice::from_ref(&speakers), Some("spk"));
        let both = [speakers.clone(), phones.clone()];
        assert_eq!(f.next_main(&both, Some("hp")), None);
        assert_eq!(
            f.next_main(std::slice::from_ref(&speakers), None),
            Some(&speakers)
        );
    }

    #[test]
    fn moving_away_from_the_headphones_yourself_is_left_alone() {
        let speakers = dev("spk", "Speakers");
        let phones = dev("hp", "Headphones");
        let tv = dev("tv", "TV");
        let mut f = HeadphoneFollower::default();
        f.next_main(&[speakers.clone(), tv.clone()], Some("spk"));
        let all = [speakers.clone(), tv.clone(), phones.clone()];
        f.next_main(&all, Some("spk"));
        f.next_main(&all, Some("tv"));
        assert_eq!(f.next_main(&[speakers, tv], Some("tv")), None);
    }

    #[test]
    fn only_headphones_are_followed() {
        let speakers = dev("spk", "Speakers");
        let mut f = HeadphoneFollower::default();
        f.next_main(std::slice::from_ref(&speakers), Some("spk"));
        let monitor = dev("mon", "DELL U2723QE (NVIDIA High Definition Audio)");
        assert_eq!(f.next_main(&[speakers, monitor], Some("spk")), None);
    }

    #[test]
    fn bluetooth_stereo_wins_over_hands_free() {
        let speakers = dev("spk", "Speakers");
        let stereo = dev("st", "Headphones (Buds Pro Stereo)");
        let calls = dev("hf", "Headset (Buds Pro Hands-Free AG Audio)");
        let mut f = HeadphoneFollower::default();
        f.next_main(std::slice::from_ref(&speakers), Some("spk"));
        let all = [speakers, calls, stereo.clone()];
        assert_eq!(f.next_main(&all, Some("spk")), Some(&stereo));
    }

    #[test]
    fn next_skips_names_for_the_same_device() {
        let d = devs();
        let cycle = vec![
            "Speakers".to_string(),
            "speak".to_string(),
            d[0].name.clone(),
        ];
        let first = next_in_cycle(&d, &cycle, None).unwrap().id.clone();
        let second = next_in_cycle(&d, &cycle, Some(&first)).unwrap().id.clone();
        assert_ne!(first, second);
    }

    fn devs() -> Vec<DeviceInfo> {
        vec![
            DeviceInfo {
                id: "a".into(),
                name: "Headphones (Arctis Nova Pro)".into(),
            },
            DeviceInfo {
                id: "b".into(),
                name: "Speakers (Realtek(R) Audio)".into(),
            },
            DeviceInfo {
                id: "c".into(),
                name: "Speakers".into(),
            },
        ]
    }

    #[test]
    fn picks_by_default_exact_and_part() {
        let d = devs();
        assert_eq!(pick_device(&d, "default", Some("b")).unwrap().id, "b");
        assert_eq!(pick_device(&d, "DEFAULT", None), None);
        assert_eq!(
            pick_device(&d, "speakers", None).unwrap().id,
            "c",
            "exact name beats a partial one"
        );
        assert_eq!(pick_device(&d, "realtek", None).unwrap().id, "b");
        assert_eq!(pick_device(&d, "arctis", None).unwrap().id, "a");
        assert_eq!(pick_device(&d, "Bluetooth", None), None);
        assert_eq!(pick_device(&d, "  ", None), None);
    }

    #[test]
    fn cycles_outputs() {
        let d = devs();
        let cycle = vec![
            "Arctis".to_string(),
            "Realtek".to_string(),
            "Missing".to_string(),
        ];
        assert_eq!(next_in_cycle(&d, &cycle, Some("a")).unwrap().id, "b");
        assert_eq!(next_in_cycle(&d, &cycle, Some("b")).unwrap().id, "a");
        assert_eq!(
            next_in_cycle(&d, &cycle, Some("c")).unwrap().id,
            "a",
            "not in the list starts at the top"
        );
        assert_eq!(next_in_cycle(&d, &[], Some("a")), None);
    }

    #[test]
    fn per_app_id_format() {
        assert_eq!(
            per_app_device_id("{0.0.0.00000000}.{1234}"),
            r"\\?\SWD#MMDEVAPI#{0.0.0.00000000}.{1234}#{e6327cad-dcec-4949-ae8a-991e976a79d2}"
        );
    }
}
