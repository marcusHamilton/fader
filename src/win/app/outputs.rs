//! Output devices: switching the default, dual output and per-app routes.
use super::*;
use crate::core::screens::OutputNames;

impl App {
    /// The output devices, and the id of the default one.
    pub(super) fn devices_and_default(&self) -> (Vec<DeviceInfo>, Option<String>) {
        (self.devices(), audio::default_output_id(&self.en))
    }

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
        let (devs, default) = self.devices_and_default();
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
            self.follow.off();
            return;
        }
        let outputs = audio::outputs_with_usb(&self.en);
        let main = audio::default_output_id(&self.en);
        let look = self.follow.look(outputs, main.as_deref());
        for line in look.log {
            log(line);
        }
        let Some(next) = look.switch_to else {
            return;
        };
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
        let gain = self.mirror_level.gain();
        log(format!("Dual output: {} -> {}", from.name, to.name));
        self.mirror = Some(Mirror::start(from.id, to.id, to.name, gain));
        true
    }

    /// The devices dual output copies from and to, as the settings name them.
    pub(super) fn mirror_ends(&self) -> Result<(DeviceInfo, DeviceInfo), MirrorProblem> {
        let (devs, default) = self.devices_and_default();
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
        let (devs, default) = self.devices_and_default();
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
        if self.mirror.is_some() && self.settings.config.mirror.follows_main() {
            self.stop_mirror();
            self.start_mirror(false);
        }
        Some(dev.name.clone())
    }

    /// Makes the per-app output setting ready to use. False if this Windows
    /// doesn't have it, which is logged once.
    fn start_routing(&mut self) -> bool {
        if self.routing.is_some() {
            return true;
        }
        if self.routing_failed {
            return false;
        }
        match PerAppRouting::new() {
            Ok(r) => {
                self.routing = Some(r);
                true
            }
            Err(e) => {
                log(format!(
                    "Per-app output isn't available on this Windows: {e}"
                ));
                self.routing_failed = true;
                false
            }
        }
    }

    /// Logs Windows' two output defaults when either changes, moves the
    /// one for calls off a virtual mixer like Voicemeeter (left over from
    /// before Fader, or taken back at boot), and tells Discord the main
    /// output so its voice can follow.
    pub(super) fn check_defaults(&mut self) {
        let ids = audio::default_ids(&self.en);
        if ids == self.default_ids {
            return;
        }
        let found = audio::defaults(&self.en);
        let name =
            |d: &Option<DeviceInfo>| d.as_ref().map_or("none", |d| d.name.as_str()).to_string();
        log(format!(
            "Windows output: {}; for calls: {}",
            name(&found.main),
            name(&found.calls)
        ));
        if let (Some(main), Some(calls)) = (&found.main, &found.calls) {
            if calls_stranded(Some(main), Some(calls)) {
                match audio::set_calls_output(&main.id) {
                    Ok(()) => log(format!(
                        "Windows' output for calls was {}, a virtual mixer; it's now {}, the main output",
                        calls.name, main.name
                    )),
                    Err(e) => log(format!(
                        "Couldn't move Windows' output for calls off {}: {e}",
                        calls.name
                    )),
                }
            }
        }
        self.default_ids = audio::default_ids(&self.en);
        self.discord.follow_output(found.main);
    }

    /// Looks once at each app's Windows per-app output (Settings > Sound >
    /// Volume mixer). One sent to a virtual mixer like Voicemeeter, left
    /// over from before Fader, plays on the main output again, unless a
    /// `[[route]]` sends it somewhere; where Discord is sent is logged.
    pub(super) fn check_app_outputs(&mut self, list: &[LiveSession]) {
        let present: HashSet<u32> = list.iter().map(|s| s.info.pid).collect();
        self.outputs_checked.retain(|p| present.contains(p));
        let routes = &self.settings.config.routes;
        let new: Vec<&LiveSession> = list
            .iter()
            .filter(|s| !s.info.system && !self.routed.contains_key(&s.info.pid))
            .filter(|s| !routes.iter().any(|r| r.app == s.info.exe))
            .filter(|s| self.outputs_checked.insert(s.info.pid))
            .collect();
        if new.is_empty() || !self.start_routing() {
            return;
        }
        let Some(routing) = &self.routing else {
            return;
        };
        for s in new {
            let Some(id) = routing.get(s.info.pid) else {
                continue;
            };
            let device = audio::device_name(&self.en, &id).unwrap_or(id);
            let exe = &s.info.exe;
            if is_virtual_mixer(&device) {
                match routing.set(s.info.pid, None) {
                    Ok(()) => log(format!(
                        "Windows sent {exe} to {device}, a virtual mixer; it plays on the main output again"
                    )),
                    Err(e) => log(format!(
                        "Couldn't give {exe} the main output back from {device}: {e}"
                    )),
                }
            } else if exe.to_lowercase().starts_with("discord") {
                log(format!(
                    "Windows sends {exe} to {device} (Settings > Sound > Volume mixer), not the main output"
                ));
            }
        }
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
        let nothing_to_do = routes.is_empty() && unroute.is_empty();
        if nothing_to_do || !self.start_routing() {
            return;
        }
        let routes = &self.settings.config.routes;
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
