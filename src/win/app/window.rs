//! The window: opening it, building its screens and doing what it asks.
use super::*;

impl App {
    pub(super) fn open_flyout(&mut self) {
        if self.flyout.is_none() {
            self.flyout = Flyout::new();
            if self.flyout.is_none() {
                log("Couldn't create the mixer window");
                return;
            }
        }
        if let Some(f) = &mut self.flyout {
            f.ctl.page = Page::Mixer;
        }
        self.settings_notice = None;
        let screen = self.build_screen();
        if let Some(f) = &mut self.flyout {
            f.show(screen);
        }
        unsafe {
            SetTimer(Some(self.hwnd), FLYOUT_TIMER, 500, None);
        }
    }

    /// Keeps the open window in step with what's playing.
    pub(super) fn flyout_tick(&mut self) {
        let visible = self.flyout.as_ref().is_some_and(|f| f.visible());
        if !visible {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), FLYOUT_TIMER);
            }
            return;
        }
        let busy = self
            .flyout
            .as_ref()
            .is_some_and(|f| f.is_dragging() || f.ctl.page != Page::Mixer);
        if !busy {
            self.refresh_flyout();
        }
    }

    pub(super) fn refresh_flyout(&mut self) {
        if !self.flyout.as_ref().is_some_and(|f| f.visible()) {
            return;
        }
        let screen = self.build_screen();
        if let Some(f) = &mut self.flyout {
            f.set_screen(screen);
        }
    }

    /// What's playing, as the shared screens and level maths want it.
    pub(super) fn playing(list: &[LiveSession]) -> Vec<Playing> {
        list.iter()
            .map(|s| {
                let (level, muted) = get_level(s);
                Playing {
                    info: s.info.clone(),
                    level,
                    muted,
                }
            })
            .collect()
    }

    pub(super) fn build_screen(&mut self) -> Screen {
        let page = self
            .flyout
            .as_ref()
            .map(|f| f.ctl.page)
            .unwrap_or(Page::Mixer);
        let config = &self.settings.config;
        match page {
            // Windows uses native menus, so list pages never open here.
            Page::Mixer | Page::Picker(_) => {
                let list = audio::sessions(&self.en, &mut self.names);
                let focused = self.front_exe(&list);
                let devs = self.devices();
                let default = audio::default_output_id(&self.en);
                let config = &self.settings.config;
                let output = devs
                    .iter()
                    .find(|d| Some(&d.id) == default.as_ref())
                    .map(|d| short(&d.name))
                    .unwrap_or_else(|| "No output".into());
                let device = match &self.mirror {
                    Some(m) => Some(short(&m.to_name)),
                    None if !config.mirror.to.is_empty() => Some(
                        pick_device(&devs, &config.mirror.to, default.as_deref())
                            .map(|d| short(&d.name))
                            .unwrap_or_else(|| config.mirror.to.clone()),
                    ),
                    None => None,
                };
                let mirror = MirrorView {
                    device,
                    on: self.mirror.is_some(),
                    level: self.mirror_level as f32 / 100.0,
                    muted: self.mirror_muted,
                };
                Screen::Mixer(screens::mixer_view(
                    config,
                    &self.levels,
                    &Self::playing(&list),
                    focused.as_deref(),
                    output,
                    mirror,
                    crate::core::edit::SYSTEM_SOUNDS,
                ))
            }
            Page::Groups => Screen::Groups(screens::groups_view(config)),
            Page::Settings => Screen::Settings(screens::settings_view(
                config,
                "Start with Windows",
                self.settings_notice.clone(),
                &self.updater.status,
            )),
            Page::Group(c) => {
                let shown = self
                    .flyout
                    .as_ref()
                    .and_then(|f| screens::group_view(config, c, &f.ctl));
                match shown {
                    Some(g) => Screen::Group(g),
                    // The group is gone (deleted, or the file was reloaded).
                    None => {
                        if let Some(f) = &mut self.flyout {
                            f.ctl.page = Page::Groups;
                        }
                        Screen::Groups(screens::groups_view(&self.settings.config))
                    }
                }
            }
        }
    }

    pub(super) fn on_flyout(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (res, cmds) = self.flyout.as_mut()?.handle(msg, wp, lp);
        let mut refresh = false;
        for cmd in cmds {
            refresh |= self.run_ui(cmd);
        }
        if refresh {
            self.refresh_flyout();
        }
        res
    }

    /// Does what the window asked. Returns whether the window needs a fresh screen.
    pub(super) fn run_ui(&mut self, cmd: UiCmd) -> bool {
        // The window may hold a group index from before a reload or delete.
        let groups = self.settings.config.channels.len();
        let stale = match &cmd {
            UiCmd::SetLevel(Slot::Channel(c), _)
            | UiCmd::EndDrag(Slot::Channel(c), _)
            | UiCmd::ToggleMute(Slot::Channel(c))
            | UiCmd::Wheel(Slot::Channel(c), _)
            | UiCmd::AddAppMenu(c) => *c >= groups,
            _ => false,
        };
        if stale {
            return true;
        }
        match cmd {
            UiCmd::SetLevel(Slot::Channel(c), v) => {
                if self.drag_sessions.as_ref().map(|(dc, _)| *dc) != Some(c) {
                    let list = audio::sessions(&self.en, &mut self.names);
                    let focused = self.front_exe(&list);
                    let m = Matcher::new(&self.settings.config.channels);
                    let hits: Vec<LiveSession> = list
                        .into_iter()
                        .filter(|s| m.channel_matches(c, &s.info, focused.as_deref()))
                        .collect();
                    self.drag_sessions = Some((c, hits));
                }
                let muted = self.levels.get(c).map(|l| l.1).unwrap_or(false);
                if let Some((_, hits)) = &self.drag_sessions {
                    for s in hits {
                        set_level(s, v);
                    }
                }
                if let Some(ch) = self.settings.config.channels.get(c).cloned() {
                    self.levels.remember(&ch, c, v, muted);
                }
                if let Some(f) = &mut self.flyout {
                    f.patch_level(Slot::Channel(c), v);
                }
                false
            }
            UiCmd::SetLevel(Slot::Mirror, v) => {
                self.mirror_level = (v * 100.0).round() as u8;
                self.apply_mirror_gain();
                if let Some(f) = &mut self.flyout {
                    f.patch_level(Slot::Mirror, v);
                }
                false
            }
            UiCmd::SetLevel(Slot::Start, v) => {
                if let Some(f) = &mut self.flyout {
                    f.patch_level(Slot::Start, v);
                }
                false
            }
            UiCmd::EndDrag(Slot::Start, v) => {
                if let Some(Page::Group(c)) = self.flyout.as_ref().map(|f| f.ctl.page) {
                    return self.edit(Edit::SetStartLevel(c, Some((v * 100.0).round() as u8)));
                }
                true
            }
            UiCmd::EndDrag(_, _) => {
                self.drag_sessions = None;
                true
            }
            UiCmd::ToggleMute(Slot::Channel(c)) | UiCmd::Wheel(Slot::Channel(c), _) => {
                let action = match cmd {
                    UiCmd::Wheel(_, true) => Action::Up(Target::Channel(c)),
                    UiCmd::Wheel(_, false) => Action::Down(Target::Channel(c)),
                    _ => Action::ToggleMute(Target::Channel(c)),
                };
                let list = audio::sessions(&self.en, &mut self.names);
                let focused = self.front_exe(&list);
                self.channel_action(c, action, &list, focused.as_deref());
                true
            }
            UiCmd::ToggleMute(_) | UiCmd::Wheel(_, _) => {
                let action = match cmd {
                    UiCmd::Wheel(_, true) => Action::Up(Target::Mirror),
                    UiCmd::Wheel(_, false) => Action::Down(Target::Mirror),
                    _ => Action::ToggleMute(Target::Mirror),
                };
                self.mirror_level_action(action);
                true
            }
            UiCmd::ToggleMirror => {
                if self.mirror.is_some() {
                    self.stop_mirror();
                } else {
                    self.start_mirror(true);
                }
                self.update_tip();
                true
            }
            UiCmd::OutputMenu => {
                let devs = self.devices();
                let default = audio::default_output_id(&self.en);
                let items: Vec<MenuItem> = devs
                    .iter()
                    .enumerate()
                    .map(|(i, d)| MenuItem::Item {
                        id: CMD_DEVICE + i as u32,
                        text: d.name.clone(),
                        checked: Some(&d.id) == default.as_ref(),
                        enabled: true,
                    })
                    .collect();
                let owner = self.flyout.as_ref().map(|f| f.hwnd).unwrap_or(self.hwnd);
                let id = ui::show_menu(owner, &items);
                if id >= CMD_DEVICE {
                    if let Some(d) = devs.get((id - CMD_DEVICE) as usize).cloned() {
                        self.set_output(&d);
                    }
                }
                true
            }
            UiCmd::OpenSettings => {
                open_with("notepad.exe", &self.settings.path.display().to_string());
                false
            }
            UiCmd::AddAppMenu(c) => {
                if let Some(rule) = self.pick_app(c) {
                    return self.edit(Edit::AddApp(c, rule));
                }
                true
            }
            UiCmd::Edit(e) => self.edit(e),
            UiCmd::Picked(_, _) => true,
            UiCmd::UpdateAction => {
                let next = self.updater.press(self.update_source());
                self.update_next(next);
                true
            }
            UiCmd::Export => {
                let owner = self.flyout.as_ref().map(|f| f.hwnd).unwrap_or(self.hwnd);
                if let Some(path) = ui::file_dialog(
                    owner,
                    "Fader settings (*.toml)\0*.toml\0",
                    "Export Fader settings",
                    Some("fader-settings.toml"),
                ) {
                    self.settings_notice = Some(self.export_to(&path));
                }
                true
            }
            UiCmd::Import => {
                let owner = self.flyout.as_ref().map(|f| f.hwnd).unwrap_or(self.hwnd);
                if let Some(path) = ui::file_dialog(
                    owner,
                    "Fader settings (*.toml)\0*.toml\0",
                    "Import Fader settings",
                    None,
                ) {
                    self.settings_notice = Some(self.import_from(&path));
                }
                true
            }
            UiCmd::Recording(on) => {
                // While a new key is being pressed, hotkeys mustn't fire.
                self.unregister_hotkeys();
                if !on {
                    self.register_hotkeys();
                }
                true
            }
            UiCmd::Refresh => true,
        }
    }

    /// Writes the settings file as it is (comments and all) to `path`.
    pub(super) fn export_to(&self, path: &str) -> Notice {
        match self.settings.export(std::path::Path::new(path)) {
            Ok(()) => Notice {
                text: "Exported. Import it on any PC running Fader.".into(),
                error: false,
            },
            Err(text) => Notice { text, error: true },
        }
    }

    /// Uses an exported file. Where updates come from and Start with Windows
    /// stay as they are (see core::settings).
    pub(super) fn import_from(&mut self, path: &str) -> Notice {
        match self.settings.import_file(std::path::Path::new(path)) {
            Ok(text) => {
                log(format!("Imported settings from {path}"));
                self.reload();
                Notice { text, error: false }
            }
            Err(text) => Notice { text, error: true },
        }
    }
}
