//! Settings files that load, and the mistakes that don't.

use super::*;

#[test]
fn the_discord_switch_and_app() {
    let named = Config::parse("[discord]\nclient_id = \"42\"\n").unwrap();
    assert!(named.discord.on, "naming an app turns it on");
    assert_eq!(named.discord.app_id(), "42");
    let off = Config::parse("[discord]\nenabled = false\nclient_id = \"42\"\n").unwrap();
    assert!(!off.discord.on && !off.discord.enabled());
    let built_in = Config::parse("[discord]\nenabled = true\n").unwrap();
    assert!(built_in.discord.uses_built_in_app());
    assert_eq!(built_in.discord.enabled(), !BUILT_IN_DISCORD_APP.is_empty());
}

#[test]
fn discord_members_and_the_discord_section() {
    let c = Config::parse(
        "[[group]]\nname = \"Music bot\"\napps = [\"discord: Rythm \"]\n\n[discord]\nclient_id = \"1234567890\"\n",
    );
    let Ok(c) = c else { panic!("{c:?}") };
    assert_eq!(c.groups[0].apps, vec![AppRule::DiscordUser("rythm".into())]);
    assert!(c.discord.enabled());
    assert_eq!(c.discord.redirect, DISCORD_REDIRECT);
    assert!(!Config::default().discord.enabled());
    let wrong = Config::parse("[discord]\nclient_id = \"abc.secret\"\n");
    assert!(wrong.is_err_and(|e| e.to_string().contains("Application ID")));
    let empty = Config::parse("[[group]]\nname = \"A\"\napps = [\"discord:\"]\n");
    assert!(empty.is_err_and(|e| e.to_string().contains("no Discord name")));
    let twice = Config::parse(
        "[[group]]\nname = \"A\"\napps = [\"discord:dj\"]\n[[group]]\nname = \"B\"\napps = [\"Discord:DJ\"]\n",
    );
    assert!(twice.is_err_and(|e| e.to_string().contains("discord:dj")));
    assert_eq!(
        AppRule::for_exe("discord:DJ Bot"),
        AppRule::DiscordUser("dj bot".into())
    );
    assert_eq!(AppRule::for_exe("spotify"), AppRule::Exe("spotify".into()));
}

#[test]
fn an_empty_file_gives_the_default_settings() {
    assert_eq!(Config::parse("").unwrap(), Config::default());
}

#[test]
fn default_config_is_valid() {
    let c = Config::parse(DEFAULT_CONFIG).unwrap_or_else(|e| panic!("{e}"));
    let everything = c.group_index("everything").expect("Everything group");
    assert_eq!(
        c.groups[everything].apps,
        vec![AppRule::Other, AppRule::System]
    );
    assert!(c.group_index("Discord").is_some());
    let f = |k: &str| {
        c.bindings
            .iter()
            .find(|b| b.hotkey == Hotkey::parse(k).unwrap())
            .map(|b| b.actions.clone())
    };
    assert_eq!(
        f("F8"),
        Some(vec![Action::Up(Target::Group(everything))]),
        "bare F keys move everything"
    );
    assert!(f("Shift+F8").is_some(), "Shift+F keys move Discord");
    assert!(!c.bindings.is_empty());
    assert!(
        !c.mirror.enabled,
        "dual output stays off until the user names their speakers"
    );
}

#[test]
fn empty_file_is_fine() {
    let c = Config::parse("").unwrap();
    assert_eq!(c.step, 5);
    assert!(c.groups.is_empty());
    assert_eq!(c.mirror.from, "default");
}

#[test]
fn parses_groups_and_rules() {
    let c = Config::parse(
        r#"
        [[group]]
        name = "Game"
        apps = ["@focused"]
        [[group]]
        name = "Chat"
        apps = ["Discord.exe", "C:\\Apps\\TeamSpeak.EXE"]
        volume = 60
        [[group]]
        name = "Rest"
        apps = ["@other", "@system"]
        "#,
    )
    .unwrap();
    assert_eq!(c.groups[0].apps, vec![AppRule::Focused]);
    assert_eq!(
        c.groups[1].apps,
        vec![
            AppRule::Exe("discord".into()),
            AppRule::Exe("teamspeak".into())
        ]
    );
    assert_eq!(c.groups[1].volume, Some(60));
    assert_eq!(c.groups[2].apps, vec![AppRule::Other, AppRule::System]);
}

#[test]
fn parses_actions() {
    let c = Config::parse(
        r#"
        [[group]]
        name = "Game"
        apps = ["@focused"]
        [[group]]
        name = "Voice Chat"
        apps = ["discord"]
        [hotkeys]
        "Ctrl+Alt+Left" = "down Game; up voice chat"
        "Ctrl+Alt+M" = "mute Voice Chat"
        "Ctrl+Alt+9" = "set Voice Chat 40%"
        "Ctrl+Alt+D" = "mirror"
        "Ctrl+Alt+S" = "down mirror"
        "Ctrl+Alt+O" = "output next"
        "Ctrl+Alt+R" = "reload"
        "F12" = "mute master"
        "#,
    )
    .unwrap();
    let find = |k: &str| {
        c.bindings
            .iter()
            .find(|b| b.hotkey == Hotkey::parse(k).unwrap())
            .unwrap()
            .actions
            .clone()
    };
    assert_eq!(
        find("Ctrl+Alt+Left"),
        vec![Action::Down(Target::Group(0)), Action::Up(Target::Group(1))]
    );
    assert_eq!(
        find("Ctrl+Alt+M"),
        vec![Action::ToggleMute(Target::Group(1))]
    );
    assert_eq!(find("Ctrl+Alt+9"), vec![Action::Set(Target::Group(1), 40)]);
    assert_eq!(find("Ctrl+Alt+D"), vec![Action::ToggleMirror]);
    assert_eq!(find("Ctrl+Alt+S"), vec![Action::Down(Target::Mirror)]);
    assert_eq!(find("Ctrl+Alt+O"), vec![Action::NextOutput]);
    assert_eq!(find("Ctrl+Alt+R"), vec![Action::Reload]);
    assert_eq!(find("F12"), vec![Action::ToggleMute(Target::Master)]);
}

#[test]
fn collects_every_mistake() {
    let err = Config::parse(
        r#"
        [general]
        step = 0
        [[group]]
        name = "Game"
        apps = ["@nope"]
        [[group]]
        name = "game"
        apps = ["discord"]
        [[group]]
        name = "Chat"
        apps = ["Discord.exe"]
        [mirror]
        enabled = true
        [hotkeys]
        "Ctrl+Alt+Up" = "up Nothing"
        "Hyper+X" = "up Game"
        "Ctrl+Alt+Down" = "jump Game"
        "#,
    )
    .unwrap_err();
    let all = err.to_string();
    for needle in [
        "general.step",
        "@nope",
        "two groups named",
        "discord.exe is in both",
        "mirror.to",
        "no group called \"Nothing\"",
        "Hyper",
        "jump Game",
    ] {
        assert!(all.contains(needle), "missing {needle:?} in:\n{all}");
    }
}

#[test]
fn rejects_mirror_loop_and_unknown_keys() {
    assert!(
        Config::parse("[mirror]\nfrom = \"Speakers\"\nto = \"speakers\"")
            .unwrap_err()
            .to_string()
            .contains("loop")
    );
    assert!(Config::parse("[general]\nstepp = 5").is_err());
    assert!(Config::parse("[[group]]\nname = \"Master\"\napps = [\"x\"]").is_err());
}

#[test]
fn settings_files_from_before_groups_were_named_still_load() {
    let c = Config::parse("[[channel]]\nname = \"Game\"\napps = [\"game.exe\"]").unwrap();
    assert_eq!(c.groups[0].name, "Game");
}

#[test]
fn same_key_twice_in_different_spelling() {
    let e = Config::parse("[hotkeys]\n\"Ctrl+Alt+R\" = \"reload\"\n\"alt+ctrl+r\" = \"reload\"")
        .unwrap_err();
    assert!(e.to_string().contains("set twice"), "{e}");
}

#[test]
fn a_catch_all_belongs_to_one_group() {
    let e = Config::parse(
        "[[group]]\nname = \"A\"\napps = [\"@other\"]\n[[group]]\nname = \"B\"\napps = [\"@other\"]\n",
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("@other is in both"), "{e}");
}

#[test]
fn the_update_repository_cant_be_a_dot_path() {
    for repo in ["../fader", "owner/..", "./x"] {
        let text = format!("[updates]\nrepo = \"{repo}\"\n");
        assert!(Config::parse(&text).is_err(), "{repo}");
    }
}
