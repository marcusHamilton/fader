//! Checking for and installing updates. When to check and what to do with
//! each result is decided by `core::update::Updater`; this file runs the
//! network and file work on a thread and restarts Fader afterwards.

use super::*;

impl App {
    pub(super) fn update_source(&self) -> Option<update::Source> {
        update_source_for(&self.settings)
    }

    /// Starts what the updater asked for.
    pub(super) fn update_next(&mut self, next: update::Next) {
        let send = self.send.clone();
        match next {
            update::Next::Nothing => return,
            update::Next::Check(src) => {
                std::thread::spawn(move || {
                    let r = update::check(
                        &linux_update::fetch,
                        &src,
                        update::VERSION,
                        update::current_build(),
                    );
                    send(Msg::Checked(r));
                });
            }
            update::Next::Install(src, m) => {
                log(format!("Installing update {}", m.label()));
                std::thread::spawn(move || {
                    let r = update::download(&linux_update::fetch, &src, &m)
                        .and_then(|bytes| linux_update::install(&bytes));
                    send(Msg::Installed(r));
                });
            }
        }
        self.refresh_settings_page();
    }

    pub(super) fn on_update(&mut self, m: Msg) {
        match m {
            Msg::Checked(r) => {
                if let Ok(Some(m)) = &r {
                    log(format!("Update available: {}", m.label()));
                }
                if let Err(e) = &r {
                    log(format!("Update check: {e}"));
                }
                let auto = self.settings.config.updates.auto;
                let next = self.updater.checked(r, auto, self.update_source());
                self.update_next(next);
                // The check's result shows even when there's nothing to do next.
                self.refresh_settings_page();
            }
            Msg::Installed(r) => {
                if let Err(e) = &r {
                    log(format!("Update: {e}"));
                }
                if let Some(exe) = self.updater.installed(r) {
                    log("Update installed; restarting");
                    linux_update::restart(&exe, self.win.is_some());
                    self.quit = true;
                }
                self.refresh_settings_page();
            }
            _ => {}
        }
    }

    pub(super) fn refresh_settings_page(&mut self) {
        if self
            .win
            .as_ref()
            .is_some_and(|w| w.ctl.page == Page::Settings)
        {
            self.refresh_window();
        }
    }
}

/// Where updates come from, for these settings: the repository and the
/// token, read from disk each time so a newly added token counts.
pub(super) fn update_source_for(settings: &SettingsFile) -> Option<update::Source> {
    update::source(
        &settings.config.updates.repo,
        update::read_token(&util::config_dir()),
    )
}
