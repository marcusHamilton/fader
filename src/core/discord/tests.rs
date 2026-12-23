//! The Discord link's tests: the curve, readings, refusals and a whole
//! session against a stand-in Discord.

use super::members::CATCH_UP;
use super::output::{plan, MainOutputs};
#[cfg(unix)]
use super::wire::{encode, read_frame, OP_FRAME, OP_HANDSHAKE};
use super::worker::offline;
use super::*;
#[cfg(unix)]
use std::io::Write;

#[test]
fn voice_channel_members_leave_you_out() {
    let channel = json!({
        "voice_states": [
            {"nick": "", "mute": false, "volume": 100,
             "user": {"id": "1", "username": "marcus", "global_name": "Marcus"}},
            {"nick": "DJ", "mute": true, "volume": 50,
             "user": {"id": "2", "username": "Jockie Music", "bot": true}},
            {"mute": false, "volume": 180,
             "user": {"id": "3", "username": "sam", "global_name": "Sam"}},
            {"user": {"id": "4"}}
        ]
    });
    let m = members_of(&channel, "1");
    assert_eq!(m.len(), 2);
    assert_eq!(m[0].shown, "DJ");
    assert_eq!(m[0].exe(), "discord:Jockie Music");
    assert_eq!((m[0].level, m[0].muted), (level_from_volume(50.0), true));
    assert_eq!((m[1].shown.as_str(), m[1].level), ("Sam", 1.0));
    assert!(members_of(&Value::Null, "1").is_empty());
}

#[test]
fn the_settings_row_asks_for_an_app_only_when_one_is_needed() {
    let off = DiscordConfig::default();
    let v = Discord::default().view(&off, None);
    assert!(!v.on && v.field.is_none() && v.hint.is_none());

    let own = DiscordConfig {
        on: true,
        client_id: "42".into(),
        ..DiscordConfig::default()
    };
    let v = Discord::default().view(&own, Some("4"));
    assert_eq!(
        v.field.as_ref().map(|f| (f.text.as_str(), f.editing)),
        Some(("4", true))
    );

    let built_in = DiscordConfig {
        on: true,
        ..DiscordConfig::default()
    };
    let v = Discord::default().view(&built_in, None);
    if BUILT_IN_DISCORD_APP.is_empty() {
        assert_eq!(v.title, "Connect Discord");
        assert!(v.field.is_some() && !v.error);
        let hint = v.hint.unwrap_or_default();
        assert!(!hint.contains("tester"), "nothing about a tester list");
    }
}

#[test]
fn a_no_from_discord_says_what_to_do() {
    assert_eq!(
        Refusal::from_approval("OAuth2 Error: access_denied"),
        Refusal::Declined
    );
    assert!(matches!(
        Refusal::from_approval("Not authorized"),
        Refusal::NotAllowed(_)
    ));
    let declined = Status::Stopped(Refusal::Declined);
    assert!(declined.stopped());
    assert!(declined.hint().is_some_and(|h| h.contains("off and on")));
    assert!(Status::Stopped(Refusal::NotAllowed("x".into()))
        .hint()
        .is_some_and(|h| h.contains("App Testers")));
    assert_eq!(Status::NotRunning.hint(), None);
    assert!(!Status::Reconnecting.stopped());
}

/// A Discord that only takes whole volumes still gets one, and keeps
/// getting them without asking twice.
#[cfg(unix)]
#[test]
fn a_discord_that_wants_whole_volumes_gets_them() {
    use std::os::unix::net::UnixStream;
    let Ok((ours, mut theirs)) = UnixStream::pair() else {
        panic!("no socket pair")
    };
    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let log = sent.clone();
    std::thread::spawn(move || {
        while let Ok((op, frame)) = read_frame(&mut theirs) {
            if op == OP_HANDSHAKE {
                let _ = theirs.write_all(&encode(OP_FRAME, &json!({"evt": "READY"})));
                continue;
            }
            let volume = &frame["args"]["volume"];
            let answer = if volume.is_u64() {
                json!({"nonce": frame["nonce"], "data": {}})
            } else {
                json!({"nonce": frame["nonce"], "evt": "ERROR",
                       "data": {"code": 4000, "message": "volume must be an integer"}})
            };
            log.lock().map(|mut l| l.push(frame.clone())).ok();
            let _ = theirs.write_all(&encode(OP_FRAME, &answer));
        }
    });
    let Ok(mut rpc) = Rpc::handshake(Box::new(ours), "1") else {
        panic!("handshake failed")
    };
    let (_orders, inbox) = mpsc::channel();
    let worker = Worker {
        settings: LinkSettings {
            client_id: "1".into(),
            built_in: false,
            redirect: String::new(),
            dir: PathBuf::new(),
        },
        http: |_| Err("no network in tests".into()),
        connect: || Err(io::ErrorKind::NotFound.into()),
        shared: Arc::new(Mutex::new(Shared {
            status: Status::Connected,
            members: Vec::new(),
            asked: HashMap::new(),
            changed: Vec::new(),
            joined: Vec::new(),
            news: Vec::new(),
            log: Vec::new(),
        })),
        inbox,
    };
    let change = |level| Change {
        id: "2".into(),
        level,
        muted: false,
    };
    let mut whole_only = false;
    assert!(worker
        .set_volume(&mut rpc, &change(0.5), &mut whole_only)
        .is_ok());
    assert!(whole_only);
    assert!(worker
        .set_volume(&mut rpc, &change(0.6), &mut whole_only)
        .is_ok());
    let volumes: Vec<Value> = sent
        .lock()
        .map(|l| l.iter().map(|f| f["args"]["volume"].clone()).collect())
        .unwrap_or_default();
    assert_eq!(
        volumes,
        vec![
            json!(volume_from_level(0.5)),
            json!(whole_volume_from_level(0.5)),
            json!(whole_volume_from_level(0.6)),
        ],
        "one exact try, then whole volumes only"
    );
}

fn person(level: f32, muted: bool, volume: f64) -> Member {
    Member {
        id: "2".into(),
        username: "rythm".into(),
        shown: "Rythm".into(),
        level,
        muted,
        volume,
    }
}

fn asked(level: f32, volume: Option<f64>, at: Instant) -> HashMap<String, Asked> {
    HashMap::from([(
        "2".to_string(),
        Asked {
            level,
            muted: false,
            volume,
            at,
        },
    )])
}

#[test]
fn a_change_in_discord_is_told_from_fader_s_own() {
    let t0 = Instant::now();
    let later = t0 + CATCH_UP * 2;
    let before = vec![person(0.5, false, 14.0)];
    let read = |before: &[Member], now: Member, a: &mut HashMap<String, Asked>, at| {
        merge_reading(before, vec![now], a, at)
    };

    // Fader asked for 40% and it hasn't gone yet: a stale reading keeps 40%.
    let mut a = asked(0.4, None, t0);
    let r = read(&before, person(0.5, false, 14.0), &mut a, t0);
    assert_eq!((r.members[0].level, r.changed.len()), (0.4, 0));

    // Sent as a whole volume that reads back as 38%: an echo, not a change.
    let mut a = asked(0.4, Some(4.0), t0);
    let r = read(
        &before,
        person(level_from_volume(4.0), false, 4.0),
        &mut a,
        later,
    );
    assert_eq!((r.members[0].level, r.changed.len()), (0.4, 0));
    assert!(
        a.is_empty(),
        "once echoed, the reported volume is the baseline"
    );
    // The next reading of that volume still shows the 40% Fader set.
    let r2 = read(
        &r.members,
        person(level_from_volume(4.0), false, 4.0),
        &mut a,
        later,
    );
    assert_eq!((r2.members[0].level, r2.changed.len()), (0.4, 0));

    // Sent exactly but kept as a whole volume: still an echo.
    let exact = volume_from_level(0.4);
    let mut a = asked(0.4, Some(exact), t0);
    let r = read(
        &before,
        person(level_from_volume(exact.round()), false, exact.round()),
        &mut a,
        later,
    );
    assert_eq!((r.members[0].level, r.changed.len()), (0.4, 0));

    // Something else, once Discord has had time: changed in Discord.
    let mut a = asked(0.4, Some(4.0), t0);
    let r = read(&before, person(0.7, false, 28.0), &mut a, later);
    assert_eq!((r.members[0].level, r.changed.len()), (0.7, 1));
    assert!(a.is_empty());

    // At a quiet 10%, a drag in Discord after the echo still counts.
    let quiet = volume_from_level(0.1);
    let mut a = asked(0.1, Some(quiet), t0);
    let r = read(&before, person(0.1, false, quiet), &mut a, later);
    assert!(r.changed.is_empty());
    let r = read(&r.members, person(0.0, false, 0.0), &mut a, later);
    assert_eq!(r.changed.len(), 1, "dragged to 0 in Discord");

    // Nothing asked: an unchanged reading is quiet, a new level is a change.
    let mut none = HashMap::new();
    let r = read(&before, person(0.5, false, 14.0), &mut none, later);
    assert!(r.changed.is_empty() && r.joined.is_empty());
    let r = read(&before, person(0.5, true, 14.0), &mut none, later);
    assert_eq!(r.changed.len(), 1, "a mute in Discord counts");
    // Someone who just joined is a join, not a change.
    let r = read(&[], person(0.5, false, 14.0), &mut none, later);
    assert_eq!((r.changed.len(), r.joined.len()), (0, 1));

    // An ask that never went out stops holding the level after a while.
    let mut lost = asked(0.4, None, t0);
    let r = read(
        &before,
        person(0.5, false, 14.0),
        &mut lost,
        t0 + CATCH_UP * 5,
    );
    assert_eq!((r.members[0].level, r.changed.len()), (0.5, 1));

    // Someone who left takes their ask with them.
    let mut gone = asked(0.4, Some(4.0), t0);
    let _ = merge_reading(&before, Vec::new(), &mut gone, later);
    assert!(gone.is_empty());
}

#[test]
fn no_network_is_not_a_refused_sign_in() {
    assert!(offline(&Err("couldn't connect".into())).is_some());
    assert!(offline(&Ok((503, Vec::new()))).is_some());
    assert!(offline(&Ok((429, Vec::new()))).is_some());
    assert!(offline(&Ok((400, b"{\"error\":\"invalid_grant\"}".to_vec()))).is_none());
    assert!(offline(&Ok((200, Vec::new()))).is_none());
}

#[test]
fn levels_map_to_discord_volumes() {
    // Marcus's readings of Discord's slider for volumes Fader sent.
    for (sent, shown) in [(67.0, 87.0), (50.0, 78.0), (25.0, 61.0)] {
        assert_eq!((slider_from_volume(sent) * 100.0).round(), shown, "{sent}");
    }
    assert_eq!(volume_from_level(0.0), 0.0, "0 is silent");
    assert_eq!(whole_volume_from_level(0.0), 0);
    assert_eq!(level_from_volume(0.0), 0.0);
    assert_eq!(volume_from_level(1.0), 100.0);
    assert_eq!(whole_volume_from_level(1.0), 100);
    assert_eq!(level_from_volume(100.0), 1.0);
    // Above 100% in Discord shows as full in Fader.
    assert_eq!(level_from_volume(200.0), 1.0);
    assert_eq!(level_from_volume(150.0), 1.0);
    // Quiet levels need small volumes, but only 0 is silence.
    assert!(volume_from_level(0.01) > 0.0);
    assert!((volume_from_level(0.1) - 0.155).abs() < 0.01);
    // Every whole percent survives a trip to Discord and back, so
    // hotkey steps never drift or stick.
    for pct in 0..=100 {
        let level = pct as f32 / 100.0;
        assert_eq!(level_from_volume(volume_from_level(level)), level, "{pct}%");
        // Whole volumes come as near as they can, and never go silent.
        let whole = whole_volume_from_level(level);
        assert!(pct == 0 || whole > 0);
        let back = level_from_volume(whole as f64);
        let best = (1..=100u32)
            .map(|v| (level_from_volume(v as f64) - level).abs())
            .fold(f32::MAX, f32::min);
        assert!(pct == 0 || (back - level).abs() <= best + 1e-6, "{pct}%");
    }
    // Steps of 5 move the slider by 5 every time.
    let mut level = 1.0;
    for want in (0..=95).rev().step_by(5) {
        let next = crate::core::mixer::step_level(level, 5, false);
        level = level_from_volume(volume_from_level(next));
        assert_eq!((level * 100.0).round() as i32, want);
    }
}

/// The whole link against a pretend Discord on a real socket: the
/// approval, the token trade, reading the channel and setting a volume.
#[cfg(unix)]
#[test]
fn the_link_signs_in_reads_the_channel_and_sets_a_volume() {
    use std::os::unix::net::{UnixListener, UnixStream};
    fn place() -> PathBuf {
        std::env::temp_dir().join(format!("fader-link-test-{}", std::process::id()))
    }
    fn connect_here() -> io::Result<Box<dyn Pipe>> {
        Ok(Box::new(UnixStream::connect(place().join("ipc"))?))
    }
    static FORMS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    fn http(r: &Request) -> Result<(u32, Vec<u8>), String> {
        FORMS
            .lock()
            .map(|mut f| f.push(r.form.clone().unwrap_or_default()))
            .ok();
        Ok((
            200,
            br#"{"access_token":"tok","refresh_token":"ref","expires_in":3600}"#.to_vec(),
        ))
    }
    let dir = place();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::remove_file(dir.join("ipc"));
    let Ok(listener) = UnixListener::bind(dir.join("ipc")) else {
        panic!("couldn't listen")
    };
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        let Ok((mut s, _)) = listener.accept() else {
            return;
        };
        // Set in Discord to the speakers, as Voicemeeter users often are.
        let mut output = "{0.0.0.00000000}.{spk}".to_string();
        while let Ok((op, frame)) = read_frame(&mut s) {
            if op == OP_HANDSHAKE {
                let _ = s.write_all(&encode(
                    OP_FRAME,
                    &json!({"cmd": "DISPATCH", "evt": "READY"}),
                ));
                continue;
            }
            let cmd = frame["cmd"].as_str().unwrap_or_default().to_string();
            if cmd == "SET_VOICE_SETTINGS" {
                if let Some(id) = frame["args"]["output"]["device_id"].as_str() {
                    output = id.to_string();
                }
            }
            let data = match cmd.as_str() {
                "GET_VOICE_SETTINGS" => {
                    json!({"output": {"device_id": output, "available_devices": [
                        {"id": "default", "name": "Default"},
                        {"id": "{0.0.0.00000000}.{spk}", "name": "Speakers (Realtek(R) Audio)"},
                        {"id": "{0.0.0.00000000}.{nova}", "name": "Headphones (Arctis Nova 5)"}
                    ]}})
                }
                "AUTHORIZE" => json!({"code": "abc"}),
                "AUTHENTICATE" => json!({"user": {"id": "1"}}),
                "GET_SELECTED_VOICE_CHANNEL" => json!({"voice_states": [
                    {"volume": 100, "mute": false, "user": {"id": "1", "username": "me"}},
                    {"volume": 100, "mute": false, "nick": "DJ", "user": {"id": "2", "username": "rythm"}}
                ]}),
                _ => Value::Null,
            };
            log.lock().map(|mut l| l.push(frame.clone())).ok();
            let answer = json!({"cmd": cmd, "nonce": frame["nonce"], "data": data});
            let _ = s.write_all(&encode(OP_FRAME, &answer));
        }
    });
    let link = Link::start(
        LinkSettings {
            client_id: "123".into(),
            built_in: false,
            redirect: "http://localhost".into(),
            dir: dir.clone(),
        },
        http,
        connect_here,
    );
    let wait_for = |what: &dyn Fn() -> bool| {
        for _ in 0..100 {
            if what() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        false
    };
    assert!(
        wait_for(&|| !link.members().is_empty()),
        "{:?}",
        link.status()
    );
    assert_eq!(link.status(), Status::Connected);
    let members = link.members();
    assert_eq!((members.len(), members[0].shown.as_str()), (1, "DJ"));
    link.set("2", 0.3, false);
    let set_sent = || {
        seen.lock()
            .map(|l| l.iter().any(|f| f["cmd"] == "SET_USER_VOICE_SETTINGS"))
            .unwrap_or(false)
    };
    assert!(wait_for(&set_sent));
    let frames = seen.lock().map(|l| l.clone()).unwrap_or_default();
    let set = frames
        .iter()
        .find(|f| f["cmd"] == "SET_USER_VOICE_SETTINGS");
    assert_eq!(
        set.map(|f| f["args"].clone()),
        Some(json!({"user_id": "2", "volume": volume_from_level(0.3), "mute": false}))
    );
    let authorize = frames.iter().find(|f| f["cmd"] == "AUTHORIZE");
    assert_eq!(
        authorize.map(|f| f["args"]["code_challenge_method"].clone()),
        Some(json!("S256"))
    );
    let forms = FORMS.lock().map(|f| f.clone()).unwrap_or_default();
    assert!(
        forms[0].starts_with("client_id=123&grant_type=authorization_code&code=abc&redirect_uri=")
    );
    assert!(forms[0].contains("&code_verifier="));
    assert_eq!(load_tokens(&dir).map(|t| t.access), Some("tok".into()));
    let (news, _) = (link.take_news(), link.take_log());
    assert!(news.iter().any(|n| n.contains("connected")));
    // Discord's voice follows the main output from the speakers to the
    // headphones.
    let speakers = DeviceInfo {
        id: "{0.0.0.00000000}.{spk}".into(),
        name: "Speakers (Realtek(R) Audio)".into(),
    };
    let nova = DeviceInfo {
        id: "{0.0.0.00000000}.{nova}".into(),
        name: "Headphones (Arctis Nova 5)".into(),
    };
    link.main_output(speakers);
    link.main_output(nova);
    let moved = || {
        seen.lock()
            .map(|l| {
                l.iter().any(|f| {
                    f["cmd"] == "SET_VOICE_SETTINGS"
                        && f["args"]["output"]["device_id"] == "{0.0.0.00000000}.{nova}"
                })
            })
            .unwrap_or(false)
    };
    assert!(wait_for(&moved), "{:?}", link.take_log());
    drop(link);
    let _ = std::fs::remove_file(dir.join(TOKEN_FILE));
    let _ = std::fs::remove_file(dir.join("ipc"));
    let _ = std::fs::remove_dir(&dir);
}

fn voice(current: &str) -> VoiceOutput {
    let d = |id: &str, name: &str| DeviceInfo {
        id: id.into(),
        name: name.into(),
    };
    VoiceOutput {
        device_id: current.into(),
        devices: vec![
            d("default", "Default"),
            d("spk", "Speakers (Realtek(R) Audio)"),
            d("nova", "Headphones (Arctis Nova 5)"),
            d("jabra", "Headset Earphone (Jabra Evolve)"),
            d("vm", "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)"),
        ],
    }
}

fn windows(id: &str, name: &str) -> DeviceInfo {
    DeviceInfo {
        id: id.into(),
        name: name.into(),
    }
}

#[test]
fn discord_s_voice_follows_the_main_output_when_left_behind() {
    let speakers = windows("{w.spk}", "Speakers (Realtek(R) Audio)");
    let nova = windows("{w.nova}", "Headphones (Arctis Nova 5)");
    let to = |id: &str| match next_output(&voice(id), &nova, std::slice::from_ref(&speakers)) {
        OutputMove::To(d) => Some(d.id),
        _ => None,
    };
    // On the speakers, which were the main output: it follows, by name.
    assert_eq!(to("spk"), Some("nova".into()));
    // Left on Voicemeeter: it follows too.
    assert_eq!(to("vm"), Some("nova".into()));
    // On a device Discord no longer lists: it follows.
    assert_eq!(to("gone"), Some("nova".into()));
    // A headset chosen in Discord for calls stays.
    assert_eq!(
        next_output(&voice("jabra"), &nova, std::slice::from_ref(&speakers)),
        OutputMove::ChosenInDiscord
    );
    assert_eq!(
        next_output(&voice("default"), &nova, &[]),
        OutputMove::OnDefault
    );
    assert_eq!(
        next_output(&voice("nova"), &nova, &[]),
        OutputMove::AlreadyThere
    );
    // The same id as Windows' wins over names.
    let by_id = VoiceOutput {
        device_id: "x".into(),
        devices: vec![windows("{w.nova}", "Something else")],
    };
    assert_eq!(
        by_id.entry_for(&nova).map(|d| d.name.as_str()),
        Some("Something else")
    );
}

#[test]
fn discord_without_the_main_output_goes_back_to_default() {
    let tv = windows("{w.tv}", "LG TV (NVIDIA High Definition Audio)");
    match next_output(&voice("vm"), &tv, &[]) {
        OutputMove::To(d) => assert_eq!(d.id, "default"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn two_close_names_match_neither() {
    let headphones = windows("", "Headphones");
    let v = VoiceOutput {
        device_id: "a".into(),
        devices: vec![
            windows("a", "Headphones (Arctis Nova 5)"),
            windows("b", "Headphones (Realtek(R) Audio)"),
        ],
    };
    assert_eq!(v.entry_for(&headphones), None);
}

#[test]
fn the_main_output_remembers_the_ones_before() {
    let mut mains = MainOutputs::default();
    mains.became(windows("1", "Speakers"));
    mains.became(windows("2", "Headphones"));
    mains.became(windows("1", "Speakers"));
    let before: Vec<&str> = mains.before.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(before, vec!["2"]);
    assert!(mains.unseen);
}

#[test]
fn the_log_says_where_discord_s_voice_plays() {
    let speakers = windows("{w.spk}", "Speakers (Realtek(R) Audio)");
    let nova = windows("{w.nova}", "Headphones (Arctis Nova 5)");
    let mut mains = MainOutputs::default();
    let (to, line) = plan(&voice("vm"), &mains);
    assert_eq!(to, None);
    assert!(
        line.ends_with("VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)"),
        "{line}"
    );
    mains.became(speakers);
    let (to, line) = plan(&voice("vm"), &mains);
    assert_eq!(to.map(|d| d.id), Some("spk".to_string()));
    assert!(line.contains("moved from VoiceMeeter Input"), "{line}");
    let (to, line) = plan(&voice("spk"), &mains);
    assert_eq!(
        (to, line.as_str()),
        (
            None,
            "Discord: its voice output is Speakers (Realtek(R) Audio)"
        )
    );
    let (_, line) = plan(&voice("default"), &mains);
    assert!(
        line.contains("Default, which plays on the main output (Speakers"),
        "{line}"
    );
    mains.became(nova);
    let (_, line) = plan(&voice("jabra"), &mains);
    assert!(
        line.contains("stays on Headset Earphone (Jabra Evolve), chosen in Discord"),
        "{line}"
    );
    assert!(line.contains("Discord offers: Default, Speakers"), "{line}");
    let (to, _) = plan(&voice("spk"), &mains);
    assert_eq!(to.map(|d| d.id), Some("nova".to_string()));
}

#[test]
fn discord_s_voice_settings_are_read_from_its_answer() {
    let answer = json!({"output": {"device_id": "spk", "available_devices": [
        {"id": "default", "name": "Default"}, {"id": "spk"}, {"name": "no id"}
    ]}});
    let voice = VoiceOutput::from_settings(&answer);
    assert_eq!(
        voice
            .as_ref()
            .map(|v| (v.device_id.as_str(), v.devices.len())),
        Some(("spk", 2))
    );
    assert_eq!(voice.map(|v| v.current_name()), Some(String::new()));
    assert_eq!(VoiceOutput::from_settings(&json!({"input": {}})), None);
    let unknown = VoiceOutput {
        device_id: "gone".into(),
        devices: vec![],
    };
    assert_eq!(unknown.current_name(), "gone");
    assert_eq!(unknown.entry_for(&windows("", "")), None);
}

#[test]
fn the_main_output_is_kept_for_a_link_that_starts_later() {
    let mut discord = Discord::default();
    let speakers = windows("{w.spk}", "Speakers (Realtek(R) Audio)");
    discord.follow_output(Some(speakers.clone()));
    discord.follow_output(Some(speakers.clone()));
    assert_eq!(discord.main, Some(speakers));
    discord.follow_output(None);
    assert_eq!(discord.main, None);
}

#[test]
fn every_status_has_its_own_line_and_only_a_no_has_a_next_step() {
    let all = [
        Status::Connecting,
        Status::Approving,
        Status::Connected,
        Status::NotRunning,
        Status::Reconnecting,
        Status::Stopped(Refusal::NotAllowed("no".into())),
        Status::Stopped(Refusal::Declined),
        Status::Stopped(Refusal::Unanswered),
        Status::Stopped(Refusal::SignIn("The code expired.".into())),
    ];
    let lines: std::collections::HashSet<String> = all.iter().map(Status::text).collect();
    assert_eq!(lines.len(), all.len());
    for status in &all {
        assert_eq!(status.hint().is_some(), status.stopped(), "{status:?}");
    }
    assert!(all[8]
        .hint()
        .is_some_and(|h| h.starts_with("The code expired.")));
    assert!(all[5].hint().is_some_and(|h| h.contains("App Testers")));
}
