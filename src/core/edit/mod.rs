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
    /// For a change to the Discord switch or Application ID: whether the
    /// link should try again at once (true) or just stop (false).
    pub fn discord_retry(&self) -> Option<bool> {
        match self {
            Edit::SetDiscord(on) => Some(*on),
            Edit::SetDiscordApp(_) => Some(true),
            _ => None,
        }
    }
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

/// What a hotkey does, in words for a list of shortcuts, such as the
/// desktop's own: "Everything quieter, Discord louder".
pub fn action_description(actions: &[Action], groups: &[Group]) -> String {
    let name = |t: Target| match t {
        Target::Mirror => "Dual output".to_string(),
        Target::Master => "Main output".to_string(),
        t => target_name(t, groups),
    };
    let parts: Vec<String> = actions
        .iter()
        .map(|a| match *a {
            Action::Up(t) => format!("{} louder", name(t)),
            Action::Down(t) => format!("{} quieter", name(t)),
            Action::ToggleMute(t) => format!("Mute {}", name(t)),
            Action::Set(t, v) => format!("{} to {v}%", name(t)),
            Action::ToggleMirror => "Dual output on or off".into(),
            Action::NextOutput => "Next output device".into(),
            Action::Reload => "Reload settings".into(),
        })
        .collect();
    let text = parts.join(", ");
    match text.get(..1) {
        Some(first) => first.to_uppercase() + &text[1..],
        None => "Fader hotkey".into(),
    }
}

/// `s` as a TOML string, in double quotes.
pub fn toml_string(s: &str) -> String {
    q(s)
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
mod tests;
