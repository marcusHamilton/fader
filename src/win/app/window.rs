//! The window: opening it, building its screens and doing what it asks.
use super::*;
use crate::core::controller::percent;

/// The file box's list of file types: name, then pattern.
const SETTINGS_FILTER: &str = "Fader settings (*.toml)\0*.toml\0";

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
        self.start_timer(FLYOUT_TIMER, FLYOUT_MS);
    }

    /// Keeps the open window in step with what's playing.
    pub(super) fn flyout_tick(&mut self) {
        let visible = self.flyout.as_ref().is_some_and(|f| f.visible());
        if !visible {
            self.stop_timer(FLYOUT_TIMER);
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
                let (level, muted) = s.level();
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
        if cmd
            .group()
            .is_some_and(|g| g >= self.settings.config.groups.len())
        {
            return true;
        }
        if let Some(action) = cmd.as_action() {
            self.window_action(action);
            return true;
        }
        match cmd {
            UiCmd::SetLevel(slot, level) => {
                self.drag_level(slot, level);
                false
            }
            UiCmd::EndDrag(Slot::Start, level) => self.save_start_level(level),
            UiCmd::EndDrag(_, _) => {
                self.drag_sessions = None;
                true
            }
            UiCmd::ToggleMirror => {
                self.toggle_mirror();
                true
            }
            UiCmd::OutputMenu => {
                self.output_menu();
                true
            }
            UiCmd::OpenSettings => {
                open_with("notepad.exe", &self.settings.path.display().to_string());
                false
            }
            UiCmd::AddAppMenu(g) => match self.pick_app(g) {
                Some(rule) => self.edit(Edit::AddApp(g, rule)),
                None => true,
            },
            UiCmd::Edit(e) => self.edit(e),
            UiCmd::UpdateAction => {
                let next = self.updater.press(self.update_source());
                self.update_next(next);
                true
            }
            UiCmd::Export => {
                self.export_dialog();
                true
            }
            UiCmd::Import => {
                self.import_dialog();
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
            UiCmd::ToggleMute(_) | UiCmd::Wheel(_, _) | UiCmd::Picked(_, _) | UiCmd::Refresh => {
                true
            }
        }
    }

    /// A mute click or wheel turn, done the way its hotkey would.
    fn window_action(&mut self, action: Action) {
        match action.target() {
            Some(Target::Group(g)) => {
                let list = audio::sessions(&self.en, &mut self.names);
                let focused = self.front_exe(&list);
                self.group_action(g, action, &list, focused.as_deref());
            }
            _ => {
                // The window shows the new level itself, so no popup row.
                let _row = self.mirror_level_action(action);
            }
        }
    }

    /// A slider moving. Levels change as it moves; nothing is saved yet.
    fn drag_level(&mut self, slot: Slot, level: f32) {
        match slot {
            Slot::Group(g) => self.drag_group_level(g, level),
            Slot::Mirror => {
                self.mirror_level = percent(level);
                self.apply_mirror_gain();
            }
            Slot::Start => {}
        }
        if let Some(f) = &mut self.flyout {
            f.patch_level(slot, level);
        }
    }

    /// Sets every app in group `g` to `level`. The apps are looked up once
    /// per drag, not on every movement.
    fn drag_group_level(&mut self, g: usize, level: f32) {
        if self.drag_sessions.as_ref().map(|(dg, _)| *dg) != Some(g) {
            let list = audio::sessions(&self.en, &mut self.names);
            let focused = self.front_exe(&list);
            let matcher = Matcher::new(&self.settings.config.groups);
            let hits: Vec<LiveSession> = list
                .into_iter()
                .filter(|s| matcher.group_matches(g, &s.info, focused.as_deref()))
                .collect();
            self.drag_sessions = Some((g, hits));
        }
        if let Some((_, hits)) = &self.drag_sessions {
            for session in hits {
                session.set_level(level);
            }
        }
        let muted = self.levels.get(g).is_some_and(|l| l.1);
        if let Some(group) = self.settings.config.groups.get(g).cloned() {
            self.levels.remember(&group, g, level, muted);
        }
    }

    /// Saves where the start level slider was let go.
    fn save_start_level(&mut self, level: f32) -> bool {
        match self.flyout.as_ref().map(|f| f.ctl.page) {
            Some(Page::Group(g)) => self.edit(Edit::SetStartLevel(g, Some(percent(level)))),
            _ => true,
        }
    }

    fn toggle_mirror(&mut self) {
        if self.mirror.is_some() {
            self.stop_mirror();
        } else {
            self.start_mirror(true);
        }
        self.update_tip();
    }

    /// The list of output devices, as a menu under the output button.
    fn output_menu(&mut self) {
        let devices = self.devices();
        let default = audio::default_output_id(&self.en);
        let items: Vec<MenuItem> = devices
            .iter()
            .enumerate()
            .map(|(i, d)| MenuItem::Item {
                id: CMD_DEVICE + i as u32,
                text: d.name.clone(),
                checked: Some(&d.id) == default.as_ref(),
                enabled: true,
            })
            .collect();
        let chosen = ui::show_menu(self.dialog_owner(), &items);
        let device = chosen
            .checked_sub(CMD_DEVICE)
            .and_then(|i| devices.get(i as usize).cloned());
        if let Some(device) = device {
            self.set_output(&device);
        }
    }

    /// The window a menu or file box belongs to: the mixer if it's open.
    fn dialog_owner(&self) -> HWND {
        self.flyout.as_ref().map_or(self.hwnd, |f| f.hwnd)
    }

    fn export_dialog(&mut self) {
        let chosen = ui::file_dialog(
            self.dialog_owner(),
            SETTINGS_FILTER,
            "Export Fader settings",
            Some("fader-settings.toml"),
        );
        if let Some(path) = chosen {
            self.settings_notice = Some(self.export_to(&path));
        }
    }

    fn import_dialog(&mut self) {
        let chosen = ui::file_dialog(
            self.dialog_owner(),
            SETTINGS_FILTER,
            "Import Fader settings",
            None,
        );
        if let Some(path) = chosen {
            self.settings_notice = Some(self.import_from(&path));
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
