//! Hotkeys and what each action does to the apps that are playing.
use super::*;

impl App {
    pub(super) fn grab_keys(&mut self) {
        self.keys = self
            .settings
            .config
            .bindings
            .iter()
            .map(|b| b.hotkey)
            .collect();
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

    /// App streams, without the combined device's own.
    pub(super) fn streams(&self) -> Vec<Stream> {
        let dual = self.dual.as_ref().map(|d| d.module);
        pulse::streams()
            .into_iter()
            .filter(|s| dual.is_none() || s.owner_module != dual)
            .collect()
    }

    pub(super) fn playing(list: &[Stream]) -> Vec<Playing> {
        list.iter()
            .map(|s| Playing {
                info: s.info.clone(),
                level: s.level,
                muted: s.muted,
            })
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
            Some(f) if !is_shell_app(&f) && f != "fader" => {
                self.front = Some(f.clone());
                Some(f)
            }
            _ => self.front.clone(),
        }
    }

    pub(super) fn run_actions(&mut self, actions: &[Action]) -> String {
        let mut said = Vec::new();
        let mut cache: Option<(Vec<Stream>, Option<String>)> = None;
        for action in actions {
            let line = match *action {
                Action::Up(Target::Channel(c))
                | Action::Down(Target::Channel(c))
                | Action::ToggleMute(Target::Channel(c))
                | Action::Set(Target::Channel(c), _) => {
                    if cache.is_none() {
                        let list = self.streams();
                        let focused = self.front_exe(&list);
                        cache = Some((list, focused));
                    }
                    let (list, focused) = cache.as_ref().expect("filled above");
                    self.channel_action(c, *action, list, focused.as_deref())
                }
                Action::Up(Target::Master)
                | Action::Down(Target::Master)
                | Action::ToggleMute(Target::Master)
                | Action::Set(Target::Master, _) => self.master_action(*action),
                Action::Up(Target::Mirror)
                | Action::Down(Target::Mirror)
                | Action::ToggleMute(Target::Mirror)
                | Action::Set(Target::Mirror, _) => self.mirror_action(*action),
                Action::ToggleMirror => {
                    if self.dual.is_some() {
                        self.stop_dual();
                        ("Dual output".into(), "Off".into(), None)
                    } else if self.start_dual(true) {
                        let to = self
                            .dual
                            .as_ref()
                            .map(|d| d.to.description.clone())
                            .unwrap_or_default();
                        ("Dual output".into(), format!("On: {to}"), None)
                    } else {
                        ("Dual output".into(), "Couldn't start".into(), None)
                    }
                }
                Action::NextOutput => match self.next_output() {
                    Some(name) => ("Output".into(), name, None),
                    None => ("Output".into(), "No other output".into(), None),
                },
                Action::Reload => {
                    self.reload();
                    ("Settings".into(), "Reloaded".into(), None)
                }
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
            .map(|(l, v, _)| format!("{l}: {v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub(super) fn channel_action(
        &mut self,
        c: usize,
        action: Action,
        list: &[Stream],
        focused: Option<&str>,
    ) -> (String, String, Option<f32>) {
        let playing = Self::playing(list);
        let config = &self.settings.config;
        let plan = match screens::channel_plan(config, &self.levels, c, action, &playing, focused) {
            Ok(p) => p,
            Err(label) => return (label, "Not playing".into(), None),
        };
        // Every app in the group lands on the same level and mute, all at once.
        let changes: Vec<_> = plan
            .hits
            .iter()
            .map(|&i| {
                let s = &list[i];
                let level = ((s.level - plan.level).abs() > 0.001).then_some(plan.level);
                let mute = (s.muted != plan.mute).then_some(plan.mute);
                (s.index, level, mute)
            })
            .collect();
        pulse::set_streams(&changes);
        let (label, level, mute) = (plan.label, plan.level, plan.mute);
        if let Some(channel) = config.channels.get(c).cloned() {
            self.levels.remember(&channel, c, level, mute);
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
        let (level, mute) = apply_action(
            action,
            (self.mirror_level as f32 / 100.0, self.mirror_muted),
            self.settings.config.step,
        );
        self.mirror_level = (level * 100.0).round() as u8;
        self.mirror_muted = mute;
        self.apply_mirror_level();
        ("Second output".into(), level_text(level, mute), Some(level))
    }

    pub(super) fn apply_mirror_level(&self) {
        if let Some(d) = &self.dual {
            let _ = pulse::set_sink_level(&d.to.name, self.mirror_level as f32 / 100.0);
            let _ = pulse::set_sink_mute(&d.to.name, self.mirror_muted);
        }
    }
}
