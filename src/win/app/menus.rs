//! The tray menu and the native pickers.
use super::*;
use crate::core::config::AppRule;
use crate::core::controller::percent;
use crate::core::mixer::normalize_exe;

impl App {
    pub(super) fn on_tray_menu(&mut self) {
        let devices = self.devices();
        let mirror_devices = self.mirror_device_choices();
        let mut items = vec![MenuItem::action(CMD_OPEN, "Open Fader")];
        items.extend(self.group_level_notes());
        items.push(MenuItem::Separator);
        items.push(MenuItem::Sub {
            text: "Output device".into(),
            items: self.device_items(&devices),
        });
        items.push(MenuItem::check(
            CMD_MIRROR,
            format!("Dual output to {}", self.mirror_target_name()),
            self.mirror.is_some(),
        ));
        items.push(MenuItem::Sub {
            text: "Dual output also plays on".into(),
            items: self.mirror_device_items(&mirror_devices),
        });
        items.push(MenuItem::check(
            CMD_FOLLOW_HEADPHONES,
            "Follow headphones",
            self.settings.config.follow_headphones,
        ));
        items.push(MenuItem::Separator);
        items.push(MenuItem::action(CMD_EDIT, "Open settings file"));
        items.push(MenuItem::action(CMD_RELOAD, "Reload settings"));
        items.push(MenuItem::check(
            CMD_STARTUP,
            "Start with Windows",
            self.settings.config.start_at_login,
        ));
        items.push(MenuItem::action(CMD_LOG, "Open log folder"));
        items.push(MenuItem::Separator);
        items.push(MenuItem::action(CMD_QUIT, "Quit"));
        // "Open Fader" is the default, in bold, as a double-click does it.
        let chosen = ui::show_menu(self.hwnd, &items, Some(CMD_OPEN));
        if let Some(device) = picked(chosen, CMD_MIRROR_DEVICE, &mirror_devices) {
            self.set_mirror_device(device.name);
        } else {
            self.on_tray_choice(chosen, &devices);
        }
    }

    fn on_tray_choice(&mut self, chosen: u32, devices: &[DeviceInfo]) {
        match chosen {
            CMD_OPEN => self.open_flyout(),
            CMD_MIRROR => self.toggle_mirror(),
            CMD_EDIT => open_with("notepad.exe", &self.settings.path.display().to_string()),
            CMD_RELOAD => self.reload(),
            CMD_STARTUP => {
                let on = !self.settings.config.start_at_login;
                self.edit(Edit::SetStartAtLogin(on));
            }
            CMD_FOLLOW_HEADPHONES => {
                let on = !self.settings.config.follow_headphones;
                self.edit(Edit::SetFollowHeadphones(on));
            }
            CMD_LOG => open_with("explorer.exe", &data_dir().display().to_string()),
            CMD_QUIT => quit(),
            id => {
                if let Some(device) = picked(id, CMD_DEVICE, devices) {
                    self.set_output(&device);
                }
            }
        }
    }

    /// One greyed-out line per group: its level, "muted" or "not playing".
    fn group_level_notes(&mut self) -> Vec<MenuItem> {
        let list = audio::sessions(&self.en, &mut self.names);
        let focused = self.front_exe(&list);
        let playing = Self::playing(&list, &self.discord.members());
        let matcher = Matcher::new(&self.settings.config.groups);
        self.settings
            .config
            .groups
            .iter()
            .enumerate()
            .map(|(i, group)| {
                let first = playing
                    .iter()
                    .find(|p| matcher.group_matches(i, &p.info, focused.as_deref()));
                let value = match first.map(|p| (p.level, p.muted)) {
                    Some((_, true)) => "muted".to_string(),
                    Some((level, false)) => format!("{}%", percent(level)),
                    None => "not playing".into(),
                };
                MenuItem::note(format!("{}: {value}", group.name))
            })
            .collect()
    }

    fn mirror_target_name(&self) -> String {
        match self.settings.config.mirror.to.as_str() {
            "" => "second device".into(),
            to => to.into(),
        }
    }

    /// The output devices, ticking the default one.
    pub(super) fn device_items(&self, devices: &[DeviceInfo]) -> Vec<MenuItem> {
        let default = audio::default_output_id(&self.en);
        devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                MenuItem::check(
                    CMD_DEVICE + i as u32,
                    d.name.clone(),
                    Some(&d.id) == default.as_ref(),
                )
            })
            .collect()
    }

    /// The Add app menu for group `g`: apps playing now, the catch-alls, or
    /// an exe file. Returns the chosen app rule.
    pub(super) fn pick_app(&mut self, g: usize) -> Option<AppRule> {
        let playing = self.playing_apps_not_in(g);
        let items = self.add_app_items(g, &playing);
        let owner = self.dialog_owner();
        match ui::show_menu(owner, &items, None) {
            CMD_APP_OTHER => Some(AppRule::Other),
            CMD_APP_FOCUSED => Some(AppRule::Focused),
            CMD_APP_SYSTEM => Some(AppRule::System),
            CMD_APP_BROWSE => ui::choose_exe(owner).map(|p| AppRule::Exe(normalize_exe(&p))),
            id if (CMD_APP..CMD_APP_OTHER).contains(&id) => playing
                .get((id - CMD_APP) as usize)
                .map(|exe| AppRule::for_exe(exe)),
            _ => None,
        }
    }

    /// Exe names of apps playing now that aren't already in group `g`.
    fn playing_apps_not_in(&mut self, g: usize) -> Vec<String> {
        let sessions = audio::sessions(&self.en, &mut self.names);
        let members: Vec<_> = self
            .discord
            .members()
            .iter()
            .map(|m| m.playing().info)
            .collect();
        self.settings
            .config
            .apps_to_offer(g, sessions.iter().map(|s| &s.info).chain(&members))
    }

    fn add_app_items(&self, g: usize, playing: &[String]) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::note("Playing now")];
        if playing.is_empty() {
            items.push(MenuItem::note("Nothing else is playing"));
        }
        for (i, exe) in playing.iter().enumerate() {
            let rule = AppRule::for_exe(exe);
            items.push(MenuItem::action(
                CMD_APP + i as u32,
                self.moving_label(g, &rule, pretty_app(exe)),
            ));
        }
        items.push(MenuItem::Separator);
        let here = &self.settings.config.groups[g].apps;
        for (id, rule) in [
            (CMD_APP_OTHER, AppRule::Other),
            (CMD_APP_FOCUSED, AppRule::Focused),
            (CMD_APP_SYSTEM, AppRule::System),
        ] {
            let already = here.contains(&rule);
            items.push(MenuItem::Item {
                id,
                text: self.moving_label(g, &rule, rule_label(&rule)),
                checked: already,
                enabled: !already,
            });
        }
        items.push(MenuItem::Separator);
        items.push(MenuItem::action(CMD_APP_BROWSE, "Choose an app…"));
        items
    }

    /// `text`, plus which group the app moves from if another has it.
    fn moving_label(&self, g: usize, rule: &AppRule, text: String) -> String {
        match self.settings.config.group_holding(rule, g) {
            Some(other) => format!("{text}  (moves from {})", other.name),
            None => text,
        }
    }
}

/// The device a menu id stands for, where the menu numbered `devices` from `first`.
pub(super) fn picked(id: u32, first: u32, devices: &[DeviceInfo]) -> Option<DeviceInfo> {
    let i = id.checked_sub(first)?;
    devices.get(usize::try_from(i).ok()?).cloned()
}

pub(super) fn open_with(program: &str, arg: &str) {
    let p = wide(program);
    let a = wide(&format!("\"{arg}\""));
    // SAFETY: NUL-terminated wide strings alive for the call; Windows starts
    // the program and keeps no pointers.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            pcwstr(&p),
            pcwstr(&a),
            None,
            SW_SHOWNORMAL,
        );
    }
}
