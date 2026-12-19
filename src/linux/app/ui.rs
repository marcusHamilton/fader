//! The window: opening it, building its screens and doing what it asks.
use super::*;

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
                    .channels
                    .get(c)
                    .map(|ch| ch.apps.clone())
                    .unwrap_or_default();
                let owner_of = |rule: &AppRule| {
                    self.settings
                        .config
                        .channels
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

    /// Does what the window asked.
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
                if self.drag.as_ref().map(|(dc, _)| *dc) != Some(c) {
                    let list = self.streams();
                    let focused = self.front_exe(&list);
                    let playing = Self::playing(&list);
                    let hits = screens::channel_hits(
                        &self.settings.config,
                        c,
                        &playing,
                        focused.as_deref(),
                    );
                    self.drag = Some((c, hits.iter().map(|&i| list[i].index).collect()));
                }
                if let Some((_, idx)) = &self.drag {
                    for &i in idx {
                        let _ = pulse::set_stream_level(i, v);
                    }
                }
                let muted = self.levels.get(c).map(|l| l.1).unwrap_or(false);
                if let Some(ch) = self.settings.config.channels.get(c).cloned() {
                    self.levels.remember(&ch, c, v, muted);
                }
                if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
                    w.patch_level(Slot::Channel(c), v, f);
                }
                false
            }
            UiCmd::SetLevel(Slot::Mirror, v) => {
                self.mirror_level = (v * 100.0).round() as u8;
                self.apply_mirror_level();
                if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
                    w.patch_level(Slot::Mirror, v, f);
                }
                false
            }
            UiCmd::SetLevel(Slot::Start, v) => {
                if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
                    w.patch_level(Slot::Start, v, f);
                }
                false
            }
            UiCmd::EndDrag(Slot::Start, v) => {
                if let Some(Page::Group(c)) = self.win.as_ref().map(|w| w.ctl.page) {
                    self.edit(Edit::SetStartLevel(c, Some((v * 100.0).round() as u8)));
                }
                true
            }
            UiCmd::EndDrag(_, _) => {
                self.drag = None;
                true
            }
            UiCmd::ToggleMute(slot) | UiCmd::Wheel(slot, _) => {
                let target = match slot {
                    Slot::Channel(c) => Target::Channel(c),
                    _ => Target::Mirror,
                };
                let action = match cmd {
                    UiCmd::Wheel(_, true) => Action::Up(target),
                    UiCmd::Wheel(_, false) => Action::Down(target),
                    _ => Action::ToggleMute(target),
                };
                match target {
                    Target::Channel(c) => {
                        let list = self.streams();
                        let focused = self.front_exe(&list);
                        self.channel_action(c, action, &list, focused.as_deref());
                    }
                    _ => {
                        self.mirror_action(action);
                    }
                }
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
                if let Some(w) = &mut self.win {
                    for c in w.ctl.open_picker(Pick::Output) {
                        self.run_ui(c);
                    }
                }
                true
            }
            UiCmd::AddAppMenu(c) => {
                if let Some(w) = &mut self.win {
                    for c in w.ctl.open_picker(Pick::App(c)) {
                        self.run_ui(c);
                    }
                }
                true
            }
            UiCmd::Picked(p, i) => {
                match (p, self.choices.get(i).cloned()) {
                    (Pick::Output, Some(Choice::Device(name))) => {
                        self.set_output(&name);
                    }
                    (Pick::App(c), Some(Choice::Rule(rule))) => self.edit(Edit::AddApp(c, rule)),
                    _ => {}
                }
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
            UiCmd::Refresh => true,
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
