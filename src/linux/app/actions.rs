//! Hotkeys and what each action does to the apps that are playing.
use super::*;
use crate::core::config::Config;
use crate::core::edit::action_description;
use crate::core::hotkey::portal_trigger;
use crate::linux::shortcuts::{PortalEvent, Shortcut};
use crate::linux::tray::TrayEvent;

impl App {
    pub(super) fn grab_keys(&mut self) {
        self.keys = self
            .settings
            .config
            .bindings
            .iter()
            .map(|b| b.hotkey)
            .collect();
        if let Some(session) = self.session.as_ref().filter(|s| s.has_portal()) {
            session.bind(portal_shortcuts(&self.settings.config));
            self.shortcuts_paused = false;
            self.grabbed = true;
            return;
        }
        if let Some(x) = &mut self.x11 {
            let taken = x.grab(&self.keys);
            for h in &taken {
                log(format!(
                    "{h} is in use by another app, so it won't work in Fader"
                ));
            }
            self.grabbed = true;
        }
    }

    pub(super) fn release_keys(&mut self) {
        // The portal's shortcuts stay with the desktop; presses are ignored
        // until they're taken up again.
        self.shortcuts_paused = true;
        if let Some(x) = &mut self.x11 {
            x.ungrab_all();
        }
        self.grabbed = false;
    }

    pub(super) fn on_key(&mut self, code: u8, state: u16, repeat: bool) {
        let Some(i) = self
            .x11
            .as_ref()
            .and_then(|x| x.match_press(&self.keys, code, state))
        else {
            return;
        };
        if let Some(b) = self.settings.config.bindings.get(i) {
            // Holding a key repeats volume steps, never toggles.
            let actions: Vec<Action> = b
                .actions
                .iter()
                .copied()
                .filter(|a| !repeat || a.repeats())
                .collect();
            if !actions.is_empty() {
                self.run_actions(&actions);
            }
        }
    }

    /// A tray click or a desktop shortcut.
    pub(super) fn on_desktop(&mut self, e: DesktopEvent, el: Option<&ActiveEventLoop>) {
        match e {
            DesktopEvent::Tray(TrayEvent::Open) => {
                if let Some(el) = el {
                    self.open_window(el);
                }
            }
            DesktopEvent::Tray(TrayEvent::Quit) => self.quit = true,
            DesktopEvent::Shortcut(PortalEvent::Pressed(id)) => {
                let binding = id
                    .strip_prefix("binding-")
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|i| self.settings.config.bindings.get(i));
                if let (Some(b), false) = (binding, self.shortcuts_paused) {
                    let actions = b.actions.clone();
                    self.run_actions(&actions);
                }
            }
            DesktopEvent::Shortcut(PortalEvent::Bound(keys)) => {
                let set: Vec<String> = keys
                    .iter()
                    .map(|(id, k)| {
                        format!("{id} = {}", if k.is_empty() { "no keys yet" } else { k })
                    })
                    .collect();
                log(format!("Shortcuts: the desktop set {}", set.join(", ")));
            }
            DesktopEvent::Shortcut(PortalEvent::Failed(why)) => {
                log(format!("Shortcuts: {why}"));
                notify(
                    "Fader's hotkeys aren't set",
                    &format!("{why}. You can set keys in your desktop's shortcut settings, running fader do \"...\"."),
                );
            }
        }
    }

    /// App streams, without the combined device's own.
    pub(super) fn streams(&self) -> Vec<Stream> {
        let dual = self.dual.as_ref().map(|d| d.module);
        pulse::streams()
            .into_iter()
            .filter(|s| dual.is_none() || s.owner_module != dual)
            .collect()
    }

    /// What's playing, as the shared screens and level maths want it: the
    /// apps, then the people in your Discord voice channel.
    pub(super) fn playing(list: &[Stream], members: &[Member]) -> Vec<Playing> {
        list.iter()
            .map(|s| Playing {
                info: s.info.clone(),
                level: s.level,
                muted: s.muted,
            })
            .chain(members.iter().map(Member::playing))
            .collect()
    }

    /// The app in front: the stream that belongs to the front window's
    /// process if there is one (Wine and Proton games), else its program.
    pub(super) fn front_exe(&mut self, list: &[Stream]) -> Option<String> {
        let pid = self.x11.as_ref().and_then(|x| x.front_pid());
        let exe = pid.and_then(|p| {
            list.iter()
                .find(|s| s.info.pid == p)
                .map(|s| s.info.exe.clone())
                .or_else(|| exe_of(p))
        });
        match exe {
            Some(f) if !is_shell_app(&f) => {
                self.front = Some(f.clone());
                Some(f)
            }
            _ => self.front.clone(),
        }
    }

    /// Runs a hotkey's actions, shows the popup and returns what happened,
    /// e.g. "Everything: 60%; Discord: 80%" for `fader do`.
    pub(super) fn run_actions(&mut self, actions: &[Action]) -> String {
        // What's playing is read once, and only if an action needs it.
        let mut playing: Option<(Vec<Stream>, Option<String>)> = None;
        let mut said = Vec::new();
        for &action in actions {
            let line = match action.target() {
                Some(Target::Group(g)) => {
                    let (list, focused) = playing.get_or_insert_with(|| {
                        let list = self.streams();
                        let focused = self.front_exe(&list);
                        (list, focused)
                    });
                    self.group_action(g, action, list, focused.as_deref())
                }
                Some(Target::Master) => self.master_action(action),
                Some(Target::Mirror) => self.mirror_action(action),
                None => self.switch_action(action),
            };
            said.push(line);
        }
        if self.settings.config.osd {
            for (label, value, level) in &said {
                osd(label, value, *level);
            }
        }
        self.refresh_window();
        said.iter()
            .map(|(label, value, _)| format!("{label}: {value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Dual output on or off, the next output, or reloading the settings.
    fn switch_action(&mut self, action: Action) -> (String, String, Option<f32>) {
        let (label, value) = match action {
            Action::ToggleMirror if self.dual.is_some() => {
                self.stop_dual();
                ("Dual output", "Off".to_string())
            }
            Action::ToggleMirror if self.start_dual(true) => {
                let to = self
                    .dual
                    .as_ref()
                    .map(|d| d.to.description.clone())
                    .unwrap_or_default();
                ("Dual output", format!("On: {to}"))
            }
            Action::ToggleMirror => ("Dual output", "Couldn't start".to_string()),
            Action::NextOutput => (
                "Output",
                self.next_output()
                    .unwrap_or_else(|| "No other output".into()),
            ),
            // Reload; level actions have a target and never come here.
            _ => {
                self.reload();
                ("Settings", "Reloaded".to_string())
            }
        };
        (label.into(), value, None)
    }

    pub(super) fn group_action(
        &mut self,
        c: usize,
        action: Action,
        list: &[Stream],
        focused: Option<&str>,
    ) -> (String, String, Option<f32>) {
        let members = self.discord.members();
        let playing = Self::playing(list, &members);
        let config = &self.settings.config;
        let plan = match screens::group_plan(config, &self.levels, c, action, &playing, focused) {
            Ok(p) => p,
            Err(label) => return (label, "Not playing".into(), None),
        };
        // Every app in the group lands on the same level and mute, all at once.
        let changes: Vec<_> = plan
            .apps(list.len())
            .map(|i| {
                let s = &list[i];
                let level = ((s.level - plan.level).abs() > 0.001).then_some(plan.level);
                let mute = (s.muted != plan.mute).then_some(plan.mute);
                (s.index, level, mute)
            })
            .collect();
        pulse::set_streams(&changes);
        for m in plan.people(list.len(), &members) {
            self.discord.set(m, plan.level, plan.mute);
        }
        let (label, level, mute) = (plan.label, plan.level, plan.mute);
        if let Some(group) = config.groups.get(c) {
            self.levels.remember(group, c, level, mute);
        }
        (label, level_text(level, mute), Some(level))
    }

    /// The output device everything plays on (the combined one with dual output on).
    pub(super) fn master_action(&mut self, action: Action) -> (String, String, Option<f32>) {
        let label = "Volume".to_string();
        let Some(name) = pulse::default_sink() else {
            return (label, "No output device".into(), None);
        };
        let Some(cur) = pulse::sink_state(&name) else {
            return (label, "No output device".into(), None);
        };
        let (level, mute) = apply_action(action, cur, self.settings.config.step);
        let _ = pulse::set_sink_level(&name, level);
        let _ = pulse::set_sink_mute(&name, mute);
        (label, level_text(level, mute), Some(level))
    }

    pub(super) fn mirror_action(&mut self, action: Action) -> (String, String, Option<f32>) {
        let (level, mute) = self.mirror_level.apply(action, self.settings.config.step);
        self.apply_mirror_level();
        ("Second output".into(), level_text(level, mute), Some(level))
    }

    pub(super) fn apply_mirror_level(&self) {
        if let Some(d) = &self.dual {
            let _ = pulse::set_sink_level(&d.to.name, self.mirror_level.level());
            let _ = pulse::set_sink_mute(&d.to.name, self.mirror_level.muted);
        }
    }
}

/// The hotkeys as the desktop's shortcuts portal is told them, each with
/// what it does, so they read well in the desktop's shortcut settings.
fn portal_shortcuts(config: &Config) -> Vec<Shortcut> {
    config
        .bindings
        .iter()
        .enumerate()
        .map(|(i, b)| Shortcut {
            id: format!("binding-{i}"),
            description: action_description(&b.actions, &config.groups),
            trigger: portal_trigger(&b.hotkey),
        })
        .collect()
}
