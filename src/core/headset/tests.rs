//! Reading headset replies, deciding on or off, and what Follow headphones is told.

use super::*;

fn reply(first: u8, status: u8) -> Vec<u8> {
    let mut r = vec![0u8; 64];
    r[0] = first;
    r[1] = status;
    r[3] = 80;
    r
}

#[test]
fn the_nova_says_off_only_in_its_status_reply() {
    let read = MODELS[0].read;
    assert_eq!(read(&reply(0xb0, 0x02)), Some(Power::Off));
    assert_eq!(read(&reply(0xb0, 0x03)), Some(Power::On));
    assert_eq!(read(&reply(0x45, 0x02)), None, "a reply to something else");
    assert_eq!(read(&[0xb0, 0x02]), None, "too short to trust");
}

#[test]
fn outputs_are_matched_by_usb_id_then_by_name() {
    let nova = UsbId {
        vendor: 0x1038,
        product: 0x2232,
    };
    let other = UsbId {
        vendor: 0x1038,
        product: 0x1234,
    };
    assert!(model_of("Speakers (USB Audio)", Some(nova)).is_some());
    assert!(model_of("Speakers (Arctis Nova 5)", Some(other)).is_none());
    assert!(model_of("Speakers (SteelSeries Arctis Nova 5)", None).is_some());
    assert!(model_of("Headphones (Arctis Nova 7)", None).is_none());
    assert!(model_of("Speakers (Realtek Audio)", None).is_none());
}

#[test]
fn usb_ids_are_read_from_windows_ids() {
    let nova = Some(UsbId {
        vendor: 0x1038,
        product: 0x2232,
    });
    assert_eq!(
        usb_id_in(r"{1}.USB\VID_1038&PID_2232&MI_00\7&2B7AE6E&0&0000"),
        nova
    );
    assert_eq!(
        usb_id_in(r"\\?\hid#vid_1038&pid_2232&mi_03#8&1f&0&0000#{4d1e55b2}"),
        nova
    );
    assert_eq!(usb_id_in(r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897"), None);
    assert_eq!(usb_id_in("vid_10"), None);
}

#[test]
fn two_reads_must_agree_and_misses_never_keep_it_off() {
    let mut r = Reading::default();
    assert_eq!(r.see(Some(Power::Off)), None, "one read isn't enough");
    assert_eq!(r.see(Some(Power::Off)), Some(Some(Power::Off)));
    assert_eq!(r.see(Some(Power::On)), None, "one odd read");
    assert_eq!(r.see(Some(Power::Off)), None);
    assert_eq!(r.see(None), None, "a failed read changes nothing");
    assert_eq!(r.see(Some(Power::On)), None);
    assert_eq!(r.see(Some(Power::On)), Some(Some(Power::On)));
    assert_eq!(r.see(Some(Power::Off)), None);
    assert_eq!(r.see(Some(Power::Off)), Some(Some(Power::Off)));
    for _ in 0..FORGET_AFTER - 1 {
        assert_eq!(r.see(None), None);
    }
    assert_eq!(r.see(None), Some(None), "too many misses: unknown again");
}

#[test]
fn a_headset_reading_off_is_left_out_of_follow_headphones() {
    fn none(_: &Model) -> Result<Option<Box<dyn Dongle>>, String> {
        Ok(None)
    }
    let out = |id: &str, name: &str| {
        (
            DeviceInfo {
                id: id.into(),
                name: name.into(),
            },
            None,
        )
    };
    let outputs = || {
        vec![
            out("spk", "Speakers (Realtek Audio)"),
            out("nova", "Speakers (Arctis Nova 5)"),
        ]
    };
    let mut watch = HeadsetWatch::new(none);
    let Following {
        present, headsets, ..
    } = for_following(&mut watch, outputs());
    assert_eq!(
        (present.len(), headsets.clone()),
        (2, vec!["nova".to_string()])
    );
    assert_eq!(watch.shared.0.lock().unwrap().wanted, vec!["Arctis Nova 5"]);
    assert_eq!(phones_score(&headsets, &present[1]), 2);
    watch
        .shared
        .0
        .lock()
        .unwrap()
        .power
        .insert("Arctis Nova 5", Power::Off);
    let f = for_following(&mut watch, outputs());
    assert_eq!(f.present.len(), 1, "off counts as unplugged");
    // Its dongle went quiet while off: back, but not as plugged in.
    {
        let mut s = watch.shared.0.lock().unwrap();
        s.power.clear();
        s.quiet.push("Arctis Nova 5");
    }
    let f = for_following(&mut watch, outputs());
    assert_eq!((f.present.len(), f.quiet), (2, vec!["nova".to_string()]));
    // Then switched on: it counts as newly there, once.
    {
        let mut s = watch.shared.0.lock().unwrap();
        s.quiet.clear();
        s.power.insert("Arctis Nova 5", Power::On);
        s.woke.push("Arctis Nova 5");
    }
    assert_eq!(
        for_following(&mut watch, outputs()).woke,
        vec!["nova".to_string()]
    );
    assert!(for_following(&mut watch, outputs()).woke.is_empty());
    // A chat output stays below the game output.
    let chat = DeviceInfo {
        id: "nova".into(),
        name: "Headset Earphone (Arctis Nova 5 Chat)".into(),
    };
    assert_eq!(phones_score(&f.headsets, &chat), 1);
    // Without the headset listed, nothing is asked.
    let f = for_following(&mut watch, vec![out("spk", "Speakers")]);
    assert!(f.headsets.is_empty());
    assert!(watch.shared.0.lock().unwrap().wanted.is_empty());
}

struct Fake(Vec<Result<Option<Vec<u8>>, String>>);

impl Dongle for Fake {
    fn ask(&mut self, _: &Model) -> Result<Option<Vec<u8>>, String> {
        if self.0.is_empty() {
            Ok(None)
        } else {
            self.0.remove(0)
        }
    }
}

#[test]
fn asking_logs_each_new_decision() {
    fn open(_: &Model) -> Result<Option<Box<dyn Dongle>>, String> {
        Ok(Some(Box::new(Fake(vec![
            Ok(Some(reply(0xb0, 0x02))),
            Ok(Some(reply(0xb0, 0x02))),
            Ok(Some(reply(0xb0, 0x02))),
            Err("the dongle was unplugged".into()),
        ]))))
    }
    let mut w = Watched {
        dongle: None,
        looked: None,
        reading: Reading::default(),
        last_said: String::new(),
        last_error: String::new(),
    };
    let mut lines = Vec::new();
    let m = &MODELS[0];
    assert_eq!(ask_once(m, &mut w, open, &mut lines), None);
    assert_eq!(
        ask_once(m, &mut w, open, &mut lines),
        Some(Some(Power::Off))
    );
    assert_eq!(ask_once(m, &mut w, open, &mut lines), None);
    assert_eq!(ask_once(m, &mut w, open, &mut lines), None);
    assert!(w.dongle.is_none(), "looked for again later");
    assert_eq!(lines.len(), 4, "{lines:#?}");
    assert!(lines[1].contains("reads off (b0 02 00 50"));
    assert!(lines[2].contains("treats the headset as off"));
    assert!(lines[3].contains("unplugged, so unknown"));
}
