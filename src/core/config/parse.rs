//! Reading the settings file: the TOML as written, then checked into a
//! `Config`, with every mistake collected into one message.

use super::*;
use crate::core::mixer::{normalize_exe, DISCORD_PREFIX};
use serde::Deserialize;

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
pub(super) fn default_step() -> u8 {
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
pub(super) fn default_from() -> String {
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
