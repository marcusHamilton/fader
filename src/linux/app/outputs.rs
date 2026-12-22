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
        let (sinks, default) = Self::sinks_and_default();
        let main = self.current_output(default.as_deref());
        let outputs = pulse::devices(&sinks)
            .into_iter()
            .zip(sinks.iter().map(|s| s.usb))
            .collect();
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
        if let Some(name) = self.set_output(&next.id) {
            if self.settings.config.osd {
                osd("Output", &name, None);
            }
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

    /// Returns false (and says why) if it couldn't start.
    pub(super) fn start_dual(&mut self, loud: bool) -> bool {
        let started = self
            .dual_ends()
            .and_then(|(from, to)| self.combine(from, to));
        if let Err(msg) = &started {
            log(msg);
            if loud {
                notify("Dual output", msg);
            }
        }
        started.is_ok()
    }

    /// The real outputs dual output plays on, as the settings name them.
    fn dual_ends(&self) -> Result<(Sink, Sink), String> {
        let mirror = &self.settings.config.mirror;
        if mirror.to.is_empty() {
            return Err(
                "Choose the second device first: click Dual output in Fader's window.".into(),
            );
        }
        let (sinks, default) = Self::sinks_and_default();
        let devs = pulse::devices(&sinks);
        let default = default.filter(|d| d != pulse::DUAL_SINK);
        let sink = |wanted: &str| {
            pick_device(&devs, wanted, default.as_deref())
                .and_then(|d| sinks.iter().find(|s| s.name == d.id))
                .cloned()
        };
        let (Some(from), Some(to)) = (sink(&mirror.from), sink(&mirror.to)) else {
            return Err(format!(
                "Couldn't find both outputs (from \"{}\", to \"{}\"). Run fader --devices to see their names.",
                mirror.from, mirror.to
            ));
        };
        if from.name == to.name {
            return Err(format!(
                "Both outputs are {}. Choose another second device in Fader's window.",
                to.description
            ));
        }
        Ok((from, to))
    }

    /// Makes the combined output and moves what's playing on `from` to it.
    fn combine(&mut self, from: Sink, to: Sink) -> Result<(), String> {
        let module = pulse::start_dual(&from.name, &to.name)
            .map_err(|e| format!("Dual output couldn't start: {e}"))?;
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
        Ok(())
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
        // With dual output on, the real main output is the one it copies from.
        let old_main = match &self.dual {
            Some(d) => Some(d.from.name.clone()),
            None => default.clone(),
        };
        let devs = pulse::devices(&sinks);
        let mirror = &self.settings.config.mirror;
        let swap = mirror_after_switch(
            &devs,
            (&mirror.from, &mirror.to),
            devs.iter().find(|d| Some(&d.id) == old_main.as_ref()),
            &DeviceInfo {
                id: target.name.clone(),
                name: target.description.clone(),
            },
        );
        if let Some(second) = swap {
            // The old main output becomes dual output's second device.
            log(format!("Dual output now also plays on {second}"));
            self.edit(Edit::SetMirrorDevice(second));
        }
        // Stopping dual output puts what played through it back on the old
        // main output, so that's where apps are moved from.
        let was_dual = self.dual.is_some();
        if was_dual {
            self.stop_dual();
        }
        let old = old_main.and_then(|d| sinks.iter().find(|s| s.name == d).map(|s| s.index));
        let _ = pulse::set_default_sink(&target.name);
        for s in self.streams() {
            if Some(s.sink) == old && !self.routed.contains_key(&s.index) {
                let _ = pulse::move_stream(s.index, &target.name);
            }
        }
        if was_dual && self.dual_target_isnt(&target) {
            // Dual output plays to the new device and the second one, taking
            // along what now plays on the new device.
            self.start_dual(true);
        }
        log(format!("Output is now {}", target.description));
        Some(target.description)
    }

    /// Whether dual output's second device, as saved, is another device
    /// than `main`, so dual output can go on playing to both.
    fn dual_target_isnt(&self, main: &Sink) -> bool {
        let (sinks, _) = Self::sinks_and_default();
        pick_device(
            &pulse::devices(&sinks),
            &self.settings.config.mirror.to,
            None,
        )
        .is_some_and(|d| d.id != main.name)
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
