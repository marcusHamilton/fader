//! Fader on Linux. It runs in the background like on Windows: hotkeys (on
//! X11), per-app levels and dual output through the sound server, and the
//! same window. On Wayland, where apps can't grab keys, the desktop's own
//! keyboard shortcuts run `fader do "up Everything"` instead.

use crate::core::config::{Action, AppRule, Target};
use crate::core::controller::{Page, Pick, UiCmd};
use crate::core::devices::{next_in_cycle, pick_device};
use crate::core::edit::{rule_label, Edit};
use crate::core::hotkey::Hotkey;
use crate::core::mixer::{is_shell_app, ChannelLevels, Matcher};
use crate::core::screens::{self, apply_action, level_text, Playing};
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
use std::path::PathBuf;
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

use cli::cli;
use desktop::*;

const POLL: Duration = Duration::from_millis(1500);
const SYSTEM_LABEL: &str = crate::core::edit::SYSTEM_SOUNDS;

/// Things that happen on other threads and reach the app.
pub enum Msg {
    /// A grabbed X11 key: keycode and modifier state.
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
    levels: ChannelLevels,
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
    drag: Option<(usize, Vec<u32>)>,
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
    let sock = util::socket_path();
    if args.iter().any(|a| a == "--updated") {
        // Started by an update: give the old copy a moment to exit.
        for _ in 0..50 {
            if ipc::send(&sock, "ping").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    // Already running: show its window instead of starting again.
    if ipc::send(&sock, "ping").is_ok() {
        if !background {
            let _ = ipc::send(&sock, "open");
        }
        return 0;
    }

    // A missing display library panics inside winit; run without the window then.
    let event_loop = std::panic::catch_unwind(|| EventLoop::<Msg>::with_user_event().build())
        .map_err(|_| "a display library is missing (libxkbcommon-x11)".to_string())
        .and_then(|r| r.map_err(|e| e.to_string()));
    let (send, headless_rx): (Post, Option<mpsc::Receiver<Msg>>) = match &event_loop {
        Ok(el) => {
            let proxy: EventLoopProxy<Msg> = el.create_proxy();
            (
                Arc::new(move |m| {
                    let _ = proxy.send_event(m);
                }),
                None,
            )
        }
        Err(e) => {
            log(format!("No display, so no window: {e}"));
            let (tx, rx) = mpsc::channel();
            let tx = std::sync::Mutex::new(tx);
            (
                Arc::new(move |m| {
                    if let Ok(t) = tx.lock() {
                        let _ = t.send(m);
                    }
                }),
                Some(rx),
            )
        }
    };

    let s = send.clone();
    if let Err(e) = ipc::serve(&sock, move |r| s(Msg::Request(r))) {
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
    if args.iter().any(|a| a == "--updated") {
        notify("Fader updated", &update::version_text());
    }
    let code = match (event_loop, headless_rx) {
        (Ok(el), _) => {
            let r = el.run_app(&mut app);
            if let Err(e) = r {
                log(format!("The window loop stopped: {e}"));
            }
            0
        }
        (Err(_), Some(rx)) => {
            while !app.quit {
                let wait = app.next_poll.saturating_duration_since(Instant::now());
                match rx.recv_timeout(wait) {
                    Ok(m) => app.on_msg(m, None),
                    Err(mpsc::RecvTimeoutError::Timeout) => app.poll(),
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            0
        }
        (Err(_), None) => 1,
    };
    app.shutdown();
    let _ = std::fs::remove_file(&sock);
    code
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
            levels: ChannelLevels::default(),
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
        self.win = None;
        log("Fader stopped");
    }

    /// Every 1.5 s: start levels for apps that just began playing, routes,
    /// and keeping the window current.
    fn poll(&mut self) {
        self.next_poll = Instant::now() + POLL;
        let next = self.updater.poll(self.update_source());
        self.update_next(next);
        let list = self.streams();
        let m = Matcher::new(&self.settings.config.channels);
        let present: HashSet<u32> = list.iter().map(|s| s.index).collect();
        for s in &list {
            if self.seen.insert(s.index) {
                if let Some(c) = m.named_channel(&s.info) {
                    let channel = &self.settings.config.channels[c];
                    if let Some((level, muted)) = self.levels.start_level(channel, c) {
                        let _ = pulse::set_stream_level(s.index, level);
                        let _ = pulse::set_stream_mute(s.index, muted);
                        log(format!(
                            "{} started; joined {} at {}%",
                            s.info.exe,
                            channel.name,
                            (level * 100.0).round()
                        ));
                    }
                }
            }
        }
        self.seen.retain(|i| present.contains(i));
        self.front_exe(&list);

        if !self.settings.config.routes.is_empty() {
            let sinks = pulse::sinks();
            let devs = pulse::devices(&sinks);
            for s in &list {
                if s.info.system {
                    continue;
                }
                let Some(route) = self
                    .settings
                    .config
                    .routes
                    .iter()
                    .find(|r| r.app == s.info.exe)
                else {
                    continue;
                };
                let Some(dev) = pick_device(&devs, &route.device, None) else {
                    continue;
                };
                if self.routed.get(&s.index) == Some(&dev.id) {
                    continue;
                }
                match pulse::move_stream(s.index, &dev.id) {
                    Ok(()) => log(format!("{} now plays on {}", s.info.exe, dev.name)),
                    Err(e) => log(format!("Couldn't send {} to {}: {e}", s.info.exe, dev.name)),
                }
                self.routed.insert(s.index, dev.id.clone());
            }
        }
        self.routed.retain(|i, _| present.contains(i));

        // The combined device goes if one of its outputs is unplugged.
        if let Some(d) = &self.dual {
            let sinks = pulse::sinks();
            if !sinks.iter().any(|s| s.name == d.to.name)
                || !sinks.iter().any(|s| s.name == d.from.name)
            {
                log("An output for dual output went away; turning it off");
                self.stop_dual();
                notify("Dual output stopped", "One of its outputs was unplugged.");
            }
        }

        let quiet = self
            .win
            .as_ref()
            .is_some_and(|w| w.ctl.drag.is_some() || w.ctl.page != Page::Mixer);
        if !quiet {
            self.refresh_window();
        }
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
            "do" => {
                match crate::core::config::parse_actions(rest, &self.settings.config.channels) {
                    Ok(actions) => self.run_actions(&actions),
                    Err(e) => format!("error: {e}"),
                }
            }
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
        self.poll();
        self.refresh_window();
        log("Settings reloaded");
    }

    /// Saves an edit made in the window (core::settings guards the file).
    fn edit(&mut self, e: Edit) {
        let deleting = matches!(e, Edit::Delete(_));
        let added = matches!(e, Edit::AddGroup);
        let saved = match self.settings.save_edit(e) {
            Ok(s) => s,
            Err(msg) => return self.error(msg),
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
