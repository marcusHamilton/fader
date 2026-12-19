//! Hotkeys and what each action does to the apps that are playing.
use super::*;

impl App {
    pub(super) fn register_hotkeys(&mut self) {
        let mut taken = Vec::new();
        for (i, b) in self.settings.config.bindings.iter().enumerate() {
            let id = i as i32 + 1;
            // Holding a volume key repeats it; toggles fire once per press.
            let repeats = b
                .actions
                .iter()
                .all(|a| matches!(a, Action::Up(_) | Action::Down(_)));
            let mut mods = HOT_KEY_MODIFIERS(b.hotkey.mods);
            if !repeats {
                mods |= MOD_NOREPEAT;
            }
            // SAFETY: Fader's own live window and plain values.
            if unsafe { RegisterHotKey(Some(self.hwnd), id, mods, b.hotkey.vk) }.is_ok() {
                self.hotkeys.push(id);
            } else {
                taken.push(b.hotkey.to_string());
            }
        }
        if !taken.is_empty() {
            let msg = format!(
                "Another app already uses {}. Pick other keys in the settings.",
                taken.join(", ")
            );
            log(&msg);
            match self.flyout.as_mut().filter(|f| f.visible()) {
                Some(f) => {
                    f.ctl.error = Some(format!(
                        "Another app already uses {}. Pick another key.",
                        taken.join(", ")
                    ))
                }
                None => self.tray.notify("Some hotkeys didn't register", &msg, true),
            }
        }
    }

    pub(super) fn unregister_hotkeys(&mut self) {
        for id in self.hotkeys.drain(..) {
            // SAFETY: an id this window registered, on the same window.
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), id);
            }
        }
    }

    pub(super) fn on_hotkey(&mut self, id: i32) {
        let Some(binding) = self
            .settings
            .config
            .bindings
            .get((id - 1) as usize)
            .cloned()
        else {
            return;
        };
        let mut rows = Vec::new();
        let mut sessions: Option<(Vec<LiveSession>, Option<String>)> = None;
        for action in &binding.actions {
            match *action {
                Action::Up(Target::Channel(c))
                | Action::Down(Target::Channel(c))
                | Action::ToggleMute(Target::Channel(c))
                | Action::Set(Target::Channel(c), _) => {
                    // Read what's playing once per key press.
                    let (list, focused) = sessions.get_or_insert_with(|| {
                        let list = audio::sessions(&self.en, &mut self.names);
                        let focused = self.front_exe(&list);
                        (list, focused)
                    });
                    rows.push(self.channel_action(c, *action, list, focused.as_deref()));
                }
                Action::Up(Target::Master)
                | Action::Down(Target::Master)
                | Action::Set(Target::Master, _)
                | Action::ToggleMute(Target::Master) => {
                    rows.push(self.master_action(*action));
                }
                Action::Up(Target::Mirror)
                | Action::Down(Target::Mirror)
                | Action::Set(Target::Mirror, _)
                | Action::ToggleMute(Target::Mirror) => {
                    rows.push(self.mirror_level_action(*action));
                }
                Action::ToggleMirror => {
                    if self.mirror.is_some() {
                        self.stop_mirror();
                        rows.push(OsdRow {
                            label: "Dual output".into(),
                            value: "Off".into(),
                            level: None,
                            muted: true,
                        });
                    } else if self.start_mirror(true) {
                        let to = self
                            .mirror
                            .as_ref()
                            .map(|m| m.to_name.clone())
                            .unwrap_or_default();
                        rows.push(OsdRow {
                            label: "Dual output".into(),
                            value: format!("On: {}", short(&to)),
                            level: None,
                            muted: false,
                        });
                    }
                }
                Action::NextOutput => {
                    if let Some(name) = self.next_output() {
                        rows.push(OsdRow {
                            label: "Output".into(),
                            value: short(&name),
                            level: None,
                            muted: false,
                        });
                    }
                }
                Action::Reload => {
                    self.reload();
                    return;
                }
            }
        }
        self.osd(rows);
        self.update_tip();
        self.refresh_flyout();
    }

    pub(super) fn channel_action(
        &mut self,
        c: usize,
        action: Action,
        list: &[LiveSession],
        focused: Option<&str>,
    ) -> OsdRow {
        let playing = Self::playing(list);
        let config = &self.settings.config;
        let plan = match screens::channel_plan(config, &self.levels, c, action, &playing, focused) {
            Ok(p) => p,
            Err(label) => {
                return OsdRow {
                    label,
                    value: "Not playing".into(),
                    level: None,
                    muted: true,
                }
            }
        };
        // Every app in the group lands on the same level and mute.
        for &i in &plan.hits {
            list[i].set_level(plan.level);
            if playing[i].muted != plan.mute {
                list[i].set_mute(plan.mute);
            }
        }
        if let Some(channel) = config.channels.get(c).cloned() {
            self.levels.remember(&channel, c, plan.level, plan.mute);
        }
        OsdRow {
            value: level_text(plan.level, plan.mute),
            label: plan.label,
            level: Some(plan.level),
            muted: plan.mute,
        }
    }

    pub(super) fn master_action(&mut self, action: Action) -> OsdRow {
        let label = "Windows volume".to_string();
        let Ok((vol, cur, muted)) = audio::master(&self.en) else {
            return OsdRow {
                label,
                value: "No output device".into(),
                level: None,
                muted: true,
            };
        };
        let (level, mute) = apply_action(action, (cur, muted), self.settings.config.step);
        vol.set(level, mute);
        OsdRow {
            label,
            value: level_text(level, mute),
            level: Some(level),
            muted: mute,
        }
    }

    pub(super) fn mirror_level_action(&mut self, action: Action) -> OsdRow {
        let (level, mute) = apply_action(
            action,
            (self.mirror_level as f32 / 100.0, self.mirror_muted),
            self.settings.config.step,
        );
        self.mirror_level = (level * 100.0).round() as u8;
        self.mirror_muted = mute;
        self.apply_mirror_gain();
        let name = self
            .mirror
            .as_ref()
            .map(|m| short(&m.to_name))
            .unwrap_or_else(|| "Second output (off)".into());
        OsdRow {
            label: name,
            value: level_text(level, mute),
            level: Some(level),
            muted: mute || self.mirror.is_none(),
        }
    }

    pub(super) fn apply_mirror_gain(&self) {
        if let Some(m) = &self.mirror {
            m.shared.set_gain(if self.mirror_muted {
                0.0
            } else {
                self.mirror_level as f32 / 100.0
            });
        }
    }
}
