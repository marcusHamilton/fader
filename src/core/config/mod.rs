//! The config file: what groups exist, which apps belong to them, the
//! dual-output setup and the hotkeys. Parsed from TOML and checked up front,
//! so mistakes show as one clear message instead of odd behaviour later.

use crate::core::hotkey::Hotkey;
use std::collections::BTreeMap;
use std::fmt;

mod parse;
use parse::{default_from, default_step};
pub use parse::{parse_actions, DISCORD_REDIRECT};

pub const DEFAULT_CONFIG: &str = include_str!("../../../fader.toml");

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub step: u8,
    pub osd: bool,
    /// Start Fader in the background when you sign in.
    pub start_at_login: bool,
    pub groups: Vec<Group>,
    pub mirror: MirrorConfig,
    pub routes: Vec<Route>,
    pub outputs: Vec<String>,
    /// Make headphones the main output when they're plugged in, and go back
    /// to the device before when they're unplugged.
    pub follow_headphones: bool,
    pub bindings: Vec<Binding>,
    pub updates: UpdateConfig,
    pub discord: DiscordConfig,
}

/// The Application ID of the Discord app Fader signs in through when the
/// settings name none. It's public, like any app's id, and needs no secret;
/// Discord only lets the people the app's owner added as testers use it.
/// Anyone else is asked for their own app's ID instead.
pub const BUILT_IN_DISCORD_APP: &str = "1584786980921933867";

/// Controlling people in your Discord voice channel (a music bot, say),
/// through a Discord app. Off until you turn it on.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscordConfig {
    /// Turned on in Settings, or by naming an app here.
    pub on: bool,
    /// Your own app's Application ID from the Discord Developer Portal, in
    /// place of the one built in.
    pub client_id: String,
    /// A redirect the app lists under OAuth2; Discord asks for one when
    /// Fader trades the sign-in for a token.
    pub redirect: String,
}

impl Default for DiscordConfig {
    fn default() -> Self {
        DiscordConfig {
            on: false,
            client_id: String::new(),
            redirect: DISCORD_REDIRECT.into(),
        }
    }
}

impl DiscordConfig {
    /// The app Fader signs in through: yours, or the one built in.
    pub fn app_id(&self) -> &str {
        if self.client_id.is_empty() {
            BUILT_IN_DISCORD_APP
        } else {
            &self.client_id
        }
    }

    /// Whether Fader signs in through the app it came with.
    pub fn uses_built_in_app(&self) -> bool {
        self.client_id.is_empty()
    }

    /// Turned on, with an app to sign in through.
    pub fn enabled(&self) -> bool {
        self.on && !self.app_id().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateConfig {
    /// Install new versions by itself.
    pub auto: bool,
    /// `owner/name` on GitHub to update from; empty means the repository
    /// this build came from.
    pub repo: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub name: String,
    pub apps: Vec<AppRule>,
    /// If set, apps in this group are put at this level when they first make sound.
    pub volume: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppRule {
    /// A program by its exe name, lowercased and without `.exe`.
    Exe(String),
    /// Whatever app owns the window in front (your game, while you play it).
    Focused,
    /// Every app not named in any group.
    Other,
    /// Windows' own sounds.
    System,
    /// Someone in your Discord voice channel, by their lowercased username
    /// (`discord:rythm`). Their volume is set inside Discord.
    DiscordUser(String),
}

impl AppRule {
    /// The rule for an entry of the playing list: an app by its exe name,
    /// or someone in your Discord voice channel.
    pub fn for_exe(exe: &str) -> AppRule {
        match crate::core::mixer::discord_user(exe) {
            Some(name) => AppRule::DiscordUser(name.to_lowercase()),
            None => AppRule::Exe(exe.to_string()),
        }
    }
}

/// The settings of an empty file: no groups, keys or routes, and every
/// other setting at its default. `Config::parse("")` gives the same.
impl Default for Config {
    fn default() -> Self {
        Config {
            step: default_step(),
            osd: true,
            start_at_login: false,
            groups: Vec::new(),
            mirror: MirrorConfig {
                enabled: false,
                from: default_from(),
                to: String::new(),
                volume: 100,
            },
            routes: Vec::new(),
            outputs: Vec::new(),
            follow_headphones: false,
            bindings: Vec::new(),
            updates: UpdateConfig {
                auto: true,
                repo: String::new(),
            },
            discord: DiscordConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirrorConfig {
    pub enabled: bool,
    pub from: String,
    pub to: String,
    pub volume: u8,
}

impl MirrorConfig {
    /// Whether dual output copies whatever the main output is ("default"),
    /// rather than one named device, so it moves when the main output does.
    pub fn follows_main(&self) -> bool {
        self.from.trim().eq_ignore_ascii_case("default")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub app: String,
    pub device: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    pub hotkey: Hotkey,
    pub text: String,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Group(usize),
    /// The second output's own level.
    Mirror,
    /// The Windows master volume of the default device (moves every app, Discord too).
    Master,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Up(Target),
    Down(Target),
    ToggleMute(Target),
    Set(Target, u8),
    ToggleMirror,
    NextOutput,
    Reload,
}

impl Action {
    /// Whether holding the key should do it again: volume steps yes, toggles no.
    pub fn repeats(&self) -> bool {
        matches!(self, Action::Up(_) | Action::Down(_))
    }

    /// What the action changes, if it changes a level.
    pub fn target(&self) -> Option<Target> {
        match *self {
            Action::Up(t) | Action::Down(t) | Action::ToggleMute(t) | Action::Set(t, _) => Some(t),
            Action::ToggleMirror | Action::NextOutput | Action::Reload => None,
        }
    }

    fn target_mut(&mut self) -> Option<&mut Target> {
        match self {
            Action::Up(t) | Action::Down(t) | Action::ToggleMute(t) | Action::Set(t, _) => Some(t),
            Action::ToggleMirror | Action::NextOutput | Action::Reload => None,
        }
    }

    /// Whether the action changes group `index`.
    pub fn touches_group(&self, index: usize) -> bool {
        self.target() == Some(Target::Group(index))
    }

    /// Keeps the action pointing at the same group after group `removed` is
    /// deleted, which moves every later group up one place.
    pub fn group_removed(&mut self, removed: usize) {
        if let Some(Target::Group(i)) = self.target_mut() {
            if *i > removed {
                *i -= 1;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub Vec<String>);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}

#[cfg(test)]
mod tests;
