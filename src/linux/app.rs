//! Fader on Linux. It runs in the background like on Windows: hotkeys (on
//! X11), per-app levels and dual output through the sound server, and the
//! same window. On Wayland, where apps can't grab keys, the desktop's own
//! keyboard shortcuts run `fader do "up Everything"` instead.

use crate::core::config::{Action, AppRule, Config, Target, DEFAULT_CONFIG};
use crate::core::controller::{Page, Pick, UiCmd};
use crate::core::devices::{next_in_cycle, pick_device};
use crate::core::edit::{action_text, describe, import_settings, rule_label, Edit};
use crate::core::hotkey::Hotkey;
use crate::core::mixer::{is_shell_app, ChannelLevels, Matcher};
use crate::core::screens::{self, apply_action, Playing};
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

const POLL: Duration = Duration::from_millis(1500);
const SYSTEM_LABEL: &str = crate::core::edit::SYSTEM_SOUNDS;

/// Things that happen on other threads and reach the app.
pub enum Msg {
    /// A grabbed X11 key: keycode and modifier state.
    Key(u8, u16),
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
    config: Config,
    path: PathBuf,
    /// The file as last loaded or saved, so edits never write over changes made by hand.
    loaded_text: Option<String>,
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
    update: update::Status,
    next_update_check: Instant,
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

fn load(path: &PathBuf) -> (Config, Option<String>, Option<String>) {
    match std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| Config::parse(&t).map(|c| (c, t)).map_err(|e| e.to_string()))
    {
        Ok((c, t)) => (c, Some(t), None),
        Err(e) => (
            Config::parse("").expect("empty settings are valid"),
            None,
            Some(e),
        ),
    }
}

impl App {
    fn new(send: Post) -> App {
        let path = util::config_path();
        if !path.exists() {
            let _ = std::fs::write(&path, DEFAULT_CONFIG);
        }
        let (config, loaded_text, err) = load(&path);
        let x11 = X11::connect();
        if let Some(x) = &x11 {
            let s = send.clone();
            x.listen(move |code, state| s(Msg::Key(code, state)));
        } else {
            log("Not on X11, so hotkeys come from desktop shortcuts running: fader do \"...\"");
        }
        let mut app = App {
            mirror_level: config.mirror.volume,
            config,
            path,
            loaded_text,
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
            update: update::Status::Idle,
            next_update_check: Instant::now() + update::FIRST_CHECK,
            want_window: false,
            quit: false,
        };
        log(format!(
            "Fader {} started, settings in {}",
            env!("CARGO_PKG_VERSION"),
            app.path.display()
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
        if app.config.mirror.enabled {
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

    // ---- hotkeys -------------------------------------------------------

    fn grab_keys(&mut self) {
        self.keys = self.config.bindings.iter().map(|b| b.hotkey).collect();
        if let Some(x) = &mut self.x11 {
            let taken = x.grab(&self.keys);
            for h in &taken {
                log(format!(
                    "{h} is in use by another app, so it won't work in Fader"
                ));
            }
            self.grabbed = true;
        }
    }

    fn release_keys(&mut self) {
        if let Some(x) = &mut self.x11 {
            x.ungrab_all();
        }
        self.grabbed = false;
    }

    fn on_key(&mut self, code: u8, state: u16) {
        let Some(i) = self
            .x11
            .as_ref()
            .and_then(|x| x.match_press(&self.keys, code, state))
        else {
            return;
        };
        if let Some(b) = self.config.bindings.get(i) {
            let actions = b.actions.clone();
            self.run_actions(&actions);
        }
    }

    // ---- what's playing --------------------------------------------------

    /// App streams, without the combined device's own.
    fn streams(&self) -> Vec<Stream> {
        let dual = self.dual.as_ref().map(|d| d.module);
        pulse::streams()
            .into_iter()
            .filter(|s| dual.is_none() || s.owner_module != dual)
            .collect()
    }

    fn playing(list: &[Stream]) -> Vec<Playing> {
        list.iter()
            .map(|s| Playing {
                info: s.info.clone(),
                level: s.level,
                muted: s.muted,
            })
            .collect()
    }

    /// The app in front: the stream that belongs to the front window's
    /// process if there is one (Wine and Proton games), else its program.
    fn front_exe(&mut self, list: &[Stream]) -> Option<String> {
        let pid = self.x11.as_ref().and_then(|x| x.front_pid());
        let exe = pid.and_then(|p| {
            list.iter()
                .find(|s| s.info.pid == p)
                .map(|s| s.info.exe.clone())
                .or_else(|| exe_of(p))
        });
        match exe {
            Some(f) if !is_shell_app(&f) && f != "fader" => {
                self.front = Some(f.clone());
                Some(f)
            }
            _ => self.front.clone(),
        }
    }

    // ---- actions ---------------------------------------------------------

    fn run_actions(&mut self, actions: &[Action]) -> String {
        let mut said = Vec::new();
        let mut cache: Option<(Vec<Stream>, Option<String>)> = None;
        for action in actions {
            let line = match *action {
                Action::Up(Target::Channel(c))
                | Action::Down(Target::Channel(c))
                | Action::ToggleMute(Target::Channel(c))
                | Action::Set(Target::Channel(c), _) => {
                    if cache.is_none() {
                        let list = self.streams();
                        let focused = self.front_exe(&list);
                        cache = Some((list, focused));
                    }
                    let (list, focused) = cache.as_ref().expect("filled above");
                    self.channel_action(c, *action, list, focused.as_deref())
                }
                Action::Up(Target::Master)
                | Action::Down(Target::Master)
                | Action::ToggleMute(Target::Master)
                | Action::Set(Target::Master, _) => self.master_action(*action),
                Action::Up(Target::Mirror)
                | Action::Down(Target::Mirror)
                | Action::ToggleMute(Target::Mirror)
                | Action::Set(Target::Mirror, _) => self.mirror_action(*action),
                Action::ToggleMirror => {
                    if self.dual.is_some() {
                        self.stop_dual();
                        ("Dual output".into(), "Off".into(), None)
                    } else if self.start_dual(true) {
                        let to = self
                            .dual
                            .as_ref()
                            .map(|d| d.to.description.clone())
                            .unwrap_or_default();
                        ("Dual output".into(), format!("On: {to}"), None)
                    } else {
                        ("Dual output".into(), "Couldn't start".into(), None)
                    }
                }
                Action::NextOutput => match self.next_output() {
                    Some(name) => ("Output".into(), name, None),
                    None => ("Output".into(), "No other output".into(), None),
                },
                Action::Reload => {
                    self.reload();
                    ("Settings".into(), "Reloaded".into(), None)
                }
            };
            said.push(line);
        }
        if self.config.osd {
            for (label, value, level) in &said {
                osd(label, value, *level);
            }
        }
        self.refresh_window();
        said.iter()
            .map(|(l, v, _)| format!("{l}: {v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn channel_action(
        &mut self,
        c: usize,
        action: Action,
        list: &[Stream],
        focused: Option<&str>,
    ) -> (String, String, Option<f32>) {
        let channel = self.config.channels[c].clone();
        let playing = Self::playing(list);
        let hits = screens::channel_hits(&self.config, c, &playing, focused);
        let mut label = channel.name.clone();
        if channel.apps.contains(&AppRule::Focused) {
            if let Some(&i) = hits.first() {
                label = format!("{} ({})", channel.name, pretty_app(&playing[i].info.exe));
            }
        }
        let Some(cur) = screens::channel_level(&self.config, &self.levels, c, &playing, &hits)
        else {
            return (label, "Not playing".into(), None);
        };
        let (level, mute) = apply_action(action, cur, self.config.step);
        for &i in &hits {
            let s = &list[i];
            if (s.level - level).abs() > 0.001 {
                let _ = pulse::set_stream_level(s.index, level);
            }
            if s.muted != mute {
                let _ = pulse::set_stream_mute(s.index, mute);
            }
        }
        self.levels.remember(&channel, c, level, mute);
        (label, level_text(level, mute), Some(level))
    }

    /// The output device everything plays on (the combined one with dual output on).
    fn master_action(&mut self, action: Action) -> (String, String, Option<f32>) {
        let label = "Volume".to_string();
        let Some(name) = pulse::default_sink() else {
            return (label, "No output device".into(), None);
        };
        let Some(cur) = pulse::sink_state(&name) else {
            return (label, "No output device".into(), None);
        };
        let (level, mute) = apply_action(action, cur, self.config.step);
        let _ = pulse::set_sink_level(&name, level);
        let _ = pulse::set_sink_mute(&name, mute);
        (label, level_text(level, mute), Some(level))
    }

    fn mirror_action(&mut self, action: Action) -> (String, String, Option<f32>) {
        let (level, mute) = apply_action(
            action,
            (self.mirror_level as f32 / 100.0, self.mirror_muted),
            self.config.step,
        );
        self.mirror_level = (level * 100.0).round() as u8;
        self.mirror_muted = mute;
        self.apply_mirror_level();
        ("Second output".into(), level_text(level, mute), Some(level))
    }

    fn apply_mirror_level(&self) {
        if let Some(d) = &self.dual {
            let _ = pulse::set_sink_level(&d.to.name, self.mirror_level as f32 / 100.0);
            let _ = pulse::set_sink_mute(&d.to.name, self.mirror_muted);
        }
    }

    // ---- outputs -----------------------------------------------------------

    fn sinks_and_default() -> (Vec<Sink>, Option<String>) {
        (pulse::sinks(), pulse::default_sink())
    }

    /// The output apps play on: dual output's first device while it's on.
    fn current_output(&self, default: Option<&str>) -> Option<String> {
        match &self.dual {
            Some(d) => Some(d.from.name.clone()),
            None => default.map(str::to_string),
        }
    }

    fn start_dual(&mut self, loud: bool) -> bool {
        let (sinks, default) = Self::sinks_and_default();
        let devs = pulse::devices(&sinks);
        let default = default.filter(|d| d != pulse::DUAL_SINK);
        let from = pick_device(&devs, &self.config.mirror.from, default.as_deref());
        let to = pick_device(&devs, &self.config.mirror.to, default.as_deref());
        let (Some(from), Some(to)) = (from, to) else {
            let msg = format!(
                "Couldn't find both outputs (from \"{}\", to \"{}\"). Run fader --devices to see their names.",
                self.config.mirror.from, self.config.mirror.to
            );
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
                        "Both outputs are {}. Pick another second output in the settings file.",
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

    fn stop_dual(&mut self) {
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
    fn set_output(&mut self, name: &str) -> Option<String> {
        let (sinks, default) = Self::sinks_and_default();
        let target = sinks.iter().find(|s| s.name == name)?.clone();
        if self.dual.is_some() {
            // Dual output plays to the new device and the second one.
            if self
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

    fn next_output(&mut self) -> Option<String> {
        let (sinks, default) = Self::sinks_and_default();
        let devs = pulse::devices(&sinks);
        let current = self.current_output(default.as_deref());
        let next = next_in_cycle(&devs, &self.config.outputs, current.as_deref())?
            .id
            .clone();
        self.set_output(&next)
    }

    // ---- settings ------------------------------------------------------------

    fn sync_startup(&self) {
        if self.config.start_with_windows != util::startup_enabled() {
            util::set_startup(self.config.start_with_windows);
        }
    }

    fn reload(&mut self) {
        let (config, text, err) = load(&self.path);
        if let Some(e) = err {
            log(format!("Settings problem, keeping the old ones: {e}"));
            notify(
                "Settings not reloaded",
                &e.lines().take(3).collect::<Vec<_>>().join("\n"),
            );
            return;
        }
        let mirror_changed = config.mirror != self.config.mirror;
        self.release_keys();
        self.config = config;
        self.loaded_text = text;
        self.levels.clear();
        self.routed.clear();
        self.grab_keys();
        if mirror_changed {
            self.mirror_level = self.config.mirror.volume;
            self.stop_dual();
            if self.config.mirror.enabled {
                self.start_dual(false);
            }
        }
        self.sync_startup();
        self.poll();
        log("Settings reloaded");
    }

    /// Saves an edit made in the window. Like on Windows, it never writes
    /// over a file that was changed by hand or didn't load.
    fn edit(&mut self, e: Edit) {
        let mut notice = None;
        if let Edit::SetKey(c, kind, Some(h)) = &e {
            if let Some(b) = self.config.bindings.iter().find(|b| b.hotkey == *h) {
                if self.config.key_for(*c, *kind) != Some(*h) {
                    notice = Some(format!(
                        "{h} was set to \"{}\"; it does this now.",
                        action_text(&b.actions, &self.config.channels)
                    ));
                }
            }
        }
        let added = matches!(e, Edit::AddGroup);
        let deleting = matches!(e, Edit::Delete(_));
        let mut next = self.config.clone();
        let shown = match next.apply(e) {
            Ok(s) => s,
            Err(msg) => return self.error(msg),
        };
        let text = next.to_toml();
        if let Err(err) = Config::parse(&text) {
            log(format!("Edit not saved, it wouldn't read back: {err}"));
            return self.error("That change couldn't be saved.".into());
        }
        let on_disk = std::fs::read_to_string(&self.path).ok();
        match (&self.loaded_text, &on_disk) {
            (None, _) => return self.error("The settings file has a problem, so nothing was saved. Fix it, then reload the settings.".into()),
            (Some(t), Some(d)) if t != d => return self.error("The settings file was changed outside Fader. Reload the settings first so those changes aren't lost.".into()),
            _ => {}
        }
        if self.path.exists() {
            let _ = std::fs::copy(&self.path, self.path.with_file_name("fader.backup.toml"));
        }
        if let Err(err) = std::fs::write(&self.path, &text) {
            return self.error(format!("Couldn't save settings: {err}"));
        }
        self.loaded_text = Some(text);
        self.config = next;
        if deleting {
            self.levels.clear();
        }
        let recording = self.win.as_ref().is_some_and(|w| w.ctl.recording.is_some());
        self.release_keys();
        if !recording {
            self.grab_keys();
        }
        if let Some(w) = &mut self.win {
            w.ctl.error = notice;
            if added {
                if let Some(c) = shown {
                    w.ctl.page = Page::Group(c);
                }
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

    fn export_to(&self, path: &str) -> Notice {
        let text = self
            .loaded_text
            .clone()
            .unwrap_or_else(|| self.config.to_toml());
        match std::fs::write(path, text) {
            Ok(()) => Notice {
                text: format!("Saved to {path}. Import it on any computer running Fader."),
                error: false,
            },
            Err(e) => Notice {
                text: format!("Couldn't save there: {e}"),
                error: true,
            },
        }
    }

    fn import_from(&mut self, path: &str) -> Notice {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Notice {
                text: "Couldn't read that file.".into(),
                error: true,
            };
        };
        let config = match import_settings(&text) {
            Ok(c) => c,
            Err(msg) => {
                return Notice {
                    text: msg,
                    error: true,
                }
            }
        };
        if self.path.exists() {
            let _ = std::fs::copy(&self.path, self.path.with_file_name("fader.backup.toml"));
        }
        if let Err(e) = std::fs::write(&self.path, &text) {
            return Notice {
                text: format!("Couldn't save the settings: {e}"),
                error: true,
            };
        }
        self.reload();
        log(format!("Imported settings from {path}"));
        Notice {
            text: describe(&config),
            error: false,
        }
    }

    // ---- updates -------------------------------------------------------------

    fn update_source(&self) -> Option<update::Source> {
        update::source(&self.config.updates.repo, linux_update::token())
    }

    fn check_for_update(&mut self) {
        if matches!(
            self.update,
            update::Status::Checking | update::Status::Installing
        ) {
            return;
        }
        let Some(src) = self.update_source() else {
            self.update = update::Status::Off;
            return;
        };
        self.update = update::Status::Checking;
        let send = self.send.clone();
        std::thread::spawn(move || {
            let r = update::check(&linux_update::fetch, &src, update::current_build());
            send(Msg::Checked(r));
        });
    }

    fn install_update(&mut self, m: update::Manifest) {
        let Some(src) = self.update_source() else {
            return;
        };
        log(format!("Installing update {}", m.label()));
        self.update = update::Status::Installing;
        let send = self.send.clone();
        std::thread::spawn(move || {
            let r = update::download(&linux_update::fetch, &src, &m)
                .and_then(|bytes| linux_update::install(&bytes));
            send(Msg::Installed(r));
        });
    }

    fn on_update(&mut self, m: Msg) {
        match m {
            Msg::Checked(Ok(None)) => self.update = update::Status::UpToDate,
            Msg::Checked(Ok(Some(m))) => {
                log(format!("Update available: {}", m.label()));
                if self.config.updates.auto {
                    self.install_update(m);
                } else {
                    self.update = update::Status::Available(m);
                }
            }
            Msg::Checked(Err(e)) | Msg::Installed(Err(e)) => {
                log(format!("Update: {e}"));
                self.update = update::Status::Failed(e);
            }
            Msg::Installed(Ok(exe)) => {
                log("Update installed; restarting");
                notify("Fader updated", "The new version is running.");
                linux_update::restart(&exe, self.win.is_some());
                self.quit = true;
            }
            _ => {}
        }
        if let Some(w) = &self.win {
            if w.ctl.page == Page::Settings {
                self.refresh_window();
            }
        }
    }

    // ---- the regular check -----------------------------------------------------

    /// Every 1.5 s: start levels for apps that just began playing, routes,
    /// and keeping the window current.
    fn poll(&mut self) {
        self.next_poll = Instant::now() + POLL;
        if Instant::now() >= self.next_update_check {
            self.next_update_check = Instant::now() + update::CHECK_EVERY;
            self.check_for_update();
        }
        let list = self.streams();
        let m = Matcher::new(&self.config.channels);
        let present: HashSet<u32> = list.iter().map(|s| s.index).collect();
        for s in &list {
            if self.seen.insert(s.index) {
                if let Some(c) = m.named_channel(&s.info) {
                    let channel = &self.config.channels[c];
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

        if !self.config.routes.is_empty() {
            let sinks = pulse::sinks();
            let devs = pulse::devices(&sinks);
            for s in &list {
                if s.info.system {
                    continue;
                }
                let Some(route) = self.config.routes.iter().find(|r| r.app == s.info.exe) else {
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

    // ---- the window --------------------------------------------------------------

    fn open_window(&mut self, el: &ActiveEventLoop) {
        if self.win.is_none() {
            if self.fonts.is_none() {
                match Fonts::system() {
                    Ok(f) => self.fonts = Some(f),
                    Err(e) => {
                        log(e.clone());
                        notify("Fader can't open its window", &e);
                        return;
                    }
                }
            }
            match UiWindow::open(el, desktop_theme()) {
                Ok(w) => self.win = Some(w),
                Err(e) => {
                    log(format!("Couldn't open the window: {e}"));
                    return;
                }
            }
        }
        self.refresh_window();
        if let Some(w) = &self.win {
            w.show();
        }
    }

    fn close_window(&mut self) {
        if let Some(mut w) = self.win.take() {
            let cmds = w.ctl.close();
            self.win = Some(w);
            for c in cmds {
                self.run_ui(c);
            }
            // The window and its fonts are dropped, so Fader stays small in the background.
            self.win = None;
            self.fonts = None;
            self.drag = None;
            give_back_memory();
            if !self.grabbed {
                self.grab_keys();
            }
        }
    }

    fn refresh_window(&mut self) {
        if self.win.is_none() {
            return;
        }
        let screen = self.build_screen();
        if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
            w.set_screen(screen, f);
        }
    }

    fn build_screen(&mut self) -> Screen {
        let Some(w) = &self.win else {
            return Screen::Groups(Vec::new());
        };
        match w.ctl.page {
            Page::Mixer => {
                let list = self.streams();
                let focused = self.front_exe(&list);
                let (sinks, default) = Self::sinks_and_default();
                let current = self.current_output(default.as_deref());
                let output = current
                    .and_then(|c| {
                        sinks
                            .iter()
                            .find(|s| s.name == c)
                            .map(|s| s.description.clone())
                    })
                    .unwrap_or_else(|| "No output".into());
                let devs = pulse::devices(&sinks);
                let device = match &self.dual {
                    Some(d) => Some(d.to.description.clone()),
                    None if !self.config.mirror.to.is_empty() => Some(
                        pick_device(&devs, &self.config.mirror.to, None)
                            .map(|d| d.name.clone())
                            .unwrap_or_else(|| self.config.mirror.to.clone()),
                    ),
                    None => None,
                };
                let mirror = MirrorView {
                    device,
                    on: self.dual.is_some(),
                    level: self.mirror_level as f32 / 100.0,
                    muted: self.mirror_muted,
                };
                Screen::Mixer(screens::mixer_view(
                    &self.config,
                    &self.levels,
                    &Self::playing(&list),
                    focused.as_deref(),
                    output,
                    mirror,
                    SYSTEM_LABEL,
                ))
            }
            Page::Groups => Screen::Groups(screens::groups_view(&self.config)),
            Page::Group(c) => match screens::group_view(&self.config, c, &w.ctl) {
                Some(g) => Screen::Group(g),
                None => Screen::Groups(screens::groups_view(&self.config)),
            },
            Page::Settings => Screen::Settings(screens::settings_view(
                &self.config,
                "Start when you log in",
                self.notice.clone(),
                &self.update,
            )),
            Page::Picker(p) => Screen::Picker(self.picker(p)),
        }
    }

    fn picker(&mut self, p: Pick) -> PickerView {
        let mut items = Vec::new();
        let mut choices = Vec::new();
        match p {
            Pick::Output => {
                let (sinks, default) = Self::sinks_and_default();
                let current = self.current_output(default.as_deref());
                for s in sinks {
                    items.push(PickItem {
                        label: s.description.clone(),
                        detail: String::new(),
                        selected: current.as_deref() == Some(&s.name),
                    });
                    choices.push(Choice::Device(s.name));
                }
                self.choices = choices;
                PickerView {
                    title: "Output".into(),
                    items,
                    empty: "No output devices found.".into(),
                }
            }
            Pick::App(c) => {
                let here = self
                    .config
                    .channels
                    .get(c)
                    .map(|ch| ch.apps.clone())
                    .unwrap_or_default();
                let owner_of = |rule: &AppRule| {
                    self.config
                        .channels
                        .iter()
                        .enumerate()
                        .find(|(i, ch)| *i != c && ch.apps.contains(rule))
                        .map(|(_, ch)| format!("Moves from {}", ch.name))
                        .unwrap_or_default()
                };
                let mut exes: Vec<String> = Vec::new();
                for s in self.streams() {
                    let rule = AppRule::Exe(s.info.exe.clone());
                    if !s.info.system && !exes.contains(&s.info.exe) && !here.contains(&rule) {
                        exes.push(s.info.exe);
                    }
                }
                for e in exes {
                    let rule = AppRule::Exe(e.clone());
                    let moves = owner_of(&rule);
                    items.push(PickItem {
                        label: pretty_app(&e),
                        detail: if moves.is_empty() {
                            "Playing now".into()
                        } else {
                            moves
                        },
                        selected: false,
                    });
                    choices.push(Choice::Rule(rule));
                }
                for rule in [AppRule::Other, AppRule::Focused, AppRule::System] {
                    if here.contains(&rule) {
                        continue;
                    }
                    let detail = match (&rule, owner_of(&rule)) {
                        (_, m) if !m.is_empty() => m,
                        (AppRule::Other, _) => "Every app not in a group".into(),
                        (AppRule::Focused, _) => "Whatever app is in front, like your game".into(),
                        _ => "Notification and alert sounds".into(),
                    };
                    items.push(PickItem {
                        label: rule_label(&rule),
                        detail,
                        selected: false,
                    });
                    choices.push(Choice::Rule(rule));
                }
                self.choices = choices;
                PickerView {
                    title: "Add an app".into(),
                    items,
                    empty: "Start the app so it plays a sound, then come back here.".into(),
                }
            }
        }
    }

    /// Does what the window asked.
    fn run_ui(&mut self, cmd: UiCmd) -> bool {
        match cmd {
            UiCmd::SetLevel(Slot::Channel(c), v) => {
                if self.drag.as_ref().map(|(dc, _)| *dc) != Some(c) {
                    let list = self.streams();
                    let focused = self.front_exe(&list);
                    let playing = Self::playing(&list);
                    let hits = screens::channel_hits(&self.config, c, &playing, focused.as_deref());
                    self.drag = Some((c, hits.iter().map(|&i| list[i].index).collect()));
                }
                if let Some((_, idx)) = &self.drag {
                    for &i in idx {
                        let _ = pulse::set_stream_level(i, v);
                    }
                }
                let muted = self.levels.get(c).map(|l| l.1).unwrap_or(false);
                if let Some(ch) = self.config.channels.get(c).cloned() {
                    self.levels.remember(&ch, c, v, muted);
                }
                if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
                    w.patch_level(Slot::Channel(c), v, f);
                }
                false
            }
            UiCmd::SetLevel(Slot::Mirror, v) => {
                self.mirror_level = (v * 100.0).round() as u8;
                self.apply_mirror_level();
                if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
                    w.patch_level(Slot::Mirror, v, f);
                }
                false
            }
            UiCmd::SetLevel(Slot::Start, v) => {
                if let (Some(w), Some(f)) = (&mut self.win, &self.fonts) {
                    w.patch_level(Slot::Start, v, f);
                }
                false
            }
            UiCmd::EndDrag(Slot::Start, v) => {
                if let Some(Page::Group(c)) = self.win.as_ref().map(|w| w.ctl.page) {
                    self.edit(Edit::SetStartLevel(c, Some((v * 100.0).round() as u8)));
                }
                true
            }
            UiCmd::EndDrag(_, _) => {
                self.drag = None;
                true
            }
            UiCmd::ToggleMute(slot) | UiCmd::Wheel(slot, _) => {
                let target = match slot {
                    Slot::Channel(c) => Target::Channel(c),
                    _ => Target::Mirror,
                };
                let action = match cmd {
                    UiCmd::Wheel(_, true) => Action::Up(target),
                    UiCmd::Wheel(_, false) => Action::Down(target),
                    _ => Action::ToggleMute(target),
                };
                match target {
                    Target::Channel(c) => {
                        let list = self.streams();
                        let focused = self.front_exe(&list);
                        self.channel_action(c, action, &list, focused.as_deref());
                    }
                    _ => {
                        self.mirror_action(action);
                    }
                }
                true
            }
            UiCmd::ToggleMirror => {
                if self.dual.is_some() {
                    self.stop_dual();
                } else {
                    self.start_dual(true);
                }
                true
            }
            UiCmd::OutputMenu => {
                if let Some(w) = &mut self.win {
                    for c in w.ctl.open_picker(Pick::Output) {
                        self.run_ui(c);
                    }
                }
                true
            }
            UiCmd::AddAppMenu(c) => {
                if let Some(w) = &mut self.win {
                    for c in w.ctl.open_picker(Pick::App(c)) {
                        self.run_ui(c);
                    }
                }
                true
            }
            UiCmd::Picked(p, i) => {
                match (p, self.choices.get(i).cloned()) {
                    (Pick::Output, Some(Choice::Device(name))) => {
                        self.set_output(&name);
                    }
                    (Pick::App(c), Some(Choice::Rule(rule))) => self.edit(Edit::AddApp(c, rule)),
                    _ => {}
                }
                true
            }
            UiCmd::OpenSettings => {
                spawn_quiet("xdg-open", &[&self.path.display().to_string()]);
                false
            }
            UiCmd::Edit(e) => {
                self.edit(e);
                true
            }
            UiCmd::Export => {
                file_dialog(true, self.send.clone());
                false
            }
            UiCmd::Import => {
                file_dialog(false, self.send.clone());
                false
            }
            UiCmd::Recording(on) => {
                if on {
                    self.release_keys();
                } else if !self.grabbed {
                    self.grab_keys();
                }
                false
            }
            UiCmd::UpdateAction => {
                match std::mem::take(&mut self.update) {
                    update::Status::Available(m) => self.install_update(m),
                    other => {
                        self.update = other;
                        self.check_for_update();
                    }
                }
                true
            }
            UiCmd::Refresh => true,
        }
    }

    fn on_msg(&mut self, m: Msg, el: Option<&ActiveEventLoop>) {
        match m {
            Msg::Key(code, state) => self.on_key(code, state),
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
            "do" => match crate::core::config::parse_actions(rest, &self.config.channels) {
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

/// Hands freed memory back to the system after the window closes, so Fader
/// sits at a few MB in the background again.
fn give_back_memory() {
    #[cfg(target_env = "gnu")]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc's malloc_trim only releases unused heap pages.
        unsafe {
            malloc_trim(0);
        }
    }
}

fn level_text(level: f32, muted: bool) -> String {
    if muted {
        "Muted".into()
    } else {
        format!("{}%", (level * 100.0).round())
    }
}

/// Runs a program and forgets it (a thread waits so it doesn't linger).
fn spawn_quiet(program: &str, args: &[&str]) {
    let child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut c) = child {
        std::thread::spawn(move || {
            let _ = c.wait();
        });
    }
}

/// A desktop notification that replaces the previous one, so holding a
/// hotkey shows one popup that updates.
fn osd(label: &str, value: &str, level: Option<f32>) {
    let mut args: Vec<String> = vec![
        "-a".into(),
        "Fader".into(),
        "-t".into(),
        "1500".into(),
        "-h".into(),
        "string:x-canonical-private-synchronous:fader".into(),
        "-h".into(),
        "string:x-dunst-stack-tag:fader".into(),
        "-h".into(),
        "boolean:transient:true".into(),
        "-i".into(),
        "audio-volume-high".into(),
    ];
    if let Some(l) = level {
        args.push("-h".into());
        args.push(format!("int:value:{}", (l * 100.0).round()));
    }
    args.push(label.into());
    args.push(value.into());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    spawn_quiet("notify-send", &refs);
}

fn notify(title: &str, body: &str) {
    spawn_quiet(
        "notify-send",
        &["-a", "Fader", "-i", "audio-volume-high", title, body],
    );
}

/// Asks where to export to or what to import, with the desktop's own file
/// dialog (zenity on GNOME, kdialog on KDE). The answer comes back as a message.
fn file_dialog(export: bool, send: Post) {
    std::thread::spawn(move || {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        let suggested = format!("{home}/fader-settings.toml");
        let tries: Vec<(&str, Vec<String>)> = if export {
            vec![
                (
                    "zenity",
                    vec![
                        "--file-selection".into(),
                        "--save".into(),
                        "--confirm-overwrite".into(),
                        "--title=Export Fader settings".into(),
                        format!("--filename={suggested}"),
                    ],
                ),
                (
                    "kdialog",
                    vec![
                        "--getsavefilename".into(),
                        suggested.clone(),
                        "*.toml".into(),
                    ],
                ),
            ]
        } else {
            vec![
                (
                    "zenity",
                    vec![
                        "--file-selection".into(),
                        "--title=Import Fader settings".into(),
                        "--file-filter=*.toml".into(),
                    ],
                ),
                (
                    "kdialog",
                    vec!["--getopenfilename".into(), home.clone(), "*.toml".into()],
                ),
            ]
        };
        for (program, args) in tries {
            match std::process::Command::new(program).args(&args).output() {
                Ok(out) => {
                    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    send(Msg::File(
                        export,
                        (out.status.success() && !p.is_empty()).then_some(p),
                    ));
                    return;
                }
                Err(_) => continue,
            }
        }
        // No dialog program: use the home folder and say so.
        if export {
            send(Msg::File(true, Some(suggested)));
        } else if std::path::Path::new(&suggested).is_file() {
            send(Msg::File(false, Some(suggested)));
        } else {
            notify(
                "No file dialog",
                "Install zenity or kdialog, or run: fader --import FILE",
            );
        }
    });
}

fn cli(args: &[String]) -> i32 {
    let sock = util::socket_path();
    let config = || {
        std::fs::read_to_string(util::config_path())
            .ok()
            .and_then(|t| Config::parse(&t).ok())
            .unwrap_or_else(|| Config::parse(DEFAULT_CONFIG).expect("default is valid"))
    };
    match args[0].as_str() {
        "do" | "open" | "quit" | "reload" => {
            let line = args.join(" ");
            if args[0] == "do" && args.len() < 2 {
                println!("Say what to do, e.g. fader do \"up Everything\"");
                return 2;
            }
            match ipc::send(&sock, &line) {
                Ok(a) if a.starts_with("error") => {
                    println!("{a}");
                    1
                }
                Ok(a) => {
                    if args[0] == "do" {
                        println!("{a}");
                    }
                    0
                }
                Err(_) if args[0] == "open" => run(Vec::new()),
                Err(_) => {
                    println!("Fader isn't running. Start it with: fader");
                    1
                }
            }
        }
        "--check-update" => {
            let repo = std::fs::read_to_string(util::config_path())
                .ok()
                .and_then(|t| Config::parse(&t).ok())
                .map(|c| c.updates.repo)
                .unwrap_or_default();
            println!("{}", update::version_text());
            let Some(src) = update::source(&repo, linux_update::token()) else {
                println!("{}", update::Status::Off.text());
                return 0;
            };
            println!(
                "Looking in {}{}",
                src.repo,
                if src.token.is_some() {
                    " with a token"
                } else {
                    ""
                }
            );
            match update::check(&linux_update::fetch, &src, update::current_build()) {
                Ok(None) => {
                    println!("{}", update::Status::UpToDate.text());
                    0
                }
                Ok(Some(m)) => {
                    println!("{} is available: {}", m.label(), m.notes);
                    0
                }
                Err(e) => {
                    println!("{e}");
                    1
                }
            }
        }
        "--devices" => {
            let default = pulse::default_sink();
            for s in pulse::sinks() {
                let mark = if Some(&s.name) == default.as_ref() {
                    "  (default)"
                } else {
                    ""
                };
                println!("{}{mark}", s.description);
            }
            0
        }
        "--apps" => {
            let config = config();
            let m = Matcher::new(&config.channels);
            for s in pulse::streams() {
                let channels: Vec<&str> = config
                    .channels
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| m.channel_matches(*i, &s.info, Some(&s.info.exe)))
                    .map(|(_, c)| c.name.as_str())
                    .collect();
                let name = if s.info.system {
                    format!("({SYSTEM_LABEL})")
                } else {
                    s.info.exe.clone()
                };
                println!(
                    "{name:<28} pid {:<7} {:>4}%{}  {}",
                    s.info.pid,
                    (s.level * 100.0).round(),
                    if s.muted { " muted" } else { "" },
                    if channels.is_empty() {
                        "-".into()
                    } else {
                        channels.join(", ")
                    }
                );
            }
            println!("\n(Groups with @focused are shown as if that app were in front.)");
            0
        }
        "--check" => {
            let path = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(util::config_path);
            match std::fs::read_to_string(&path) {
                Err(e) => {
                    println!("Couldn't read {}: {e}", path.display());
                    1
                }
                Ok(t) => match Config::parse(&t) {
                    Ok(c) => {
                        println!(
                            "{} is fine: {} groups, {} hotkeys.",
                            path.display(),
                            c.channels.len(),
                            c.bindings.len()
                        );
                        for b in &c.bindings {
                            println!("  {:<22} {}", b.hotkey.to_string(), b.text);
                        }
                        0
                    }
                    Err(e) => {
                        println!("{} has problems:\n{e}", path.display());
                        1
                    }
                },
            }
        }
        "--export" | "--import" => {
            let Some(file) = args.get(1) else {
                println!("Give a file, e.g. fader {} fader-settings.toml", args[0]);
                return 2;
            };
            let path = util::config_path();
            if args[0] == "--export" {
                let text = std::fs::read_to_string(&path).unwrap_or_else(|_| DEFAULT_CONFIG.into());
                return match std::fs::write(file, text) {
                    Ok(()) => {
                        println!("Exported to {file}.");
                        0
                    }
                    Err(e) => {
                        println!("Couldn't write {file}: {e}");
                        1
                    }
                };
            }
            let Ok(text) = std::fs::read_to_string(file) else {
                println!("Couldn't read {file}.");
                return 1;
            };
            match import_settings(&text) {
                Err(e) => {
                    println!("{e}");
                    1
                }
                Ok(c) => {
                    if path.exists() {
                        let _ = std::fs::copy(&path, path.with_file_name("fader.backup.toml"));
                    }
                    if let Err(e) = std::fs::write(&path, &text) {
                        println!("Couldn't save the settings: {e}");
                        return 1;
                    }
                    let _ = ipc::send(&sock, "reload");
                    println!(
                        "{} The old settings are in fader.backup.toml.",
                        describe(&c)
                    );
                    0
                }
            }
        }
        _ => {
            println!(
                "Fader {}: per-app volume, hotkeys and dual output.\n\n\
                 fader                 start in the background and open the window\n\
                 fader --background    start without the window (used when you log in)\n\
                 fader open            open the window of the running Fader\n\
                 fader do \"ACTIONS\"    e.g. fader do \"up Everything; down Discord\"\n\
                 fader reload | quit\n\
                 fader --devices       list outputs\n\
                 fader --apps          list apps playing and their groups\n\
                 fader --check [FILE]  check a settings file\n\
                 fader --check-update  look for a newer version\n\
                 fader --export FILE   save the settings to FILE\n\
                 fader --import FILE   use the settings in FILE\n\n\
                 Settings: {}\n\
                 On Wayland, bind keys to `fader do \"...\"` in your desktop's keyboard shortcuts.",
                env!("CARGO_PKG_VERSION"),
                util::config_path().display()
            );
            if matches!(args[0].as_str(), "--help" | "-h" | "help") {
                0
            } else {
                2
            }
        }
    }
}
