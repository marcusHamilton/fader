//! Fader on Linux. It runs in the background like on Windows: hotkeys (on
//! X11), per-app levels and dual output through the sound server, and the
//! same window. On Wayland, where apps can't grab keys, the desktop's own
//! keyboard shortcuts run `fader do "up Everything"` instead.

use crate::core::config::{Action, AppRule, Target};
use crate::core::controller::percent;
use crate::core::controller::{Page, Pick, UiCmd};
use crate::core::devices::{
    mirror_after_switch, next_in_cycle, pick_device, DeviceInfo, HeadphoneFollower,
};
use crate::core::discord::{Discord, Member};
use crate::core::edit::{rule_label, Edit};
use crate::core::headset::{self, HeadsetWatch};
use crate::core::hotkey::Hotkey;
use crate::core::mixer::{is_shell_app, GroupLevels, Matcher};
use crate::core::screens::{self, apply_action, level_text, OutputNames, Playing};
use crate::core::settings::SettingsFile;
use crate::core::update;
use crate::core::view::{pretty_app, MirrorView, Notice, PickItem, PickerView, Screen, Slot};
use crate::linux::ipc::{self, Request};
use crate::linux::pulse::{self, Sink, Stream};
use crate::linux::update as linux_update;
use crate::linux::util::{self, log};
use crate::linux::window::{desktop_theme, UiWindow};
use crate::linux::x11::{exe_of, X11};
use crate::skia::Fonts;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;

mod actions;
mod cli;
mod desktop;
mod outputs;
mod ui;
mod updates;
use updates::update_source_for;

use cli::cli;
use desktop::*;

const POLL: Duration = Duration::from_millis(1500);
const SYSTEM_LABEL: &str = crate::core::edit::SYSTEM_SOUNDS;

/// Things that happen on other threads and reach the app.
pub enum Msg {
    /// A grabbed X11 key: keycode, modifier state, and whether it's a repeat.
    Key(u8, u16, bool),
    Request(Request),
    /// A file dialog closed: export (true) or import, and the file picked.
    File(bool, Option<String>),
    /// An update check finished.
    Checked(Result<Option<update::Manifest>, String>),
    /// An update was downloaded, checked and put in place (or not).
    Installed(Result<PathBuf, String>),
}

type Post = Arc<dyn Fn(Msg) + Send + Sync>;

/// Dual output that's on: the combined device and what it plays to.
struct Dual {
    module: u32,
    from: Sink,
    to: Sink,
}

/// A choice on a list page.
#[derive(Clone)]
enum Choice {
    Device(String),
    Rule(AppRule),
}

struct App {
    settings: SettingsFile,
    levels: GroupLevels,
    follower: HeadphoneFollower,
    /// Routes that failed, logged once each.
    route_failures: HashSet<(String, String)>,
    /// Asks known headsets' dongles whether the headset is on.
    headsets: HeadsetWatch,
    /// Streams already given their group's start level.
    seen: HashSet<u32>,
    /// Streams moved by a route, and where to.
    routed: HashMap<u32, String>,
    /// The last app in front that wasn't the desktop itself.
    front: Option<String>,
    x11: Option<X11>,
    /// Hotkeys in config order, and whether they're grabbed now.
    keys: Vec<Hotkey>,
    grabbed: bool,
    dual: Option<Dual>,
    mirror_level: u8,
    mirror_muted: bool,
    win: Option<UiWindow>,
    fonts: Option<Fonts>,
    choices: Vec<Choice>,
    notice: Option<Notice>,
    /// The streams being dragged, read once at the start of a drag.
    drag: Option<(usize, Vec<u32>, Vec<Member>)>,
    /// People in your Discord voice channel, through your own Discord app.
    discord: Discord,
    send: Post,
    next_poll: Instant,
    updater: update::Updater,
    want_window: bool,
    quit: bool,
}

pub fn run(args: Vec<String>) -> i32 {
    if args.iter().any(|a| a != "--background" && a != "--updated") {
        return cli(&args);
    }
    let background = args.iter().any(|a| a == "--background");
    let updated = args.iter().any(|a| a == "--updated");
    let sock = util::socket_path();
    if updated {
        wait_for_old_copy(&sock);
    }
    if ipc::send(&sock, "ping").is_ok() {
        // Already running: show its window instead of starting again.
        if !background {
            let _ = ipc::send(&sock, "open");
        }
        return 0;
    }
    let event_loop = window_event_loop();
    let (send, headless) = message_channel(&event_loop);
    let serving = send.clone();
    if let Err(e) = ipc::serve(&sock, move |r| serving(Msg::Request(r))) {
        log(format!(
            "Couldn't open the command socket {}: {e}",
            sock.display()
        ));
        if e.kind() == std::io::ErrorKind::AddrInUse {
            return 0;
        }
    }
    let mut app = App::new(send);
    app.want_window = !background;
    if updated {
        notify("Fader updated", &update::version_text());
    }
    let code = match (event_loop, headless) {
        (Ok(event_loop), _) => {
            if let Err(e) = event_loop.run_app(&mut app) {
                log(format!("The window loop stopped: {e}"));
            }
            0
        }
        (Err(_), Some(messages)) => {
            app.run_headless(&messages);
            0
        }
        (Err(_), None) => 1,
    };
    app.shutdown();
    let _ = std::fs::remove_file(&sock);
    code
}

/// Started by an update: gives the old copy up to 10 s to exit.
fn wait_for_old_copy(sock: &Path) {
    for _ in 0..50 {
        if ipc::send(sock, "ping").is_err() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The window's event loop, or why there can't be one. A missing display
/// library panics inside winit; Fader then runs without the window.
fn window_event_loop() -> Result<EventLoop<Msg>, String> {
    let no_display =
        std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none();
    if no_display {
        return Err("no display found (DISPLAY and WAYLAND_DISPLAY aren't set)".into());
    }
    std::panic::catch_unwind(|| EventLoop::<Msg>::with_user_event().build())
        .map_err(|_| "a display library is missing (libxkbcommon-x11)".to_string())
        .and_then(|built| built.map_err(|e| e.to_string()))
}

/// How the socket and timers reach the app: through the window's event loop,
/// or without a window through a plain channel the app reads itself.
fn message_channel(
    event_loop: &Result<EventLoop<Msg>, String>,
) -> (Post, Option<mpsc::Receiver<Msg>>) {
    match event_loop {
        Ok(event_loop) => {
            let proxy: EventLoopProxy<Msg> = event_loop.create_proxy();
            let send: Post = Arc::new(move |m| {
                let _ = proxy.send_event(m);
            });
            (send, None)
        }
        Err(e) => {
            log(format!(
                "Running without a window: {e}. `fader do` still works."
            ));
            let (tx, rx) = mpsc::channel();
            let tx = std::sync::Mutex::new(tx);
            let send: Post = Arc::new(move |m| {
                if let Ok(tx) = tx.lock() {
                    let _ = tx.send(m);
                }
            });
            (send, Some(rx))
        }
    }
}

impl App {
    /// Without a window: handles messages and polls until told to quit.
    fn run_headless(&mut self, messages: &mpsc::Receiver<Msg>) {
        while !self.quit {
            let wait = self.next_poll.saturating_duration_since(Instant::now());
            match messages.recv_timeout(wait) {
                Ok(m) => self.on_msg(m, None),
                Err(mpsc::RecvTimeoutError::Timeout) => self.poll(),
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

impl App {
    fn new(send: Post) -> App {
        let (settings, err) = SettingsFile::open(util::config_path());
        let x11 = X11::connect();
        if let Some(x) = &x11 {
            let s = send.clone();
            x.listen(move |code, state, repeat| s(Msg::Key(code, state, repeat)));
        } else {
            log("Not on X11, so hotkeys come from desktop shortcuts running: fader do \"...\"");
        }
        let mut app = App {
            mirror_level: settings.config.mirror.volume,
            settings,
            levels: GroupLevels::default(),
            follower: HeadphoneFollower::default(),
            route_failures: HashSet::new(),
            headsets: HeadsetWatch::new(crate::linux::headset::open),
            seen: HashSet::new(),
            routed: HashMap::new(),
            front: None,
            x11,
            keys: Vec::new(),
            grabbed: false,
            dual: None,
            mirror_muted: false,
            win: None,
            fonts: None,
            choices: Vec::new(),
            notice: None,
            drag: None,
            discord: Discord::default(),
            send,
            next_poll: Instant::now(),
            updater: update::Updater::default(),
            want_window: false,
            quit: false,
        };
        log(format!(
            "Fader {} started, settings in {}",
            env!("CARGO_PKG_VERSION"),
            app.settings.path.display()
        ));
        if let Some(e) = err {
            log(format!("Settings problem: {e}"));
            notify(
                "Fader settings have a problem",
                &e.lines().take(3).collect::<Vec<_>>().join("\n"),
            );
        } else {
            app.sync_startup();
        }
        pulse::listen_for_changes();
        // A combined device left from a crash would otherwise stay the default.
        if let Some(m) = pulse::dual_module() {
            pulse::stop_dual(m);
        }
        app.grab_keys();
        if app.settings.config.mirror.enabled {
            app.start_dual(false);
        }
        app.poll();
        app
    }

    fn shutdown(&mut self) {
        self.release_keys();
        self.stop_dual();
        pulse::stop_listening();
        self.win = None;
        log("Fader stopped");
    }

    /// Runs every 1.5 s: starting levels for newly opened apps, device
    /// routes, update checks, and keeping dual output and the window current.
    fn poll(&mut self) {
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
    fn poll_discord(&mut self, again: bool) {
        let config = &self.settings.config.discord;
        self.discord
            .sync(config, &self.settings.path, linux_update::fetch, again);
        let (news, lines) = self.discord.take_news();
        for line in lines {
            log(line);
        }
        for line in news {
            notify("Discord", &line);
        }
        // Someone joining takes their group's level, as an app that starts does.
        let joined = self.discord.take_joined();
        for (m, level, muted) in
            screens::discord_start_levels(&self.settings.config, &self.levels, joined)
        {
            log(format!(
                "Discord: {} joined; set to their group's {}%",
                m.shown,
                percent(level)
            ));
            self.discord.set(&m, level, muted);
        }
        // A volume or mute changed in Discord itself becomes its group's
        // level, so the slider shows it and the next hotkey step starts there.
        let changed = self.discord.take_changed();
        let _ = screens::adopt_discord_levels(&self.settings.config, &mut self.levels, &changed);
        for m in &changed {
            log(format!(
                "Discord: {} is at {}%{} in Discord",
                m.shown,
                (m.level * 100.0).round(),
                if m.muted { ", muted" } else { "" }
            ));
        }
    }

    /// Apps that just started join their group at its current level.
    fn set_start_levels(&mut self, list: &[Stream]) {
        let matcher = Matcher::new(&self.settings.config.groups);
        for stream in list {
            if !self.seen.insert(stream.index) {
                continue;
            }
            let Some(g) = matcher.named_group(&stream.info) else {
                continue;
            };
            let group = &self.settings.config.groups[g];
            let Some((level, muted)) = self.levels.start_level(group, g) else {
                continue;
            };
            let _ = pulse::set_stream_level(stream.index, level);
            let _ = pulse::set_stream_mute(stream.index, muted);
            log(format!(
                "{} started; joined {} at {}%",
                stream.info.exe,
                group.name,
                percent(level)
            ));
        }
    }

    /// Sends apps with a [[route]] to their device, once per stream.
    fn apply_routes(&mut self, list: &[Stream]) {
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
    fn stop_dual_if_unplugged(&mut self) {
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

    fn on_msg(&mut self, m: Msg, el: Option<&ActiveEventLoop>) {
        match m {
            Msg::Key(code, state, repeat) => self.on_key(code, state, repeat),
            Msg::File(export, path) => {
                if let Some(p) = path {
                    self.notice = Some(if export {
                        self.export_to(&p)
                    } else {
                        self.import_from(&p)
                    });
                    self.refresh_window();
                }
            }
            m @ (Msg::Checked(_) | Msg::Installed(_)) => self.on_update(m),
            Msg::Request(r) => {
                let answer = self.on_request(&r.line, el);
                let _ = r.reply.send(answer);
            }
        }
    }

    fn on_request(&mut self, line: &str, el: Option<&ActiveEventLoop>) -> String {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        match verb {
            "ping" => "pong".into(),
            "open" => match el {
                Some(el) => {
                    self.open_window(el);
                    "ok".into()
                }
                None => "There's no display to show the window on.".into(),
            },
            "quit" => {
                self.quit = true;
                "ok".into()
            }
            "reload" => {
                self.reload();
                "ok".into()
            }
            "do" => match crate::core::config::parse_actions(rest, &self.settings.config.groups) {
                Ok(actions) => self.run_actions(&actions),
                Err(e) => format!("error: {e}"),
            },
            _ => format!("error: unknown command \"{verb}\""),
        }
    }

    fn sync_startup(&self) {
        if self.settings.config.start_at_login != util::startup_enabled() {
            util::set_startup(self.settings.config.start_at_login);
        }
    }

    fn reload(&mut self) {
        let mirror_changed = match self.settings.reload() {
            Ok(changed) => changed,
            Err(e) => {
                log(format!("Settings problem, keeping the old ones: {e}"));
                notify(
                    "Settings not reloaded",
                    &e.lines().take(3).collect::<Vec<_>>().join("\n"),
                );
                return;
            }
        };
        self.release_keys();
        self.levels.clear();
        self.routed.clear();
        self.grab_keys();
        if mirror_changed {
            self.mirror_level = self.settings.config.mirror.volume;
            self.stop_dual();
            if self.settings.config.mirror.enabled {
                self.start_dual(false);
            }
        }
        self.sync_startup();
        self.poll_discord(true);
        self.poll();
        self.refresh_window();
        log("Settings reloaded");
    }

    /// Saves a change made in the window (core::settings guards the file)
    /// and puts it to use. Returns false if it was refused; the window then
    /// says why.
    fn edit(&mut self, e: Edit) -> bool {
        let deleting = matches!(e, Edit::Delete(_));
        let added = matches!(e, Edit::AddGroup);
        // The Discord link follows its switch at once, so off and on again
        // quickly still tries again.
        let discord = match e {
            Edit::SetDiscord(on) => Some(on),
            Edit::SetDiscordApp(_) => Some(true),
            _ => None,
        };
        let saved = match self.settings.save_edit(e) {
            Ok(s) => s,
            Err(msg) => {
                self.error(msg);
                return false;
            }
        };
        if deleting {
            self.levels.clear();
        }
        let recording = self.win.as_ref().is_some_and(|w| w.ctl.recording.is_some());
        self.release_keys();
        if !recording {
            self.grab_keys();
        }
        if let Some(w) = &mut self.win {
            w.ctl.error = saved.notice;
            if let (true, Some(c)) = (added, saved.shown) {
                w.ctl.page = Page::Group(c);
            }
        }
        self.sync_startup();
        log("Settings saved from the window");
        if let Some(again) = discord {
            self.poll_discord(again);
        }
        true
    }

    fn error(&mut self, msg: String) {
        match &mut self.win {
            Some(w) => w.ctl.error = Some(msg),
            None => log(msg),
        }
    }
}

impl ApplicationHandler<Msg> for App {
    fn new_events(&mut self, _el: &ActiveEventLoop, cause: StartCause) {
        if matches!(cause, StartCause::ResumeTimeReached { .. }) {
            self.poll();
        }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.want_window {
            self.want_window = false;
            self.open_window(el);
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, m: Msg) {
        self.on_msg(m, Some(el));
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        if self.win.as_ref().map(|w| w.id()) != Some(id) {
            return;
        }
        if matches!(ev, WindowEvent::CloseRequested) {
            self.close_window();
            return;
        }
        let out = match (&mut self.win, &self.fonts) {
            (Some(w), Some(f)) => w.handle(&ev, f),
            _ => None,
        };
        let Some(out) = out else { return };
        let mut refresh = false;
        for c in out.cmds {
            refresh |= self.run_ui(c);
        }
        if out.close {
            self.close_window();
        } else if refresh {
            self.refresh_window();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.quit {
            el.exit();
        } else {
            el.set_control_flow(ControlFlow::WaitUntil(self.next_poll));
        }
    }
}
