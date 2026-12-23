//! The 1.5 s poll: new apps join their groups, dual output and routes are kept
//! right, Discord is caught up with, and the tray tip stays current.

use super::*;

impl App {
    /// Runs every 1.5 s: starting levels for newly opened apps, device
    /// routes, update checks, and keeping the tray tip current.
    pub(super) fn poll(&mut self) {
        let (updater, settings) = (&mut self.updater, &self.settings);
        let next = updater.poll(|| update_source_for(settings));
        self.update_next(next);
        let sessions = audio::read_sessions(&self.en, &mut self.names);
        let list = sessions.list;
        self.set_start_levels(&list);
        if sessions.complete {
            let present: HashSet<&str> = list.iter().map(|s| s.key.as_str()).collect();
            self.seen.retain(|k| present.contains(k.as_str()));
        }
        // Remember the game while it's in front, for the window and tray.
        self.front_exe(&list);
        self.check_mirror();
        self.route_apps(&list);
        self.check_app_outputs(&list);
        self.follow_headphones();
        self.check_defaults();
        self.poll_discord(false);
        if self.levels.due(std::time::Instant::now()) {
            self.save_levels();
        }
    }

    /// Keeps the Discord link as the settings ask, shows what it has to
    /// say, and redraws the mixer when someone joins, leaves or changes.
    pub(super) fn poll_discord(&mut self, again: bool) {
        let config = &self.settings.config.discord;
        self.discord
            .sync(config, &self.settings.path, win_update::fetch, again);
        let news = self
            .discord
            .catch_up(&self.settings.config, &mut self.levels);
        for line in news.log {
            log(line);
        }
        for line in news.popups {
            self.tray.notify("Discord", &line, false);
        }
        let members = self.discord.members();
        if members != self.shown_members || news.levels_changed {
            self.shown_members = members;
            self.refresh_flyout();
        }
    }

    /// Apps that just started join their group at its current level.
    pub(super) fn set_start_levels(&mut self, list: &[LiveSession]) {
        if std::mem::take(&mut self.keep_playing_levels) {
            self.seen.extend(list.iter().map(|s| s.key.clone()));
            return;
        }
        let groups = &self.settings.config.groups;
        let matcher = Matcher::new(groups);
        for session in list {
            // Checked before copying the key: most polls see no new app.
            if self.seen.contains(&session.key) {
                continue;
            }
            self.seen.insert(session.key.clone());
            let Some(start) = self.levels.start_for(groups, &matcher, &session.info) else {
                continue;
            };
            session.set_level(start.level);
            session.set_mute(start.muted);
            log(start.describe(&session.info.exe));
        }
    }

    /// Turns dual output off if it can't run, and moves it along when it
    /// copies "the default device" and that changes.
    pub(super) fn check_mirror(&mut self) {
        let Some(mirror) = &self.mirror else {
            if self.mirror_waiting && self.mirror_ends().is_ok() {
                log("Both dual output devices are here now");
                self.start_mirror(false);
                self.update_tip();
                self.refresh_flyout();
            }
            return;
        };
        if mirror.shared.failed() || !mirror.running() {
            let why = mirror
                .shared
                .status
                .lock()
                .map(|s| s.clone())
                .unwrap_or_default();
            self.stop_mirror();
            self.tray.notify("Dual output stopped", &why, true);
            self.refresh_flyout();
            return;
        }
        let moved = self.settings.config.mirror.follows_main()
            && audio::default_output_id(&self.en).is_some_and(|d| d != mirror.from_id);
        if moved {
            log("The default output changed; dual output follows it");
            self.stop_mirror();
            self.start_mirror(false);
        }
    }

    /// The app in front, or the last one that was (when Fader's own window
    /// or the taskbar is in front).
    pub(super) fn front_exe(&mut self, list: &[LiveSession]) -> Option<String> {
        match foreground_exe(&mut self.names, list) {
            Some(f) if !crate::core::mixer::is_shell_app(&f) => {
                self.front = Some(f.clone());
                Some(f)
            }
            _ => self.front.clone(),
        }
    }

    pub(super) fn update_tip(&mut self) {
        let tip = match &self.mirror {
            Some(m) => {
                let status = m
                    .shared
                    .status
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                format!("Fader\nDual output {}: {}", status, short(&m.to_name))
            }
            None => "Fader".to_string(),
        };
        if tip != self.tip {
            self.tray.set_tip(&tip);
            self.tip = tip;
        }
    }
}
