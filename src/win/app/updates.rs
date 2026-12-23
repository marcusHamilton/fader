//! Checking for and installing updates. When to check and what to do with
//! each result is decided by `core::update::Updater`; this file runs the
//! network and file work on a thread and restarts Fader afterwards.

use super::*;

impl App {
    pub(super) fn update_source(&self) -> Option<update::Source> {
        update_source_for(&self.settings)
    }

    /// Runs `job` on its own thread and hands the result back to the UI
    /// thread, which picks it up when it's free (see `with_app_or_later`).
    fn update_thread(&self, job: impl FnOnce() -> UpdateDone + Send + 'static) {
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let done = job();
            if let Ok(mut v) = UPDATE_DONE.lock() {
                v.push(done);
            }
            // SAFETY: posting to our own window; if it's gone, the call just fails.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    WM_UPDATE_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    /// Starts what the updater asked for.
    pub(super) fn update_next(&mut self, next: update::Next) {
        match next {
            update::Next::Nothing => return,
            update::Next::Check(src) => self.update_thread(move || {
                UpdateDone::Checked(update::check(
                    &win_update::fetch,
                    &src,
                    update::VERSION,
                    update::current_build(),
                ))
            }),
            update::Next::Install(src, m) => {
                log(format!("Installing update {}", m.label()));
                self.update_thread(move || {
                    UpdateDone::Installed(
                        update::download(&win_update::fetch, &src, &m)
                            .and_then(|bytes| win_update::install(&bytes)),
                    )
                });
            }
        }
        self.refresh_settings_page();
    }

    pub(super) fn on_update(&mut self, d: UpdateDone) {
        match d {
            UpdateDone::Checked(r) => {
                match &r {
                    Ok(Some(m)) => log(format!("Update available: {}", m.label())),
                    Err(e) => log(format!("Update check: {e}")),
                    Ok(None) => {}
                }
                let auto = self.settings.config.updates.auto;
                let next = self.updater.checked(r, auto, self.update_source());
                self.update_next(next);
                // The check's result shows even when there's nothing to do next.
                self.refresh_settings_page();
            }
            UpdateDone::Installed(r) => {
                if let Err(e) = &r {
                    log(format!("Update: {e}"));
                }
                if let Some(exe) = self.updater.installed(r) {
                    log("Update installed; restarting");
                    let mut restart = std::process::Command::new(&exe);
                    restart.arg("--updated");
                    if self.mirror.is_some() {
                        restart.arg(DUAL_OUTPUT_ON);
                    }
                    match restart.spawn() {
                        Ok(_) => quit(),
                        Err(e) => {
                            self.updater.status = update::Status::Failed(format!(
                                "The update is installed; restart Fader to use it ({e})."
                            ))
                        }
                    }
                }
                self.refresh_settings_page();
            }
        }
    }

    fn refresh_settings_page(&mut self) {
        if self
            .flyout
            .as_ref()
            .is_some_and(|f| f.ctl.page == Page::Settings)
        {
            self.refresh_flyout();
        }
    }
}

/// Where updates come from, for these settings: the repository and the
/// token, read from disk each time so a newly added token counts.
pub(super) fn update_source_for(settings: &SettingsFile) -> Option<update::Source> {
    update::source(
        &settings.config.updates.repo,
        update::read_token(&data_dir()),
    )
}
