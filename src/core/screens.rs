//! Turning settings plus what's playing into the window's screens, and the
//! level maths behind every hotkey and slider. Shared by Windows and Linux,
//! which only supply the list of playing apps.

use crate::core::config::{Action, AppRule, Config};
use crate::core::controller::Controller;
use crate::core::discord::Member;
use crate::core::edit::{rule_label, KeyKind};
use crate::core::mixer::{step_level, GroupLevels, Matcher, SessionInfo};
use crate::core::view::{
    pretty_app, summarize_apps, DiscordView, GroupEditView, GroupSummary, MirrorView, MixerGroup,
    MixerView, Notice, SettingsView, Slot, UpdatesView,
};

/// One app playing now, with its level.
#[derive(Debug, Clone, PartialEq)]
pub struct Playing {
    pub info: SessionInfo,
    pub level: f32,
    pub muted: bool,
}

/// Which of `playing` belong to group `c`.
pub fn group_hits(
    config: &Config,
    c: usize,
    playing: &[Playing],
    focused: Option<&str>,
) -> Vec<usize> {
    if c >= config.groups.len() {
        return Vec::new();
    }
    let m = Matcher::new(&config.groups);
    playing
        .iter()
        .enumerate()
        .filter(|(_, p)| m.group_matches(c, &p.info, focused))
        .map(|(i, _)| i)
        .collect()
}

/// A group's level: what a hotkey last set it to, otherwise its first app's.
pub fn group_level(
    config: &Config,
    levels: &GroupLevels,
    c: usize,
    playing: &[Playing],
    hits: &[usize],
) -> Option<(f32, bool)> {
    let focused_rule = config.groups.get(c)?.apps.contains(&AppRule::Focused);
    levels
        .get(c)
        .filter(|_| !focused_rule)
        .or_else(|| hits.first().map(|&i| (playing[i].level, playing[i].muted)))
}

/// People whose volume or mute was changed in Discord itself become their
/// group's level, so its slider shows it and the next hotkey step starts
/// from it. Returns whether any group's level changed.
pub fn adopt_discord_levels(config: &Config, levels: &mut GroupLevels, changed: &[Member]) -> bool {
    let m = Matcher::new(&config.groups);
    let mut any = false;
    for member in changed {
        // The group that names them, as for an app's starting level.
        if let Some(g) = m.named_group(&member.playing().info) {
            levels.remember(&config.groups[g], g, member.level, member.muted);
            any = true;
        }
    }
    any
}

/// People who just joined Discord voice take their group's level, as an app
/// that starts does: the level last set with a hotkey, or the group's
/// starting volume. Returns who to set, and to what; someone already there
/// is left alone.
pub fn discord_start_levels(
    config: &Config,
    levels: &GroupLevels,
    joined: Vec<Member>,
) -> Vec<(Member, f32, bool)> {
    let m = Matcher::new(&config.groups);
    joined
        .into_iter()
        .filter_map(|member| {
            let g = m.named_group(&member.playing().info)?;
            let (level, muted) = levels.start_level(&config.groups[g], g)?;
            let same = (level - member.level).abs() < 0.005 && muted == member.muted;
            (!same).then_some((member, level, muted))
        })
        .collect()
}

/// What a level action does to (level, muted).
pub fn apply_action(action: Action, (cur, muted): (f32, bool), step: u8) -> (f32, bool) {
    match action {
        Action::Up(_) => (step_level(cur, step, true), false),
        Action::Down(_) => (step_level(cur, step, false), muted),
        Action::Set(_, v) => (v as f32 / 100.0, muted),
        _ => (cur, !muted),
    }
}

/// What a level action does to one group: which apps it reaches and where
/// they end up.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupPlan {
    /// "Discord", or "Game (eldenring)" for the window in front.
    pub label: String,
    /// Indexes into the playing list.
    pub hits: Vec<usize>,
    pub level: f32,
    pub mute: bool,
}

/// Plans a hotkey, wheel or mute on group `c`. `Err` holds the label when
/// nothing in the group is playing, or the group no longer exists.
pub fn group_plan(
    config: &Config,
    levels: &GroupLevels,
    c: usize,
    action: Action,
    playing: &[Playing],
    focused: Option<&str>,
) -> Result<GroupPlan, String> {
    let Some(group) = config.groups.get(c) else {
        return Err(String::new());
    };
    let hits = group_hits(config, c, playing, focused);
    let mut label = group.name.clone();
    if group.apps.contains(&AppRule::Focused) {
        if let Some(&i) = hits.first() {
            label = format!("{} ({})", group.name, pretty_app(&playing[i].info.exe));
        }
    }
    let Some(cur) = group_level(config, levels, c, playing, &hits) else {
        return Err(label);
    };
    let (level, mute) = apply_action(action, cur, config.step);
    Ok(GroupPlan {
        label,
        hits,
        level,
        mute,
    })
}

/// "45%" or "Muted", for the level popup.
pub fn level_text(level: f32, muted: bool) -> String {
    if muted {
        "Muted".into()
    } else {
        format!("{}%", (level * 100.0).round())
    }
}

pub fn key_label(config: &Config, c: usize, kind: KeyKind) -> Option<String> {
    config.key_for(c, kind).map(|h| h.to_string())
}

/// The mixer page. `system_label` is what the OS's own sounds are called.
pub fn mixer_view(
    config: &Config,
    levels: &GroupLevels,
    playing: &[Playing],
    focused: Option<&str>,
    output: String,
    mirror: MirrorView,
    system_label: &str,
) -> MixerView {
    let mut groups = Vec::new();
    for (c, ch) in config.groups.iter().enumerate() {
        let hits = group_hits(config, c, playing, focused);
        let mut names: Vec<String> = Vec::new();
        for &i in &hits {
            let p = &playing[i];
            let n = if p.info.system {
                system_label.to_string()
            } else {
                pretty_app(&p.info.exe)
            };
            if !names.contains(&n) {
                names.push(n);
            }
        }
        let (level, muted) = group_level(config, levels, c, playing, &hits)
            .or(ch.volume.map(|v| (v as f32 / 100.0, false)))
            .unwrap_or((1.0, false));
        let mut detail = summarize_apps(&names);
        let keys: Vec<String> = [KeyKind::Quieter, KeyKind::Louder]
            .iter()
            .filter_map(|k| key_label(config, c, *k))
            .collect();
        if !keys.is_empty() {
            detail = format!("{detail}  ·  {}", keys.join(" "));
        }
        groups.push(MixerGroup {
            name: ch.name.clone(),
            detail,
            level,
            muted,
        });
    }
    MixerView {
        output,
        groups,
        mirror,
    }
}

pub fn groups_view(config: &Config) -> Vec<GroupSummary> {
    config
        .groups
        .iter()
        .enumerate()
        .map(|(c, ch)| GroupSummary {
            name: ch.name.clone(),
            apps: ch
                .apps
                .iter()
                .map(rule_label)
                .collect::<Vec<_>>()
                .join(", "),
            keys: config
                .keys_mentioning(c)
                .iter()
                .map(|h| h.to_string())
                .collect::<Vec<_>>()
                .join("  "),
        })
        .collect()
}

/// The group editor for group `c`, with the window's typing and recording state.
pub fn group_view(config: &Config, c: usize, ctl: &Controller) -> Option<GroupEditView> {
    let ch = config.groups.get(c)?;
    let start = match ctl.drag {
        Some((Slot::Start, v)) => Some(v),
        _ => ch.volume.map(|v| v as f32 / 100.0),
    };
    Some(GroupEditView {
        index: c,
        name: ctl
            .editing_name()
            .map_or_else(|| ch.name.clone(), str::to_string),
        editing_name: ctl.editing_name().is_some(),
        apps: ch.apps.iter().map(rule_label).collect(),
        start,
        keys: KeyKind::ALL.map(|k| key_label(config, c, k)),
        recording: ctl.recording,
        error: ctl.error.clone(),
        confirm_delete: ctl.confirm_delete,
    })
}

/// Where the sound goes, by the names the window shows.
pub struct OutputNames {
    pub main: String,
    /// Dual output's second device, if one is chosen.
    pub mirror_device: Option<String>,
}

pub fn settings_view(
    config: &Config,
    startup_title: &str,
    outputs: OutputNames,
    notice: Option<Notice>,
    update: &crate::core::update::Status,
    discord: DiscordView,
) -> SettingsView {
    SettingsView {
        output: outputs.main,
        mirror_device: outputs.mirror_device,
        follow_headphones: config.follow_headphones,
        start_at_login: config.start_at_login,
        startup_title: startup_title.into(),
        popup: config.osd,
        version: crate::core::update::version_text(),
        message: notice,
        updates: UpdatesView {
            auto: config.updates.auto,
            status: update.text(),
            action: update.action().map(str::to_string),
            error: matches!(update, crate::core::update::Status::Failed(_)),
        },
        discord,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot_at(level: f32, muted: bool) -> Vec<Playing> {
        vec![Playing {
            info: SessionInfo {
                pid: 0,
                exe: "discord:rythm".into(),
                system: false,
            },
            level,
            muted,
        }]
    }

    #[test]
    fn someone_joining_discord_takes_their_groups_level() {
        let c = Config::parse(
            "[[group]]\nname = \"Bot\"\napps = [\"discord:rythm\"]\n[[group]]\nname = \"Other\"\napps = [\"@other\"]\n",
        )
        .unwrap();
        let mut levels = GroupLevels::default();
        let bot = |level| Member {
            id: "2".into(),
            username: "rythm".into(),
            shown: "Rythm".into(),
            level,
            muted: false,
            volume: 0.0,
        };
        assert!(
            discord_start_levels(&c, &levels, vec![bot(1.0)]).is_empty(),
            "no level yet"
        );
        levels.remember(&c.groups[0], 0, 0.3, false);
        let set = discord_start_levels(&c, &levels, vec![bot(1.0)]);
        assert_eq!(set.len(), 1);
        assert_eq!((set[0].1, set[0].2), (0.3, false));
        assert!(
            discord_start_levels(&c, &levels, vec![bot(0.3)]).is_empty(),
            "already there"
        );
        let sam = Member {
            username: "sam".into(),
            ..bot(1.0)
        };
        assert!(
            discord_start_levels(&c, &levels, vec![sam]).is_empty(),
            "in no group"
        );
    }

    /// Marcus's question: a change made in Discord used to be ignored after
    /// a hotkey press, and the next press stepped from the old level. Now
    /// it becomes the group's level.
    #[test]
    fn a_change_made_in_discord_becomes_the_groups_level() {
        let c = Config::parse(
            "[[group]]\nname = \"Bot\"\napps = [\"discord:rythm\", \"spotify\"]\n[[group]]\nname = \"Other\"\napps = [\"@other\"]\n",
        )
        .unwrap();
        let mut levels = GroupLevels::default();
        let down = Action::Down(Target::Group(0));
        let plan = group_plan(&c, &levels, 0, down, &bot_at(0.65, false), None).unwrap();
        levels.remember(&c.groups[0], 0, plan.level, plan.mute);
        assert_eq!(levels.get(0), Some((0.6, false)));
        // Discord's slider moved the bot to 30% and muted it.
        let bot = Member {
            id: "2".into(),
            username: "rythm".into(),
            shown: "Rythm".into(),
            level: 0.3,
            muted: true,
            volume: 3.4,
        };
        assert!(adopt_discord_levels(
            &c,
            &mut levels,
            std::slice::from_ref(&bot)
        ));
        assert_eq!(levels.get(0), Some((0.3, true)));
        assert_eq!(levels.get(1), None, "other groups keep theirs");
        let up = Action::Up(Target::Group(0));
        let next = group_plan(&c, &levels, 0, up, &bot_at(0.30, true), None).unwrap();
        assert_eq!(
            (next.level, next.mute),
            (0.35, false),
            "steps from Discord's 30%"
        );
        // Someone in no group changes nothing.
        let stranger = Member {
            username: "sam".into(),
            ..bot
        };
        assert!(!adopt_discord_levels(&c, &mut levels, &[stranger]));
    }

    #[test]
    fn a_discord_group_without_discord_just_isnt_playing() {
        let c = Config::parse(
            "[[group]]\nname = \"Everything\"\napps = [\"@other\"]\n[[group]]\nname = \"Bot\"\napps = [\"discord:rythm\"]\n",
        )
        .unwrap();
        let playing = vec![Playing {
            info: SessionInfo {
                pid: 1,
                exe: "chrome".into(),
                system: false,
            },
            level: 0.5,
            muted: false,
        }];
        let levels = GroupLevels::default();
        let down = |g| Action::Down(Target::Group(g));
        // No Discord: the bot's group is quiet, and the other group still works.
        assert_eq!(
            group_plan(&c, &levels, 1, down(1), &playing, None),
            Err("Bot".into())
        );
        let everything = group_plan(&c, &levels, 0, down(0), &playing, None);
        assert_eq!(everything.map(|p| p.hits), Ok(vec![0]));
        let view = mixer_view(
            &c,
            &levels,
            &playing,
            None,
            String::new(),
            MirrorView {
                device: None,
                on: false,
                level: 1.0,
                muted: false,
            },
            "System",
        );
        assert_eq!(view.groups.len(), 2);
    }

    #[test]
    fn a_plan_for_a_group_that_is_gone_or_silent() {
        let c = Config::parse(DEFAULT_CONFIG).unwrap();
        let levels = GroupLevels::default();
        let up = Action::Up(Target::Group(0));
        assert_eq!(
            group_plan(&c, &levels, 9, up, &[], None),
            Err(String::new())
        );
        assert_eq!(
            group_plan(&c, &levels, 1, up, &[], None),
            Err("Discord".into())
        );
        let playing = vec![p("discord", 0.5)];
        let plan =
            group_plan(&c, &levels, 1, Action::Up(Target::Group(1)), &playing, None).unwrap();
        assert_eq!((plan.hits, plan.level, plan.mute), (vec![0], 0.55, false));
        assert_eq!(level_text(0.55, false), "55%");
        assert_eq!(level_text(0.55, true), "Muted");
    }
    use crate::core::config::{Target, DEFAULT_CONFIG};
    use crate::core::view::Theme;

    fn p(exe: &str, level: f32) -> Playing {
        Playing {
            info: SessionInfo {
                pid: 1,
                exe: exe.into(),
                system: false,
            },
            level,
            muted: false,
        }
    }

    #[test]
    fn mixer_lists_apps_and_keys() {
        let c = Config::parse(DEFAULT_CONFIG).unwrap();
        let playing = vec![
            p("chrome", 0.3),
            p("discord", 0.6),
            p("spotify", 0.3),
            Playing {
                info: SessionInfo {
                    pid: 0,
                    exe: String::new(),
                    system: true,
                },
                level: 1.0,
                muted: false,
            },
        ];
        let mirror = MirrorView {
            device: None,
            on: false,
            level: 1.0,
            muted: false,
        };
        let v = mixer_view(
            &c,
            &GroupLevels::default(),
            &playing,
            None,
            "Headphones".into(),
            mirror,
            "System sounds",
        );
        assert_eq!(v.groups[0].detail, "Chrome, Spotify +1  ·  F7 F8");
        assert_eq!(v.groups[0].level, 0.3);
        assert_eq!(v.groups[1].detail, "Discord  ·  Shift+F7 Shift+F8");
    }

    #[test]
    fn remembered_level_wins() {
        let c = Config::parse(DEFAULT_CONFIG).unwrap();
        let mut levels = GroupLevels::default();
        levels.remember(&c.groups[0], 0, 0.8, true);
        let playing = vec![p("chrome", 0.3)];
        let hits = group_hits(&c, 0, &playing, None);
        assert_eq!(
            group_level(&c, &levels, 0, &playing, &hits),
            Some((0.8, true))
        );
    }

    #[test]
    fn hotkey_actions_step_set_and_mute() {
        let t = Target::Group(0);
        assert_eq!(
            apply_action(Action::Up(t), (0.47, true), 5),
            (0.5, false),
            "up unmutes"
        );
        assert_eq!(apply_action(Action::Down(t), (0.5, true), 5), (0.45, true));
        assert_eq!(
            apply_action(Action::ToggleMute(t), (0.5, false), 5),
            (0.5, true)
        );
        assert_eq!(
            apply_action(Action::Set(t, 20), (0.5, false), 5),
            (0.2, false)
        );
    }

    #[test]
    fn group_editor_uses_window_state() {
        let c = Config::parse(DEFAULT_CONFIG).unwrap();
        let mut ctl = Controller::new(Theme::DARK);
        ctl.text = Some(crate::core::controller::TextField::group_name(0, "Chat"));
        ctl.drag = Some((Slot::Start, 0.4));
        let g = group_view(&c, 1, &ctl).unwrap();
        assert_eq!(
            (g.name.as_str(), g.editing_name, g.start),
            ("Chat", true, Some(0.4))
        );
        assert_eq!(g.keys[0].as_deref(), Some("Shift+F8"));
        assert!(group_view(&c, 9, &ctl).is_none());
        assert!(groups_view(&c)[1].keys.contains("Shift+F8"));
    }
}
