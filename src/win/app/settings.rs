//! Saving changes to the settings, and reloading them.

use super::*;

impl App {
    /// Keeps Windows' startup list in step with `start_at_login`,
    /// pointing at wherever this exe is now.
    pub(super) fn sync_startup(&self) {
        if self.settings.config.start_at_login {
            set_startup(true);
        } else if startup_enabled() {
            set_startup(false);
        }
    }

    pub(super) fn reload(&mut self) {
        let before = self.settings.config.groups.clone();
        let mirror_changed = match self.settings.reload() {
            Ok(changed) => changed,
            Err(e) => {
                log(format!("Settings problem, keeping the old ones: {e}"));
                self.tray
                    .notify("Settings not reloaded", &first_lines(&e), true);
                return;
            }
        };
        self.routing_failed = false;
        self.unregister_hotkeys();
        self.levels
            .follow(&before, &self.settings.config.groups, None);
        self.register_hotkeys();
        if mirror_changed {
            self.mirror_level.percent = self.settings.config.mirror.volume;
            self.stop_mirror();
            if self.settings.config.mirror.enabled {
                self.start_mirror_when_ready();
            }
        }
        self.unroute_removed();
        self.sync_startup();
        self.poll_discord(true);
        self.poll();
        self.update_tip();
        // The window may show groups that are gone now.
        self.refresh_flyout();
        self.message("Settings", "Reloaded");
        log("Settings reloaded");
    }

    /// Saves a change made in the window (core::settings guards the file)
    /// and puts it to use. Returns false if it was refused; the window or a
    /// notification then says why.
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
                match &mut self.flyout {
                    Some(f) => f.ctl.error = Some(msg),
                    None => self.tray.notify("Settings not saved", &msg, true),
                }
                return false;
            }
        };
        self.unregister_hotkeys();
        self.levels
            .follow(&before, &self.settings.config.groups, renamed);
        if let Some(f) = &mut self.flyout {
            f.ctl.error = saved.notice;
            if let (true, Some(c)) = (added, saved.shown) {
                f.ctl.page = Page::Group(c);
            }
        }
        let recording = self
            .flyout
            .as_ref()
            .is_some_and(|f| f.ctl.recording.is_some());
        if !recording {
            self.register_hotkeys();
        }
        self.sync_startup();
        if let Some(again) = discord {
            self.poll_discord(again);
        }
        log("Settings saved from the window");
        true
    }
}
