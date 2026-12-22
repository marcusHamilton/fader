//! Hotkeys and what each action does to the apps that are playing.
use super::*;
use crate::core::view::{group_color, MIRROR_ACCENT};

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
        // What's playing is read once per key press, and only if needed.
        let mut playing: Option<(Vec<LiveSession>, Option<String>)> = None;
        let mut rows = Vec::new();
        for &action in &binding.actions {
            if action == Action::Reload {
                self.reload();
                return;
            }
            let row = match action.target() {
                Some(Target::Group(g)) => {
                    let (list, focused) = playing.get_or_insert_with(|| {
                        let list = audio::sessions(&self.en, &mut self.names);
                        let focused = self.front_exe(&list);
                        (list, focused)
                    });
                    Some(self.group_action(g, action, list, focused.as_deref()))
                }
                Some(Target::Master) => Some(self.master_action(action)),
                Some(Target::Mirror) => Some(self.mirror_level_action(action)),
                None => self.switch_action(action),
            };
            rows.extend(row);
        }
        self.osd(rows);
        self.update_tip();
        self.refresh_flyout();
    }

    /// Dual output on or off, or the next output device. Returns what the
    /// popup shows.
    fn switch_action(&mut self, action: Action) -> Option<OsdRow> {
        match action {
            Action::ToggleMirror if self.mirror.is_some() => {
                self.stop_mirror();
                Some(OsdRow::message("Dual output", "Off", true))
            }
            Action::ToggleMirror => {
                if !self.start_mirror(true) {
                    return None;
                }
                let to = self
                    .mirror
                    .as_ref()
                    .map(|m| short(&m.to_name))
                    .unwrap_or_default();
                Some(OsdRow::message("Dual output", format!("On: {to}"), false))
            }
            Action::NextOutput => {
                let name = self.next_output()?;
                Some(OsdRow::message("Output", short(&name), false))
            }
            _ => None,
        }
    }

    pub(super) fn group_action(
        &mut self,
        c: usize,
        action: Action,
        list: &[LiveSession],
        focused: Option<&str>,
    ) -> OsdRow {
        let members = self.discord.members();
        let playing = Self::playing(list, &members);
        let config = &self.settings.config;
        let plan = match screens::group_plan(config, &self.levels, c, action, &playing, focused) {
            Ok(p) => p,
            Err(label) => {
                return OsdRow::message(&label, "Not playing", true);
            }
        };
        // Every app in the group lands on the same level and mute.
        for &i in &plan.hits {
            match list.get(i) {
                Some(session) => {
                    session.set_level(plan.level);
                    if playing[i].muted != plan.mute {
                        session.set_mute(plan.mute);
                    }
                }
                // Past the apps come the people in Discord.
                None => {
                    if let Some(m) = members.get(i - list.len()) {
                        self.discord.set(m, plan.level, plan.mute);
                    }
                }
            }
        }
        if let Some(group) = config.groups.get(c).cloned() {
            self.levels.remember(&group, c, plan.level, plan.mute);
        }
        let accent = config
            .groups
            .get(c)
            .map_or(group_color("", 0), |g| group_color(&g.name, c));
        OsdRow {
            value: level_text(plan.level, plan.mute),
            label: plan.label,
            level: Some(plan.level),
            muted: plan.mute,
            accent,
        }
    }

    pub(super) fn master_action(&mut self, action: Action) -> OsdRow {
        let label = "Windows volume".to_string();
        let Ok((vol, cur, muted)) = audio::master(&self.en) else {
            return OsdRow::message(&label, "No output device", true);
        };
        let (level, mute) = apply_action(action, (cur, muted), self.settings.config.step);
        vol.set(level, mute);
        OsdRow {
            label,
            value: level_text(level, mute),
            level: Some(level),
            muted: mute,
            accent: group_color("", 0),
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
            accent: MIRROR_ACCENT,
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
