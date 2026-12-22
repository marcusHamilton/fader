//! Changes made from the group editor, and writing the settings back out.
//! Every edit goes through here so the file on disk always parses again.

use crate::core::config::{Action, AppRule, Binding, Config, Group, Target, DISCORD_REDIRECT};
use crate::core::hotkey::Hotkey;
use crate::core::mixer::{SessionInfo, DISCORD_PREFIX};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Louder,
    Quieter,
    Mute,
}

impl KeyKind {
    pub const ALL: [KeyKind; 3] = [KeyKind::Louder, KeyKind::Quieter, KeyKind::Mute];
    pub fn label(self) -> &'static str {
        match self {
            KeyKind::Louder => "Louder",
            KeyKind::Quieter => "Quieter",
            KeyKind::Mute => "Mute",
        }
    }
    fn action(self, c: usize) -> Action {
        match self {
            KeyKind::Louder => Action::Up(Target::Group(c)),
            KeyKind::Quieter => Action::Down(Target::Group(c)),
            KeyKind::Mute => Action::ToggleMute(Target::Group(c)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    AddGroup,
    Rename(usize, String),
    AddApp(usize, AppRule),
    RemoveApp(usize, usize),
    SetStartLevel(usize, Option<u8>),
    SetKey(usize, KeyKind, Option<Hotkey>),
    Delete(usize),
    SetStartAtLogin(bool),
    SetPopup(bool),
    SetAutoUpdate(bool),
    /// Dual output's second device, by name.
    SetMirrorDevice(String),
    SetFollowHeadphones(bool),
    /// The Discord music bot switch in Settings.
    SetDiscord(bool),
    /// Your own Discord app's Application ID; empty goes back to the one
    /// built in. Turns the switch on.
    SetDiscordApp(String),
}

impl Edit {
    /// The group the edit is about, if it's about one.
    fn group(&self) -> Option<usize> {
        match *self {
            Edit::Rename(g, _)
            | Edit::AddApp(g, _)
            | Edit::RemoveApp(g, _)
            | Edit::SetStartLevel(g, _)
            | Edit::SetKey(g, _, _)
            | Edit::Delete(g) => Some(g),
            Edit::AddGroup
            | Edit::SetStartAtLogin(_)
            | Edit::SetPopup(_)
            | Edit::SetAutoUpdate(_)
            | Edit::SetMirrorDevice(_)
            | Edit::SetFollowHeadphones(_)
            | Edit::SetDiscord(_)
            | Edit::SetDiscordApp(_) => None,
        }
    }
}

/// What the OS's own sounds are called.
pub const SYSTEM_SOUNDS: &str = if cfg!(windows) {
    "Windows sounds"
} else {
    "System sounds"
};

pub fn rule_text(r: &AppRule) -> String {
    match r {
        // Program names end in .exe only on Windows.
        AppRule::Exe(e) if cfg!(windows) => format!("{e}.exe"),
        AppRule::Exe(e) => e.clone(),
        AppRule::Focused => "@focused".into(),
        AppRule::Other => "@other".into(),
        AppRule::System => "@system".into(),
        AppRule::DiscordUser(name) => format!("{DISCORD_PREFIX}{name}"),
    }
}

/// How an app rule reads in the window.
pub fn rule_label(r: &AppRule) -> String {
    match r {
        AppRule::Exe(e) => crate::core::view::pretty_app(e),
        AppRule::Focused => "Window in front".into(),
        AppRule::Other => "Everything else".into(),
        AppRule::System => SYSTEM_SOUNDS.into(),
        AppRule::DiscordUser(name) => {
            crate::core::view::pretty_app(&format!("{DISCORD_PREFIX}{name}"))
        }
    }
}

fn target_name(t: Target, groups: &[Group]) -> String {
    match t {
        Target::Group(c) => groups.get(c).map(|c| c.name.clone()).unwrap_or_default(),
        Target::Mirror => "mirror".into(),
        Target::Master => "master".into(),
    }
}

pub fn action_text(actions: &[Action], groups: &[Group]) -> String {
    actions
        .iter()
        .map(|a| match *a {
            Action::Up(t) => format!("up {}", target_name(t, groups)),
            Action::Down(t) => format!("down {}", target_name(t, groups)),
            Action::ToggleMute(t) => format!("mute {}", target_name(t, groups)),
            Action::Set(t, v) => format!("set {} {v}", target_name(t, groups)),
            Action::ToggleMirror => "mirror".into(),
            Action::NextOutput => "output next".into(),
            Action::Reload => "reload".into(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn q(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    format!(
        "[{}]",
        items
            .into_iter()
            .map(|s| q(&s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

impl Config {
    pub fn key_for(&self, c: usize, kind: KeyKind) -> Option<Hotkey> {
        let want = [kind.action(c)];
        self.bindings
            .iter()
            .find(|b| b.actions == want)
            .map(|b| b.hotkey)
    }

    /// The group other than `except` that already has `rule`, if any:
    /// adding it to `except` would move it from there.
    pub fn group_holding(&self, rule: &AppRule, except: usize) -> Option<&Group> {
        self.groups
            .iter()
            .enumerate()
            .find(|(i, group)| *i != except && group.apps.contains(rule))
            .map(|(_, group)| group)
    }

    /// The apps playing now that could be added to group `g`: each once,
    /// leaving out system sounds and apps already there.
    pub fn apps_to_offer<'a>(
        &self,
        g: usize,
        playing: impl IntoIterator<Item = &'a SessionInfo>,
    ) -> Vec<String> {
        let here = self
            .groups
            .get(g)
            .map(|group| group.apps.as_slice())
            .unwrap_or_default();
        let mut offer: Vec<String> = Vec::new();
        for session in playing {
            let fresh = !session.system
                && !session.exe.is_empty()
                && !offer.contains(&session.exe)
                && !here.contains(&AppRule::for_exe(&session.exe));
            if fresh {
                offer.push(session.exe.clone());
            }
        }
        offer
    }

    /// The hotkeys that touch group `c`, for showing next to it.
    pub fn keys_mentioning(&self, c: usize) -> Vec<Hotkey> {
        self.bindings
            .iter()
            .filter(|b| b.actions.iter().any(|a| a.touches_group(c)))
            .map(|b| b.hotkey)
            .collect()
    }

    /// Applies one edit. Returns the group to show afterwards, if any.
    pub fn apply(&mut self, edit: Edit) -> Result<Option<usize>, String> {
        if let Some(g) = edit.group() {
            if g >= self.groups.len() {
                return Err("That group is gone".to_string());
            }
        }
        match edit {
            Edit::AddGroup => Ok(Some(self.add_group())),
            Edit::Rename(g, name) => self.rename_group(g, &name).map(Some),
            Edit::AddApp(g, rule) => Ok(Some(self.add_app(g, rule))),
            Edit::RemoveApp(g, j) => {
                if j < self.groups[g].apps.len() {
                    self.groups[g].apps.remove(j);
                }
                Ok(Some(g))
            }
            Edit::SetStartLevel(g, level) => {
                self.groups[g].volume = level.map(|v| v.min(100));
                Ok(Some(g))
            }
            Edit::SetKey(g, kind, key) => Ok(Some(self.set_key(g, kind, key))),
            Edit::Delete(g) => {
                self.delete_group(g);
                Ok(None)
            }
            Edit::SetStartAtLogin(on) => {
                self.start_at_login = on;
                Ok(None)
            }
            Edit::SetPopup(on) => {
                self.osd = on;
                Ok(None)
            }
            Edit::SetAutoUpdate(on) => {
                self.updates.auto = on;
                Ok(None)
            }
            Edit::SetMirrorDevice(name) => self.set_mirror_device(&name).map(|()| None),
            Edit::SetFollowHeadphones(on) => {
                self.follow_headphones = on;
                Ok(None)
            }
            Edit::SetDiscord(on) => {
                self.discord.on = on;
                Ok(None)
            }
            Edit::SetDiscordApp(id) => {
                let id = id.trim();
                if !id.bytes().all(|b| b.is_ascii_digit()) || id.len() > 25 {
                    return Err("An Application ID is only digits. Copy it from General Information in the Discord Developer Portal.".into());
                }
                self.discord.client_id = id.to_string();
                self.discord.on = true;
                Ok(None)
            }
        }
    }

    fn set_mirror_device(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Choose a device for dual output".into());
        }
        if name.eq_ignore_ascii_case(self.mirror.from.trim()) {
            return Err(format!(
                "Dual output already copies from {name}, so it can't copy to it too"
            ));
        }
        self.mirror.to = name.to_string();
        Ok(())
    }

    /// A new empty group with a name no other group has.
    fn add_group(&mut self) -> usize {
        let name = (1..)
            .map(|n| match n {
                1 => "New group".to_string(),
                n => format!("New group {n}"),
            })
            .find(|name| self.group_index(name).is_none())
            .unwrap_or_default();
        self.groups.push(Group {
            name,
            apps: Vec::new(),
            volume: None,
        });
        self.groups.len() - 1
    }

    fn rename_group(&mut self, g: usize, name: &str) -> Result<usize, String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("A group needs a name".into());
        }
        if name.contains(';') {
            return Err("Names can't contain ;".into());
        }
        if ["mirror", "master"]
            .iter()
            .any(|r| name.eq_ignore_ascii_case(r))
        {
            return Err(format!("\"{name}\" is a built-in name"));
        }
        let taken = self
            .groups
            .iter()
            .enumerate()
            .any(|(i, other)| i != g && other.name.eq_ignore_ascii_case(&name));
        if taken {
            return Err(format!("There's already a group called {name}"));
        }
        self.groups[g].name = name;
        self.refresh_texts();
        Ok(g)
    }

    /// An app lives in one group, so adding it here moves it.
    fn add_app(&mut self, g: usize, rule: AppRule) -> usize {
        for (i, other) in self.groups.iter_mut().enumerate() {
            if i != g {
                other.apps.retain(|a| *a != rule);
            }
        }
        if !self.groups[g].apps.contains(&rule) {
            self.groups[g].apps.push(rule);
        }
        g
    }

    /// A key does one job, so taking it here frees it elsewhere.
    fn set_key(&mut self, g: usize, kind: KeyKind, key: Option<Hotkey>) -> usize {
        let want = vec![kind.action(g)];
        self.bindings.retain(|b| b.actions != want);
        if let Some(hotkey) = key {
            self.bindings.retain(|b| b.hotkey != hotkey);
            self.bindings.push(Binding {
                hotkey,
                text: String::new(),
                actions: want,
            });
        }
        self.refresh_texts();
        g
    }

    /// Removes a group. A key that also does other things keeps doing them.
    fn delete_group(&mut self, g: usize) {
        for binding in &mut self.bindings {
            binding.actions.retain(|a| !a.touches_group(g));
            for action in &mut binding.actions {
                action.group_removed(g);
            }
        }
        self.bindings.retain(|b| !b.actions.is_empty());
        self.groups.remove(g);
        self.refresh_texts();
    }

    fn refresh_texts(&mut self) {
        let groups = self.groups.clone();
        for b in &mut self.bindings {
            b.text = action_text(&b.actions, &groups);
        }
    }

    /// The settings file for this config. Comments from a hand-edited file
    /// aren't kept, so the header points at the README for the full guide.
    pub fn to_toml(&self) -> String {
        let mut o = String::new();
        o.push_str("# Fader settings. Saved by Fader's group editor; you can still edit this\n");
        o.push_str("# by hand (SETUP.md explains every option), then reload the settings.\n\n");
        o.push_str(&format!(
            "[general]\nstep = {}\nosd = {}\nstart_at_login = {}\n",
            self.step, self.osd, self.start_at_login
        ));
        for c in &self.groups {
            o.push_str(&format!(
                "\n[[group]]\nname = {}\napps = {}\n",
                q(&c.name),
                list(c.apps.iter().map(rule_text))
            ));
            if let Some(v) = c.volume {
                o.push_str(&format!("volume = {v}\n"));
            }
        }
        let m = &self.mirror;
        o.push_str(&format!(
            "\n[mirror]\nenabled = {}\nfrom = {}\nto = {}\nvolume = {}\n",
            m.enabled,
            q(&m.from),
            q(&m.to),
            m.volume
        ));
        for r in &self.routes {
            o.push_str(&format!(
                "\n[[route]]\napp = {}\ndevice = {}\n",
                q(&rule_text(&AppRule::Exe(r.app.clone()))),
                q(&r.device)
            ));
        }
        o.push_str(&format!(
            "\n[outputs]\ncycle = {}\nfollow_headphones = {}\n",
            list(self.outputs.iter().cloned()),
            self.follow_headphones
        ));
        o.push_str(&format!("\n[updates]\nauto = {}\n", self.updates.auto));
        if !self.updates.repo.is_empty() {
            o.push_str(&format!("repo = {}\n", q(&self.updates.repo)));
        }
        let d = &self.discord;
        if d.on || !d.client_id.is_empty() || d.redirect != DISCORD_REDIRECT {
            o.push_str(&format!("\n[discord]\nenabled = {}\n", d.on));
            if !d.client_id.is_empty() {
                o.push_str(&format!("client_id = {}\n", q(&d.client_id)));
            }
            if d.redirect != DISCORD_REDIRECT {
                o.push_str(&format!("redirect = {}\n", q(&self.discord.redirect)));
            }
        }
        o.push_str("\n[hotkeys]\n");
        for b in &self.bindings {
            o.push_str(&format!(
                "{} = {}\n",
                q(&b.hotkey.to_string()),
                q(&action_text(&b.actions, &self.groups))
            ));
        }
        o
    }
}

/// Checks a settings file someone wants to import. Returns the settings, or
/// a message that says what's wrong in plain words.
pub fn import_settings(text: &str) -> Result<Config, String> {
    if text.len() > 1_000_000 {
        return Err("That file is too big to be Fader settings.".into());
    }
    if text.trim().is_empty() {
        return Err("That file is empty.".into());
    }
    Config::parse(text).map_err(|e| {
        let first: Vec<&str> = e.0.iter().map(String::as_str).take(2).collect();
        format!(
            "That file can't be used: {}",
            first.join(" ").lines().next().unwrap_or("")
        )
    })
}

/// A one-line summary of imported settings.
pub fn describe(c: &Config) -> String {
    let groups = c.groups.len();
    let keys = c.bindings.len();
    format!(
        "Imported {groups} group{} and {keys} hotkey{}.",
        if groups == 1 { "" } else { "s" },
        if keys == 1 { "" } else { "s" }
    )
}

#[cfg(test)]
mod tests {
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
}
