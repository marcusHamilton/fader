//! The window: opening it, building its screens and doing what it asks.
use super::*;
use crate::core::controller::percent;

impl App {
    pub(super) fn open_window(&mut self, el: &ActiveEventLoop) {
        if self.win.is_none() {
            if self.fonts.is_none() {
                match Fonts::system() {
                    Ok(f) => self.fonts = Some(f),
                    Err(e) => {
                        log(e.clone());
                        notify("Fader can't open its window", &e);
                        return;
                    }
                }
            }
            match UiWindow::open(el, desktop_theme()) {
                Ok(w) => self.win = Some(w),
                Err(e) => {
                    log(format!("Couldn't open the window: {e}"));
                    return;
                }
            }
        }
        self.refresh_window();
        if let Some(w) = &self.win {
            w.show();
        }
    }

    pub(super) fn close_window(&mut self) {
        if let Some(mut w) = self.win.take() {
            let cmds = w.ctl.close();
            self.win = Some(w);
            for c in cmds {
                self.run_ui(c);
            }
            // The window and its fonts are dropped, so Fader stays small in the background.
            self.win = None;
            self.fonts = None;
            self.drag = None;
            give_back_memory();
            if !self.grabbed {
                self.grab_keys();
            }
        }
    }

    pub(super) fn refresh_window(&mut self) {
        if self.win.is_none() {
            return;
        }
        let screen = self.build_screen();
        if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
            w.set_screen(screen, f);
        }
    }

    pub(super) fn build_screen(&mut self) -> Screen {
        let Some(w) = &self.win else {
            return Screen::Groups(Vec::new());
        };
        match w.ctl.page {
            Page::Mixer => {
                let list = self.streams();
                let focused = self.front_exe(&list);
                let (sinks, default) = Self::sinks_and_default();
                let current = self.current_output(default.as_deref());
                let output = current
                    .and_then(|c| {
                        sinks
                            .iter()
                            .find(|s| s.name == c)
                            .map(|s| s.description.clone())
                    })
                    .unwrap_or_else(|| "No output".into());
                let devs = pulse::devices(&sinks);
                let device = match &self.dual {
                    Some(d) => Some(d.to.description.clone()),
                    None if !self.settings.config.mirror.to.is_empty() => Some(
                        pick_device(&devs, &self.settings.config.mirror.to, None)
                            .map(|d| d.name.clone())
                            .unwrap_or_else(|| self.settings.config.mirror.to.clone()),
                    ),
                    None => None,
                };
                let mirror = MirrorView {
                    device,
                    on: self.dual.is_some(),
                    level: self.mirror_level as f32 / 100.0,
                    muted: self.mirror_muted,
                };
                Screen::Mixer(screens::mixer_view(
                    &self.settings.config,
                    &self.levels,
                    &Self::playing(&list),
                    focused.as_deref(),
                    output,
                    mirror,
                    SYSTEM_LABEL,
                ))
            }
            Page::Groups => Screen::Groups(screens::groups_view(&self.settings.config)),
            Page::Group(c) => match screens::group_view(&self.settings.config, c, &w.ctl) {
                Some(g) => Screen::Group(g),
                None => Screen::Groups(screens::groups_view(&self.settings.config)),
            },
            Page::Settings => Screen::Settings(screens::settings_view(
                &self.settings.config,
                "Start when you log in",
                self.notice.clone(),
                &self.updater.status,
            )),
            Page::Picker(p) => Screen::Picker(self.picker(p)),
        }
    }

    pub(super) fn picker(&mut self, p: Pick) -> PickerView {
        let mut items = Vec::new();
        let mut choices = Vec::new();
        match p {
            Pick::Output => {
                let (sinks, default) = Self::sinks_and_default();
                let current = self.current_output(default.as_deref());
                for s in sinks {
                    items.push(PickItem {
                        label: s.description.clone(),
                        detail: String::new(),
                        selected: current.as_deref() == Some(&s.name),
                    });
                    choices.push(Choice::Device(s.name));
                }
                self.choices = choices;
                PickerView {
                    title: "Output".into(),
                    items,
                    empty: "No output devices found.".into(),
                }
            }
            Pick::App(c) => {
                let here = self
                    .settings
                    .config
                    .groups
                    .get(c)
                    .map(|ch| ch.apps.clone())
                    .unwrap_or_default();
                let owner_of = |rule: &AppRule| {
                    self.settings
                        .config
                        .groups
                        .iter()
                        .enumerate()
                        .find(|(i, ch)| *i != c && ch.apps.contains(rule))
                        .map(|(_, ch)| format!("Moves from {}", ch.name))
                        .unwrap_or_default()
                };
                let mut exes: Vec<String> = Vec::new();
                for s in self.streams() {
                    let rule = AppRule::Exe(s.info.exe.clone());
                    if !s.info.system && !exes.contains(&s.info.exe) && !here.contains(&rule) {
                        exes.push(s.info.exe);
                    }
                }
                for e in exes {
                    let rule = AppRule::Exe(e.clone());
                    let moves = owner_of(&rule);
                    items.push(PickItem {
                        label: pretty_app(&e),
                        detail: if moves.is_empty() {
                            "Playing now".into()
                        } else {
                            moves
                        },
                        selected: false,
                    });
                    choices.push(Choice::Rule(rule));
                }
                for rule in [AppRule::Other, AppRule::Focused, AppRule::System] {
                    if here.contains(&rule) {
                        continue;
                    }
                    let detail = match (&rule, owner_of(&rule)) {
                        (_, m) if !m.is_empty() => m,
                        (AppRule::Other, _) => "Every app not in a group".into(),
                        (AppRule::Focused, _) => "Whatever app is in front, like your game".into(),
                        _ => "Notification and alert sounds".into(),
                    };
                    items.push(PickItem {
                        label: rule_label(&rule),
                        detail,
                        selected: false,
                    });
                    choices.push(Choice::Rule(rule));
                }
                self.choices = choices;
                PickerView {
                    title: "Add an app".into(),
                    items,
                    empty: "Start the app so it plays a sound, then come back here.".into(),
                }
            }
        }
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
            UiCmd::EndDrag(Slot::Start, level) => {
                if let Some(Page::Group(g)) = self.win.as_ref().map(|w| w.ctl.page) {
                    self.edit(Edit::SetStartLevel(g, Some(percent(level))));
                }
                true
            }
            UiCmd::EndDrag(_, _) => {
                self.drag = None;
                true
            }
            UiCmd::ToggleMirror => {
                if self.dual.is_some() {
                    self.stop_dual();
                } else {
                    self.start_dual(true);
                }
                true
            }
            UiCmd::OutputMenu => {
                self.open_picker(Pick::Output);
                true
            }
            UiCmd::AddAppMenu(g) => {
                self.open_picker(Pick::App(g));
                true
            }
            UiCmd::Picked(pick, i) => {
                self.picked(pick, i);
                true
            }
            UiCmd::OpenSettings => {
                spawn_quiet("xdg-open", &[&self.settings.path.display().to_string()]);
                false
            }
            UiCmd::Edit(e) => {
                self.edit(e);
                true
            }
            UiCmd::Export => {
                file_dialog(true, self.send.clone());
                false
            }
            UiCmd::Import => {
                file_dialog(false, self.send.clone());
                false
            }
            UiCmd::Recording(on) => {
                // While a new key is being pressed, hotkeys mustn't fire.
                if on {
                    self.release_keys();
                } else if !self.grabbed {
                    self.grab_keys();
                }
                false
            }
            UiCmd::UpdateAction => {
                let next = self.updater.press(self.update_source());
                self.update_next(next);
                true
            }
            UiCmd::ToggleMute(_) | UiCmd::Wheel(_, _) | UiCmd::Refresh => true,
        }
    }

    /// A mute click or wheel turn, done the way its hotkey would.
    fn window_action(&mut self, action: Action) {
        match action.target() {
            Some(Target::Group(g)) => {
                let list = self.streams();
                let focused = self.front_exe(&list);
                self.group_action(g, action, &list, focused.as_deref());
            }
            _ => {
                // The window shows the new level itself, so no popup.
                let _shown = self.mirror_action(action);
            }
        }
    }

    /// A slider moving. Levels change as it moves; nothing is saved yet.
    fn drag_level(&mut self, slot: Slot, level: f32) {
        match slot {
            Slot::Group(g) => self.drag_group_level(g, level),
            Slot::Mirror => {
                self.mirror_level = percent(level);
                self.apply_mirror_level();
            }
            Slot::Start => {}
        }
        if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
            w.patch_level(slot, level, f);
        }
    }

    /// Sets every app in group `g` to `level`. The streams are looked up
    /// once per drag, not on every movement.
    fn drag_group_level(&mut self, g: usize, level: f32) {
        if self.drag.as_ref().map(|(dg, _)| *dg) != Some(g) {
            let list = self.streams();
            let focused = self.front_exe(&list);
            let playing = Self::playing(&list);
            let hits = screens::group_hits(&self.settings.config, g, &playing, focused.as_deref());
            self.drag = Some((g, hits.iter().map(|&i| list[i].index).collect()));
        }
        if let Some((_, streams)) = &self.drag {
            for &stream in streams {
                let _ = pulse::set_stream_level(stream, level);
            }
        }
        let muted = self.levels.get(g).is_some_and(|l| l.1);
        if let Some(group) = self.settings.config.groups.get(g).cloned() {
            self.levels.remember(&group, g, level, muted);
        }
    }

    /// Opens a list page in the window and does what opening it asks.
    fn open_picker(&mut self, pick: Pick) {
        let Some(w) = &mut self.win else {
            return;
        };
        for cmd in w.ctl.open_picker(pick) {
            self.run_ui(cmd);
        }
    }

    /// Something was chosen on a list page.
    fn picked(&mut self, pick: Pick, i: usize) {
        match (pick, self.choices.get(i).cloned()) {
            (Pick::Output, Some(Choice::Device(name))) => {
                // The window shows the new output, so its popup text isn't needed.
                let _shown = self.set_output(&name);
            }
            (Pick::App(g), Some(Choice::Rule(rule))) => self.edit(Edit::AddApp(g, rule)),
            _ => {}
        }
    }

    pub(super) fn export_to(&self, path: &str) -> Notice {
        match self.settings.export(std::path::Path::new(path)) {
            Ok(()) => Notice {
                text: format!("Saved to {path}. Import it on any computer running Fader."),
                error: false,
            },
            Err(text) => Notice { text, error: true },
        }
    }

    /// Uses an exported file. Where updates come from and startup stay as
    /// they are (see core::settings).
    pub(super) fn import_from(&mut self, path: &str) -> Notice {
        match self.settings.import_file(std::path::Path::new(path)) {
            Ok(text) => {
                log(format!("Imported settings from {path}"));
                // Apply it like a reload: hotkeys, dual output, startup.
                self.reload();
                Notice { text, error: false }
            }
            Err(text) => Notice { text, error: true },
        }
    }
}
