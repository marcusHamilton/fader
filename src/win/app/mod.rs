//! The running app: one hidden window that receives hotkeys, tray clicks and
//! a slow timer that notices apps starting up. Everything happens on this one
//! thread except the dual-output copy, which has its own.

use crate::core::config::{Action, Target};
use crate::core::devices::{
    calls_stranded, is_virtual_mixer, mirror_after_switch, next_in_cycle, pick_device, DeviceInfo,
};
use crate::core::discord::{Discord, Member};
use crate::core::edit::{rule_label, Edit};
use crate::core::headset::FollowHeadphones;
use crate::core::hotkey::Hotkey;
use crate::core::hotkey_fallback::HotkeyFallback;
use crate::core::levels::GroupLevels;
use crate::core::mixer::{Matcher, MirrorLevel};
use crate::core::screens::{self, apply_action, level_text, Playing};
use crate::core::settings::{first_lines, SettingsFile};
use crate::core::update;
use crate::core::view::{pretty_app, MirrorView, Notice, Screen, Slot};
use crate::win::audio::{self, foreground_exe, LiveSession, NameCache, PerAppRouting};
use crate::win::flyout::{Flyout, Page, UiCmd};
use crate::win::mirror::{self, Mirror};
use crate::win::ui::{self, MenuItem, Osd, OsdRow, Tray, WM_TRAY};
use crate::win::update as win_update;
use crate::win::util::{config_path, data_dir, log, pcwstr, wide};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Media::Audio::IMMDeviceEnumerator;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, KillTimer, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage,
    CS_DBLCLKS, MSG, SW_SHOWNORMAL, WINDOW_EX_STYLE, WM_DESTROY, WM_HOTKEY, WM_INPUT,
    WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    WM_ACTIVATE, WM_CAPTURECHANGED, WM_CLOSE, WM_ENDSESSION,
};

mod actions;
mod cli;
mod instance;
mod listen;
mod menus;
mod outputs;
mod poll;
mod settings;
mod startup;
mod updates;
use updates::update_source_for;
mod window;

use cli::cli;
use menus::{open_with, picked};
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
/// How often the open window catches up with what's playing.
const FLYOUT_MS: u32 = 500;

const CMD_MIRROR: u32 = 1000;
const CMD_EDIT: u32 = 1001;
const CMD_RELOAD: u32 = 1002;
const CMD_STARTUP: u32 = 1003;
const CMD_LOG: u32 = 1004;
const CMD_QUIT: u32 = 1005;
const CMD_OPEN: u32 = 1006;
const CMD_FOLLOW_HEADPHONES: u32 = 1007;
const CMD_APP: u32 = 3000;
const CMD_APP_OTHER: u32 = 3900;
const CMD_APP_FOCUSED: u32 = 3901;
const CMD_APP_SYSTEM: u32 = 3902;
const CMD_APP_BROWSE: u32 = 3903;
const CMD_DEVICE: u32 = 2000;
const CMD_MIRROR_DEVICE: u32 = 2500;

struct App {
    hwnd: HWND,
    settings: SettingsFile,
    en: IMMDeviceEnumerator,
    names: NameCache,
    /// Follow headphones: picks the main output as headphones come and go.
    follow: FollowHeadphones,
    seen: HashSet<String>,
    levels: GroupLevels,
    routing: Option<PerAppRouting>,
    /// pid -> (exe, device id) for apps sent to a set device.
    routed: HashMap<u32, (String, String)>,
    routing_failed: bool,
    /// Every app Fader ever sent to a set device. Windows remembers those
    /// settings itself, so when a route is taken out the app is given back
    /// the default the next time it plays, even if it was closed then.
    ever_routed: HashSet<String>,
    /// Routes that failed, so each is logged once while it's retried.
    route_failures: HashSet<(String, String)>,
    /// Apps whose Windows per-app output has been looked at, by process.
    outputs_checked: HashSet<u32>,
    /// The ids of Windows' main and calls defaults, as last seen.
    default_ids: (Option<String>, Option<String>),
    /// The last app in front that wasn't Windows' shell or Fader, so the
    /// "window in front" group still means your game while Fader's window is open.
    front: Option<String>,
    /// What the last export or import did, shown on the Settings page.
    settings_notice: Option<crate::core::view::Notice>,
    mirror: Option<Mirror>,
    /// The settings turn dual output on, but a device isn't plugged in yet:
    /// it starts as soon as both are there.
    mirror_waiting: bool,
    /// The next poll takes what's playing as it is, without start levels.
    keep_playing_levels: bool,
    /// Dual output's level on the second device.
    mirror_level: MirrorLevel,
    hotkeys: Vec<i32>,
    /// Hotkey presses heard as keys, for games that turn hotkeys off.
    fallback: HotkeyFallback,
    /// Apps already named in the log for keeping hotkeys from Fader.
    fallback_logged: HashSet<String>,
    tray: Tray,
    osd: Option<Osd>,
    tip: String,
    taskbar_created: u32,
    flyout: Option<Flyout>,
    drag_sessions: Option<(usize, Vec<LiveSession>, Vec<Member>)>,
    /// People in your Discord voice channel, through your own Discord app.
    discord: Discord,
    /// The Discord members the window last showed.
    shown_members: Vec<Member>,
    updater: update::Updater,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

type Deferred = Box<dyn FnOnce(&mut App)>;

thread_local! {
    /// Work that arrived while the app was busy (a menu or dialog runs its
    /// own message loop while the app is borrowed). It runs right after.
    static LATER: RefCell<VecDeque<Deferred>> = const { RefCell::new(VecDeque::new()) };
}

/// Runs `f` on the app now, or skips it if the app is busy. For things that
/// only matter in the moment, like a timer tick or a mouse move.
fn with_app(f: impl FnOnce(&mut App)) {
    try_with_app(f);
}

/// Runs `f` on the app now if it's free. Returns whether it ran.
fn try_with_app(f: impl FnOnce(&mut App)) -> bool {
    let ran = APP.with(|a| match a.try_borrow_mut() {
        Ok(mut a) => {
            if let Some(app) = a.as_mut() {
                f(app);
            }
            true
        }
        Err(_) => false,
    });
    run_deferred();
    ran
}

/// Runs `f` on the app now, or as soon as it's free. For things that must not
/// be lost: hotkeys and update results.
fn with_app_or_later(f: impl FnOnce(&mut App) + 'static) {
    let busy = APP.with(|a| a.try_borrow_mut().is_err());
    if busy {
        LATER.with(|l| l.borrow_mut().push_back(Box::new(f)));
    } else {
        with_app(f);
    }
}

fn run_deferred() {
    loop {
        let next = LATER.with(|l| l.borrow_mut().pop_front());
        let Some(f) = next else { break };
        let ran = APP.with(|a| match a.try_borrow_mut() {
            Ok(mut a) => {
                if let Some(app) = a.as_mut() {
                    f(app);
                }
                true
            }
            Err(_) => {
                LATER.with(|l| l.borrow_mut().push_front(f));
                false
            }
        });
        if !ran {
            break;
        }
    }
}

/// Added after `--updated` when the copy that installed the update had dual
/// output on, so the new copy carries on where it left off.
const DUAL_OUTPUT_ON: &str = "--dual-output-on";

pub fn run(args: Vec<String>) -> i32 {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    // Started by hand, Fader opens its window; at sign-in or after an
    // update, it waits in the tray.
    let (updated, dual_output_on, open_window) = match words[..] {
        [] => (false, false, true),
        [startup::BACKGROUND] => (false, false, false),
        ["--updated"] => (true, false, false),
        ["--updated", DUAL_OUTPUT_ON] => (true, true, false),
        _ => return cli(&args),
    };
    // SAFETY: takes a constant; must come before any window is made.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if updated {
        instance::wait_for_old_copy();
    }
    let Some(_only_copy) = instance::claim() else {
        if open_window {
            instance::open_running_copy();
        }
        return 0;
    };
    // SAFETY: takes no pointers; this thread runs Fader's windows and stays
    // in the apartment for the life of the process.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    finish_update(updated);
    let (settings, config_err) = SettingsFile::open(config_path());
    let en = match audio::enumerator() {
        Ok(e) => e,
        Err(e) => {
            log(format!("Windows audio isn't available: {e}"));
            return 1;
        }
    };
    let hwnd = match create_main_window() {
        Ok(hwnd) => hwnd,
        Err(e) => {
            log(format!("Couldn't create the main window: {e}"));
            return 1;
        }
    };
    let mut app = App::new(hwnd, settings, en);
    // After an update, apps already playing keep the levels they have.
    app.keep_playing_levels = updated;
    app.start(config_err);
    if dual_output_on && app.mirror.is_none() {
        app.start_mirror_when_ready();
    }
    APP.with(|a| *a.borrow_mut() = Some(app));
    forward_flyout_messages();
    if open_window {
        with_app(App::open_flyout);
    }
    run_message_loop(hwnd);
    if let Some(app) = APP.with(|a| a.borrow_mut().take()) {
        app.shut_down();
    }
    log("Fader stopped");
    0
}

/// Ends the message loop, and so Fader, once the current message is done.
fn quit() {
    // SAFETY: takes an exit code; only affects this thread's message loop.
    unsafe { PostQuitMessage(0) };
}

/// Tidies up after an update: the old exe it set aside, and the version
/// shown in Settings > Apps.
fn finish_update(updated: bool) {
    win_update::clean_up_old();
    if updated {
        win_update::note_version(env!("CARGO_PKG_VERSION"));
        log(format!("Updated to {}", update::version_text()));
    }
}

/// The hidden window hotkeys, tray clicks and timers arrive at.
fn create_main_window() -> windows::core::Result<HWND> {
    let class = w!("FaderMain");
    let wc = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(wndproc),
        hInstance: ui::instance(),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: `wc` names a static class string and a window procedure that
    // lives for the whole program; all window strings are static too.
    unsafe {
        RegisterClassW(&wc);
        CreateWindowExW(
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
        )
    }
}

/// Sends the mixer window's messages to the app. While a menu or file box
/// keeps the app busy, the messages that close the panel or end a drag are
/// kept for afterwards; the rest only matter in the moment.
fn forward_flyout_messages() {
    crate::win::flyout::HANDLER.with(|h| {
        *h.borrow_mut() = Some(Box::new(|_hwnd, msg, wp, lp| {
            let mut out = None;
            if try_with_app(|a| out = a.on_flyout(msg, wp, lp)) {
                return out;
            }
            match msg {
                WM_ACTIVATE | WM_CLOSE | WM_CAPTURECHANGED => {
                    with_app_or_later(move |a| a.on_flyout_later(msg, wp, lp));
                    // Default handling of WM_CLOSE would destroy the panel.
                    (msg == WM_CLOSE).then_some(LRESULT(0))
                }
                _ => None,
            }
        }))
    });
}

/// Handles messages until the main window closes.
fn run_message_loop(hwnd: HWND) {
    let mut msg = MSG::default();
    // SAFETY: `hwnd` is the live main window; `msg` is a writable local
    // that GetMessageW fills before each dispatch.
    unsafe {
        SetTimer(Some(hwnd), POLL_TIMER, POLL_MS, None);
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

impl App {
    fn new(hwnd: HWND, settings: SettingsFile, en: IMMDeviceEnumerator) -> App {
        let mirror_level = MirrorLevel::new(settings.config.mirror.volume);
        let (levels, levels_problem) =
            GroupLevels::open(&levels_path(&settings.path), &settings.config.groups);
        if let Some(p) = levels_problem {
            log(p);
        }
        App {
            hwnd,
            settings,
            en,
            names: NameCache::default(),
            follow: FollowHeadphones::new(crate::win::headset::open),
            seen: HashSet::new(),
            levels,
            routing: None,
            routed: HashMap::new(),
            routing_failed: false,
            ever_routed: outputs::load_ever_routed(),
            route_failures: HashSet::new(),
            outputs_checked: HashSet::new(),
            default_ids: (None, None),
            front: None,
            settings_notice: None,
            mirror: None,
            mirror_level,
            mirror_waiting: false,
            keep_playing_levels: false,
            hotkeys: Vec::new(),
            fallback: HotkeyFallback::default(),
            fallback_logged: HashSet::new(),
            tray: Tray::new(hwnd, ui::make_icon()),
            osd: Osd::new(),
            tip: String::new(),
            flyout: None,
            drag_sessions: None,
            discord: Discord::default(),
            shown_members: Vec::new(),
            updater: update::Updater::default(),
            // SAFETY: a static name; returns a message number.
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        }
    }

    /// Hotkeys, start-at-login, dual output and a first look at what's playing.
    fn start(&mut self, config_err: Option<String>) {
        log(format!(
            "Fader {} started, settings in {}",
            env!("CARGO_PKG_VERSION"),
            self.settings.path.display()
        ));
        self.register_hotkeys();
        self.start_listening();
        if config_err.is_none() {
            self.sync_startup();
        }
        if self.settings.config.mirror.enabled {
            self.start_mirror_when_ready();
        }
        self.poll();
        self.update_tip();
        if let Some(e) = config_err {
            self.tray
                .notify("Fader settings have a problem", &first_lines(&e), true);
            log(format!("Settings problem: {e}"));
        }
    }

    /// Runs `id` on the main window every `ms` until stopped.
    fn start_timer(&self, id: usize, ms: u32) {
        // SAFETY: Fader's own live window and plain values.
        unsafe { SetTimer(Some(self.hwnd), id, ms, None) };
    }

    fn stop_timer(&self, id: usize) {
        // SAFETY: Fader's own live window and plain values.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), id);
        }
    }

    fn shut_down(mut self) {
        if self.levels.unsaved() {
            self.save_levels();
        }
        self.unregister_hotkeys();
        self.flyout = None;
        if let Some(mirror) = self.mirror.take() {
            mirror.stop();
        }
        self.tray.remove();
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
        WM_TIMER if wp.0 == listen::FALLBACK_TIMER => {
            with_app(|a| a.fallback_tick());
            LRESULT(0)
        }
        WM_INPUT => {
            if let Some((vk, down)) = listen::key_in(lp) {
                // Kept for later while a menu holds the app, so no release
                // is missed.
                with_app_or_later(move |a| a.on_key(vk, down));
            }
            // SAFETY: passing the message on lets Windows free its input.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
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
        // Windows is signing out or shutting down, and ends Fader without
        // its message loop finishing: the levels are written now.
        WM_ENDSESSION if wp.0 != 0 => {
            with_app(|a| {
                if a.levels.unsaved() {
                    a.save_levels();
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            quit();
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
                // SAFETY: passing Windows' own arguments straight back.
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
        }
    }
}

impl App {
    /// One line on the on-screen display, when it's on.
    fn message(&self, label: &str, value: &str) {
        self.osd(vec![OsdRow::message(label, value, false)]);
    }

    /// Shows rows on the on-screen display, when it's on.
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
