//! Discord people as members of groups: a change made in Discord becomes
//! their group's level, and someone who joins takes it, as apps do.

use super::{Discord, Member};
use crate::core::config::Config;
use crate::core::controller::percent;
use crate::core::levels::GroupLevels;
use crate::core::mixer::Matcher;

/// What catching up with Discord came to, for the platform to show.
#[derive(Debug, Default)]
pub struct CatchUp {
    /// Lines for Fader's log.
    pub log: Vec<String>,
    /// Lines to show once, as a popup.
    pub popups: Vec<String>,
    /// Whether a group's level changed, so the mixer needs drawing again.
    pub levels_changed: bool,
}

impl Discord {
    /// Takes in what Discord has said since the last call: people who
    /// joined get their group's level, and changes made in Discord become
    /// their group's level.
    pub fn catch_up(&self, config: &Config, levels: &mut GroupLevels) -> CatchUp {
        let (popups, mut log) = self.take_news();
        for (m, level, muted) in discord_start_levels(config, levels, self.take_joined()) {
            log.push(format!(
                "Discord: {} joined; set to their group's {}%",
                m.shown,
                percent(level)
            ));
            self.set(&m, level, muted);
        }
        let changed = self.take_changed();
        let levels_changed = adopt_discord_levels(config, levels, &changed);
        log.extend(changed.iter().map(|m| {
            format!(
                "Discord: {} is at {}%{} in Discord",
                m.shown,
                percent(m.level),
                if m.muted { ", muted" } else { "" }
            )
        }));
        CatchUp {
            log,
            popups,
            levels_changed,
        }
    }
}

/// People whose volume or mute was changed in Discord itself become their
/// group's level, so its slider shows it and the next hotkey step starts
/// from it. Returns whether any group's level changed.
fn adopt_discord_levels(config: &Config, levels: &mut GroupLevels, changed: &[Member]) -> bool {
    let m = Matcher::new(&config.groups);
    let mut any = false;
    for member in changed {
        // The group that names them, as for an app's starting level.
        if let Some(g) = m.named_group(&member.playing().info) {
            levels.remember(&config.groups[g], member.level, member.muted);
            any = true;
        }
    }
    any
}

/// People who just joined Discord voice take their group's level, as an app
/// that starts does: the level last set with a hotkey, or the group's
/// starting volume. Returns who to set, and to what; someone already there
/// is left alone.
fn discord_start_levels(
    config: &Config,
    levels: &GroupLevels,
    joined: Vec<Member>,
) -> Vec<(Member, f32, bool)> {
    let m = Matcher::new(&config.groups);
    joined
        .into_iter()
        .filter_map(|member| {
            let g = m.named_group(&member.playing().info)?;
            let (level, muted) = levels.start_level(&config.groups[g])?;
            let same = (level - member.level).abs() < 0.005 && muted == member.muted;
            (!same).then_some((member, level, muted))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::{Action, Target};
    use crate::core::mixer::SessionInfo;
    use crate::core::screens::{group_plan, Playing};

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
        levels.remember(&c.groups[0], 0.3, false);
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

    /// A change made in Discord used to be ignored after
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
        levels.remember(&c.groups[0], plan.level, plan.mute);
        assert_eq!(levels.get(&c.groups[0]), Some((0.6, false)));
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
        assert_eq!(levels.get(&c.groups[0]), Some((0.3, true)));
        assert_eq!(levels.get(&c.groups[1]), None, "other groups keep theirs");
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
}
