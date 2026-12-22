//! Reading pactl's answers.

use super::*;

#[test]
fn fader_s_own_changes_make_only_what_they_touch_stale() {
    let k = cache::changed_by;
    assert!(k(&["-f", "json", "list", "sinks"]).is_empty());
    assert_eq!(k(&["set-sink-input-volume", "4", "50"]), ["sink-inputs"]);
    assert_eq!(k(&["set-sink-mute", "spk", "1"]), ["sinks"]);
    assert_eq!(k(&["set-default-sink", "spk"]).len(), 3);
    assert_eq!(k(&["load-module", "module-combine-sink"]).len(), 3);
}

#[test]
fn change_events_say_which_answers_are_stale() {
    let k = cache::stale_kinds;
    assert_eq!(k("Event 'change' on sink-input #12"), ["sink-inputs"]);
    assert_eq!(k("Event 'new' on sink #126"), ["sinks"]);
    assert_eq!(k("Event 'change' on server #-1"), ["sinks", "default"]);
    assert_eq!(k("Event 'change' on card #50"), ["sinks"]);
    assert!(k("Event 'change' on source-output #3").is_empty());
    assert!(k("Event 'new' on client #77").is_empty());
    assert!(k("garbage").is_empty());
}

#[test]
fn an_app_known_only_by_its_name_reads_back_the_same() {
    use crate::core::config::{AppRule, Config};
    let exe = app_name_as_exe("Firefox Web/Browser");
    assert_eq!(exe, "firefox web browser");
    let toml = format!("[[group]]\nname = \"Web\"\napps = [\"{exe}\"]\n");
    let back = Config::parse(&toml).unwrap();
    assert_eq!(back.groups[0].apps, vec![AppRule::Exe(exe)]);
    assert_eq!(app_name_as_exe("  "), "");
}

#[test]
fn a_long_answer_doesnt_stall() {
    let child = Command::new("sh")
        .args(["-c", "head -c 200000 /dev/zero"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert_eq!(finish(child).unwrap().len(), 200_000);
}

const STREAMS: &str = include_str!("../../../tests/fixtures/sink-inputs.json");
const SINKS: &str = include_str!("../../../tests/fixtures/sinks.json");

#[test]
fn reads_app_streams() {
    let s = parse_streams(STREAMS);
    assert_eq!(s.len(), 2);
    let spotify = s.iter().find(|x| x.info.exe == "spotify").unwrap();
    assert!(spotify.info.pid > 0);
    assert_eq!(spotify.level, 1.0);
    assert!(!spotify.muted);
    assert!(s.iter().any(|x| x.info.exe == "discord"));
}

#[test]
fn reads_devices() {
    let s = parse_sinks(SINKS);
    assert_eq!(
        s.iter().map(|x| x.description.as_str()).collect::<Vec<_>>(),
        ["Headphones", "Speakers"]
    );
    assert_eq!(devices(&s)[0].id, "headphones");
}

#[test]
fn levels_and_events() {
    let json = r#"[{"index":5,"sink":1,"mute":true,"owner_module":7,
        "volume":{"front-left":{"value":32768},"front-right":{"value":16384}},
        "properties":{"application.name":"Firefox","media.role":"event"}},
        {"index":6,"sink":1,"mute":false,"volume":{"mono":{"value":49152}},
        "properties":{"application.name":"Steam","application.process.binary":"/usr/bin/Steam"}},
        {"index":8,"properties":{}}]"#;
    let s = parse_streams(json);
    assert_eq!(s.len(), 2, "a stream with no app name is skipped");
    assert!(s[0].info.system && s[0].muted);
    assert_eq!(s[0].level, 0.5, "the louder channel counts");
    assert_eq!(s[0].owner_module, Some(7));
    assert_eq!(s[1].info.exe, "steam");
    assert_eq!(s[1].level, 0.75);
    assert!(parse_streams("not json").is_empty());
}

#[test]
fn levels_become_sound_server_units() {
    assert_eq!(pct(0.5), "32768");
    assert_eq!(pct(1.5), "65536");
}
