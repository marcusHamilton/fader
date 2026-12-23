//! The window: opening it, building its screens and doing what it asks.
use super::*;
use crate::core::controller::percent;
use crate::core::install::install_banner;
use crate::core::view::Banner;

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
                let outputs = self.output_names();
                let output = outputs.main;
                let mirror = MirrorView {
                    device: outputs.mirror_device,
                    on: self.dual.is_some(),
                    level: self.mirror_level.level(),
                    muted: self.mirror_level.muted,
                };
                let mut view = screens::mixer_view(
                    &self.settings.config,
                    &self.levels,
                    &Self::playing(&list, &self.discord.members()),
                    focused.as_deref(),
                    output,
                    mirror,
                    SYSTEM_LABEL,
                );
                view.banner = self.banner();
                Screen::Mixer(view)
            }
            Page::Groups => Screen::Groups(screens::groups_view(&self.settings.config)),
            Page::Group(c) => match screens::group_view(&self.settings.config, c, &w.ctl) {
                Some(g) => Screen::Group(g),
                None => Screen::Groups(screens::groups_view(&self.settings.config)),
            },
            Page::Settings => Screen::Settings(screens::settings_view(
                &self.settings.config,
                "Start when you log in",
                self.output_names(),
                self.notice.clone(),
                &self.updater.status,
                self.discord
                    .view(&self.settings.config.discord, w.ctl.editing_app_id()),
            )),
            Page::Picker(p) => Screen::Picker(self.picker(p)),
        }
    }

    /// The list page for choosing an output or an app, remembering what
    /// each row stands for.
    pub(super) fn picker(&mut self, pick: Pick) -> PickerView {
        let (view, choices) = match pick {
            Pick::Output => self.output_picker(),
            Pick::MirrorDevice => self.mirror_device_picker(),
            Pick::App(g) => self.app_picker(g),
        };
        self.choices = choices;
        view
    }

    fn output_picker(&self) -> (PickerView, Vec<Choice>) {
        let (sinks, default) = Self::sinks_and_default();
        let current = self.current_output(default.as_deref());
        let items = sinks
            .iter()
            .map(|sink| PickItem {
                label: sink.description.clone(),
                detail: String::new(),
                selected: current.as_deref() == Some(&sink.name),
            })
            .collect();
        let choices = sinks.into_iter().map(|s| Choice::Device(s.name)).collect();
        let view = PickerView {
            title: "Output".into(),
            items,
            empty: "No output devices found.".into(),
        };
        (view, choices)
    }

    /// Every output but the main one, for dual output to copy to.
    fn mirror_device_picker(&self) -> (PickerView, Vec<Choice>) {
        let (sinks, default) = Self::sinks_and_default();
        let main = self.current_output(default.as_deref());
        let chosen = &self.settings.config.mirror.to;
        let others: Vec<_> = sinks
            .into_iter()
            .filter(|s| main.as_deref() != Some(&s.name))
            .collect();
        let items = others
            .iter()
            .map(|sink| PickItem {
                label: sink.description.clone(),
                detail: String::new(),
                selected: sink.description.eq_ignore_ascii_case(chosen),
            })
            .collect();
        let choices = others
            .into_iter()
            .map(|s| Choice::Device(s.description))
            .collect();
        let view = PickerView {
            title: "Dual output also plays on".into(),
            items,
            empty: "Plug in a second output device to use dual output.".into(),
        };
        (view, choices)
    }

    /// Apps playing now, then the catch-alls group `g` doesn't have yet.
    fn app_picker(&self, g: usize) -> (PickerView, Vec<Choice>) {
        let config = &self.settings.config;
        let streams = self.streams();
        let members: Vec<_> = self
            .discord
            .members()
            .iter()
            .map(|m| m.playing().info)
            .collect();
        let playing = config.apps_to_offer(g, streams.iter().map(|s| &s.info).chain(&members));
        let moves_from = |rule: &AppRule| {
            config
                .group_holding(rule, g)
                .map(|other| format!("Moves from {}", other.name))
        };
        let mut items = Vec::new();
        let mut choices = Vec::new();
        for exe in playing {
            let rule = AppRule::for_exe(&exe);
            items.push(PickItem {
                label: pretty_app(&exe),
                detail: moves_from(&rule).unwrap_or_else(|| "Playing now".into()),
                selected: false,
            });
            choices.push(Choice::Rule(rule));
        }
        let here = config
            .groups
            .get(g)
            .map(|group| group.apps.as_slice())
            .unwrap_or_default();
        for rule in [AppRule::Other, AppRule::Focused, AppRule::System] {
            if here.contains(&rule) {
                continue;
            }
            items.push(PickItem {
                label: rule_label(&rule),
                detail: moves_from(&rule).unwrap_or_else(|| catch_all_detail(&rule).into()),
                selected: false,
            });
            choices.push(Choice::Rule(rule));
        }
        let view = PickerView {
            title: "Add an app".into(),
            items,
            empty: "Start the app so it plays a sound, then come back here.".into(),
        };
        (view, choices)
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
            UiCmd::MirrorDeviceMenu => {
                self.open_picker(Pick::MirrorDevice);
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
            UiCmd::BannerAction => {
                if self.banner().is_some_and(|b| b.action.is_some()) {
                    self.install_from_window();
                }
                true
            }
            UiCmd::UpdateAction => {
                let next = self.updater.press(self.update_source());
                self.update_next(next);
                true
            }
            UiCmd::Paste => {
                let text = clipboard_text().unwrap_or_default();
                if let Some(w) = &mut self.win {
                    w.ctl.paste(&text);
                }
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
                self.mirror_level.set_level(level);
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
        if self.drag.as_ref().map(|(dg, ..)| *dg) != Some(g) {
            let list = self.streams();
            let focused = self.front_exe(&list);
            let members = self.discord.members();
            let playing = Self::playing(&list, &members);
            let hits = screens::group_hits(&self.settings.config, g, &playing, focused.as_deref());
            let streams = hits.iter().filter_map(|&i| list.get(i)).map(|s| s.index);
            let people = hits
                .iter()
                .filter_map(|&i| members.get(i.checked_sub(list.len())?));
            self.drag = Some((g, streams.collect(), people.cloned().collect()));
        }
        if let Some((_, streams, people)) = &self.drag {
            let changes: Vec<_> = streams.iter().map(|&s| (s, Some(level), None)).collect();
            pulse::set_streams(&changes);
            for m in people {
                self.discord.set(m, level, m.muted);
            }
        }
        if let Some(group) = self.settings.config.groups.get(g) {
            let muted = self.levels.get(group).is_some_and(|l| l.1);
            self.levels.remember(group, level, muted);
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
            (Pick::MirrorDevice, Some(Choice::Device(name))) => self.set_mirror_device(name),
            (Pick::App(g), Some(Choice::Rule(rule))) => {
                self.edit(Edit::AddApp(g, rule));
            }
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
        let before = self.settings.config.groups.clone();
        match self.settings.import_file(std::path::Path::new(path)) {
            Ok(text) => {
                self.levels
                    .follow(&before, &self.settings.config.groups, None);
                log(format!("Imported settings from {path}"));
                // Apply it like a reload: hotkeys, dual output, startup.
                self.reload();
                Notice { text, error: false }
            }
            Err(text) => Notice { text, error: true },
        }
    }
}

/// What a catch-all app rule covers, in a few words.
fn catch_all_detail(rule: &AppRule) -> &'static str {
    match rule {
        AppRule::Other => "Every app not in a group",
        AppRule::Focused => "Whatever app is in front, like your game",
        _ => "Notification and alert sounds",
    }
}

/// The clipboard's text, from whichever clipboard tool is there: Wayland's
/// wl-paste, or xclip or xsel on X11.
fn clipboard_text() -> Option<String> {
    let tools: [(&str, &[&str]); 3] = [
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-o", "-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--output"]),
    ];
    tools.iter().find_map(|(tool, args)| {
        let out = std::process::Command::new(tool).args(*args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    })
}

impl App {
    /// The card above the groups: a sound problem first, else the offer to
    /// put Fader in the app menu.
    fn banner(&self) -> Option<Banner> {
        if let Some(problem) = pulse::problem() {
            let os = std::fs::read_to_string("/etc/os-release")
                .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
                .unwrap_or_default();
            return Some(problem.banner(&os));
        }
        self.offer_install.then(install_banner)
    }

    /// Installs Fader into your own folders and starts the installed copy,
    /// which takes over once this one has quit.
    fn install_from_window(&mut self) {
        match crate::linux::install::install() {
            Ok(program) => {
                self.offer_install = false;
                crate::linux::install::start_installed(&program);
                self.quit = true;
            }
            Err(e) => {
                log(format!("Install: {e}"));
                notify("Fader couldn't install", &e);
            }
        }
    }
}
