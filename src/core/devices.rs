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
/// headset for calls, and the stereo one should win. So should a gaming
/// headset's game output over its chat output.
pub fn headphones_score(name: &str) -> u8 {
    let name = name.to_lowercase();
    let score = if name.contains("headphone") {
        3
    } else if ["earphone", "earbud", "buds", "airpods", "arctis"]
        .iter()
        .any(|w| name.contains(w))
    {
        2
    } else if name.contains("headset") {
        1
    } else {
        0
    };
    if score > 1 && (name.contains("hands-free") || name.contains("chat")) {
        1
    } else {
        score
    }
}

/// Follow headphones: makes headphones the main output when they're plugged
/// in (or switched on), and goes back to the last other main output when
/// they're unplugged (or switched off) while playing. That holds for
/// headphones Fader switched to, ones you picked yourself, and ones that
/// were already playing when Fader started. It looks at the outputs every
/// so often and says what to switch to.
#[derive(Debug, Default)]
pub struct HeadphoneFollower {
    /// The outputs at the last look; None before the first look.
    known: Option<Vec<String>>,
    /// The main output at the last look, and whether it was headphones.
    last_main: Option<(String, bool)>,
    /// The last main output that wasn't headphones: where to go back to.
    home: Option<String>,
}

impl HeadphoneFollower {
    /// Says these outputs were there all along, so their showing up again
    /// at the next look isn't headphones being plugged in.
    pub fn already_there(&mut self, ids: &[String]) {
        if let Some(known) = &mut self.known {
            for id in ids {
                if !known.contains(id) {
                    known.push(id.clone());
                }
            }
        }
    }

    /// Says these outputs are newly there, though they never left the list
    /// (a headset switched on after its dongle went quiet), so the next look
    /// takes them as plugged in.
    pub fn back_again(&mut self, ids: &[String]) {
        if let Some(known) = &mut self.known {
            known.retain(|k| !ids.contains(k));
        }
    }

    /// Takes a look at the outputs there are. `phones` says how much a
    /// device is headphones (0 for not), as headphones_score does by name.
    /// Returns the device that should become the main output, when it
    /// should change.
    pub fn next_main<'a>(
        &mut self,
        devices: &'a [DeviceInfo],
        main: Option<&str>,
        phones: impl Fn(&DeviceInfo) -> u8,
    ) -> Option<&'a DeviceInfo> {
        let main_device = main.and_then(|m| devices.iter().find(|d| d.id == m));
        // Headphones that stopped counting (switched off) but are still
        // playing keep counting as headphones, so a switch back that
        // failed is tried again on the next look.
        let still_playing = |(id, phones): &(String, bool)| *phones && Some(id.as_str()) == main;
        let main_is_phones = match main_device {
            Some(d) => phones(d) > 0,
            None => self.last_main.as_ref().is_some_and(still_playing),
        };
        let next = self.decide(devices, main, main_is_phones, &phones);
        // Noted after deciding: what the system fell back to when the
        // headphones went is no place to go back to.
        if let (Some(d), false) = (main_device, main_is_phones) {
            self.home = Some(d.id.clone());
        }
        next
    }

    fn decide<'a>(
        &mut self,
        devices: &'a [DeviceInfo],
        main: Option<&str>,
        main_is_phones: bool,
        phones: &impl Fn(&DeviceInfo) -> u8,
    ) -> Option<&'a DeviceInfo> {
        let was_main = std::mem::replace(
            &mut self.last_main,
            main.map(|m| (m.to_string(), main_is_phones)),
        );
        let ids = devices.iter().map(|d| d.id.clone()).collect();
        // The first look only learns what's there: nothing was plugged in.
        let known = self.known.replace(ids)?;
        let plugged = devices
            .iter()
            .filter(|d| !known.contains(&d.id) && phones(d) > 0)
            .max_by_key(|d| phones(d));
        if let Some(p) = plugged {
            return (Some(p.id.as_str()) != main).then_some(p);
        }
        // Headphones that were playing are gone. If you'd moved to another
        // output before that, it's left alone.
        let (gone, true) = was_main? else {
            return None;
        };
        if devices.iter().any(|d| d.id == gone) {
            return None;
        }
        self.back(devices, main, &gone, phones)
    }

    /// Where to go once headphones stop: the last other main output, or,
    /// when Fader has only ever seen headphones playing, the first output
    /// that sounds like speakers, then the first that isn't headphones.
    fn back<'a>(
        &self,
        devices: &'a [DeviceInfo],
        main: Option<&str>,
        gone: &str,
        phones: &impl Fn(&DeviceInfo) -> u8,
    ) -> Option<&'a DeviceInfo> {
        let others = || devices.iter().filter(|d| d.id != gone && phones(d) == 0);
        let home = self.home.as_deref();
        let to = match devices.iter().find(|d| Some(d.id.as_str()) == home) {
            Some(home) => home,
            // Without a place to go back to, the system's own pick stands,
            // unless it's still on the headphones or on nothing.
            None if main.is_some_and(|m| m != gone) => return None,
            None => others()
                .find(|d| d.name.to_lowercase().contains("speaker"))
                .or_else(|| others().next())?,
        };
        (Some(to.id.as_str()) != main).then_some(to)
    }
}

/// The device id form that Windows' per-app output setting takes.
pub fn per_app_device_id(endpoint_id: &str) -> String {
    format!(r"\\?\SWD#MMDEVAPI#{endpoint_id}#{{e6327cad-dcec-4949-ae8a-991e976a79d2}}")
}

/// The endpoint id inside the per-app form, or `None` if it isn't one.
pub fn endpoint_from_per_app_id(per_app: &str) -> Option<&str> {
    let rest = per_app.split_once("MMDEVAPI#")?.1;
    let id = rest.rsplit_once("#{")?.0;
    (!id.is_empty()).then_some(id)
}

/// Whether a device is a virtual mixer's input, such as Voicemeeter's or
/// VB-Audio's cables: sound sent there only comes out if that mixer runs.
pub fn is_virtual_mixer(name: &str) -> bool {
    let name = name.to_lowercase();
    [
        "voicemeeter",
        "vb-audio",
        "vb-cable",
        "virtual cable",
        "vaio",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// Whether Windows' default for calls (its "communications" device, which
/// Teams, Zoom and other call apps play on) should move with the main
/// output. It does when it was on the same device, when there was none,
/// and when it sits on a virtual mixer like Voicemeeter, left over from
/// before Fader; a real headset set apart for calls stays.
pub fn communications_follow(main: Option<&str>, calls: Option<&DeviceInfo>) -> bool {
    match calls {
        None => true,
        Some(calls) => Some(calls.id.as_str()) == main || is_virtual_mixer(&calls.name),
    }
}

/// Whether the calls default is stranded on a virtual mixer while the main
/// output is a real device, so it should be moved over without waiting for
/// a switch: after a boot, say.
pub fn calls_stranded(main: Option<&DeviceInfo>, calls: Option<&DeviceInfo>) -> bool {
    match (main, calls) {
        (Some(main), Some(calls)) => {
            main.id != calls.id && is_virtual_mixer(&calls.name) && !is_virtual_mixer(&main.name)
        }
        _ => false,
    }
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
        let spk = dev("spk", "Speakers (Realtek(R) Audio)");
        let headset = dev("headset", "Headset Earphone (Jabra Evolve)");
        let vm = dev("vm", "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)");
        assert!(communications_follow(Some("spk"), Some(&spk)));
        assert!(communications_follow(Some("spk"), None));
        assert!(communications_follow(None, None));
        assert!(!communications_follow(Some("spk"), Some(&headset)));
        // Left over from Voicemeeter: it follows.
        assert!(communications_follow(Some("spk"), Some(&vm)));
    }

    #[test]
    fn per_app_ids_give_back_their_endpoint() {
        let id = "{0.0.0.00000000}.{8a1c-77}";
        assert_eq!(endpoint_from_per_app_id(&per_app_device_id(id)), Some(id));
        assert_eq!(endpoint_from_per_app_id(""), None);
        assert_eq!(endpoint_from_per_app_id("nonsense"), None);
    }

    #[test]
    fn a_calls_default_left_on_voicemeeter_is_stranded() {
        let spk = dev("spk", "Speakers (Realtek(R) Audio)");
        let headset = dev("headset", "Headset Earphone (Jabra Evolve)");
        let vm = dev(
            "vm",
            "VoiceMeeter Aux Input (VB-Audio VoiceMeeter AUX VAIO)",
        );
        assert!(calls_stranded(Some(&spk), Some(&vm)));
        assert!(!calls_stranded(Some(&spk), Some(&headset)));
        assert!(!calls_stranded(Some(&spk), Some(&spk)));
        // The main output is itself on Voicemeeter: nothing better to move to.
        assert!(!calls_stranded(Some(&vm), Some(&vm)));
        assert!(!calls_stranded(None, Some(&vm)));
        assert!(is_virtual_mixer("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(!is_virtual_mixer("Headphones (Arctis Nova 5)"));
    }

    impl HeadphoneFollower {
        fn next_main_n<'a>(
            &mut self,
            devices: &'a [DeviceInfo],
            main: Option<&str>,
        ) -> Option<&'a DeviceInfo> {
            self.next_main(devices, main, |d| headphones_score(&d.name))
        }
    }

    #[test]
    fn headphones_you_picked_yourself_go_back_when_unplugged() {
        let speakers = dev("spk", "Speakers (Realtek Audio)");
        let phones = dev("hp", "Headphones (Arctis Nova 5)");
        let both = [speakers.clone(), phones.clone()];
        let mut f = HeadphoneFollower::default();
        // Both were there from the start; you moved to the headphones.
        assert_eq!(f.next_main_n(&both, Some("spk")), None);
        assert_eq!(f.next_main_n(&both, Some("hp")), None);
        // They went away and Windows kept nothing playing, or something else.
        assert_eq!(
            f.next_main_n(std::slice::from_ref(&speakers), None),
            Some(&speakers)
        );
    }

    #[test]
    fn headphones_playing_when_fader_started_go_back_to_speakers() {
        let tv = dev("tv", "LG TV (NVIDIA High Definition Audio)");
        let speakers = dev("spk", "Speakers (Realtek Audio)");
        let phones = dev("hp", "Speakers (SteelSeries Arctis Nova 5)");
        let mut f = HeadphoneFollower::default();
        let all = [tv.clone(), speakers.clone(), phones.clone()];
        assert_eq!(f.next_main_n(&all, Some("hp")), None, "first look");
        // Switched off: the headset no longer counts as there, though
        // Windows still plays on it.
        let off = [tv, speakers.clone()];
        assert_eq!(f.next_main_n(&off, Some("hp")), Some(&speakers));
        // The switch back failed: it's tried again at the next look.
        let mut h = HeadphoneFollower::default();
        h.next_main_n(&all, Some("hp"));
        assert_eq!(h.next_main_n(&off, Some("hp")), Some(&speakers));
        assert_eq!(h.next_main_n(&off, Some("hp")), Some(&speakers), "again");
        // Had the system moved on by itself, its pick would stand.
        let mut g = HeadphoneFollower::default();
        g.next_main_n(&all, Some("hp"));
        let gone = [dev("tv", "LG TV"), speakers.clone()];
        assert_eq!(g.next_main_n(&gone, Some("tv")), None);
        // Back on: it's there again, so it plays again.
        assert_eq!(f.next_main_n(&off, Some("spk")), None);
        assert_eq!(f.next_main_n(&all, Some("spk")), Some(&phones));
    }

    #[test]
    fn outputs_that_were_there_all_along_are_not_plugged_in() {
        let speakers = dev("spk", "Speakers");
        let phones = dev("hp", "Headphones");
        let mut f = HeadphoneFollower::default();
        f.next_main_n(std::slice::from_ref(&speakers), Some("spk"));
        f.already_there(&["hp".to_string()]);
        assert_eq!(f.next_main_n(&[speakers, phones], Some("spk")), None);
    }

    #[test]
    fn a_gaming_headsets_chat_output_loses_to_its_game_output() {
        assert!(
            headphones_score("Speakers (Arctis Nova 5)")
                > headphones_score("Headset Earphone (Arctis Nova 5 Chat)")
        );
        assert!(headphones_score("Speakers (Arctis Nova 5)") > 0);
        assert_eq!(headphones_score("Speakers (Realtek Audio)"), 0);
    }

    #[test]
    fn a_device_that_is_headphones_by_more_than_its_name_counts() {
        let speakers = dev("spk", "Speakers (Realtek Audio)");
        let usb = dev("usb", "Speakers (USB Audio Device)");
        let mut f = HeadphoneFollower::default();
        let known = |d: &DeviceInfo| u8::from(d.id == "usb") * 2;
        f.next_main(std::slice::from_ref(&speakers), Some("spk"), known);
        let both = [speakers, usb.clone()];
        assert_eq!(f.next_main(&both, Some("spk"), known), Some(&usb));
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
            f.next_main_n(std::slice::from_ref(&speakers), Some("spk")),
            None,
            "first look"
        );
        let both = [speakers.clone(), phones.clone()];
        assert_eq!(f.next_main_n(&both, Some("spk")), Some(&phones));
        assert_eq!(f.next_main_n(&both, Some("hp")), None, "already there");
        // Unplugged: the system fell back to something; Fader goes back.
        let after = [speakers.clone(), dev("tv", "LG TV (NVIDIA)")];
        assert_eq!(f.next_main_n(&after, Some("tv")), Some(&speakers));
    }

    #[test]
    fn headphones_the_system_already_switched_to_still_go_back() {
        let speakers = dev("spk", "Speakers");
        let phones = dev("hp", "Headphones");
        let mut f = HeadphoneFollower::default();
        f.next_main_n(std::slice::from_ref(&speakers), Some("spk"));
        let both = [speakers.clone(), phones.clone()];
        assert_eq!(f.next_main_n(&both, Some("hp")), None);
        assert_eq!(
            f.next_main_n(std::slice::from_ref(&speakers), None),
            Some(&speakers)
        );
    }

    #[test]
    fn moving_away_from_the_headphones_yourself_is_left_alone() {
        let speakers = dev("spk", "Speakers");
        let phones = dev("hp", "Headphones");
        let tv = dev("tv", "TV");
        let mut f = HeadphoneFollower::default();
        f.next_main_n(&[speakers.clone(), tv.clone()], Some("spk"));
        let all = [speakers.clone(), tv.clone(), phones.clone()];
        f.next_main_n(&all, Some("spk"));
        f.next_main_n(&all, Some("tv"));
        assert_eq!(f.next_main_n(&[speakers, tv], Some("tv")), None);
    }

    #[test]
    fn only_headphones_are_followed() {
        let speakers = dev("spk", "Speakers");
        let mut f = HeadphoneFollower::default();
        f.next_main_n(std::slice::from_ref(&speakers), Some("spk"));
        let monitor = dev("mon", "DELL U2723QE (NVIDIA High Definition Audio)");
        assert_eq!(f.next_main_n(&[speakers, monitor], Some("spk")), None);
    }

    #[test]
    fn bluetooth_stereo_wins_over_hands_free() {
        let speakers = dev("spk", "Speakers");
        let stereo = dev("st", "Headphones (Buds Pro Stereo)");
        let calls = dev("hf", "Headset (Buds Pro Hands-Free AG Audio)");
        let mut f = HeadphoneFollower::default();
        f.next_main_n(std::slice::from_ref(&speakers), Some("spk"));
        let all = [speakers, calls, stereo.clone()];
        assert_eq!(f.next_main_n(&all, Some("spk")), Some(&stereo));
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
