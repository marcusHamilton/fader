//! Saving changes to the settings, and reloading them.

use super::*;

impl App {
    pub(super) fn sync_startup(&self) {
        if self.settings.config.start_at_login != util::startup_enabled() {
            util::set_startup(self.settings.config.start_at_login);
        }
    }

    pub(super) fn reload(&mut self) {
        let before = self.settings.config.groups.clone();
        let mirror_changed = match self.settings.reload() {
            Ok(changed) => changed,
            Err(e) => {
                log(format!("Settings problem, keeping the old ones: {e}"));
                notify("Settings not reloaded", &first_lines(&e));
                return;
            }
        };
        self.release_keys();
        self.levels
            .follow(&before, &self.settings.config.groups, None);
        self.routed.clear();
        self.grab_keys();
        if mirror_changed {
            self.mirror_level.percent = self.settings.config.mirror.volume;
            self.stop_dual();
            if self.settings.config.mirror.enabled {
                self.start_dual(false);
            }
        }
        self.sync_startup();
        self.poll_discord(true);
        self.poll();
        self.refresh_window();
        log("Settings reloaded");
    }

    /// Saves a change made in the window (core::settings guards the file)
    /// and puts it to use. Returns false if it was refused; the window then
    /// says why.
    pub(super) fn edit(&mut self, e: Edit) -> bool {
        let before = self.settings.config.groups.clone();
        let renamed = match e {
            Edit::Rename(g, _) => Some(g),
            _ => None,
        };
        let added = matches!(e, Edit::AddGroup);
        // The Discord link follows its switch at once, so off and on again
        // quickly still tries again.
        let discord = e.discord_retry();
        let saved = match self.settings.save_edit(e) {
            Ok(s) => s,
            Err(msg) => {
                self.error(msg);
                return false;
            }
        };
        self.levels
            .follow(&before, &self.settings.config.groups, renamed);
        let recording = self.win.as_ref().is_some_and(|w| w.ctl.recording.is_some());
        self.release_keys();
        if !recording {
            self.grab_keys();
        }
        if let Some(w) = &mut self.win {
            w.ctl.error = saved.notice;
            if let (true, Some(c)) = (added, saved.shown) {
                w.ctl.page = Page::Group(c);
            }
        }
        self.sync_startup();
        log("Settings saved from the window");
        if let Some(again) = discord {
            self.poll_discord(again);
        }
        true
    }

    pub(super) fn error(&mut self, msg: String) {
        match &mut self.win {
            Some(w) => w.ctl.error = Some(msg),
            None => log(msg),
        }
    }
}
