//! Output devices: switching the default and dual output.
use super::*;

impl App {
    pub(super) fn sinks_and_default() -> (Vec<Sink>, Option<String>) {
        (pulse::sinks(), pulse::default_sink())
    }

    /// The output apps play on: dual output's first device while it's on.
    pub(super) fn current_output(&self, default: Option<&str>) -> Option<String> {
        match &self.dual {
            Some(d) => Some(d.from.name.clone()),
            None => default.map(str::to_string),
        }
    }

    /// The main output and dual output's second device, as the window
    /// names them.
    pub(super) fn output_names(&self) -> OutputNames {
        let (sinks, default) = Self::sinks_and_default();
        let current = self.current_output(default.as_deref());
        let main = current
            .and_then(|c| sinks.iter().find(|s| s.name == c))
            .map_or_else(|| "No output".into(), |s| s.description.clone());
        let chosen = &self.settings.config.mirror.to;
        let mirror_device = match &self.dual {
            Some(d) => Some(d.to.description.clone()),
            None if chosen.is_empty() => None,
            None => Some(
                pick_device(&pulse::devices(&sinks), chosen, None)
                    .map_or_else(|| chosen.clone(), |d| d.name.clone()),
            ),
        };
        OutputNames {
            main,
            mirror_device,
        }
    }

    /// Saves dual output's second device and turns dual output on with it.
    pub(super) fn set_mirror_device(&mut self, name: String) {
        if !self.edit(Edit::SetMirrorDevice(name)) {
            return;
        }
        self.stop_dual();
        self.start_dual(true);
    }

    pub(super) fn start_dual(&mut self, loud: bool) -> bool {
        let (sinks, default) = Self::sinks_and_default();
        let devs = pulse::devices(&sinks);
        let default = default.filter(|d| d != pulse::DUAL_SINK);
        let from = pick_device(&devs, &self.settings.config.mirror.from, default.as_deref());
        let to = pick_device(&devs, &self.settings.config.mirror.to, default.as_deref());
        let (Some(from), Some(to)) = (from, to) else {
            let msg = if self.settings.config.mirror.to.is_empty() {
                "Choose the second device first: click Dual output in Fader's window.".to_string()
            } else {
                format!(
                    "Couldn't find both outputs (from \"{}\", to \"{}\"). Run fader --devices to see their names.",
                    self.settings.config.mirror.from, self.settings.config.mirror.to
                )
            };
            log(&msg);
            if loud {
                notify("Dual output", &msg);
            }
            return false;
        };
        if from.id == to.id {
            if loud {
                notify(
                    "Dual output",
                    &format!(
                        "Both outputs are {}. Choose another second device in Fader's window.",
                        to.name
                    ),
                );
            }
            return false;
        }
        let find = |id: &str| sinks.iter().find(|s| s.name == id).cloned();
        let (Some(from), Some(to)) = (find(&from.id), find(&to.id)) else {
            return false;
        };
        match pulse::start_dual(&from.name, &to.name) {
            Ok(module) => {
                // Everything on the first output moves to the combined one.
                let _ = pulse::set_default_sink(pulse::DUAL_SINK);
                for s in pulse::streams() {
                    if s.sink == from.index
                        && s.owner_module != Some(module)
                        && !self.routed.contains_key(&s.index)
                    {
                        let _ = pulse::move_stream(s.index, pulse::DUAL_SINK);
                    }
                }
                log(format!(
                    "Dual output on: {} and {}",
                    from.description, to.description
                ));
                self.dual = Some(Dual { module, from, to });
                self.apply_mirror_level();
                true
            }
            Err(e) => {
                log(format!("Dual output couldn't start: {e}"));
                if loud {
                    notify("Dual output couldn't start", &e);
                }
                false
            }
        }
    }

    pub(super) fn stop_dual(&mut self) {
        if let Some(d) = self.dual.take() {
            // Back to the first output, before the combined device goes.
            let _ = pulse::set_default_sink(&d.from.name);
            // Streams on the combined device are the ones on no real device.
            let real: HashSet<u32> = pulse::sinks().iter().map(|k| k.index).collect();
            for s in pulse::streams() {
                if s.owner_module != Some(d.module) && !real.contains(&s.sink) {
                    let _ = pulse::move_stream(s.index, &d.from.name);
                }
            }
            pulse::stop_dual(d.module);
            // The second output's own level goes back to what it was.
            let _ = pulse::set_sink_level(&d.to.name, d.to.level);
            let _ = pulse::set_sink_mute(&d.to.name, d.to.muted);
            log("Dual output off");
        }
    }

    /// Makes `name` the output, moving what plays on the old one.
    pub(super) fn set_output(&mut self, name: &str) -> Option<String> {
        let (sinks, default) = Self::sinks_and_default();
        let target = sinks.iter().find(|s| s.name == name)?.clone();
        if self.dual.is_some() {
            // Dual output plays to the new device and the second one.
            if self
                .settings
                .config
                .mirror
                .to
                .eq_ignore_ascii_case(&target.description)
                || self.dual.as_ref().is_some_and(|d| d.to.name == target.name)
            {
                self.stop_dual();
            } else {
                self.stop_dual();
                let _ = pulse::set_default_sink(&target.name);
                self.start_dual(true);
                return Some(target.description);
            }
        }
        let old = default.and_then(|d| sinks.iter().find(|s| s.name == d).map(|s| s.index));
        let _ = pulse::set_default_sink(&target.name);
        for s in self.streams() {
            if Some(s.sink) == old && !self.routed.contains_key(&s.index) {
                let _ = pulse::move_stream(s.index, &target.name);
            }
        }
        log(format!("Output is now {}", target.description));
        Some(target.description)
    }

    pub(super) fn next_output(&mut self) -> Option<String> {
        let (sinks, default) = Self::sinks_and_default();
        let devs = pulse::devices(&sinks);
        let current = self.current_output(default.as_deref());
        let next = next_in_cycle(&devs, &self.settings.config.outputs, current.as_deref())?
            .id
            .clone();
        self.set_output(&next)
    }
}
