//! Output devices: switching the default, dual output and per-app routes.
use super::*;
use crate::core::screens::OutputNames;

impl App {
    pub(super) fn devices(&self) -> Vec<DeviceInfo> {
        audio::outputs(&self.en)
            .map(|v| v.into_iter().map(|(i, _)| i).collect())
            .unwrap_or_default()
    }

    pub(super) fn device_list_text(devs: &[DeviceInfo]) -> String {
        devs.iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The main output and dual output's second device, as the window
    /// names them.
    pub(super) fn output_names(&self) -> OutputNames {
        let devs = self.devices();
        let default = audio::default_output_id(&self.en);
        let main = devs
            .iter()
            .find(|d| Some(&d.id) == default.as_ref())
            .map_or_else(|| "No output".into(), |d| short(&d.name));
        let chosen = &self.settings.config.mirror.to;
        let mirror_device = match &self.mirror {
            Some(m) => Some(short(&m.to_name)),
            None if chosen.is_empty() => None,
            None => Some(
                pick_device(&devs, chosen, default.as_deref())
                    .map_or_else(|| chosen.clone(), |d| short(&d.name)),
            ),
        };
        OutputNames {
            main,
            mirror_device,
        }
    }

    /// The devices dual output can copy to: all but the main output.
    pub(super) fn mirror_device_choices(&self) -> Vec<DeviceInfo> {
        let default = audio::default_output_id(&self.en);
        let mut devices = self.devices();
        devices.retain(|d| Some(&d.id) != default.as_ref());
        devices
    }

    /// The menu items for `devices`, ticking dual output's second device.
    pub(super) fn mirror_device_items(&self, devices: &[DeviceInfo]) -> Vec<MenuItem> {
        let chosen = pick_device(devices, &self.settings.config.mirror.to, None);
        devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                MenuItem::check(
                    CMD_MIRROR_DEVICE + i as u32,
                    d.name.clone(),
                    chosen.is_some_and(|c| c.id == d.id),
                )
            })
            .collect()
    }

    /// Saves dual output's second device and turns dual output on with it.
    pub(super) fn set_mirror_device(&mut self, name: String) {
        if !self.edit(Edit::SetMirrorDevice(name)) {
            return;
        }
        self.stop_mirror();
        self.start_mirror(true);
        self.update_tip();
    }

    /// Starts dual output as the settings ask: now, or once a device that
    /// isn't plugged in yet (Bluetooth, a USB dock) turns up.
    pub(super) fn start_mirror_when_ready(&mut self) {
        match self.mirror_ends() {
            Err(MirrorProblem::Missing(why)) if !self.settings.config.mirror.to.is_empty() => {
                log(format!("Dual output waits for its devices: {why}"));
                self.mirror_waiting = true;
            }
            _ => {
                self.start_mirror(false);
            }
        }
    }

    /// With Follow headphones on, switches to headphones just plugged in or
    /// switched on, and back to the last other output when they're unplugged
    /// or switched off.
    pub(super) fn follow_headphones(&mut self) {
        if !self.settings.config.follow_headphones {
            // Starts fresh when turned on, so it learns what's plugged in first.
            self.follower = HeadphoneFollower::default();
            self.headsets.want(Vec::new());
            return;
        }
        let outputs = audio::outputs_with_usb(&self.en);
        let main = audio::default_output_id(&self.en);
        let seen = headset::for_following(&mut self.headsets, outputs);
        for line in self.headsets.take_log() {
            log(line);
        }
        self.follower.already_there(&seen.quiet);
        self.follower.back_again(&seen.woke);
        let score = |d: &DeviceInfo| headset::phones_score(&seen.headsets, d);
        let Some(next) = self
            .follower
            .next_main(&seen.present, main.as_deref(), score)
            .cloned()
        else {
            return;
        };
        log(format!("Follow headphones: switching to {}", next.name));
        if let Some(name) = self.set_output(&next) {
            self.message("Output", &short(&name));
            self.refresh_flyout();
        }
    }

    /// Returns false (and says why) if it couldn't start.
    pub(super) fn start_mirror(&mut self, loud: bool) -> bool {
        self.mirror_waiting = false;
        let (from, to) = match self.mirror_ends() {
            Ok(ends) => ends,
            Err(MirrorProblem::Missing(msg)) => {
                self.tray.notify("Dual output didn't start", &msg, true);
                log(msg);
                return false;
            }
            Err(MirrorProblem::SameDevice(msg)) => {
                if loud {
                    self.message("Dual output", "Same device");
                }
                self.tray.notify("Dual output didn't start", &msg, false);
                return false;
            }
        };
        let gain = if self.mirror_muted {
            0.0
        } else {
            self.mirror_level as f32 / 100.0
        };
        log(format!("Dual output: {} -> {}", from.name, to.name));
        self.mirror = Some(Mirror::start(from.id, to.id, to.name, gain));
        true
    }

    /// The devices dual output copies from and to, as the settings name them.
    pub(super) fn mirror_ends(&self) -> Result<(DeviceInfo, DeviceInfo), MirrorProblem> {
        let devs = self.devices();
        let default = audio::default_output_id(&self.en);
        let cfg = &self.settings.config.mirror;
        let find = |wanted: &str| {
            pick_device(&devs, wanted, default.as_deref())
                .cloned()
                .ok_or_else(|| {
                    MirrorProblem::Missing(format!(
                        "No output device matches \"{wanted}\". Devices: {}",
                        Self::device_list_text(&devs)
                    ))
                })
        };
        if cfg.to.is_empty() {
            return Err(MirrorProblem::Missing(
                "Choose the second device first: click Dual output in Fader's window.".into(),
            ));
        }
        let (from, to) = (find(&cfg.from)?, find(&cfg.to)?);
        if from.id == to.id {
            return Err(MirrorProblem::SameDevice(format!(
                "{} is already the main output, so there's nothing to copy it to.",
                to.name
            )));
        }
        Ok((from, to))
    }

    pub(super) fn stop_mirror(&mut self) {
        self.mirror_waiting = false;
        if let Some(m) = self.mirror.take() {
            m.stop();
            log("Dual output off");
        }
    }

    pub(super) fn next_output(&mut self) -> Option<String> {
        let devs = self.devices();
        let default = audio::default_output_id(&self.en);
        let Some(next) =
            next_in_cycle(&devs, &self.settings.config.outputs, default.as_deref()).cloned()
        else {
            self.tray.notify(
                "Output switch",
                "None of the devices in [outputs] cycle are plugged in.",
                true,
            );
            return None;
        };
        self.set_output(&next)
    }

    pub(super) fn set_output(&mut self, dev: &DeviceInfo) -> Option<String> {
        let devs = self.devices();
        let old_id = audio::default_output_id(&self.en);
        let old_main = devs.iter().find(|d| Some(&d.id) == old_id.as_ref());
        let mirror = &self.settings.config.mirror;
        let swap = mirror_after_switch(&devs, (&mirror.from, &mirror.to), old_main, dev);
        if let Err(e) = audio::set_default_output(&dev.id) {
            log(format!("Couldn't switch output to {}: {e}", dev.name));
            self.message("Output", "Couldn't switch");
            return None;
        }
        log(format!("Default output is now {}", dev.name));
        if let Some(name) = swap {
            // The old main output becomes dual output's second device.
            log(format!("Dual output now also plays on {name}"));
            self.edit(Edit::SetMirrorDevice(name));
        }
        // A copy of "the default device" has to follow it to the new one.
        if self.mirror.is_some()
            && self
                .settings
                .config
                .mirror
                .from
                .eq_ignore_ascii_case("default")
        {
            self.stop_mirror();
            self.start_mirror(false);
        }
        Some(dev.name.clone())
    }

    /// Gives back the Windows default to apps whose route was taken out.
    pub(super) fn unroute_removed(&mut self) {
        let keep: HashSet<String> = self
            .settings
            .config
            .routes
            .iter()
            .map(|r| r.app.clone())
            .collect();
        let drop: Vec<u32> = self
            .routed
            .iter()
            .filter(|(_, (exe, _))| !keep.contains(exe))
            .map(|(p, _)| *p)
            .collect();
        for pid in drop {
            if let Some(r) = &self.routing {
                let _ = r.set(pid, None);
            }
            self.routed.remove(&pid);
        }
    }

    /// Sends apps with a `[[route]]` to their device, and gives apps whose
    /// route was taken out the default device back.
    pub(super) fn route_apps(&mut self, list: &[LiveSession]) {
        let routes = &self.settings.config.routes;
        let unroute: Vec<&LiveSession> = list
            .iter()
            .filter(|s| self.ever_routed.contains(&s.info.exe))
            .filter(|s| !routes.iter().any(|r| r.app == s.info.exe))
            .collect();
        if (routes.is_empty() && unroute.is_empty()) || self.routing_failed {
            return;
        }
        if self.routing.is_none() {
            match PerAppRouting::new() {
                Ok(r) => self.routing = Some(r),
                Err(e) => {
                    log(format!(
                        "Per-app output isn't available on this Windows: {e}"
                    ));
                    self.routing_failed = true;
                    return;
                }
            }
        }
        let Some(routing) = &self.routing else {
            return;
        };
        let mut changed = false;
        for s in unroute {
            if routing.set(s.info.pid, None).is_ok() {
                log(format!("{} plays on the default device again", s.info.exe));
                self.ever_routed.remove(&s.info.exe);
                changed = true;
            }
        }
        let devs = self.devices();
        for s in list.iter().filter(|s| !s.info.system) {
            let Some(route) = routes.iter().find(|r| r.app == s.info.exe) else {
                continue;
            };
            let Some(dev) = pick_device(&devs, &route.device, None) else {
                continue;
            };
            // Already there, unless the route now names another device.
            if self
                .routed
                .get(&s.info.pid)
                .is_some_and(|(_, d)| *d == dev.id)
            {
                continue;
            }
            if let Err(e) = routing.set(s.info.pid, Some(&dev.id)) {
                // Tried again next poll; logged once per app and device.
                if self
                    .route_failures
                    .insert((s.info.exe.clone(), dev.id.clone()))
                {
                    log(format!("Couldn't send {} to {}: {e}", s.info.exe, dev.name));
                }
                continue;
            }
            log(format!("{} now plays on {}", s.info.exe, dev.name));
            self.routed
                .insert(s.info.pid, (s.info.exe.clone(), dev.id.clone()));
            changed |= self.ever_routed.insert(s.info.exe.clone());
        }
        let pids: HashSet<u32> = list.iter().map(|s| s.info.pid).collect();
        self.routed.retain(|p, _| pids.contains(p));
        if changed {
            save_ever_routed(&self.ever_routed);
        }
    }
}

/// Device names are long ("Speakers (Realtek(R) Audio)"); the part before
/// the brackets is usually what people call it.
pub(super) fn short(name: &str) -> String {
    name.split(" (").next().unwrap_or(name).to_string()
}

fn ever_routed_file() -> PathBuf {
    data_dir().join("routed-apps.txt")
}

pub(super) fn load_ever_routed() -> HashSet<String> {
    std::fs::read_to_string(ever_routed_file())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

fn save_ever_routed(apps: &HashSet<String>) {
    let mut list: Vec<&String> = apps.iter().collect();
    list.sort();
    let text: String = list.iter().map(|a| format!("{a}\n")).collect();
    let _ = std::fs::write(ever_routed_file(), text);
}

/// Why dual output can't start.
pub(super) enum MirrorProblem {
    /// A device the settings name isn't plugged in, or none is chosen.
    Missing(String),
    /// Both ends are the same device, which would loop the sound.
    SameDevice(String),
}
