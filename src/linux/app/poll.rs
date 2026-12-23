//! The 1.5 s poll: new apps join their groups, routes and dual output are kept
//! right, and Discord is caught up with.

use super::*;

impl App {
    /// Runs every 1.5 s: starting levels for newly opened apps, device
    /// routes, update checks, and keeping dual output and the window current.
    pub(super) fn poll(&mut self) {
        self.next_poll = Instant::now() + POLL;
        let (updater, settings) = (&mut self.updater, &self.settings);
        let next = updater.poll(|| update_source_for(settings));
        self.update_next(next);
        let list = self.streams();
        let present: HashSet<u32> = list.iter().map(|s| s.index).collect();
        self.set_start_levels(&list);
        self.seen.retain(|i| present.contains(i));
        self.front_exe(&list);
        self.apply_routes(&list);
        self.routed.retain(|i, _| present.contains(i));
        self.stop_dual_if_unplugged();
        self.follow_headphones();
        self.poll_discord(false);
        if self.levels.due(Instant::now()) {
            self.save_levels();
        }
        let busy = self
            .win
            .as_ref()
            .is_some_and(|w| w.ctl.drag.is_some() || w.ctl.page != Page::Mixer);
        if !busy {
            self.refresh_window();
        }
    }

    /// Keeps the Discord link as the settings ask and shows what it has to
    /// say. The window redraws on the next poll, as for apps.
    pub(super) fn poll_discord(&mut self, again: bool) {
        let config = &self.settings.config.discord;
        self.discord
            .sync(config, &self.settings.path, linux_update::fetch, again);
        self.discord.follow_output(self.main_output());
        let news = self
            .discord
            .catch_up(&self.settings.config, &mut self.levels);
        for line in news.log {
            log(line);
        }
        for line in news.popups {
            notify("Discord", &line);
        }
    }

    /// Apps that just started join their group at its current level.
    pub(super) fn set_start_levels(&mut self, list: &[Stream]) {
        if std::mem::take(&mut self.keep_playing_levels) {
            self.seen.extend(list.iter().map(|s| s.index));
            return;
        }
        let groups = &self.settings.config.groups;
        let matcher = Matcher::new(groups);
        for stream in list {
            if !self.seen.insert(stream.index) {
                continue;
            }
            let Some(start) = self.levels.start_for(groups, &matcher, &stream.info) else {
                continue;
            };
            let _ = pulse::set_stream_level(stream.index, start.level);
            let _ = pulse::set_stream_mute(stream.index, start.muted);
            log(start.describe(&stream.info.exe));
        }
    }

    /// Sends apps with a [[route]] to their device, once per stream.
    pub(super) fn apply_routes(&mut self, list: &[Stream]) {
        if self.settings.config.routes.is_empty() {
            return;
        }
        let devices = pulse::devices(&pulse::sinks());
        for stream in list.iter().filter(|s| !s.info.system) {
            let route = self
                .settings
                .config
                .routes
                .iter()
                .find(|r| r.app == stream.info.exe);
            let Some(device) = route.and_then(|r| pick_device(&devices, &r.device, None)) else {
                continue;
            };
            if self.routed.get(&stream.index) == Some(&device.id) {
                continue;
            }
            match pulse::move_stream(stream.index, &device.id) {
                Ok(()) => {
                    log(format!("{} now plays on {}", stream.info.exe, device.name));
                    self.routed.insert(stream.index, device.id.clone());
                }
                // Tried again next poll; logged once per app and device.
                Err(e) => {
                    if self
                        .route_failures
                        .insert((stream.info.exe.clone(), device.id.clone()))
                    {
                        log(format!(
                            "Couldn't send {} to {}: {e}",
                            stream.info.exe, device.name
                        ));
                    }
                }
            }
        }
    }

    /// The combined device goes if one of its outputs is unplugged.
    pub(super) fn stop_dual_if_unplugged(&mut self) {
        let Some(dual) = &self.dual else {
            return;
        };
        let sinks = pulse::sinks();
        let plugged = |name: &str| sinks.iter().any(|s| s.name == name);
        if plugged(&dual.to.name) && plugged(&dual.from.name) {
            return;
        }
        log("An output for dual output went away; turning it off");
        self.stop_dual();
        notify("Dual output stopped", "One of its outputs was unplugged.");
    }
}
