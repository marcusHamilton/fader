//! Which app sessions belong to which group, and how a hotkey press moves a
//! level. Pure logic: the Windows side feeds it what's playing right now.

use crate::core::config::{AppRule, Group};
use std::collections::{HashMap, HashSet};

/// One app making (or able to make) sound, as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub pid: u32,
    /// Lowercased exe name without `.exe`, e.g. `discord`.
    pub exe: String,
    pub system: bool,
}

/// What a Discord voice channel member's `exe` starts with in the playing
/// list, and how a group names one: `discord:rythm`.
pub const DISCORD_PREFIX: &str = "discord:";

/// The Discord username in a playing-list entry, if it is a voice channel
/// member rather than an app.
pub fn discord_user(exe: &str) -> Option<&str> {
    exe.strip_prefix(DISCORD_PREFIX)
}

/// `C:\Games\Foo\Foo-Win64.EXE` -> `foo-win64`.
pub fn normalize_exe(name: &str) -> String {
    let file = name.trim().rsplit(['\\', '/']).next().unwrap_or("");
    let lower = file.to_ascii_lowercase();
    lower
        .strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(lower)
}

/// Windows puts the app's path in each session's id, e.g.
/// `{0.0.0.00000000}.{guid}|\Device\HarddiskVolume3\Games\Foo.exe%b{guid}`.
/// Reading it from there works even for games whose anti-cheat stops other
/// programs from looking at the process.
pub fn exe_from_session_id(id: &str) -> Option<String> {
    let (_, rest) = id.split_once('|')?;
    let path = rest.split("%b").next()?;
    if path.is_empty() || !path.to_ascii_lowercase().ends_with(".exe") {
        return None;
    }
    Some(normalize_exe(path))
}

/// Apps that own a window but are never the thing you mean by "game".
const NOT_A_GAME: &[&str] = &[
    "explorer",
    "fader",
    "shellexperiencehost",
    "searchhost",
    "startmenuexperiencehost",
    "applicationframehost",
    // Linux desktops' own shells and panels.
    "gnome-shell",
    "plasmashell",
    "kwin_x11",
    "xfdesktop",
    "xfce4-panel",
    "cinnamon",
];

/// The desktop's own shell and Fader itself: never "the game in front".
pub fn is_shell_app(exe: &str) -> bool {
    NOT_A_GAME.contains(&exe)
}

pub struct Matcher<'a> {
    groups: &'a [Group],
    claimed: HashSet<&'a str>,
    /// Some group follows the window in front, so "everything else" leaves it out.
    has_focused: bool,
}

impl<'a> Matcher<'a> {
    pub fn new(groups: &'a [Group]) -> Self {
        let claimed = groups
            .iter()
            .flat_map(|c| c.apps.iter())
            .filter_map(|a| match a {
                AppRule::Exe(e) => Some(e.as_str()),
                _ => None,
            })
            .collect();
        let has_focused = groups.iter().any(|c| c.apps.contains(&AppRule::Focused));
        Matcher {
            groups,
            claimed,
            has_focused,
        }
    }

    pub fn rule_matches(&self, rule: &AppRule, s: &SessionInfo, focused_exe: Option<&str>) -> bool {
        match rule {
            AppRule::System => s.system,
            _ if s.system => false,
            AppRule::DiscordUser(name) => {
                discord_user(&s.exe).is_some_and(|u| u.eq_ignore_ascii_case(name))
            }
            // People in Discord are only ever in a group by name.
            _ if discord_user(&s.exe).is_some() => false,
            AppRule::Exe(e) => *e == s.exe,
            AppRule::Other => {
                !self.claimed.contains(s.exe.as_str())
                    && !(self.has_focused && self.is_focused_app(s, focused_exe))
            }
            AppRule::Focused => self.is_focused_app(s, focused_exe),
        }
    }

    fn is_focused_app(&self, s: &SessionInfo, focused_exe: Option<&str>) -> bool {
        focused_exe == Some(s.exe.as_str())
            && !self.claimed.contains(s.exe.as_str())
            && !NOT_A_GAME.contains(&s.exe.as_str())
    }

    pub fn group_matches(&self, group: usize, s: &SessionInfo, focused_exe: Option<&str>) -> bool {
        // A group that's gone (the window can hold an old index) matches nothing.
        self.groups
            .get(group)
            .is_some_and(|c| c.apps.iter().any(|r| self.rule_matches(r, s, focused_exe)))
    }

    /// The first group that names this session's app outright. Used to give a
    /// newly started app its group's starting level.
    pub fn named_group(&self, s: &SessionInfo) -> Option<usize> {
        if s.system {
            return self
                .groups
                .iter()
                .position(|c| c.apps.contains(&AppRule::System));
        }
        if discord_user(&s.exe).is_some() {
            return self
                .groups
                .iter()
                .position(|c| c.apps.iter().any(|r| self.rule_matches(r, s, None)));
        }
        self.groups
            .iter()
            .position(|c| {
                c.apps
                    .iter()
                    .any(|a| matches!(a, AppRule::Exe(e) if *e == s.exe))
            })
            .or_else(|| {
                self.groups
                    .iter()
                    .position(|c| c.apps.contains(&AppRule::Other))
            })
    }
}

/// The level each group was last set to by a hotkey, so that an app
/// opened later joins its group at that level instead of its own.
/// `@focused` groups aren't remembered: each game keeps its own level.
#[derive(Debug, Default)]
pub struct GroupLevels(HashMap<usize, (f32, bool)>);

impl GroupLevels {
    pub fn remember(&mut self, group: &Group, index: usize, level: f32, muted: bool) {
        if !group.apps.contains(&AppRule::Focused) {
            self.0.insert(index, (level, muted));
        }
    }

    pub fn get(&self, index: usize) -> Option<(f32, bool)> {
        self.0.get(&index).copied()
    }

    /// Where an app that just started joins: the first group that names it,
    /// at that group's start level. None when it has no group or the group
    /// has no level to give.
    pub fn start_for<'g>(
        &self,
        groups: &'g [Group],
        matcher: &Matcher,
        app: &SessionInfo,
    ) -> Option<StartLevel<'g>> {
        let g = matcher.named_group(app)?;
        let (level, muted) = self.start_level(&groups[g], g)?;
        Some(StartLevel {
            group: &groups[g].name,
            level,
            muted,
        })
    }

    /// What a newly opened app in this group should start at, if anything:
    /// the last hotkey level, else the group's `volume` setting.
    pub fn start_level(&self, group: &Group, index: usize) -> Option<(f32, bool)> {
        self.get(index)
            .or(group.volume.map(|v| (fraction(v), false)))
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// The level an app that just started is set to, and the group it joins.
#[derive(Debug, Clone, PartialEq)]
pub struct StartLevel<'g> {
    pub group: &'g str,
    pub level: f32,
    pub muted: bool,
}

impl StartLevel<'_> {
    /// The log line for `exe` joining its group.
    pub fn describe(&self, exe: &str) -> String {
        format!(
            "{exe} started; joined {} at {}%{}",
            self.group,
            (self.level.clamp(0.0, 1.0) * 100.0).round(),
            if self.muted { " (muted)" } else { "" }
        )
    }
}

/// A level (0.0–1.0) as a whole percentage.
pub fn percent(level: f32) -> u8 {
    (level.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// A whole percentage as a level (0.0–1.0).
pub fn fraction(percent: u8) -> f32 {
    f32::from(percent) / 100.0
}

/// Dual output's level on its second device, kept as the whole percent it
/// shows, with its mute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MirrorLevel {
    pub percent: u8,
    pub muted: bool,
}

impl MirrorLevel {
    pub fn new(percent: u8) -> MirrorLevel {
        MirrorLevel {
            percent,
            muted: false,
        }
    }

    pub fn level(&self) -> f32 {
        fraction(self.percent)
    }

    /// What the second device plays at: nothing while muted.
    pub fn gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.level()
        }
    }

    /// Sets the level from a drag, to the nearest whole percent.
    pub fn set_level(&mut self, level: f32) {
        self.percent = percent(level);
    }

    /// Carries out a hotkey, wheel or mute. Returns the new level and mute.
    pub fn apply(&mut self, action: crate::core::config::Action, step: u8) -> (f32, bool) {
        let (level, muted) =
            crate::core::screens::apply_action(action, (self.level(), self.muted), step);
        self.set_level(level);
        self.muted = muted;
        (level, muted)
    }
}

/// Moves a 0.0–1.0 level by one step, landing on whole multiples of the step
/// so that 47% up by 5 becomes 50%, not 52%.
pub fn step_level(current: f32, step: u8, up: bool) -> f32 {
    let step = step.max(1) as i32;
    let pct = (current.clamp(0.0, 1.0) * 100.0).round() as i32;
    let next = if up {
        (pct / step + 1) * step
    } else {
        ((pct + step - 1) / step - 1) * step
    };
    next.clamp(0, 100) as f32 / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Group;

    #[test]
    fn people_in_discord_join_only_the_group_that_names_them() {
        let groups = vec![
            Group {
                name: "Everything".into(),
                apps: vec![AppRule::Other, AppRule::Focused],
                volume: None,
            },
            Group {
                name: "Bot".into(),
                apps: vec![AppRule::DiscordUser("rythm".into())],
                volume: Some(30),
            },
        ];
        let m = Matcher::new(&groups);
        let bot = s(0, "discord:Rythm");
        let friend = s(0, "discord:sam");
        assert!(!m.group_matches(0, &bot, Some("discord:Rythm")));
        assert!(m.group_matches(1, &bot, None));
        assert!(!m.group_matches(0, &friend, None));
        assert!(!m.group_matches(1, &friend, None));
        assert_eq!(m.named_group(&bot), Some(1));
        assert_eq!(m.named_group(&friend), None);
        // An app is never mistaken for a person.
        assert!(m.group_matches(0, &s(1, "rythm"), None));
    }

    fn s(pid: u32, exe: &str) -> SessionInfo {
        SessionInfo {
            pid,
            exe: exe.into(),
            system: false,
        }
    }

    fn groups() -> Vec<Group> {
        vec![
            Group {
                name: "Game".into(),
                apps: vec![AppRule::Focused],
                volume: None,
            },
            Group {
                name: "Discord".into(),
                apps: vec![AppRule::Exe("discord".into())],
                volume: Some(60),
            },
            Group {
                name: "Music".into(),
                apps: vec![AppRule::Exe("spotify".into())],
                volume: None,
            },
            Group {
                name: "Rest".into(),
                apps: vec![AppRule::Other],
                volume: Some(30),
            },
            Group {
                name: "Dings".into(),
                apps: vec![AppRule::System],
                volume: None,
            },
        ]
    }

    #[test]
    fn normalizes_exe_names() {
        assert_eq!(normalize_exe("Discord.exe"), "discord");
        assert_eq!(
            normalize_exe(r"C:\Games\Cyberpunk 2077\bin\x64\Cyberpunk2077.EXE"),
            "cyberpunk2077"
        );
        assert_eq!(normalize_exe("/opt/thing"), "thing");
        assert_eq!(normalize_exe("spotify"), "spotify");
    }

    #[test]
    fn exe_from_session_ids() {
        assert_eq!(
            exe_from_session_id(r"{0.0.0.00000000}.{5f2c}|\Device\HarddiskVolume3\Program Files\Riot Games\VALORANT-Win64-Shipping.exe%b{00000000-0000-0000-0000-000000000000}").as_deref(),
            Some("valorant-win64-shipping")
        );
        assert_eq!(
            exe_from_session_id(
                r"{0.0.0.00000000}.{5f2c}|#%b{A9EF3FD9-4240-455E-A4D5-F2B3301887B2}"
            ),
            None,
            "system sounds"
        );
        assert_eq!(exe_from_session_id("garbage"), None);
    }

    #[test]
    fn focused_matches_the_front_app_but_never_a_named_one() {
        let ch = groups();
        let m = Matcher::new(&ch);
        assert!(m.group_matches(0, &s(1, "eldenring"), Some("eldenring")));
        assert!(!m.group_matches(0, &s(1, "eldenring"), Some("chrome")));
        // Alt-tabbing to Discord must not let the game keys change Discord.
        assert!(!m.group_matches(0, &s(2, "discord"), Some("discord")));
        assert!(!m.group_matches(0, &s(3, "explorer"), Some("explorer")));
        assert!(!m.group_matches(0, &s(1, "eldenring"), None));
    }

    #[test]
    fn named_other_and_system() {
        let ch = groups();
        let m = Matcher::new(&ch);
        let sys = SessionInfo {
            pid: 0,
            exe: String::new(),
            system: true,
        };
        assert!(m.group_matches(1, &s(2, "discord"), None));
        assert!(!m.group_matches(1, &s(2, "discordptb"), None));
        assert!(m.group_matches(3, &s(4, "chrome"), None));
        assert!(!m.group_matches(3, &s(2, "discord"), None));
        assert!(
            !m.group_matches(3, &sys, None),
            "system sounds aren't 'other' apps"
        );
        assert!(m.group_matches(4, &sys, None));
        assert!(!m.group_matches(1, &sys, None));
    }

    #[test]
    fn everything_else_leaves_the_game_to_the_game_group() {
        let ch = groups(); // has both @focused (Game) and @other (Rest)
        let m = Matcher::new(&ch);
        assert!(m.group_matches(0, &s(1, "eldenring"), Some("eldenring")));
        assert!(
            !m.group_matches(3, &s(1, "eldenring"), Some("eldenring")),
            "the game is only in Game"
        );
        assert!(
            m.group_matches(3, &s(1, "eldenring"), Some("chrome")),
            "alt-tabbed away it's 'everything else' again"
        );
        let no_game_group: Vec<Group> = ch.into_iter().skip(1).collect();
        let m = Matcher::new(&no_game_group);
        assert!(
            m.group_matches(2, &s(1, "eldenring"), Some("eldenring")),
            "without a Game group the game is in Rest"
        );
    }

    #[test]
    fn named_group_for_starting_levels() {
        let ch = groups();
        let m = Matcher::new(&ch);
        assert_eq!(m.named_group(&s(2, "discord")), Some(1));
        assert_eq!(m.named_group(&s(5, "chrome")), Some(3));
        assert_eq!(
            m.named_group(&SessionInfo {
                pid: 0,
                exe: String::new(),
                system: true
            }),
            Some(4)
        );
        let only_named = vec![Group {
            name: "D".into(),
            apps: vec![AppRule::Exe("discord".into())],
            volume: None,
        }];
        assert_eq!(Matcher::new(&only_named).named_group(&s(5, "chrome")), None);
    }

    #[test]
    fn new_apps_join_at_the_group_level() {
        let ch = groups();
        let mut levels = GroupLevels::default();
        assert_eq!(
            levels.start_level(&ch[1], 1),
            Some((0.6, false)),
            "configured volume first"
        );
        assert_eq!(
            levels.start_level(&ch[2], 2),
            None,
            "no setting, no hotkey yet: leave it alone"
        );
        levels.remember(&ch[1], 1, 0.35, false);
        levels.remember(&ch[3], 3, 0.2, true);
        assert_eq!(
            levels.start_level(&ch[1], 1),
            Some((0.35, false)),
            "the hotkey level wins"
        );
        assert_eq!(levels.start_level(&ch[3], 3), Some((0.2, true)));
        levels.remember(&ch[0], 0, 0.9, false);
        assert_eq!(levels.get(0), None, "a focused game keeps its own level");
        levels.clear();
        assert_eq!(levels.get(1), None);
    }

    #[test]
    fn steps_snap_to_the_grid() {
        let p = |x: f32| (x * 100.0).round() as i32;
        assert_eq!(p(step_level(0.47, 5, true)), 50);
        assert_eq!(p(step_level(0.47, 5, false)), 45);
        assert_eq!(p(step_level(0.50, 5, true)), 55);
        assert_eq!(p(step_level(0.50, 5, false)), 45);
        assert_eq!(p(step_level(0.98, 5, true)), 100);
        assert_eq!(p(step_level(1.0, 5, true)), 100);
        assert_eq!(p(step_level(0.02, 5, false)), 0);
        assert_eq!(p(step_level(0.0, 5, false)), 0);
        assert_eq!(p(step_level(0.33, 10, true)), 40);
        assert_eq!(p(step_level(0.333, 1, true)), 34);
    }

    #[test]
    fn an_app_that_starts_joins_its_group_at_its_level() {
        let c = crate::core::config::Config::parse(
            "[[group]]\nname = \"Game\"\napps = [\"game\"]\nvolume = 40\n",
        )
        .unwrap();
        let m = Matcher::new(&c.groups);
        let app = |exe: &str| SessionInfo {
            pid: 1,
            exe: exe.into(),
            system: false,
        };
        let mut levels = GroupLevels::default();
        let start = levels.start_for(&c.groups, &m, &app("game")).unwrap();
        assert_eq!((start.group, start.level), ("Game", 0.4));
        assert_eq!(
            start.describe("game.exe"),
            "game.exe started; joined Game at 40%"
        );
        levels.remember(&c.groups[0], 0, 0.25, true);
        let start = levels.start_for(&c.groups, &m, &app("game")).unwrap();
        assert_eq!(
            start.describe("game.exe"),
            "game.exe started; joined Game at 25% (muted)"
        );
        assert!(levels.start_for(&c.groups, &m, &app("other")).is_none());
    }
}
