//! The config file: what groups exist, which apps belong to them, the
//! dual-output setup and the hotkeys. Parsed from TOML and checked up front,
//! so mistakes show as one clear message instead of odd behaviour later.

use crate::core::hotkey::Hotkey;
use crate::core::mixer::{normalize_exe, DISCORD_PREFIX};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;

pub const DEFAULT_CONFIG: &str = include_str!("../../fader.toml");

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

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    general: RawGeneral,
    /// `[[group]]`. Earlier versions called it `[[channel]]`.
    #[serde(default, alias = "channel")]
    group: Vec<RawGroup>,
    #[serde(default)]
    mirror: RawMirror,
    #[serde(default)]
    route: Vec<RawRoute>,
    #[serde(default)]
    outputs: RawOutputs,
    #[serde(default)]
    hotkeys: BTreeMap<String, String>,
    #[serde(default)]
    discord: RawDiscord,
    #[serde(default)]
    updates: RawUpdates,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUpdates {
    #[serde(default = "yes")]
    auto: bool,
    #[serde(default)]
    repo: String,
}
impl Default for RawUpdates {
    fn default() -> Self {
        RawUpdates {
            auto: true,
            repo: String::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGeneral {
    #[serde(default = "default_step")]
    step: u8,
    #[serde(default = "yes")]
    osd: bool,
    /// Start at sign-in. Earlier versions called it `start_with_windows`.
    #[serde(default, alias = "start_with_windows")]
    start_at_login: bool,
}
impl Default for RawGeneral {
    fn default() -> Self {
        RawGeneral {
            step: default_step(),
            osd: true,
            start_at_login: false,
        }
    }
}
fn default_step() -> u8 {
    5
}
fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGroup {
    name: String,
    apps: Vec<String>,
    volume: Option<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMirror {
    #[serde(default)]
    enabled: bool,
    #[serde(default = "default_from")]
    from: String,
    #[serde(default)]
    to: String,
    #[serde(default = "hundred")]
    volume: u8,
}
impl Default for RawMirror {
    fn default() -> Self {
        RawMirror {
            enabled: false,
            from: default_from(),
            to: String::new(),
            volume: 100,
        }
    }
}
fn default_from() -> String {
    "default".into()
}
fn hundred() -> u8 {
    100
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoute {
    app: String,
    device: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawDiscord {
    /// Left out, naming an app turns it on, as before there was a switch.
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect: String,
}

/// The redirect Fader uses when the settings don't name one.
pub const DISCORD_REDIRECT: &str = "http://localhost";

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawOutputs {
    #[serde(default)]
    cycle: Vec<String>,
    #[serde(default)]
    follow_headphones: bool,
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, ConfigError> {
        let raw: Raw = toml::from_str(text)
            .map_err(|e| ConfigError(vec![e.to_string().trim().to_string()]))?;
        let mut errors = Errors::default();
        check_step(raw.general.step, &mut errors);
        let groups = parse_groups(raw.group, &mut errors);
        check_one_group_per_app(&groups, &mut errors);
        check_mirror(&raw.mirror, &mut errors);
        let routes = parse_routes(raw.route, &mut errors);
        let bindings = parse_bindings(&raw.hotkeys, &groups, &mut errors);
        let repo = parse_repo(&raw.updates.repo, &mut errors);
        let discord = parse_discord(raw.discord, &mut errors);
        if !errors.0.is_empty() {
            return Err(ConfigError(errors.0));
        }
        Ok(Config {
            step: raw.general.step,
            osd: raw.general.osd,
            start_at_login: raw.general.start_at_login,
            groups,
            mirror: MirrorConfig {
                enabled: raw.mirror.enabled,
                from: raw.mirror.from.trim().to_string(),
                to: raw.mirror.to.trim().to_string(),
                volume: raw.mirror.volume,
            },
            routes,
            follow_headphones: raw.outputs.follow_headphones,
            outputs: raw
                .outputs
                .cycle
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            bindings,
            updates: UpdateConfig {
                auto: raw.updates.auto,
                repo,
            },
            discord,
        })
    }

    pub fn group_index(&self, name: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
    }
}

/// Every problem found in a settings file, so all of them are shown at once.
#[derive(Default)]
struct Errors(Vec<String>);

impl Errors {
    fn add(&mut self, problem: impl Into<String>) {
        self.0.push(problem.into());
    }
}

fn check_step(step: u8, errors: &mut Errors) {
    if !(1..=50).contains(&step) {
        errors.add(format!(
            "general.step is {step}, but it has to be between 1 and 50"
        ));
    }
}

fn parse_groups(raw: Vec<RawGroup>, errors: &mut Errors) -> Vec<Group> {
    let mut groups = Vec::new();
    for group in raw {
        if let Some(group) = parse_group(group, &groups, errors) {
            groups.push(group);
        }
    }
    groups
}

/// One group, checked against the groups before it. None if it has no name.
fn parse_group(raw: RawGroup, earlier: &[Group], errors: &mut Errors) -> Option<Group> {
    let name = raw.name.trim().to_string();
    if name.is_empty() {
        errors.add("A group has an empty name");
        return None;
    }
    if ["mirror", "master"]
        .iter()
        .any(|r| name.eq_ignore_ascii_case(r))
    {
        errors.add(format!(
            "\"{name}\" is a built-in name (mirror is the second output, master the Windows volume), so a group can't use it"
        ));
    }
    if earlier.iter().any(|g| g.name.eq_ignore_ascii_case(&name)) {
        errors.add(format!("There are two groups named \"{name}\""));
    }
    if name.contains(';') {
        errors.add(format!(
            "Group \"{name}\" has a ; in its name, which hotkeys use to join actions"
        ));
    }
    if let Some(v) = raw.volume.filter(|v| *v > 100) {
        errors.add(format!(
            "Group \"{name}\" has volume {v}, but the most is 100"
        ));
    }
    let apps = raw
        .apps
        .iter()
        .filter_map(|app| {
            parse_app_rule(app)
                .map_err(|e| errors.add(format!("Group \"{name}\" {e}")))
                .ok()
        })
        .collect();
    Some(Group {
        name,
        apps,
        volume: raw.volume,
    })
}

/// `[discord]`: the app's id is a long number, so a pasted secret or token
/// is caught before it's ever sent anywhere.
fn parse_discord(raw: RawDiscord, errors: &mut Errors) -> DiscordConfig {
    let client_id = raw.client_id.trim().to_string();
    if !client_id.is_empty()
        && !(client_id.len() <= 25 && client_id.bytes().all(|b| b.is_ascii_digit()))
    {
        errors.add(
            "discord.client_id should be your app's Application ID, a long number from the Discord Developer Portal",
        );
    }
    let redirect = raw.redirect.trim();
    if !redirect.is_empty() && !redirect.starts_with("http://") && !redirect.starts_with("https://")
    {
        errors.add("discord.redirect should be a web address, like http://localhost");
    }
    DiscordConfig {
        on: raw.enabled.unwrap_or(!client_id.is_empty()),
        client_id,
        redirect: if redirect.is_empty() {
            DISCORD_REDIRECT.to_string()
        } else {
            redirect.to_string()
        },
    }
}

/// An app in a group: an exe name, or one of the special names.
fn parse_app_rule(app: &str) -> Result<AppRule, String> {
    match app.trim().to_ascii_lowercase().as_str() {
        "@focused" | "@game" => Ok(AppRule::Focused),
        "@other" | "@everything-else" => Ok(AppRule::Other),
        "@system" => Ok(AppRule::System),
        s if s.starts_with(DISCORD_PREFIX) => match s[DISCORD_PREFIX.len()..].trim() {
            "" => Err(format!("has \"{app}\" with no Discord name after it")),
            name => Ok(AppRule::DiscordUser(name.to_string())),
        },
        s if s.starts_with('@') => Err(format!(
            "uses \"{app}\"; the special names are @focused, @other and @system"
        )),
        "" => Err("has an empty app name".into()),
        _ => Ok(AppRule::Exe(normalize_exe(app))),
    }
}

/// An app can only belong to one group, or two hotkeys would fight over it.
/// An app, or a catch-all like `@other`, can belong to one group only;
/// otherwise both groups' hotkeys would move it.
fn check_one_group_per_app(groups: &[Group], errors: &mut Errors) {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    for group in groups {
        for app in &group.apps {
            let name = match app {
                AppRule::Exe(exe) => format!("{exe}.exe"),
                AppRule::Focused => "@focused".into(),
                AppRule::Other => "@other".into(),
                AppRule::System => "@system".into(),
                AppRule::DiscordUser(name) => format!("{DISCORD_PREFIX}{name}"),
            };
            match seen.insert(name.clone(), &group.name) {
                Some(earlier) if earlier != group.name => errors.add(format!(
                    "{name} is in both \"{earlier}\" and \"{}\"",
                    group.name
                )),
                _ => {}
            }
        }
    }
}

fn check_mirror(mirror: &RawMirror, errors: &mut Errors) {
    if mirror.volume > 100 {
        errors.add(format!(
            "mirror.volume is {}, but the most is 100",
            mirror.volume
        ));
    }
    let to = mirror.to.trim();
    if mirror.enabled && to.is_empty() {
        errors.add("mirror is enabled but mirror.to doesn't name the second device");
    }
    if !to.is_empty() && to.eq_ignore_ascii_case(mirror.from.trim()) {
        errors.add("mirror.from and mirror.to are the same device, which would loop the sound back on itself");
    }
}

fn parse_routes(raw: Vec<RawRoute>, errors: &mut Errors) -> Vec<Route> {
    raw.into_iter()
        .filter_map(|r| {
            if r.app.trim().is_empty() || r.device.trim().is_empty() {
                errors.add("A [[route]] needs both app and device");
                return None;
            }
            Some(Route {
                app: normalize_exe(&r.app),
                device: r.device.trim().to_string(),
            })
        })
        .collect()
}

fn parse_bindings(
    raw: &BTreeMap<String, String>,
    groups: &[Group],
    errors: &mut Errors,
) -> Vec<Binding> {
    let mut bindings: Vec<Binding> = Vec::new();
    for (key, action_text) in raw {
        let hotkey = match Hotkey::parse(key) {
            Ok(h) => h,
            Err(e) => {
                errors.add(format!("Hotkey {e}"));
                continue;
            }
        };
        if !hotkey.safe_to_take() {
            errors.add(format!(
                "{hotkey} alone would stop you typing it anywhere while Fader runs. Add Ctrl or Alt, or use an F key"
            ));
            continue;
        }
        if bindings.iter().any(|b| b.hotkey == hotkey) {
            errors.add(format!("{hotkey} is set twice"));
            continue;
        }
        match parse_actions(action_text, groups) {
            Ok(actions) => bindings.push(Binding {
                hotkey,
                text: action_text.trim().to_string(),
                actions,
            }),
            Err(e) => errors.add(format!("{key}: {e}")),
        }
    }
    bindings
}

/// `owner/name` on GitHub, or empty for the repository the build came from.
fn parse_repo(raw: &str, errors: &mut Errors) -> String {
    let repo = raw.trim().to_string();
    let part_ok = |p: &str| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    let looks_right =
        repo.is_empty() || (repo.split('/').count() == 2 && repo.split('/').all(part_ok));
    if !looks_right {
        errors.add(format!(
            "updates.repo is \"{repo}\", but it has to look like owner/name"
        ));
    }
    repo
}

fn parse_target(word: Option<&str>, groups: &[Group]) -> Result<Target, String> {
    let w = word.ok_or("needs a group name, mirror or master")?;
    if w.eq_ignore_ascii_case("mirror") {
        return Ok(Target::Mirror);
    }
    if w.eq_ignore_ascii_case("master") {
        return Ok(Target::Master);
    }
    groups
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(w))
        .map(Target::Group)
        .ok_or_else(|| {
            let names: Vec<&str> = groups.iter().map(|c| c.name.as_str()).collect();
            format!(
                "there's no group called \"{w}\" (groups: {}, or mirror, master)",
                names.join(", ")
            )
        })
}

/// Parses `up Game; down Discord` into actions. Group names may contain
/// spaces, so everything after the verb is the name.
pub fn parse_actions(text: &str, groups: &[Group]) -> Result<Vec<Action>, String> {
    let mut out = Vec::new();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (verb, rest) = match part.split_once(char::is_whitespace) {
            Some((v, r)) => (v, Some(r.trim())),
            None => (part, None),
        };
        let action = match verb.to_ascii_lowercase().as_str() {
            "up" => Action::Up(parse_target(rest, groups)?),
            "down" => Action::Down(parse_target(rest, groups)?),
            "mute" => Action::ToggleMute(parse_target(rest, groups)?),
            "set" => {
                let rest = rest.ok_or("set needs a group and a level, like: set Discord 40")?;
                let (name, level) = rest.rsplit_once(char::is_whitespace).ok_or("set needs a group and a level, like: set Discord 40")?;
                let level: u8 = level.trim().trim_end_matches('%').parse().map_err(|_| format!("\"{level}\" isn't a level from 0 to 100"))?;
                if level > 100 {
                    return Err(format!("{level} is more than 100"));
                }
                Action::Set(parse_target(Some(name.trim()), groups)?, level)
            }
            "mirror" if rest.is_none() || rest.is_some_and(|r| r.eq_ignore_ascii_case("toggle")) => Action::ToggleMirror,
            "output" if rest.is_some_and(|r| r.eq_ignore_ascii_case("next")) => Action::NextOutput,
            "reload" if rest.is_none() => Action::Reload,
            _ => return Err(format!("\"{part}\" isn't an action I know (try up, down, mute, set, mirror, output next, reload)")),
        };
        out.push(action);
    }
    if out.is_empty() {
        return Err("has no action".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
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
        let e =
            Config::parse("[hotkeys]\n\"Ctrl+Alt+R\" = \"reload\"\n\"alt+ctrl+r\" = \"reload\"")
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
}
