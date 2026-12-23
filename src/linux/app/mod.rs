//! Fader on Linux. It runs in the background like on Windows: hotkeys (on
//! X11), per-app levels and dual output through the sound server, and the
//! same window. On Wayland, where apps can't grab keys, the desktop's own
//! keyboard shortcuts run `fader do "up Everything"` instead.

use crate::core::config::{Action, AppRule, Target};
use crate::core::controller::percent;
use crate::core::controller::{Page, Pick, UiCmd};
use crate::core::devices::{mirror_after_switch, next_in_cycle, pick_device, DeviceInfo};
use crate::core::discord::{Discord, Member};
use crate::core::edit::{rule_label, Edit};
use crate::core::headset::FollowHeadphones;
use crate::core::hotkey::Hotkey;
use crate::core::levels::GroupLevels;
use crate::core::mixer::{is_shell_app, Matcher, MirrorLevel};
use crate::core::screens::{self, apply_action, level_text, OutputNames, Playing};
use crate::core::settings::{first_lines, SettingsFile};
use crate::core::update;
use crate::core::view::{pretty_app, MirrorView, Notice, PickItem, PickerView, Screen, Slot};
use crate::linux::ipc::{self, Request};
use crate::linux::pulse::{self, Sink, Stream};
use crate::linux::session::{on_wayland, DesktopEvent, Session};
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
mod poll;
mod settings;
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
    /// A tray click, or a desktop shortcut.
    Desktop(DesktopEvent),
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
    /// The first poll takes what's playing as it is, without start levels.
    keep_playing_levels: bool,
    /// Follow headphones: picks the main output as headphones come and go.
    follow: FollowHeadphones,
    /// Routes that failed, logged once each.
    route_failures: HashSet<(String, String)>,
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
    /// Dual output's level on the second device.
    mirror_level: MirrorLevel,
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
    /// The tray icon and desktop shortcuts, through the session bus.
    session: Option<Session>,
    /// Hotkeys heard through the portal are set aside while a key is recorded.
    shortcuts_paused: bool,
    /// Whether the window offers to put Fader in the app menu.
    offer_install: bool,
    quit: bool,
}

pub fn run(args: Vec<String>) -> i32 {
    let started_by = ["--background", "--updated", "--installed"];
    if args.iter().any(|a| !started_by.contains(&a.as_str())) {
        return cli(&args);
    }
    let background = args.iter().any(|a| a == "--background");
    let updated = args.iter().any(|a| a == "--updated");
    let installed = args.iter().any(|a| a == "--installed");
    let sock = util::socket_path();
    if updated || installed {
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
    // After an update or the move to the installed copy, apps already
    // playing keep the levels they have.
    let mut app = App::new(send, updated || installed);
    app.want_window = !background;
    if updated {
        notify("Fader updated", &update::version_text());
    }
    if installed {
        notify(
            "Fader is in your app menu",
            "Open it from there from now on. The copy you downloaded can go.",
        );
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
    fn new(send: Post, keep_playing_levels: bool) -> App {
        let (settings, err) = SettingsFile::open(util::config_path());
        let (levels, levels_problem) =
            GroupLevels::open(&levels_path(&settings.path), &settings.config.groups);
        let x11 = X11::connect();
        let tell = send.clone();
        let session = Session::start(on_wayland(), move |e| tell(Msg::Desktop(e)));
        let portal = session.as_ref().is_some_and(Session::has_portal);
        match &x11 {
            // On Wayland the desktop's shortcuts portal hears every key;
            // X11 grabs would only hear keys pressed in other X11 apps.
            Some(_) if portal => {}
            Some(x) => {
                let s = send.clone();
                x.listen(move |code, state, repeat| s(Msg::Key(code, state, repeat)));
            }
            None if portal => {}
            None => log(
                "Not on X11 and no shortcuts portal, so hotkeys come from desktop shortcuts running: fader do \"...\"",
            ),
        }
        let mut app = App {
            mirror_level: MirrorLevel::new(settings.config.mirror.volume),
            settings,
            levels,
            keep_playing_levels,
            follow: FollowHeadphones::new(crate::linux::headset::open),
            route_failures: HashSet::new(),
            seen: HashSet::new(),
            routed: HashMap::new(),
            front: None,
            x11,
            keys: Vec::new(),
            grabbed: false,
            dual: None,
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
            offer_install: crate::linux::install::should_offer(),
            session,
            shortcuts_paused: false,
            quit: false,
        };
        log(format!(
            "Fader {} started, settings in {}",
            env!("CARGO_PKG_VERSION"),
            app.settings.path.display()
        ));
        if let Some(p) = levels_problem {
            log(p);
        }
        if let Some(e) = err {
            log(format!("Settings problem: {e}"));
            notify("Fader settings have a problem", &first_lines(&e));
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
        if self.levels.unsaved() {
            self.save_levels();
        }
        self.release_keys();
        self.stop_dual();
        pulse::stop_listening();
        self.win = None;
        log("Fader stopped");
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
            Msg::Desktop(e) => self.on_desktop(e, el),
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

/// The group levels file, beside the settings file in use.
fn levels_path(settings: &std::path::Path) -> std::path::PathBuf {
    settings.with_file_name(crate::core::levels::FILE_NAME)
}

impl App {
    /// Writes the group levels down, saying once if that fails.
    fn save_levels(&mut self) {
        let path = levels_path(&self.settings.path);
        if let Err(e) = self.levels.save(&path, &self.settings.config.groups) {
            log(e);
        }
    }
}
