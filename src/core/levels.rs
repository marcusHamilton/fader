//! The level each group was last set to, by a hotkey, its slider or Discord,
//! so that an app opened later joins its group at that level instead of its
//! own. The levels are kept in a small file of their own beside the
//! settings, so they last through a restart without touching `fader.toml`.
//!
//! Which level an app starts at: the group's last level when it has one,
//! else the group's start level from the settings. Changing a group's start
//! level drops its last level, so the new start level is used at once.
//! `@focused` groups aren't remembered: each game keeps its own level.

use crate::core::config::{AppRule, Group};
use crate::core::mixer::{fraction, Matcher, SessionInfo, StartLevel};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long the levels stay put before they're written down, so holding a
/// key or dragging a slider writes the file once, not on every step.
pub const SAVE_AFTER: Duration = Duration::from_secs(1);

/// What the levels file is called, beside the settings file.
pub const FILE_NAME: &str = "levels.toml";

#[derive(Debug, Default)]
pub struct GroupLevels {
    /// By group name in ASCII lowercase, as group names are told apart.
    levels: HashMap<String, (f32, bool)>,
    /// When the levels last changed, while that change isn't written yet.
    unsaved_since: Option<Instant>,
}

fn key(group: &Group) -> String {
    group.name.to_ascii_lowercase()
}

fn remembered(group: &Group) -> bool {
    !group.apps.contains(&AppRule::Focused)
}

impl GroupLevels {
    pub fn remember(&mut self, group: &Group, level: f32, muted: bool) {
        if !remembered(group) || !level.is_finite() {
            return;
        }
        let new = (level.clamp(0.0, 1.0), muted);
        if self.levels.insert(key(group), new) != Some(new) {
            self.unsaved_since = Some(Instant::now());
        }
    }

    /// The group's last level and mute, if it has one.
    pub fn get(&self, group: &Group) -> Option<(f32, bool)> {
        self.levels
            .get(&key(group))
            .copied()
            .filter(|_| remembered(group))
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
        let group = &groups[matcher.named_group(app)?];
        let (level, muted) = self.start_level(group)?;
        Some(StartLevel {
            group: &group.name,
            level,
            muted,
        })
    }

    /// What a newly opened app in this group should start at, if anything:
    /// its last level, else the group's start level.
    pub fn start_level(&self, group: &Group) -> Option<(f32, bool)> {
        self.get(group)
            .or(group.volume.map(|v| (fraction(v), false)))
    }

    /// Keeps the levels right after the groups change, whether in the
    /// window, by reloading the file or by an import. Groups are matched by
    /// name, and `renamed` is the group just renamed in the window, which
    /// keeps its level. A deleted group's level goes, and so does the level
    /// of a group whose start level changed.
    pub fn follow(&mut self, before: &[Group], after: &[Group], renamed: Option<usize>) {
        let mut next = HashMap::new();
        for (i, g) in after.iter().enumerate() {
            let was = match renamed {
                Some(r) if r == i => before.get(i),
                _ => before.iter().find(|b| b.name.eq_ignore_ascii_case(&g.name)),
            };
            let Some(was) = was else { continue };
            if was.volume != g.volume || !remembered(g) {
                continue;
            }
            if let Some(&level) = self.levels.get(&key(was)) {
                next.insert(key(g), level);
            }
        }
        if next != self.levels {
            self.levels = next;
            self.unsaved_since = Some(Instant::now());
        }
    }

    /// Reads the levels file. Levels for groups that aren't in the settings
    /// are left out. A file that can't be read gives no levels and says why;
    /// it's written over with good levels at the next change.
    pub fn read(text: &str, groups: &[Group]) -> Result<GroupLevels, String> {
        #[derive(Deserialize)]
        struct File {
            #[serde(default)]
            group: Vec<Saved>,
        }
        #[derive(Deserialize)]
        struct Saved {
            name: String,
            level: f32,
            #[serde(default)]
            muted: bool,
        }
        let file: File = toml::from_str(text).map_err(|e| e.message().to_string())?;
        let mut levels = GroupLevels::default();
        for saved in file.group {
            let group = groups
                .iter()
                .find(|g| g.name.eq_ignore_ascii_case(&saved.name));
            if let Some(g) = group {
                levels.remember(g, saved.level, saved.muted);
            }
        }
        levels.unsaved_since = None;
        Ok(levels)
    }

    /// The levels file, in the settings' group order.
    pub fn to_text(&self, groups: &[Group]) -> String {
        let mut o = String::from(
            "# Written by Fader: the level each group was last set to, so apps\n\
             # that open after a restart join at it. Safe to delete.\n",
        );
        for g in groups {
            if let Some((level, muted)) = self.get(g) {
                o.push_str(&format!(
                    "\n[[group]]\nname = {}\nlevel = {level:.4}\nmuted = {muted}\n",
                    crate::core::edit::toml_string(&g.name)
                ));
            }
        }
        o
    }

    /// Whether a change waits to be written and has stayed put long enough.
    pub fn due(&self, now: Instant) -> bool {
        self.unsaved_since
            .is_some_and(|t| now.saturating_duration_since(t) >= SAVE_AFTER)
    }

    /// Whether any change isn't written yet, for when Fader stops.
    pub fn unsaved(&self) -> bool {
        self.unsaved_since.is_some()
    }

    /// Writes the levels to `path`. A failure is said once, and tried again
    /// at the next change.
    pub fn save(&mut self, path: &Path, groups: &[Group]) -> Result<(), String> {
        self.unsaved_since = None;
        crate::core::settings::write_whole(path, self.to_text(groups))
            .map_err(|e| format!("Couldn't save the group levels: {e}"))
    }

    /// The levels in `path`, and what went wrong reading it, if anything. A
    /// missing file is no problem: there are no levels yet.
    pub fn open(path: &Path, groups: &[Group]) -> (GroupLevels, Option<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => match GroupLevels::read(&text, groups) {
                Ok(levels) => (levels, None),
                Err(e) => (
                    GroupLevels::default(),
                    Some(format!("The saved group levels couldn't be read ({e}), so groups start from their start levels")),
                ),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (GroupLevels::default(), None),
            Err(e) => (
                GroupLevels::default(),
                Some(format!("The saved group levels couldn't be read ({e})")),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Config;

    fn groups(text: &str) -> Vec<Group> {
        Config::parse(text).unwrap().groups
    }

    const TWO: &str = "[[group]]\nname = \"Game\"\napps = [\"game\"]\nvolume = 40\n\n[[group]]\nname = \"Music\"\napps = [\"spotify\"]\n\n[[group]]\nname = \"Front\"\napps = [\"@focused\"]\n";

    #[test]
    fn the_last_level_wins_over_the_start_level() {
        let g = groups(TWO);
        let mut levels = GroupLevels::default();
        assert_eq!(levels.start_level(&g[0]), Some((0.4, false)));
        assert_eq!(levels.start_level(&g[1]), None, "nothing to give yet");
        levels.remember(&g[0], 0.25, true);
        levels.remember(&g[1], 0.6, false);
        assert_eq!(levels.start_level(&g[0]), Some((0.25, true)));
        assert_eq!(levels.start_level(&g[1]), Some((0.6, false)));
        levels.remember(&g[2], 0.9, false);
        assert_eq!(
            levels.get(&g[2]),
            None,
            "a game in front keeps its own level"
        );
        levels.remember(&g[1], f32::NAN, false);
        levels.remember(&g[0], 1.7, false);
        assert_eq!(levels.get(&g[1]), Some((0.6, false)));
        assert_eq!(levels.get(&g[0]), Some((1.0, false)));
    }

    #[test]
    fn an_app_that_starts_joins_its_group_at_its_level() {
        let g = groups(TWO);
        let m = Matcher::new(&g);
        let app = |exe: &str| SessionInfo {
            pid: 1,
            exe: exe.into(),
            system: false,
        };
        let mut levels = GroupLevels::default();
        let start = levels.start_for(&g, &m, &app("game")).unwrap();
        assert_eq!(
            start.describe("game.exe"),
            "game.exe started; joined Game at 40%"
        );
        levels.remember(&g[0], 0.25, true);
        let start = levels.start_for(&g, &m, &app("game")).unwrap();
        assert_eq!(
            start.describe("game.exe"),
            "game.exe started; joined Game at 25% (muted)"
        );
        assert!(levels.start_for(&g, &m, &app("other")).is_none());
    }

    #[test]
    fn levels_come_back_from_their_file() {
        let g = groups(TWO);
        let mut levels = GroupLevels::default();
        levels.remember(&g[0], 0.35, true);
        levels.remember(&g[1], 0.05, false);
        let text = levels.to_text(&g);
        assert!(
            text.contains("name = \"Game\"\nlevel = 0.3500\nmuted = true\n"),
            "{text}"
        );
        let back = GroupLevels::read(&text, &g).unwrap();
        assert_eq!(back.get(&g[0]), Some((0.35, true)));
        assert_eq!(back.get(&g[1]), Some((0.05, false)));
        assert!(!back.unsaved(), "reading isn't a change");
        // Names that aren't groups any more, odd cases, and odd values.
        let hand = "[[group]]\nname = \"game\"\nlevel = 2.0\n\n[[group]]\nname = \"Gone\"\nlevel = 0.5\n\n[[group]]\nname = \"Front\"\nlevel = 0.5\n";
        let read = GroupLevels::read(hand, &g).unwrap();
        assert_eq!(read.get(&g[0]), Some((1.0, false)));
        assert_eq!(read.get(&g[1]), None);
        assert_eq!(read.get(&g[2]), None);
        assert_eq!(read.to_text(&g).matches("[[group]]").count(), 1);
    }

    #[test]
    fn names_with_quotes_survive_the_file() {
        let g = groups("[[group]]\nname = 'Voice \"Chat\" \\ x'\napps = [\"discord\"]\n");
        let mut levels = GroupLevels::default();
        levels.remember(&g[0], 0.5, false);
        let back = GroupLevels::read(&levels.to_text(&g), &g).unwrap();
        assert_eq!(back.get(&g[0]), Some((0.5, false)));
    }

    #[test]
    fn a_damaged_or_missing_file_gives_no_levels() {
        let g = groups(TWO);
        assert!(GroupLevels::read("[[group]\nname=", &g).is_err());
        assert!(GroupLevels::read("[[group]]\nname = \"Game\"\n", &g).is_err());
        assert!(GroupLevels::read("", &g).is_ok_and(|l| l.get(&g[0]).is_none()));
        let dir = std::env::temp_dir().join(format!("fader-levels-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        let _ = std::fs::remove_file(&path);
        let (levels, problem) = GroupLevels::open(&path, &g);
        assert!(problem.is_none() && levels.get(&g[0]).is_none());
        std::fs::write(&path, "not = [toml").unwrap();
        let (levels, problem) = GroupLevels::open(&path, &g);
        assert!(levels.get(&g[0]).is_none());
        assert!(problem.is_some_and(|p| p.contains("couldn't be read")));
        // The next save writes a good file over it.
        let mut levels = levels;
        levels.remember(&g[0], 0.3, false);
        levels.save(&path, &g).unwrap();
        let (back, problem) = GroupLevels::open(&path, &g);
        assert!(problem.is_none());
        assert_eq!(back.get(&g[0]), Some((0.3, false)));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn a_held_key_is_written_once_it_stops() {
        let g = groups(TWO);
        let mut levels = GroupLevels::default();
        let start = Instant::now();
        assert!(!levels.due(start + SAVE_AFTER));
        levels.remember(&g[0], 0.5, false);
        assert!(levels.unsaved());
        assert!(!levels.due(Instant::now()), "still changing");
        assert!(levels.due(Instant::now() + SAVE_AFTER));
        // The same level again isn't a change.
        levels.unsaved_since = None;
        levels.remember(&g[0], 0.5, false);
        assert!(!levels.unsaved());
        levels.remember(&g[0], 0.5, true);
        assert!(levels.unsaved(), "a mute is a change");
    }

    #[test]
    fn levels_follow_renamed_deleted_and_changed_groups() {
        let before = groups(TWO);
        let mut levels = GroupLevels::default();
        levels.remember(&before[0], 0.3, false);
        levels.remember(&before[1], 0.7, true);
        // Renamed in the window: same place, new name.
        let mut after = before.clone();
        after[1].name = "Tunes".into();
        levels.follow(&before, &after, Some(1));
        assert_eq!(levels.get(&after[1]), Some((0.7, true)));
        assert_eq!(levels.get(&after[0]), Some((0.3, false)));
        // Only the case changed.
        let mut cased = after.clone();
        cased[1].name = "TUNES".into();
        levels.follow(&after, &cased, None);
        assert_eq!(levels.get(&cased[1]), Some((0.7, true)));
        // Deleted: the others keep theirs, though they moved up.
        let deleted = vec![cased[1].clone(), cased[2].clone()];
        levels.follow(&cased, &deleted, None);
        assert_eq!(levels.get(&deleted[0]), Some((0.7, true)));
        assert_eq!(levels.to_text(&deleted).matches("[[group]]").count(), 1);
        // A new start level is used at once.
        let mut started = deleted.clone();
        started[0].volume = Some(20);
        levels.follow(&deleted, &started, None);
        assert_eq!(levels.start_level(&started[0]), Some((0.2, false)));
        // A group that becomes the game in front loses its level.
        let mut both = before.clone();
        levels.remember(&both[1], 0.4, false);
        both[1].apps = vec![AppRule::Focused];
        levels.follow(&before, &both, None);
        assert_eq!(levels.get(&before[1]), None);
    }

    #[test]
    fn an_import_keeps_levels_of_groups_it_still_has() {
        let before = groups(TWO);
        let mut levels = GroupLevels::default();
        levels.remember(&before[0], 0.3, false);
        levels.remember(&before[1], 0.7, false);
        // A different set of groups: Music is still there, Game isn't, and a
        // new group sits where Game was.
        let imported = groups("[[group]]\nname = \"Chat\"\napps = [\"discord\"]\n\n[[group]]\nname = \"music\"\napps = [\"spotify\"]\n\n[[group]]\nname = \"Front\"\napps = [\"@focused\"]\n");
        levels.follow(&before, &imported, None);
        assert_eq!(
            levels.get(&imported[0]),
            None,
            "Chat is new, not Game renamed"
        );
        assert_eq!(levels.get(&imported[1]), Some((0.7, false)));
        // Nothing changed: nothing to write.
        levels.unsaved_since = None;
        levels.follow(&imported, &imported, None);
        assert!(!levels.unsaved());
    }
}
