//! Edits made from the window, and the settings file each one writes.

use super::*;
use crate::core::config::DEFAULT_CONFIG;

fn cfg() -> Config {
    Config::parse(DEFAULT_CONFIG).unwrap()
}

#[test]
fn discord_members_save_and_are_offered() {
    let mut c = cfg();
    c.discord.client_id = "42".into();
    let g = c.apply(Edit::AddGroup).unwrap().unwrap();
    c.apply(Edit::AddApp(g, AppRule::for_exe("discord:Rythm")))
        .unwrap();
    let back = Config::parse(&c.to_toml()).unwrap();
    same(&c, &back);
    assert_eq!(back.discord.client_id, "42");
    assert_eq!(
        rule_label(&AppRule::DiscordUser("rythm".into())),
        "Rythm (Discord)"
    );
    let playing = [
        SessionInfo {
            pid: 0,
            exe: "discord:Rythm".into(),
            system: false,
        },
        SessionInfo {
            pid: 0,
            exe: "discord:sam".into(),
            system: false,
        },
    ];
    assert_eq!(
        c.apps_to_offer(g, &playing),
        vec!["discord:sam".to_string()]
    );
}

#[test]
fn the_discord_app_saves_and_checks_its_id() {
    let mut c = cfg();
    c.apply(Edit::SetDiscordApp(" 1452 ".into())).unwrap();
    assert!(c.discord.on);
    assert_eq!(c.discord.client_id, "1452");
    assert!(c.apply(Edit::SetDiscordApp("abc".into())).is_err());
    c.apply(Edit::SetDiscord(false)).unwrap();
    let back = Config::parse(&c.to_toml()).unwrap();
    same(&c, &back);
    assert!(!back.discord.on);
    c.apply(Edit::SetDiscordApp(String::new())).unwrap();
    assert!(c.discord.uses_built_in_app());
}

fn same(a: &Config, b: &Config) {
    assert_eq!(a.groups, b.groups);
    assert_eq!(a.mirror, b.mirror);
    assert_eq!(a.routes, b.routes);
    assert_eq!(a.outputs, b.outputs);
    assert_eq!(a.follow_headphones, b.follow_headphones);
    assert_eq!(
        (a.step, a.osd, a.start_at_login),
        (b.step, b.osd, b.start_at_login)
    );
    assert_eq!(a.updates, b.updates);
    assert_eq!(a.discord, b.discord);
    let mut ka: Vec<_> = a
        .bindings
        .iter()
        .map(|x| (x.hotkey.to_string(), x.actions.clone()))
        .collect();
    let mut kb: Vec<_> = b
        .bindings
        .iter()
        .map(|x| (x.hotkey.to_string(), x.actions.clone()))
        .collect();
    ka.sort_by(|x, y| x.0.cmp(&y.0));
    kb.sort_by(|x, y| x.0.cmp(&y.0));
    assert_eq!(ka, kb);
}

#[test]
fn round_trips_through_the_file() {
    let mut c = cfg();
    c.routes.push(crate::core::config::Route {
        app: "discord".into(),
        device: "Head\"phones".into(),
    });
    c.apply(Edit::Rename(1, "Voice \\ \"Chat\"".into()))
        .unwrap();
    let back = Config::parse(&c.to_toml()).unwrap_or_else(|e| panic!("{e}\n{}", c.to_toml()));
    same(&c, &back);
}

#[test]
fn add_group_and_fill_it() {
    let mut c = cfg();
    let g = c.apply(Edit::AddGroup).unwrap().unwrap();
    assert_eq!(c.groups[g].name, "New group");
    let g2 = c.apply(Edit::AddGroup).unwrap().unwrap();
    assert_eq!(c.groups[g2].name, "New group 2");
    c.apply(Edit::Rename(g, "Music".into())).unwrap();
    c.apply(Edit::AddApp(g, AppRule::Exe("spotify".into())))
        .unwrap();
    c.apply(Edit::SetStartLevel(g, Some(40))).unwrap();
    c.apply(Edit::SetKey(
        g,
        KeyKind::Louder,
        Some(Hotkey::parse("Alt+F8").unwrap()),
    ))
    .unwrap();
    assert_eq!(c.key_for(g, KeyKind::Louder), Hotkey::parse("Alt+F8").ok());
    let back = Config::parse(&c.to_toml()).unwrap();
    same(&c, &back);
    assert_eq!(back.groups[g].volume, Some(40));
}

#[test]
fn empty_groups_are_allowed() {
    let mut c = cfg();
    c.apply(Edit::AddGroup).unwrap();
    assert!(Config::parse(&c.to_toml()).is_ok());
}

#[test]
fn adding_an_app_moves_it() {
    let mut c = cfg();
    let g = c.apply(Edit::AddGroup).unwrap().unwrap();
    c.apply(Edit::AddApp(g, AppRule::Exe("discord".into())))
        .unwrap();
    c.apply(Edit::AddApp(g, AppRule::Exe("discord".into())))
        .unwrap();
    assert_eq!(c.groups[g].apps, vec![AppRule::Exe("discord".into())]);
    let d = c.group_index("Discord").unwrap();
    assert!(c.groups[d].apps.is_empty());
    assert!(Config::parse(&c.to_toml()).is_ok(), "no app in two groups");
    c.apply(Edit::RemoveApp(g, 0)).unwrap();
    assert!(c.groups[g].apps.is_empty());
}

#[test]
fn rename_rules() {
    let mut c = cfg();
    assert!(c.apply(Edit::Rename(0, "  ".into())).is_err());
    assert!(c.apply(Edit::Rename(0, "discord".into())).is_err());
    assert!(c.apply(Edit::Rename(0, "Master".into())).is_err());
    assert!(c.apply(Edit::Rename(0, "a;b".into())).is_err());
    c.apply(Edit::Rename(0, "All apps".into())).unwrap();
    assert!(
        c.to_toml().contains("\"F8\" = \"up All apps\""),
        "hotkeys follow a rename"
    );
}

#[test]
fn keys_move_rather_than_clash() {
    let mut c = cfg();
    let d = c.group_index("Discord").unwrap();
    let f8 = Hotkey::parse("F8").unwrap();
    c.apply(Edit::SetKey(d, KeyKind::Louder, Some(f8))).unwrap();
    assert_eq!(c.key_for(d, KeyKind::Louder), Some(f8));
    assert_eq!(c.key_for(0, KeyKind::Louder), None, "F8 left Everything");
    assert_eq!(c.bindings.iter().filter(|b| b.hotkey == f8).count(), 1);
    c.apply(Edit::SetKey(d, KeyKind::Louder, None)).unwrap();
    assert_eq!(c.key_for(d, KeyKind::Louder), None);
    assert!(Config::parse(&c.to_toml()).is_ok());
}

#[test]
fn delete_drops_its_keys_and_renumbers_the_rest() {
    let mut c = cfg();
    let g = c.apply(Edit::AddGroup).unwrap().unwrap();
    c.apply(Edit::SetKey(
        g,
        KeyKind::Mute,
        Some(Hotkey::parse("F9").unwrap()),
    ))
    .unwrap();
    c.apply(Edit::Delete(0)).unwrap();
    assert_eq!(c.groups[0].name, "Discord");
    let shift_f8 = c
        .bindings
        .iter()
        .find(|b| b.hotkey == Hotkey::parse("Shift+F8").unwrap())
        .unwrap();
    assert_eq!(shift_f8.text, "up Discord", "renumbered to the new index");
    assert_eq!(c.key_for(g - 1, KeyKind::Mute), Hotkey::parse("F9").ok());
    assert!(c.bindings.iter().all(|b| !b.text.contains("Everything")));
    let both = c
        .bindings
        .iter()
        .find(|b| b.hotkey == Hotkey::parse("Ctrl+Alt+Left").unwrap())
        .expect("a key that did two things keeps the other one");
    assert_eq!(both.text, "up Discord");
    let back = Config::parse(&c.to_toml()).unwrap();
    same(&c, &back);
    assert!(c.apply(Edit::Delete(9)).is_err());
}

#[test]
fn general_settings_save() {
    let mut c = cfg();
    assert!(!c.start_at_login, "off until you turn it on");
    c.apply(Edit::SetStartAtLogin(true)).unwrap();
    c.apply(Edit::SetPopup(false)).unwrap();
    c.apply(Edit::SetAutoUpdate(false)).unwrap();
    c.apply(Edit::SetFollowHeadphones(true)).unwrap();
    c.updates.repo = "someone/fader".into();
    let back = Config::parse(&c.to_toml()).unwrap();
    assert!(!back.updates.auto);
    assert_eq!(back.updates.repo, "someone/fader");
    assert!(back.start_at_login);
    assert!(!back.osd);
    assert!(back.follow_headphones);
}

#[test]
fn the_second_device_saves_and_never_loops_back() {
    let mut c = cfg();
    c.apply(Edit::SetMirrorDevice(" Speakers (Realtek Audio) ".into()))
        .unwrap();
    let back = Config::parse(&c.to_toml()).unwrap();
    assert_eq!(back.mirror.to, "Speakers (Realtek Audio)");
    c.mirror.from = "Headphones".into();
    assert!(c.apply(Edit::SetMirrorDevice("headphones".into())).is_err());
    assert!(c.apply(Edit::SetMirrorDevice("  ".into())).is_err());
    assert_eq!(
        c.mirror.to, "Speakers (Realtek Audio)",
        "a refused pick changes nothing"
    );
}

#[test]
fn import_checks_the_file() {
    let c = import_settings(DEFAULT_CONFIG).unwrap();
    assert_eq!(describe(&c), "Imported 2 groups and 11 hotkeys.");
    assert_eq!(import_settings("  \n").unwrap_err(), "That file is empty.");
    let e = import_settings("[general]\nstep = 0").unwrap_err();
    assert!(
        e.starts_with("That file can't be used:") && e.contains("step"),
        "{e}"
    );
    assert!(import_settings("<html>not toml</html>").is_err());
    // An exported file comes back exactly.
    let mut c = cfg();
    c.apply(Edit::AddGroup).unwrap();
    let back = import_settings(&c.to_toml()).unwrap();
    same(&c, &back);
}

#[test]
fn rules_read_as_plain_words() {
    assert_eq!(rule_label(&AppRule::Other), "Everything else");
    assert_eq!(rule_label(&AppRule::Exe("spotify".into())), "Spotify");
}

#[test]
fn only_new_apps_are_offered_and_moves_are_named() {
    let c = Config::parse(
        "[[group]]\nname = \"Game\"\napps = [\"valorant\"]\n[[group]]\nname = \"Chat\"\napps = [\"discord\"]",
    )
    .unwrap();
    let playing = |exe: &str, system| SessionInfo {
        pid: 1,
        exe: exe.into(),
        system,
    };
    let sessions = [
        playing("valorant", false),
        playing("discord", false),
        playing("discord", false),
        playing("", true),
    ];
    assert_eq!(c.apps_to_offer(0, &sessions), vec!["discord".to_string()]);
    let discord = AppRule::Exe("discord".into());
    assert_eq!(
        c.group_holding(&discord, 0).map(|g| g.name.as_str()),
        Some("Chat")
    );
    assert!(c.group_holding(&discord, 1).is_none());
}

#[test]
fn names_with_control_characters_still_save() {
    let c = Config::parse("[[group]]\nname = \"a\\u007Fb\"\napps = []\n").unwrap();
    let back = Config::parse(&c.to_toml()).unwrap();
    assert_eq!(back.groups[0].name, "a\u{7f}b");
}

#[test]
fn hotkeys_are_described_in_words() {
    let c = cfg();
    let words: Vec<String> = c
        .bindings
        .iter()
        .map(|b| action_description(&b.actions, &c.groups))
        .collect();
    assert!(
        words.contains(&"Everything quieter".to_string()),
        "{words:?}"
    );
    assert!(
        words.contains(&"Everything quieter, Discord louder".to_string()),
        "{words:?}"
    );
    assert!(
        words.contains(&"Dual output on or off".to_string()),
        "{words:?}"
    );
    assert!(words.contains(&"Mute Discord".to_string()), "{words:?}");
    assert_eq!(action_description(&[], &c.groups), "Fader hotkey");
    assert_eq!(
        action_description(&[Action::Set(Target::Master, 30)], &c.groups),
        "Main output to 30%"
    );
}
