//! Changes made from the group editor, and writing the settings back out.
//! Every edit goes through here so the file on disk always parses again.

use crate::core::config::{Action, AppRule, Binding, Channel, Config, Target};
use crate::core::hotkey::Hotkey;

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
            KeyKind::Louder => Action::Up(Target::Channel(c)),
            KeyKind::Quieter => Action::Down(Target::Channel(c)),
            KeyKind::Mute => Action::ToggleMute(Target::Channel(c)),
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
    }
}

/// How an app rule reads in the window.
pub fn rule_label(r: &AppRule) -> String {
    match r {
        AppRule::Exe(e) => crate::core::view::pretty_app(e),
        AppRule::Focused => "Window in front".into(),
        AppRule::Other => "Everything else".into(),
        AppRule::System => SYSTEM_SOUNDS.into(),
    }
}

fn target_name(t: Target, channels: &[Channel]) -> String {
    match t {
        Target::Channel(c) => channels.get(c).map(|c| c.name.clone()).unwrap_or_default(),
        Target::Mirror => "mirror".into(),
        Target::Master => "master".into(),
    }
}

pub fn action_text(actions: &[Action], channels: &[Channel]) -> String {
    actions
        .iter()
        .map(|a| match *a {
            Action::Up(t) => format!("up {}", target_name(t, channels)),
            Action::Down(t) => format!("down {}", target_name(t, channels)),
            Action::ToggleMute(t) => format!("mute {}", target_name(t, channels)),
            Action::Set(t, v) => format!("set {} {v}", target_name(t, channels)),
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
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04X}", c as u32)),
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

    /// The hotkeys that touch channel `c`, for showing next to it.
    pub fn keys_mentioning(&self, c: usize) -> Vec<Hotkey> {
        self.bindings
            .iter()
            .filter(|b| b.actions.iter().any(|a| matches!(a, Action::Up(Target::Channel(x)) | Action::Down(Target::Channel(x)) | Action::ToggleMute(Target::Channel(x)) | Action::Set(Target::Channel(x), _) if *x == c)))
            .map(|b| b.hotkey)
            .collect()
    }

    /// Applies one edit. Returns the channel to show afterwards, if any.
    pub fn apply(&mut self, edit: Edit) -> Result<Option<usize>, String> {
        let check = |cfg: &Config, c: usize| {
            if c < cfg.channels.len() {
                Ok(())
            } else {
                Err("That group is gone".to_string())
            }
        };
        match edit {
            Edit::AddGroup => {
                let mut name = "New group".to_string();
                let mut n = 2;
                while self.channel_index(&name).is_some() {
                    name = format!("New group {n}");
                    n += 1;
                }
                self.channels.push(Channel {
                    name,
                    apps: Vec::new(),
                    volume: None,
                });
                Ok(Some(self.channels.len() - 1))
            }
            Edit::Rename(c, name) => {
                check(self, c)?;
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
                if self
                    .channels
                    .iter()
                    .enumerate()
                    .any(|(i, ch)| i != c && ch.name.eq_ignore_ascii_case(&name))
                {
                    return Err(format!("There's already a group called {name}"));
                }
                self.channels[c].name = name;
                self.refresh_texts();
                Ok(Some(c))
            }
            Edit::AddApp(c, rule) => {
                check(self, c)?;
                // An app lives in one group; adding it here moves it.
                for (i, ch) in self.channels.iter_mut().enumerate() {
                    if i != c {
                        ch.apps.retain(|a| *a != rule);
                    }
                }
                if !self.channels[c].apps.contains(&rule) {
                    self.channels[c].apps.push(rule);
                }
                Ok(Some(c))
            }
            Edit::RemoveApp(c, j) => {
                check(self, c)?;
                if j < self.channels[c].apps.len() {
                    self.channels[c].apps.remove(j);
                }
                Ok(Some(c))
            }
            Edit::SetStartLevel(c, v) => {
                check(self, c)?;
                self.channels[c].volume = v.map(|v| v.min(100));
                Ok(Some(c))
            }
            Edit::SetKey(c, kind, key) => {
                check(self, c)?;
                let want = vec![kind.action(c)];
                self.bindings.retain(|b| b.actions != want);
                if let Some(h) = key {
                    // A key does one job; taking it here frees it elsewhere.
                    self.bindings.retain(|b| b.hotkey != h);
                    self.bindings.push(Binding {
                        hotkey: h,
                        text: String::new(),
                        actions: want,
                    });
                }
                self.refresh_texts();
                Ok(Some(c))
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
            Edit::Delete(c) => {
                check(self, c)?;
                let touches = |a: &Action| matches!(a, Action::Up(Target::Channel(x)) | Action::Down(Target::Channel(x)) | Action::ToggleMute(Target::Channel(x)) | Action::Set(Target::Channel(x), _) if *x == c);
                // A key that also does other things keeps doing those.
                for b in &mut self.bindings {
                    b.actions.retain(|a| !touches(a));
                }
                self.bindings.retain(|b| !b.actions.is_empty());
                for b in &mut self.bindings {
                    for a in &mut b.actions {
                        let t = match a {
                            Action::Up(t)
                            | Action::Down(t)
                            | Action::ToggleMute(t)
                            | Action::Set(t, _) => t,
                            _ => continue,
                        };
                        if let Target::Channel(x) = t {
                            if *x > c {
                                *x -= 1;
                            }
                        }
                    }
                }
                self.channels.remove(c);
                self.refresh_texts();
                Ok(None)
            }
        }
    }

    fn refresh_texts(&mut self) {
        let channels = self.channels.clone();
        for b in &mut self.bindings {
            b.text = action_text(&b.actions, &channels);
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
        for c in &self.channels {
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
            "\n[outputs]\ncycle = {}\n",
            list(self.outputs.iter().cloned())
        ));
        o.push_str(&format!("\n[updates]\nauto = {}\n", self.updates.auto));
        if !self.updates.repo.is_empty() {
            o.push_str(&format!("repo = {}\n", q(&self.updates.repo)));
        }
        o.push_str("\n[hotkeys]\n");
        for b in &self.bindings {
            o.push_str(&format!(
                "{} = {}\n",
                q(&b.hotkey.to_string()),
                q(&action_text(&b.actions, &self.channels))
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
    let groups = c.channels.len();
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

    fn same(a: &Config, b: &Config) {
        assert_eq!(a.channels, b.channels);
        assert_eq!(a.mirror, b.mirror);
        assert_eq!(a.routes, b.routes);
        assert_eq!(a.outputs, b.outputs);
        assert_eq!(
            (a.step, a.osd, a.start_at_login),
            (b.step, b.osd, b.start_at_login)
        );
        assert_eq!(a.updates, b.updates);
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
        assert_eq!(c.channels[g].name, "New group");
        let g2 = c.apply(Edit::AddGroup).unwrap().unwrap();
        assert_eq!(c.channels[g2].name, "New group 2");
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
        assert_eq!(back.channels[g].volume, Some(40));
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
        assert_eq!(c.channels[g].apps, vec![AppRule::Exe("discord".into())]);
        let d = c.channel_index("Discord").unwrap();
        assert!(c.channels[d].apps.is_empty());
        assert!(Config::parse(&c.to_toml()).is_ok(), "no app in two groups");
        c.apply(Edit::RemoveApp(g, 0)).unwrap();
        assert!(c.channels[g].apps.is_empty());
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
        let d = c.channel_index("Discord").unwrap();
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
        assert_eq!(c.channels[0].name, "Discord");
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
        c.updates.repo = "someone/fader".into();
        let back = Config::parse(&c.to_toml()).unwrap();
        assert!(!back.updates.auto);
        assert_eq!(back.updates.repo, "someone/fader");
        assert!(back.start_at_login);
        assert!(!back.osd);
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
}
