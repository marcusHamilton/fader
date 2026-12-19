//! The tray menu and the native pickers.
use super::*;

impl App {
    pub(super) fn on_tray_menu(&mut self) {
        let list = audio::sessions(&self.en, &mut self.names);
        let focused = self.front_exe(&list);
        let m = Matcher::new(&self.settings.config.channels);
        let mut items = vec![MenuItem::Item {
            id: CMD_OPEN,
            text: "Open Fader".into(),
            checked: false,
            enabled: true,
        }];
        for (i, ch) in self.settings.config.channels.iter().enumerate() {
            let hit = list
                .iter()
                .find(|s| m.channel_matches(i, &s.info, focused.as_deref()));
            let value = match hit {
                Some(s) => {
                    let (lvl, muted) = s.level();
                    if muted {
                        "muted".into()
                    } else {
                        format!("{}%", (lvl * 100.0).round())
                    }
                }
                None => "not playing".into(),
            };
            items.push(MenuItem::Item {
                id: 0,
                text: format!("{}: {value}", ch.name),
                checked: false,
                enabled: false,
            });
        }
        items.push(MenuItem::Separator);
        let to = if self.settings.config.mirror.to.is_empty() {
            "second device".to_string()
        } else {
            self.settings.config.mirror.to.clone()
        };
        items.push(MenuItem::Item {
            id: CMD_MIRROR,
            text: format!("Dual output to {to}"),
            checked: self.mirror.is_some(),
            enabled: true,
        });
        let devs = self.devices();
        let default = audio::default_output_id(&self.en);
        let dev_items: Vec<MenuItem> = devs
            .iter()
            .enumerate()
            .map(|(i, d)| MenuItem::Item {
                id: CMD_DEVICE + i as u32,
                text: d.name.clone(),
                checked: Some(&d.id) == default.as_ref(),
                enabled: true,
            })
            .collect();
        items.push(MenuItem::Sub {
            text: "Output device".into(),
            items: dev_items,
        });
        items.push(MenuItem::Separator);
        items.push(MenuItem::Item {
            id: CMD_EDIT,
            text: "Edit settings".into(),
            checked: false,
            enabled: true,
        });
        items.push(MenuItem::Item {
            id: CMD_RELOAD,
            text: "Reload settings".into(),
            checked: false,
            enabled: true,
        });
        items.push(MenuItem::Item {
            id: CMD_STARTUP,
            text: "Start with Windows".into(),
            checked: self.settings.config.start_at_login,
            enabled: true,
        });
        items.push(MenuItem::Item {
            id: CMD_LOG,
            text: "Open log folder".into(),
            checked: false,
            enabled: true,
        });
        items.push(MenuItem::Separator);
        items.push(MenuItem::Item {
            id: CMD_QUIT,
            text: "Quit".into(),
            checked: false,
            enabled: true,
        });

        match ui::show_menu(self.hwnd, &items) {
            CMD_OPEN => self.open_flyout(),
            CMD_MIRROR => {
                if self.mirror.is_some() {
                    self.stop_mirror();
                } else {
                    self.start_mirror(true);
                }
                self.update_tip();
            }
            CMD_EDIT => open_with("notepad.exe", &self.settings.path.display().to_string()),
            CMD_RELOAD => self.reload(),
            CMD_STARTUP => {
                let on = !self.settings.config.start_at_login;
                self.edit(Edit::SetStartAtLogin(on));
            }
            CMD_LOG => open_with("explorer.exe", &data_dir().display().to_string()),
            CMD_QUIT => quit(),
            id if id >= CMD_DEVICE => {
                if let Some(d) = devs.get((id - CMD_DEVICE) as usize).cloned() {
                    self.set_output(&d);
                }
            }
            _ => {}
        }
    }

    /// The Add app menu: apps playing now, the catch-alls, or an exe file.
    pub(super) fn pick_app(&mut self, c: usize) -> Option<crate::core::config::AppRule> {
        use crate::core::config::AppRule;
        let list = audio::sessions(&self.en, &mut self.names);
        let mut exes: Vec<String> = Vec::new();
        for s in &list {
            if !s.info.system
                && !exes.contains(&s.info.exe)
                && !self.settings.config.channels[c]
                    .apps
                    .contains(&AppRule::Exe(s.info.exe.clone()))
            {
                exes.push(s.info.exe.clone());
            }
        }
        let owner_of = |rule: &AppRule| -> Option<String> {
            self.settings
                .config
                .channels
                .iter()
                .enumerate()
                .find(|(i, ch)| *i != c && ch.apps.contains(rule))
                .map(|(_, ch)| ch.name.clone())
        };
        let label = |rule: &AppRule, text: String| match owner_of(rule) {
            Some(g) => format!("{text}  (moves from {g})"),
            None => text,
        };
        let mut items = vec![MenuItem::Item {
            id: 0,
            text: "Playing now".into(),
            checked: false,
            enabled: false,
        }];
        if exes.is_empty() {
            items.push(MenuItem::Item {
                id: 0,
                text: "Nothing else is playing".into(),
                checked: false,
                enabled: false,
            });
        }
        for (i, e) in exes.iter().enumerate() {
            items.push(MenuItem::Item {
                id: CMD_APP + i as u32,
                text: label(&AppRule::Exe(e.clone()), pretty_app(e)),
                checked: false,
                enabled: true,
            });
        }
        items.push(MenuItem::Separator);
        let here = &self.settings.config.channels[c].apps;
        for (id, rule) in [
            (CMD_APP_OTHER, AppRule::Other),
            (CMD_APP_FOCUSED, AppRule::Focused),
            (CMD_APP_SYSTEM, AppRule::System),
        ] {
            items.push(MenuItem::Item {
                id,
                text: label(&rule, rule_label(&rule)),
                checked: here.contains(&rule),
                enabled: !here.contains(&rule),
            });
        }
        items.push(MenuItem::Separator);
        items.push(MenuItem::Item {
            id: CMD_APP_BROWSE,
            text: "Choose an app…".into(),
            checked: false,
            enabled: true,
        });
        let owner = self.flyout.as_ref().map(|f| f.hwnd).unwrap_or(self.hwnd);
        match ui::show_menu(owner, &items) {
            CMD_APP_OTHER => Some(AppRule::Other),
            CMD_APP_FOCUSED => Some(AppRule::Focused),
            CMD_APP_SYSTEM => Some(AppRule::System),
            CMD_APP_BROWSE => {
                ui::choose_exe(owner).map(|p| AppRule::Exe(crate::core::mixer::normalize_exe(&p)))
            }
            id if (CMD_APP..CMD_APP_OTHER).contains(&id) => exes
                .get((id - CMD_APP) as usize)
                .map(|e| AppRule::Exe(e.clone())),
            _ => None,
        }
    }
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
