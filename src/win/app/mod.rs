//! The running app: one hidden window that receives hotkeys, tray clicks and
//! a slow timer that notices apps starting up. Everything happens on this one
//! thread except the dual-output copy, which has its own.

use crate::core::config::{Action, Target};
use crate::core::devices::{next_in_cycle, pick_device, DeviceInfo};
use crate::core::edit::{rule_label, Edit};
use crate::core::hotkey::Hotkey;
use crate::core::mixer::{ChannelLevels, Matcher};
use crate::core::screens::{self, apply_action, level_text, Playing};
use crate::core::settings::SettingsFile;
use crate::core::update;
use crate::core::view::{pretty_app, MirrorView, Notice, Screen, Slot};
use crate::win::audio::{
    self, foreground_exe, get_level, set_level, set_mute, LiveSession, NameCache, PerAppRouting,
};
use crate::win::flyout::{Flyout, Page, UiCmd};
use crate::win::mirror::{self, Mirror};
use crate::win::ui::{self, MenuItem, Osd, OsdRow, Tray, WM_TRAY};
use crate::win::update as win_update;
use crate::win::util::{config_path, data_dir, log, pcwstr, wide};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Media::Audio::IMMDeviceEnumerator;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetMessageW, KillTimer,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer,
    TranslateMessage, CS_DBLCLKS, MSG, SW_SHOWNORMAL, WINDOW_EX_STYLE, WM_CLOSE, WM_DESTROY,
    WM_HOTKEY, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};

mod actions;
mod cli;
mod menus;
mod outputs;
mod startup;
mod updates;
mod window;

use cli::cli;
use menus::open_with;
use outputs::short;
use startup::{set_startup, startup_enabled};

/// Sent by a second copy of Fader (the Start menu shortcut) to open the window.
const WM_OPEN_WINDOW: u32 = 0x8000 + 7;

/// An update check or install finished on its thread; the result waits in UPDATE_DONE.
const WM_UPDATE_DONE: u32 = 0x8000 + 8;

enum UpdateDone {
    Checked(Result<Option<update::Manifest>, String>),
    Installed(Result<PathBuf, String>),
}

static UPDATE_DONE: std::sync::Mutex<Vec<UpdateDone>> = std::sync::Mutex::new(Vec::new());

const POLL_TIMER: usize = 1;
const FLYOUT_TIMER: usize = 2;
const POLL_MS: u32 = 1500;

const CMD_MIRROR: u32 = 1000;
const CMD_EDIT: u32 = 1001;
const CMD_RELOAD: u32 = 1002;
const CMD_STARTUP: u32 = 1003;
const CMD_LOG: u32 = 1004;
const CMD_QUIT: u32 = 1005;
const CMD_OPEN: u32 = 1006;
const CMD_APP: u32 = 3000;
const CMD_APP_OTHER: u32 = 3900;
const CMD_APP_FOCUSED: u32 = 3901;
const CMD_APP_SYSTEM: u32 = 3902;
const CMD_APP_BROWSE: u32 = 3903;
const CMD_DEVICE: u32 = 2000;

struct App {
    hwnd: HWND,
    settings: SettingsFile,
    en: IMMDeviceEnumerator,
    names: NameCache,
    seen: HashSet<String>,
    levels: ChannelLevels,
    routing: Option<PerAppRouting>,
    /// pid -> (exe, device id) for apps sent to a set device.
    routed: HashMap<u32, (String, String)>,
    routing_failed: bool,
    /// Every app Fader ever sent to a set device. Windows remembers those
    /// settings itself, so when a route is taken out the app is given back
    /// the default the next time it plays, even if it was closed then.
    ever_routed: HashSet<String>,
    /// The last app in front that wasn't Windows' shell or Fader, so the
    /// "window in front" group still means your game while Fader's window is open.
    front: Option<String>,
    /// What the last export or import did, shown on the Settings page.
    settings_notice: Option<crate::core::view::Notice>,
    mirror: Option<Mirror>,
    mirror_level: u8,
    mirror_muted: bool,
    hotkeys: Vec<i32>,
    tray: Tray,
    osd: Option<Osd>,
    tip: String,
    taskbar_created: u32,
    flyout: Option<Flyout>,
    drag_sessions: Option<(usize, Vec<LiveSession>)>,
    updater: update::Updater,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

type Deferred = Box<dyn FnOnce(&mut App)>;

thread_local! {
    /// Work that arrived while the app was busy (a menu or dialog runs its
    /// own message loop while the app is borrowed). It runs right after.
    static LATER: RefCell<Vec<Deferred>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` on the app now, or skips it if the app is busy. For things that
/// only matter in the moment, like a timer tick or a mouse move.
fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Ok(mut a) = a.try_borrow_mut() {
            if let Some(app) = a.as_mut() {
                f(app);
            }
        }
    });
    run_deferred();
}

/// Runs `f` on the app now, or as soon as it's free. For things that must not
/// be lost: hotkeys and update results.
fn with_app_or_later(f: impl FnOnce(&mut App) + 'static) {
    let busy = APP.with(|a| a.try_borrow_mut().is_err());
    if busy {
        LATER.with(|l| l.borrow_mut().push(Box::new(f)));
    } else {
        with_app(f);
    }
}

fn run_deferred() {
    loop {
        let next = LATER.with(|l| {
            let mut l = l.borrow_mut();
            (!l.is_empty()).then(|| l.remove(0))
        });
        let Some(f) = next else { break };
        let ran = APP.with(|a| match a.try_borrow_mut() {
            Ok(mut a) => {
                if let Some(app) = a.as_mut() {
                    f(app);
                }
                true
            }
            Err(_) => {
                LATER.with(|l| l.borrow_mut().insert(0, f));
                false
            }
        });
        if !ran {
            break;
        }
    }
}

pub fn run(args: Vec<String>) -> i32 {
    let updated = args.len() == 1 && args[0] == "--updated";
    if !args.is_empty() && !updated {
        return cli(&args);
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if updated {
            // Started by an update: wait for the old copy to exit first.
            for _ in 0..50 {
                match CreateMutexW(None, false, w!("Local\\FaderAudioMixer")) {
                    Ok(h) => {
                        let busy = GetLastError() == ERROR_ALREADY_EXISTS;
                        let _ = CloseHandle(h);
                        if !busy {
                            break;
                        }
                    }
                    Err(_) => break,
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        let _mutex = CreateMutexW(None, true, w!("Local\\FaderAudioMixer"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Already running: open its window, as the Start menu shortcut expects.
            if let Ok(h) = FindWindowW(w!("FaderMain"), None) {
                let _ = PostMessageW(Some(h), WM_OPEN_WINDOW, WPARAM(0), LPARAM(0));
            }
            return 0;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    // Tidy up after an update: the old exe it set aside, and the version
    // shown in Settings > Apps.
    win_update::clean_up_old();
    if updated {
        win_update::note_version(env!("CARGO_PKG_VERSION"));
        log(format!("Updated to {}", update::version_text()));
    }

    let (settings, config_err) = SettingsFile::open(config_path());

    let en = match audio::enumerator() {
        Ok(e) => e,
        Err(e) => {
            log(format!("Windows audio isn't available: {e}"));
            return 1;
        }
    };

    let hwnd = unsafe {
        let class = w!("FaderMain");
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: ui::instance(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Fader"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(ui::instance()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                log(format!("Couldn't create the main window: {e}"));
                return 1;
            }
        }
    };

    let tray = Tray::new(hwnd, ui::make_icon());
    let mirror_level = settings.config.mirror.volume;
    let mut app = App {
        hwnd,
        settings,
        en,
        names: NameCache::default(),
        seen: HashSet::new(),
        levels: ChannelLevels::default(),
        routing: None,
        routed: HashMap::new(),
        routing_failed: false,
        ever_routed: outputs::load_ever_routed(),
        front: None,
        settings_notice: None,
        mirror: None,
        mirror_level,
        mirror_muted: false,
        hotkeys: Vec::new(),
        tray,
        osd: Osd::new(),
        tip: String::new(),
        flyout: None,
        drag_sessions: None,
        updater: update::Updater::default(),
        taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
    };
    log(format!(
        "Fader {} started, settings in {}",
        env!("CARGO_PKG_VERSION"),
        app.settings.path.display()
    ));
    app.register_hotkeys();
    if config_err.is_none() {
        app.sync_startup();
    }
    if app.settings.config.mirror.enabled {
        app.start_mirror(false);
    }
    app.poll();
    app.update_tip();
    if let Some(e) = config_err {
        app.tray
            .notify("Fader settings have a problem", &first_lines(&e), true);
        log(format!("Settings problem: {e}"));
    }
    APP.with(|a| *a.borrow_mut() = Some(app));
    crate::win::flyout::HANDLER.with(|h| {
        *h.borrow_mut() = Some(Box::new(|_hwnd, msg, wp, lp| {
            let mut out = None;
            with_app(|a| out = a.on_flyout(msg, wp, lp));
            out
        }))
    });

    unsafe {
        SetTimer(Some(hwnd), POLL_TIMER, POLL_MS, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    if let Some(mut app) = APP.with(|a| a.borrow_mut().take()) {
        app.unregister_hotkeys();
        app.flyout = None;
        if let Some(m) = app.mirror.take() {
            m.stop();
        }
        app.tray.remove();
    }
    log("Fader stopped");
    0
}

fn first_lines(s: &str) -> String {
    let lines: Vec<&str> = s.lines().take(3).collect();
    let more = s.lines().count().saturating_sub(3);
    if more > 0 {
        format!("{}\n…and {more} more (see the log)", lines.join("\n"))
    } else {
        lines.join("\n")
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            let id = wp.0 as i32;
            with_app_or_later(move |a| a.on_hotkey(id));
            LRESULT(0)
        }
        WM_TIMER if wp.0 == POLL_TIMER => {
            with_app(|a| {
                a.poll();
                a.update_tip();
            });
            LRESULT(0)
        }
        WM_TIMER if wp.0 == FLYOUT_TIMER => {
            with_app(|a| a.flyout_tick());
            LRESULT(0)
        }
        WM_TRAY => {
            let event = (lp.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP {
                with_app(|a| a.on_tray_menu());
            } else if event == WM_LBUTTONDBLCLK {
                with_app(|a| a.open_flyout());
            }
            LRESULT(0)
        }
        WM_UPDATE_DONE => {
            // Taken only once the app is free, so no result is ever lost.
            with_app_or_later(|a| {
                let done: Vec<UpdateDone> = UPDATE_DONE
                    .lock()
                    .map(|mut v| std::mem::take(&mut *v))
                    .unwrap_or_default();
                for d in done {
                    a.on_update(d);
                }
            });
            LRESULT(0)
        }
        WM_OPEN_WINDOW => {
            with_app(|a| a.open_flyout());
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let mut handled = false;
            with_app(|a| {
                if msg == a.taskbar_created && msg != 0 {
                    a.tray.add();
                    handled = true;
                }
            });
            if handled {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
    }
}

impl App {
    /// Runs every 1.5 s: starting levels for newly opened apps, device
    /// routes, update checks, and keeping the tray tip current.
    fn poll(&mut self) {
        let next = self.updater.poll(self.update_source());
        self.update_next(next);
        let list = audio::sessions(&self.en, &mut self.names);
        let m = Matcher::new(&self.settings.config.channels);
        let mut present = HashSet::new();
        for s in &list {
            present.insert(s.key.clone());
            if self.seen.insert(s.key.clone()) {
                if let Some(c) = m.named_channel(&s.info) {
                    let channel = &self.settings.config.channels[c];
                    if let Some((level, muted)) = self.levels.start_level(channel, c) {
                        set_level(s, level);
                        set_mute(s, muted);
                        log(format!(
                            "{} started; joined {} at {}%{}",
                            s.info.exe,
                            channel.name,
                            (level * 100.0).round(),
                            if muted { " (muted)" } else { "" }
                        ));
                    }
                }
            }
        }
        self.seen.retain(|k| present.contains(k));

        // Remember the game while it's in front, for the window and tray.
        self.front_exe(&list);

        // Dual output copying "the default device" follows it when it changes.
        let follow = self
            .settings
            .config
            .mirror
            .from
            .eq_ignore_ascii_case("default");
        if let Some(m) = &self.mirror {
            if m.shared.failed() {
                let why = m
                    .shared
                    .status
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                self.stop_mirror();
                self.tray.notify("Dual output stopped", &why, true);
                self.refresh_flyout();
            } else if follow {
                if let Some(d) = audio::default_output_id(&self.en) {
                    if d != m.from_id {
                        log("The default output changed; dual output follows it");
                        self.stop_mirror();
                        self.start_mirror(false);
                    }
                }
            }
        }

        self.route_apps(&list);
    }

    fn update_tip(&mut self) {
        let tip = match &self.mirror {
            Some(m) => {
                let status = m
                    .shared
                    .status
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                format!("Fader\nDual output {}: {}", status, short(&m.to_name))
            }
            None => "Fader".to_string(),
        };
        if tip != self.tip {
            self.tray.set_tip(&tip);
            self.tip = tip;
        }
    }

    /// Keeps Windows' startup list in step with `start_at_login`,
    /// pointing at wherever this exe is now.
    fn sync_startup(&self) {
        if self.settings.config.start_at_login {
            set_startup(true);
        } else if startup_enabled() {
            set_startup(false);
        }
    }

    fn reload(&mut self) {
        let mirror_changed = match self.settings.reload() {
            Ok(changed) => changed,
            Err(e) => {
                log(format!("Settings problem, keeping the old ones: {e}"));
                self.tray
                    .notify("Settings not reloaded", &first_lines(&e), true);
                return;
            }
        };
        self.routing_failed = false;
        self.unregister_hotkeys();
        self.levels.clear();
        self.register_hotkeys();
        if mirror_changed {
            self.mirror_level = self.settings.config.mirror.volume;
            self.stop_mirror();
            if self.settings.config.mirror.enabled {
                self.start_mirror(false);
            }
        }
        self.unroute_removed();
        self.sync_startup();
        self.poll();
        self.update_tip();
        // The window may show groups that are gone now.
        self.refresh_flyout();
        self.message("Settings", "Reloaded");
        log("Settings reloaded");
    }

    /// Applies an edit from the window, saves the settings (core::settings
    /// guards the file) and puts them to use.
    fn edit(&mut self, e: Edit) -> bool {
        let deleting = matches!(e, Edit::Delete(_));
        let added = matches!(e, Edit::AddGroup);
        let saved = match self.settings.save_edit(e) {
            Ok(s) => s,
            Err(msg) => {
                match &mut self.flyout {
                    Some(f) => f.ctl.error = Some(msg),
                    None => self.tray.notify("Settings not saved", &msg, true),
                }
                return true;
            }
        };
        self.unregister_hotkeys();
        if deleting {
            self.levels.clear();
        }
        if let Some(f) = &mut self.flyout {
            f.ctl.error = saved.notice;
            if let (true, Some(c)) = (added, saved.shown) {
                f.ctl.page = Page::Group(c);
            }
        }
        let recording = self
            .flyout
            .as_ref()
            .is_some_and(|f| f.ctl.recording.is_some());
        if !recording {
            self.register_hotkeys();
        }
        self.sync_startup();
        log("Settings saved from the window");
        true
    }

    /// The app in front, or the last one that was (when Fader's own window
    /// or the taskbar is in front).
    fn front_exe(&mut self, list: &[LiveSession]) -> Option<String> {
        match foreground_exe(&mut self.names, list) {
            Some(f) if !crate::core::mixer::is_shell_app(&f) => {
                self.front = Some(f.clone());
                Some(f)
            }
            _ => self.front.clone(),
        }
    }

    fn message(&self, label: &str, value: &str) {
        self.osd(vec![OsdRow {
            label: label.into(),
            value: value.into(),
            level: None,
            muted: false,
        }]);
    }

    fn osd(&self, rows: Vec<OsdRow>) {
        if self.settings.config.osd {
            if let Some(o) = &self.osd {
                o.show(rows);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Command line, for checking setup from a terminal.
