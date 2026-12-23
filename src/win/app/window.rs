//! The window: opening it, building its screens and doing what it asks.
use super::*;
use crate::core::controller::percent;

/// The file box's list of file types: name, then pattern.
const SETTINGS_FILTER: &str = "Fader settings (*.toml)\0*.toml\0";

impl App {
    pub(super) fn open_flyout(&mut self) {
        if self.flyout.as_ref().is_some_and(|f| !f.alive()) {
            self.flyout = None;
        }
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

    /// What's playing, as the shared screens and level maths want it: the
    /// apps, then the people in your Discord voice channel.
    pub(super) fn playing(list: &[LiveSession], members: &[Member]) -> Vec<Playing> {
        list.iter()
            .map(|s| {
                let (level, muted) = s.level();
                Playing {
                    info: s.info.clone(),
                    level,
                    muted,
                }
            })
            .chain(members.iter().map(Member::playing))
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
                let outputs = self.output_names();
                let output = outputs.main;
                let config = &self.settings.config;
                let mirror = MirrorView {
                    device: outputs.mirror_device,
                    on: self.mirror.is_some(),
                    level: self.mirror_level.level(),
                    muted: self.mirror_level.muted,
                };
                Screen::Mixer(screens::mixer_view(
                    config,
                    &self.levels,
                    &Self::playing(&list, &self.discord.members()),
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
                self.output_names(),
                self.settings_notice.clone(),
                &self.updater.status,
                self.discord.view(
                    &config.discord,
                    self.flyout.as_ref().and_then(|f| f.ctl.editing_app_id()),
                ),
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

    /// A message that arrived while the app was busy. A panel that's back in
    /// front by now stays open.
    pub(super) fn on_flyout_later(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) {
        let back_in_front = self.flyout.as_ref().is_some_and(|f| f.in_front());
        if msg == WM_ACTIVATE && back_in_front {
            return;
        }
        let _ = self.on_flyout(msg, wp, lp);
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
            UiCmd::MirrorDeviceMenu => {
                self.mirror_device_menu();
                true
            }
            UiCmd::OpenSettings => {
                open_with("notepad.exe", &self.settings.path.display().to_string());
                false
            }
            UiCmd::AddAppMenu(g) => match self.pick_app(g) {
                Some(rule) => {
                    self.edit(Edit::AddApp(g, rule));
                    true
                }
                None => true,
            },
            UiCmd::Edit(e) => {
                self.edit(e);
                true
            }
            UiCmd::UpdateAction => {
                let next = self.updater.press(self.update_source());
                self.update_next(next);
                true
            }
            // Windows shows no banner: its installer puts Fader in the Start menu.
            UiCmd::BannerAction => false,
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
            UiCmd::Paste => {
                let text = crate::win::util::clipboard_text(self.hwnd).unwrap_or_default();
                if let Some(f) = &mut self.flyout {
                    f.ctl.paste(&text);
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
                self.mirror_level.set_level(level);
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
        if self.drag_sessions.as_ref().map(|(dg, ..)| *dg) != Some(g) {
            let list = audio::sessions(&self.en, &mut self.names);
            let focused = self.front_exe(&list);
            let matcher = Matcher::new(&self.settings.config.groups);
            let hits: Vec<LiveSession> = list
                .into_iter()
                .filter(|s| matcher.group_matches(g, &s.info, focused.as_deref()))
                .collect();
            let members: Vec<Member> = self
                .discord
                .members()
                .into_iter()
                .filter(|m| matcher.group_matches(g, &m.playing().info, None))
                .collect();
            self.drag_sessions = Some((g, hits, members));
        }
        if let Some((_, hits, members)) = &self.drag_sessions {
            for session in hits {
                session.set_level(level);
            }
            for m in members {
                self.discord.set(m, level, m.muted);
            }
        }
        if let Some(group) = self.settings.config.groups.get(g) {
            let muted = self.levels.get(group).is_some_and(|l| l.1);
            self.levels.remember(group, level, muted);
        }
    }

    /// Saves where the start level slider was let go.
    fn save_start_level(&mut self, level: f32) -> bool {
        match self.flyout.as_ref().map(|f| f.ctl.page) {
            Some(Page::Group(g)) => {
                self.edit(Edit::SetStartLevel(g, Some(percent(level))));
                true
            }
            _ => true,
        }
    }

    pub(super) fn toggle_mirror(&mut self) {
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
        let items = self.device_items(&devices);
        let chosen = ui::show_menu(self.dialog_owner(), &items, None);
        if let Some(device) = picked(chosen, CMD_DEVICE, &devices) {
            self.set_output(&device);
        }
    }

    /// Every output but the main one, as a menu for dual output's second device.
    fn mirror_device_menu(&mut self) {
        let devices = self.mirror_device_choices();
        let items = self.mirror_device_items(&devices);
        let chosen = ui::show_menu(self.dialog_owner(), &items, None);
        if let Some(device) = picked(chosen, CMD_MIRROR_DEVICE, &devices) {
            self.set_mirror_device(device.name);
        }
    }

    /// The window a menu or file box belongs to: the mixer if it's open.
    pub(super) fn dialog_owner(&self) -> HWND {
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
        let before = self.settings.config.groups.clone();
        match self.settings.import_file(std::path::Path::new(path)) {
            Ok(text) => {
                self.levels
                    .follow(&before, &self.settings.config.groups, None);
                log(format!("Imported settings from {path}"));
                self.reload();
                Notice { text, error: false }
            }
            Err(text) => Notice { text, error: true },
        }
    }
}
