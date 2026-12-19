//! The running app: one hidden window that receives hotkeys, tray clicks and
//! a slow timer that notices apps starting up. Everything happens on this one
//! thread except the dual-output copy, which has its own.

use crate::core::config::{Action, Config, Target, DEFAULT_CONFIG};
use crate::core::devices::{next_in_cycle, pick_device, DeviceInfo};
use crate::core::edit::{rule_label, Edit, KeyKind};
use crate::core::hotkey::Hotkey;
use crate::core::mixer::{step_level, ChannelLevels, Matcher};
use crate::core::update;
use crate::core::view::{
    pretty_app, summarize_apps, ChannelView, GroupEditView, GroupSummary, MirrorView, MixerView,
    Screen, Slot,
};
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
    config: Config,
    path: PathBuf,
    en: IMMDeviceEnumerator,
    names: NameCache,
    seen: HashSet<String>,
    levels: ChannelLevels,
    routing: Option<PerAppRouting>,
    /// pid -> (exe, device id) for apps sent to a set device.
    routed: HashMap<u32, (String, String)>,
    routing_failed: bool,
    /// The settings file's text as last loaded or saved; None if it didn't load.
    loaded_text: Option<String>,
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
    update: update::Status,
    next_update_check: std::time::Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Ok(mut a) = a.try_borrow_mut() {
            if let Some(app) = a.as_mut() {
                f(app);
            }
        }
    });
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

    let path = config_path();
    if !path.exists() {
        let _ = std::fs::write(&path, DEFAULT_CONFIG);
    }
    let (config, config_err, loaded_text) = match std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| Config::parse(&t).map(|c| (c, t)).map_err(|e| e.to_string()))
    {
        Ok((c, t)) => (c, None, Some(t)),
        Err(e) => (
            Config::parse("").expect("empty config is valid"),
            Some(e),
            None,
        ),
    };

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
    let mirror_level = config.mirror.volume;
    let mut app = App {
        hwnd,
        config,
        path,
        en,
        names: NameCache::default(),
        seen: HashSet::new(),
        levels: ChannelLevels::default(),
        routing: None,
        routed: HashMap::new(),
        routing_failed: false,
        loaded_text,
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
        update: update::Status::Idle,
        next_update_check: std::time::Instant::now() + update::FIRST_CHECK,
        taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
    };
    log(format!(
        "Fader {} started, settings in {}",
        env!("CARGO_PKG_VERSION"),
        app.path.display()
    ));
    app.register_hotkeys();
    if config_err.is_none() {
        app.sync_startup();
    }
    if app.config.mirror.enabled {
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
            with_app(|a| a.on_hotkey(id));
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
            let done: Vec<UpdateDone> = UPDATE_DONE
                .lock()
                .map(|mut v| std::mem::take(&mut *v))
                .unwrap_or_default();
            for d in done {
                with_app(|a| a.on_update(d));
            }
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
    fn register_hotkeys(&mut self) {
        let mut taken = Vec::new();
        for (i, b) in self.config.bindings.iter().enumerate() {
            let id = i as i32 + 1;
            // Holding a volume key repeats it; toggles fire once per press.
            let repeats = b
                .actions
                .iter()
                .all(|a| matches!(a, Action::Up(_) | Action::Down(_)));
            let mut mods = HOT_KEY_MODIFIERS(b.hotkey.mods);
            if !repeats {
                mods |= MOD_NOREPEAT;
            }
            if unsafe { RegisterHotKey(Some(self.hwnd), id, mods, b.hotkey.vk) }.is_ok() {
                self.hotkeys.push(id);
            } else {
                taken.push(b.hotkey.to_string());
            }
        }
        if !taken.is_empty() {
            let msg = format!(
                "Another app already uses {}. Pick other keys in the settings.",
                taken.join(", ")
            );
            log(&msg);
            match self.flyout.as_mut().filter(|f| f.visible()) {
                Some(f) => {
                    f.ctl.error = Some(format!(
                        "Another app already uses {}. Pick another key.",
                        taken.join(", ")
                    ))
                }
                None => self.tray.notify("Some hotkeys didn't register", &msg, true),
            }
        }
    }

    fn unregister_hotkeys(&mut self) {
        for id in self.hotkeys.drain(..) {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), id);
            }
        }
    }

    fn osd(&self, rows: Vec<OsdRow>) {
        if self.config.osd {
            if let Some(o) = &self.osd {
                o.show(rows);
            }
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

    fn on_hotkey(&mut self, id: i32) {
        let Some(binding) = self.config.bindings.get((id - 1) as usize).cloned() else {
            return;
        };
        let mut rows = Vec::new();
        let mut sessions: Option<(Vec<LiveSession>, Option<String>)> = None;
        for action in &binding.actions {
            match *action {
                Action::Up(Target::Channel(c))
                | Action::Down(Target::Channel(c))
                | Action::ToggleMute(Target::Channel(c))
                | Action::Set(Target::Channel(c), _) => {
                    // Read what's playing once per key press.
                    if sessions.is_none() {
                        let list = audio::sessions(&self.en, &mut self.names);
                        let focused = self.front_exe(&list);
                        sessions = Some((list, focused));
                    }
                    let (list, focused) = sessions.as_ref().expect("filled above");
                    rows.push(self.channel_action(c, *action, list, focused.as_deref()));
                }
                Action::Up(Target::Master)
                | Action::Down(Target::Master)
                | Action::Set(Target::Master, _)
                | Action::ToggleMute(Target::Master) => {
                    rows.push(self.master_action(*action));
                }
                Action::Up(Target::Mirror)
                | Action::Down(Target::Mirror)
                | Action::Set(Target::Mirror, _)
                | Action::ToggleMute(Target::Mirror) => {
                    rows.push(self.mirror_level_action(*action));
                }
                Action::ToggleMirror => {
                    if self.mirror.is_some() {
                        self.stop_mirror();
                        rows.push(OsdRow {
                            label: "Dual output".into(),
                            value: "Off".into(),
                            level: None,
                            muted: true,
                        });
                    } else if self.start_mirror(true) {
                        let to = self
                            .mirror
                            .as_ref()
                            .map(|m| m.to_name.clone())
                            .unwrap_or_default();
                        rows.push(OsdRow {
                            label: "Dual output".into(),
                            value: format!("On: {}", short(&to)),
                            level: None,
                            muted: false,
                        });
                    }
                }
                Action::NextOutput => {
                    if let Some(name) = self.next_output() {
                        rows.push(OsdRow {
                            label: "Output".into(),
                            value: short(&name),
                            level: None,
                            muted: false,
                        });
                    }
                }
                Action::Reload => {
                    self.reload();
                    return;
                }
            }
        }
        self.osd(rows);
        self.update_tip();
        self.refresh_flyout();
    }

    fn channel_action(
        &mut self,
        c: usize,
        action: Action,
        list: &[LiveSession],
        focused: Option<&str>,
    ) -> OsdRow {
        let channel = &self.config.channels[c];
        let m = Matcher::new(&self.config.channels);
        let hits: Vec<&LiveSession> = list
            .iter()
            .filter(|s| m.channel_matches(c, &s.info, focused))
            .collect();
        let mut label = channel.name.clone();
        if channel
            .apps
            .contains(&crate::core::config::AppRule::Focused)
        {
            if let Some(f) = hits.first() {
                label = format!("{} ({})", channel.name, f.info.exe);
            }
        }
        // A channel's level is what a hotkey last set it to; before any
        // hotkey, it's the level of the first app in it.
        let base = self
            .levels
            .get(c)
            .filter(|_| {
                !channel
                    .apps
                    .contains(&crate::core::config::AppRule::Focused)
            })
            .or_else(|| hits.first().map(|s| get_level(s)));
        let Some((cur, muted)) = base else {
            return OsdRow {
                label,
                value: "Not playing".into(),
                level: None,
                muted: true,
            };
        };
        let (level, mute) = match action {
            Action::Up(_) => (step_level(cur, self.config.step, true), false),
            Action::Down(_) => (step_level(cur, self.config.step, false), muted),
            Action::Set(_, v) => (v as f32 / 100.0, muted),
            _ => (cur, !muted),
        };
        // Every app in the channel lands on the same level and mute.
        for s in &hits {
            set_level(s, level);
            if get_level(s).1 != mute {
                set_mute(s, mute);
            }
        }
        let channel = channel.clone();
        self.levels.remember(&channel, c, level, mute);
        let value = if mute {
            "Muted".to_string()
        } else {
            format!("{}%", (level * 100.0).round())
        };
        OsdRow {
            label,
            value,
            level: Some(level),
            muted: mute,
        }
    }

    fn master_action(&mut self, action: Action) -> OsdRow {
        let Ok((vol, cur, muted)) = audio::master(&self.en) else {
            return OsdRow {
                label: "Windows volume".into(),
                value: "No output device".into(),
                level: None,
                muted: true,
            };
        };
        let (level, mute) = match action {
            Action::Up(_) => (step_level(cur, self.config.step, true), false),
            Action::Down(_) => (step_level(cur, self.config.step, false), muted),
            Action::Set(_, v) => (v as f32 / 100.0, muted),
            _ => (cur, !muted),
        };
        vol.set(level, mute);
        OsdRow {
            label: "Windows volume".into(),
            value: if mute {
                "Muted".into()
            } else {
                format!("{}%", (level * 100.0).round())
            },
            level: Some(level),
            muted: mute,
        }
    }

    fn mirror_level_action(&mut self, action: Action) -> OsdRow {
        let step = self.config.step;
        match action {
            Action::Up(_) => {
                self.mirror_level = (step_level(self.mirror_level as f32 / 100.0, step, true)
                    * 100.0)
                    .round() as u8;
                self.mirror_muted = false;
            }
            Action::Down(_) => {
                self.mirror_level = (step_level(self.mirror_level as f32 / 100.0, step, false)
                    * 100.0)
                    .round() as u8
            }
            Action::Set(_, v) => self.mirror_level = v,
            _ => self.mirror_muted = !self.mirror_muted,
        }
        self.apply_mirror_gain();
        let name = self
            .mirror
            .as_ref()
            .map(|m| short(&m.to_name))
            .unwrap_or_else(|| "Second output (off)".into());
        let value = if self.mirror_muted {
            "Muted".into()
        } else {
            format!("{}%", self.mirror_level)
        };
        OsdRow {
            label: name,
            value,
            level: Some(self.mirror_level as f32 / 100.0),
            muted: self.mirror_muted || self.mirror.is_none(),
        }
    }

    fn apply_mirror_gain(&self) {
        if let Some(m) = &self.mirror {
            m.shared.set_gain(if self.mirror_muted {
                0.0
            } else {
                self.mirror_level as f32 / 100.0
            });
        }
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        audio::outputs(&self.en)
            .map(|v| v.into_iter().map(|(i, _)| i).collect())
            .unwrap_or_default()
    }

    fn device_list_text(devs: &[DeviceInfo]) -> String {
        devs.iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Returns false (and says why) if it couldn't start.
    fn start_mirror(&mut self, loud: bool) -> bool {
        let devs = self.devices();
        let default = audio::default_output_id(&self.en);
        let cfg = &self.config.mirror;
        let Some(from) = pick_device(&devs, &cfg.from, default.as_deref()).cloned() else {
            let msg = format!(
                "No output device matches \"{}\". Devices: {}",
                cfg.from,
                Self::device_list_text(&devs)
            );
            self.tray.notify("Dual output didn't start", &msg, true);
            log(msg);
            return false;
        };
        let Some(to) = pick_device(&devs, &cfg.to, default.as_deref()).cloned() else {
            let msg = if cfg.to.is_empty() {
                "Set mirror.to in the settings to the second device's name.".to_string()
            } else {
                format!(
                    "No output device matches \"{}\". Devices: {}",
                    cfg.to,
                    Self::device_list_text(&devs)
                )
            };
            self.tray.notify("Dual output didn't start", &msg, true);
            log(msg);
            return false;
        };
        if from.id == to.id {
            let msg = format!(
                "{} is already the main output, so there's nothing to copy it to.",
                to.name
            );
            if loud {
                self.message("Dual output", "Same device");
            }
            self.tray.notify("Dual output didn't start", &msg, false);
            return false;
        }
        let gain = if self.mirror_muted {
            0.0
        } else {
            self.mirror_level as f32 / 100.0
        };
        log(format!("Dual output: {} -> {}", from.name, to.name));
        self.mirror = Some(Mirror::start(from.id, to.id, to.name, gain));
        true
    }

    fn stop_mirror(&mut self) {
        if let Some(m) = self.mirror.take() {
            m.stop();
            log("Dual output off");
        }
    }

    fn next_output(&mut self) -> Option<String> {
        let devs = self.devices();
        let default = audio::default_output_id(&self.en);
        let Some(next) = next_in_cycle(&devs, &self.config.outputs, default.as_deref()).cloned()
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

    fn set_output(&mut self, dev: &DeviceInfo) -> Option<String> {
        if let Err(e) = audio::set_default_output(&dev.id) {
            log(format!("Couldn't switch output to {}: {e}", dev.name));
            self.message("Output", "Couldn't switch");
            return None;
        }
        log(format!("Default output is now {}", dev.name));
        // A copy of "the default device" has to follow it to the new one.
        if self.mirror.is_some() && self.config.mirror.from.eq_ignore_ascii_case("default") {
            self.stop_mirror();
            self.start_mirror(false);
        }
        Some(dev.name.clone())
    }

    fn reload(&mut self) {
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        match Config::parse(&text) {
            Err(e) => {
                log(format!("Settings problem, keeping the old ones: {e}"));
                self.tray
                    .notify("Settings not reloaded", &first_lines(&e.to_string()), true);
            }
            Ok(c) => {
                self.loaded_text = Some(text.clone());
                self.routing_failed = false;
                self.unregister_hotkeys();
                let mirror_changed = c.mirror != self.config.mirror;
                self.config = c;
                self.levels.clear();
                self.register_hotkeys();
                if mirror_changed {
                    self.mirror_level = self.config.mirror.volume;
                    self.stop_mirror();
                    if self.config.mirror.enabled {
                        self.start_mirror(false);
                    }
                }
                self.unroute_removed();
                self.sync_startup();
                self.poll();
                self.update_tip();
                self.message("Settings", "Reloaded");
                log("Settings reloaded");
            }
        }
    }

    /// Gives back the Windows default to apps whose route was taken out.
    fn unroute_removed(&mut self) {
        let keep: HashSet<String> = self.config.routes.iter().map(|r| r.app.clone()).collect();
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

    /// Runs every couple of seconds: starting levels for newly opened apps,
    /// device routes, and keeping the tray tip current.
    fn update_source(&self) -> Option<update::Source> {
        update::source(&self.config.updates.repo, win_update::token())
    }

    fn update_thread(&self, job: impl FnOnce() -> UpdateDone + Send + 'static) {
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let done = job();
            if let Ok(mut v) = UPDATE_DONE.lock() {
                v.push(done);
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    WM_UPDATE_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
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
        self.update_thread(move || {
            UpdateDone::Checked(update::check(
                &win_update::fetch,
                &src,
                update::current_build(),
            ))
        });
    }

    fn install_update(&mut self, m: update::Manifest) {
        let Some(src) = self.update_source() else {
            return;
        };
        log(format!("Installing update {}", m.label()));
        self.update = update::Status::Installing;
        self.update_thread(move || {
            UpdateDone::Installed(
                update::download(&win_update::fetch, &src, &m)
                    .and_then(|bytes| win_update::install(&bytes)),
            )
        });
    }

    fn on_update(&mut self, d: UpdateDone) {
        match d {
            UpdateDone::Checked(Ok(None)) => self.update = update::Status::UpToDate,
            UpdateDone::Checked(Ok(Some(m))) => {
                log(format!("Update available: {}", m.label()));
                if self.config.updates.auto {
                    self.install_update(m);
                } else {
                    self.update = update::Status::Available(m);
                }
            }
            UpdateDone::Checked(Err(e)) | UpdateDone::Installed(Err(e)) => {
                log(format!("Update: {e}"));
                self.update = update::Status::Failed(e);
            }
            UpdateDone::Installed(Ok(exe)) => {
                log("Update installed; restarting");
                let started = std::process::Command::new(&exe).arg("--updated").spawn();
                match started {
                    Ok(_) => unsafe { PostQuitMessage(0) },
                    Err(e) => {
                        self.update = update::Status::Failed(format!(
                            "The update is installed; restart Fader to use it ({e})."
                        ))
                    }
                }
            }
        }
        if self
            .flyout
            .as_ref()
            .is_some_and(|f| f.ctl.page == Page::Settings)
        {
            self.refresh_flyout();
        }
    }

    fn poll(&mut self) {
        if std::time::Instant::now() >= self.next_update_check {
            self.next_update_check = std::time::Instant::now() + update::CHECK_EVERY;
            self.check_for_update();
        }
        let list = audio::sessions(&self.en, &mut self.names);
        let m = Matcher::new(&self.config.channels);
        let mut present = HashSet::new();
        for s in &list {
            present.insert(s.key.clone());
            if self.seen.insert(s.key.clone()) {
                if let Some(c) = m.named_channel(&s.info) {
                    let channel = &self.config.channels[c];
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
        let follow = self.config.mirror.from.eq_ignore_ascii_case("default");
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

        if !self.config.routes.is_empty() && !self.routing_failed {
            if self.routing.is_none() {
                match PerAppRouting::new() {
                    Ok(r) => self.routing = Some(r),
                    Err(e) => {
                        log(format!(
                            "Per-app output isn't available on this Windows: {e}"
                        ));
                        self.routing_failed = true;
                        return;
                    }
                }
            }
            let devs = self.devices();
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
                // Already there, unless the route now names another device.
                if self
                    .routed
                    .get(&s.info.pid)
                    .is_some_and(|(_, d)| *d == dev.id)
                {
                    continue;
                }
                if let Some(r) = &self.routing {
                    match r.set(s.info.pid, Some(&dev.id)) {
                        Ok(()) => log(format!("{} now plays on {}", s.info.exe, dev.name)),
                        Err(e) => log(format!("Couldn't send {} to {}: {e}", s.info.exe, dev.name)),
                    }
                }
                self.routed
                    .insert(s.info.pid, (s.info.exe.clone(), dev.id.clone()));
            }
            let pids: HashSet<u32> = list.iter().map(|s| s.info.pid).collect();
            self.routed.retain(|p, _| pids.contains(p));
        }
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

    fn on_tray_menu(&mut self) {
        let list = audio::sessions(&self.en, &mut self.names);
        let focused = self.front_exe(&list);
        let m = Matcher::new(&self.config.channels);
        let mut items = vec![MenuItem::Item {
            id: CMD_OPEN,
            text: "Open Fader".into(),
            checked: false,
            enabled: true,
        }];
        for (i, ch) in self.config.channels.iter().enumerate() {
            let hit = list
                .iter()
                .find(|s| m.channel_matches(i, &s.info, focused.as_deref()));
            let value = match hit {
                Some(s) => {
                    let (lvl, muted) = get_level(s);
                    if muted {
                        "muted".into()
                    } else {
                        format!("{}%", (lvl * 100.0).round())
                    }
                }
                None => "not playing".into(),
            };
            items.push(MenuItem::Item {
                id: 0,
                text: format!("{}: {value}", ch.name),
                checked: false,
                enabled: false,
            });
        }
        items.push(MenuItem::Separator);
        let to = if self.config.mirror.to.is_empty() {
            "second device".to_string()
        } else {
            self.config.mirror.to.clone()
        };
        items.push(MenuItem::Item {
            id: CMD_MIRROR,
            text: format!("Dual output to {to}"),
            checked: self.mirror.is_some(),
            enabled: true,
        });
        let devs = self.devices();
        let default = audio::default_output_id(&self.en);
        let dev_items: Vec<MenuItem> = devs
            .iter()
            .enumerate()
            .map(|(i, d)| MenuItem::Item {
                id: CMD_DEVICE + i as u32,
                text: d.name.clone(),
                checked: Some(&d.id) == default.as_ref(),
                enabled: true,
            })
            .collect();
        items.push(MenuItem::Sub {
            text: "Output device".into(),
            items: dev_items,
        });
        items.push(MenuItem::Separator);
        items.push(MenuItem::Item {
            id: CMD_EDIT,
            text: "Edit settings".into(),
            checked: false,
            enabled: true,
        });
        items.push(MenuItem::Item {
            id: CMD_RELOAD,
            text: "Reload settings".into(),
            checked: false,
            enabled: true,
        });
        items.push(MenuItem::Item {
            id: CMD_STARTUP,
            text: "Start with Windows".into(),
            checked: self.config.start_with_windows,
            enabled: true,
        });
        items.push(MenuItem::Item {
            id: CMD_LOG,
            text: "Open log folder".into(),
            checked: false,
            enabled: true,
        });
        items.push(MenuItem::Separator);
        items.push(MenuItem::Item {
            id: CMD_QUIT,
            text: "Quit".into(),
            checked: false,
            enabled: true,
        });

        match ui::show_menu(self.hwnd, &items) {
            CMD_OPEN => self.open_flyout(),
            CMD_MIRROR => {
                if self.mirror.is_some() {
                    self.stop_mirror();
                } else {
                    self.start_mirror(true);
                }
                self.update_tip();
            }
            CMD_EDIT => open_with("notepad.exe", &self.path.display().to_string()),
            CMD_RELOAD => self.reload(),
            CMD_STARTUP => {
                let on = !self.config.start_with_windows;
                self.edit(Edit::SetStartWithWindows(on));
            }
            CMD_LOG => open_with("explorer.exe", &data_dir().display().to_string()),
            CMD_QUIT => unsafe { PostQuitMessage(0) },
            id if id >= CMD_DEVICE => {
                if let Some(d) = devs.get((id - CMD_DEVICE) as usize).cloned() {
                    self.set_output(&d);
                }
            }
            _ => {}
        }
    }
}

impl App {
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

    /// Keeps Windows' startup list in step with `start_with_windows`,
    /// pointing at wherever this exe is now.
    fn sync_startup(&self) {
        if self.config.start_with_windows {
            set_startup(true);
        } else if startup_enabled() {
            set_startup(false);
        }
    }

    /// Writes the settings file as it is (comments and all) to `path`.
    fn export_to(&self, path: &str) -> crate::core::view::Notice {
        let text = self
            .loaded_text
            .clone()
            .unwrap_or_else(|| self.config.to_toml());
        match std::fs::write(path, text) {
            Ok(()) => crate::core::view::Notice {
                text: "Exported. Import it on any PC running Fader.".into(),
                error: false,
            },
            Err(e) => crate::core::view::Notice {
                text: format!("Couldn't save there: {e}"),
                error: true,
            },
        }
    }

    /// Checks a settings file and, if it's good, makes it the settings in use.
    /// The settings it replaces are kept as fader.backup.toml.
    fn import_from(&mut self, path: &str) -> crate::core::view::Notice {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(_) => {
                return crate::core::view::Notice {
                    text: "Couldn't read that file.".into(),
                    error: true,
                }
            }
        };
        let config = match crate::core::edit::import_settings(&text) {
            Ok(c) => c,
            Err(msg) => {
                return crate::core::view::Notice {
                    text: msg,
                    error: true,
                }
            }
        };
        if self.path.exists() {
            let _ = std::fs::copy(&self.path, self.path.with_file_name("fader.backup.toml"));
        }
        if let Err(e) = std::fs::write(&self.path, &text) {
            return crate::core::view::Notice {
                text: format!("Couldn't save the settings: {e}"),
                error: true,
            };
        }
        self.reload();
        log(format!("Imported settings from {path}"));
        crate::core::view::Notice {
            text: crate::core::edit::describe(&config),
            error: false,
        }
    }

    fn open_flyout(&mut self) {
        if self.flyout.is_none() {
            self.flyout = Flyout::new();
            if self.flyout.is_none() {
                log("Couldn't create the mixer window");
                return;
            }
        }
        if let Some(f) = &mut self.flyout {
            f.ctl.page = Page::Mixer;
        }
        self.settings_notice = None;
        let screen = self.build_screen();
        if let Some(f) = &mut self.flyout {
            f.show(screen);
        }
        unsafe {
            SetTimer(Some(self.hwnd), FLYOUT_TIMER, 500, None);
        }
    }

    /// Keeps the open window in step with what's playing.
    fn flyout_tick(&mut self) {
        let visible = self.flyout.as_ref().is_some_and(|f| f.visible());
        if !visible {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), FLYOUT_TIMER);
            }
            return;
        }
        let busy = self
            .flyout
            .as_ref()
            .is_some_and(|f| f.is_dragging() || f.ctl.page != Page::Mixer);
        if !busy {
            self.refresh_flyout();
        }
    }

    fn refresh_flyout(&mut self) {
        if !self.flyout.as_ref().is_some_and(|f| f.visible()) {
            return;
        }
        let screen = self.build_screen();
        if let Some(f) = &mut self.flyout {
            f.set_screen(screen);
        }
    }

    fn key_label(&self, c: usize, kind: KeyKind) -> Option<String> {
        self.config.key_for(c, kind).map(|h| h.to_string())
    }

    fn build_screen(&mut self) -> Screen {
        let (page, drag, editing, recording, error, confirm) = match &self.flyout {
            Some(f) => (
                f.ctl.page,
                f.ctl.drag,
                f.ctl.editing_name.clone(),
                f.ctl.recording,
                f.ctl.error.clone(),
                f.ctl.confirm_delete,
            ),
            None => (Page::Mixer, None, None, None, None, false),
        };
        match page {
            // Windows uses native menus, so list pages never open here.
            Page::Mixer | Page::Picker(_) => {
                let list = audio::sessions(&self.en, &mut self.names);
                let focused = self.front_exe(&list);
                let m = Matcher::new(&self.config.channels);
                let mut channels = Vec::new();
                for (c, ch) in self.config.channels.iter().enumerate() {
                    let hits: Vec<&LiveSession> = list
                        .iter()
                        .filter(|s| m.channel_matches(c, &s.info, focused.as_deref()))
                        .collect();
                    let mut names: Vec<String> = Vec::new();
                    for s in &hits {
                        let n = if s.info.system {
                            "Windows sounds".to_string()
                        } else {
                            pretty_app(&s.info.exe)
                        };
                        if !names.contains(&n) {
                            names.push(n);
                        }
                    }
                    let focused_rule = ch.apps.contains(&crate::core::config::AppRule::Focused);
                    let (level, muted) = self
                        .levels
                        .get(c)
                        .filter(|_| !focused_rule)
                        .or_else(|| hits.first().map(|s| get_level(s)))
                        .or(ch.volume.map(|v| (v as f32 / 100.0, false)))
                        .unwrap_or((1.0, false));
                    let mut detail = summarize_apps(&names);
                    let keys: Vec<String> = [KeyKind::Quieter, KeyKind::Louder]
                        .iter()
                        .filter_map(|k| self.key_label(c, *k))
                        .collect();
                    if !keys.is_empty() {
                        detail = format!("{detail}  ·  {}", keys.join(" "));
                    }
                    channels.push(ChannelView {
                        name: ch.name.clone(),
                        detail,
                        level,
                        muted,
                    });
                }
                let devs = self.devices();
                let default = audio::default_output_id(&self.en);
                let output = devs
                    .iter()
                    .find(|d| Some(&d.id) == default.as_ref())
                    .map(|d| short(&d.name))
                    .unwrap_or_else(|| "No output".into());
                let device = match &self.mirror {
                    Some(m) => Some(short(&m.to_name)),
                    None if !self.config.mirror.to.is_empty() => Some(
                        pick_device(&devs, &self.config.mirror.to, default.as_deref())
                            .map(|d| short(&d.name))
                            .unwrap_or_else(|| self.config.mirror.to.clone()),
                    ),
                    None => None,
                };
                let mirror = MirrorView {
                    device,
                    on: self.mirror.is_some(),
                    level: self.mirror_level as f32 / 100.0,
                    muted: self.mirror_muted,
                };
                Screen::Mixer(MixerView {
                    output,
                    channels,
                    mirror,
                })
            }
            Page::Groups => Screen::Groups(
                self.config
                    .channels
                    .iter()
                    .enumerate()
                    .map(|(c, ch)| GroupSummary {
                        name: ch.name.clone(),
                        apps: ch
                            .apps
                            .iter()
                            .map(rule_label)
                            .collect::<Vec<_>>()
                            .join(", "),
                        keys: self
                            .config
                            .keys_mentioning(c)
                            .iter()
                            .map(|h| h.to_string())
                            .collect::<Vec<_>>()
                            .join("  "),
                    })
                    .collect(),
            ),
            Page::Settings => Screen::Settings(crate::core::screens::settings_view(
                &self.config,
                "Start with Windows",
                self.settings_notice.clone(),
                &self.update,
            )),
            Page::Group(c) => {
                let Some(ch) = self.config.channels.get(c) else {
                    if let Some(f) = &mut self.flyout {
                        f.ctl.page = Page::Groups;
                    }
                    return self.build_screen();
                };
                let start = match drag {
                    Some((Slot::Start, v)) => Some(v),
                    _ => ch.volume.map(|v| v as f32 / 100.0),
                };
                Screen::Group(GroupEditView {
                    index: c,
                    name: editing.clone().unwrap_or_else(|| ch.name.clone()),
                    editing_name: editing.is_some(),
                    apps: ch.apps.iter().map(rule_label).collect(),
                    start,
                    keys: KeyKind::ALL.map(|k| self.key_label(c, k)),
                    recording,
                    error,
                    confirm_delete: confirm,
                })
            }
        }
    }

    fn on_flyout(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (res, cmds) = self.flyout.as_mut()?.handle(msg, wp, lp);
        let mut refresh = false;
        for cmd in cmds {
            refresh |= self.run_ui(cmd);
        }
        if refresh {
            self.refresh_flyout();
        }
        res
    }

    /// Does what the window asked. Returns whether the window needs a fresh screen.
    fn run_ui(&mut self, cmd: UiCmd) -> bool {
        match cmd {
            UiCmd::SetLevel(Slot::Channel(c), v) => {
                if self.drag_sessions.as_ref().map(|(dc, _)| *dc) != Some(c) {
                    let list = audio::sessions(&self.en, &mut self.names);
                    let focused = self.front_exe(&list);
                    let m = Matcher::new(&self.config.channels);
                    let hits: Vec<LiveSession> = list
                        .into_iter()
                        .filter(|s| m.channel_matches(c, &s.info, focused.as_deref()))
                        .collect();
                    self.drag_sessions = Some((c, hits));
                }
                let muted = self.levels.get(c).map(|l| l.1).unwrap_or(false);
                if let Some((_, hits)) = &self.drag_sessions {
                    for s in hits {
                        set_level(s, v);
                    }
                }
                if let Some(ch) = self.config.channels.get(c).cloned() {
                    self.levels.remember(&ch, c, v, muted);
                }
                if let Some(f) = &mut self.flyout {
                    f.patch_level(Slot::Channel(c), v);
                }
                false
            }
            UiCmd::SetLevel(Slot::Mirror, v) => {
                self.mirror_level = (v * 100.0).round() as u8;
                self.apply_mirror_gain();
                if let Some(f) = &mut self.flyout {
                    f.patch_level(Slot::Mirror, v);
                }
                false
            }
            UiCmd::SetLevel(Slot::Start, v) => {
                if let Some(f) = &mut self.flyout {
                    f.patch_level(Slot::Start, v);
                }
                false
            }
            UiCmd::EndDrag(Slot::Start, v) => {
                if let Some(Page::Group(c)) = self.flyout.as_ref().map(|f| f.ctl.page) {
                    return self.edit(Edit::SetStartLevel(c, Some((v * 100.0).round() as u8)));
                }
                true
            }
            UiCmd::EndDrag(_, _) => {
                self.drag_sessions = None;
                true
            }
            UiCmd::ToggleMute(Slot::Channel(c)) | UiCmd::Wheel(Slot::Channel(c), _) => {
                let action = match cmd {
                    UiCmd::Wheel(_, true) => Action::Up(Target::Channel(c)),
                    UiCmd::Wheel(_, false) => Action::Down(Target::Channel(c)),
                    _ => Action::ToggleMute(Target::Channel(c)),
                };
                let list = audio::sessions(&self.en, &mut self.names);
                let focused = self.front_exe(&list);
                self.channel_action(c, action, &list, focused.as_deref());
                true
            }
            UiCmd::ToggleMute(_) | UiCmd::Wheel(_, _) => {
                let action = match cmd {
                    UiCmd::Wheel(_, true) => Action::Up(Target::Mirror),
                    UiCmd::Wheel(_, false) => Action::Down(Target::Mirror),
                    _ => Action::ToggleMute(Target::Mirror),
                };
                self.mirror_level_action(action);
                true
            }
            UiCmd::ToggleMirror => {
                if self.mirror.is_some() {
                    self.stop_mirror();
                } else {
                    self.start_mirror(true);
                }
                self.update_tip();
                true
            }
            UiCmd::OutputMenu => {
                let devs = self.devices();
                let default = audio::default_output_id(&self.en);
                let items: Vec<MenuItem> = devs
                    .iter()
                    .enumerate()
                    .map(|(i, d)| MenuItem::Item {
                        id: CMD_DEVICE + i as u32,
                        text: d.name.clone(),
                        checked: Some(&d.id) == default.as_ref(),
                        enabled: true,
                    })
                    .collect();
                let owner = self.flyout.as_ref().map(|f| f.hwnd).unwrap_or(self.hwnd);
                let id = ui::show_menu(owner, &items);
                if id >= CMD_DEVICE {
                    if let Some(d) = devs.get((id - CMD_DEVICE) as usize).cloned() {
                        self.set_output(&d);
                    }
                }
                true
            }
            UiCmd::OpenSettings => {
                open_with("notepad.exe", &self.path.display().to_string());
                false
            }
            UiCmd::AddAppMenu(c) => {
                if let Some(rule) = self.pick_app(c) {
                    return self.edit(Edit::AddApp(c, rule));
                }
                true
            }
            UiCmd::Edit(e) => self.edit(e),
            UiCmd::Picked(_, _) => true,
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
            UiCmd::Export => {
                let owner = self.flyout.as_ref().map(|f| f.hwnd).unwrap_or(self.hwnd);
                if let Some(path) = ui::file_dialog(
                    owner,
                    "Fader settings (*.toml)\0*.toml\0",
                    "Export Fader settings",
                    Some("fader-settings.toml"),
                ) {
                    self.settings_notice = Some(self.export_to(&path));
                }
                true
            }
            UiCmd::Import => {
                let owner = self.flyout.as_ref().map(|f| f.hwnd).unwrap_or(self.hwnd);
                if let Some(path) = ui::file_dialog(
                    owner,
                    "Fader settings (*.toml)\0*.toml\0",
                    "Import Fader settings",
                    None,
                ) {
                    self.settings_notice = Some(self.import_from(&path));
                }
                true
            }
            UiCmd::Recording(on) => {
                // While a new key is being pressed, hotkeys mustn't fire.
                self.unregister_hotkeys();
                if !on {
                    self.register_hotkeys();
                }
                true
            }
            UiCmd::Refresh => true,
        }
    }

    /// Applies an edit from the window, saves the settings and puts them to use.
    fn edit(&mut self, e: Edit) -> bool {
        // Say so when a new key is taken from another job.
        let mut notice = None;
        if let Edit::SetKey(c, kind, Some(h)) = &e {
            if let Some(b) = self.config.bindings.iter().find(|b| b.hotkey == *h) {
                if self.config.key_for(*c, *kind) != Some(*h) {
                    notice = Some(format!(
                        "{h} was set to \"{}\"; it does this now.",
                        crate::core::edit::action_text(&b.actions, &self.config.channels)
                    ));
                }
            }
        }
        let mut next = self.config.clone();
        let deleting = matches!(e, Edit::Delete(_));
        let added = matches!(e, Edit::AddGroup);
        match next.apply(e) {
            Err(msg) => {
                if let Some(f) = &mut self.flyout {
                    f.ctl.error = Some(msg);
                }
            }
            Ok(shown) => {
                // The file must read back the same, or nothing is saved.
                let text = next.to_toml();
                match Config::parse(&text) {
                    Err(err) => {
                        log(format!("Edit not saved, it wouldn't read back: {err}"));
                        if let Some(f) = &mut self.flyout {
                            f.ctl.error = Some("That change couldn't be saved.".into());
                        }
                    }
                    Ok(_) => {
                        // Never write over changes made to the file by hand, or a
                        // file that didn't load (we'd be saving an empty setup).
                        let on_disk = std::fs::read_to_string(&self.path).ok();
                        let problem = match (&self.loaded_text, &on_disk) {
                            (None, _) => Some("The settings file has a problem, so nothing was saved. Fix it, then pick Reload settings."),
                            (Some(t), Some(d)) if t != d => Some("The settings file was changed outside Fader. Pick Reload settings first so those changes aren't lost."),
                            _ => None,
                        };
                        if let Some(p) = problem {
                            if let Some(f) = &mut self.flyout {
                                f.ctl.error = Some(p.to_string());
                            } else {
                                self.tray.notify("Settings not saved", p, true);
                            }
                            return true;
                        }
                        // The previous version is kept, one step back.
                        if self.path.exists() {
                            let _ = std::fs::copy(
                                &self.path,
                                self.path.with_file_name("fader.backup.toml"),
                            );
                        }
                        if let Err(err) = std::fs::write(&self.path, &text) {
                            log(format!("Couldn't save settings: {err}"));
                            if let Some(f) = &mut self.flyout {
                                f.ctl.error = Some(format!("Couldn't save settings: {err}"));
                            }
                            return true;
                        }
                        self.loaded_text = Some(text.clone());
                        self.unregister_hotkeys();
                        self.config = next;
                        if deleting {
                            self.levels.clear();
                        }
                        if let Some(f) = &mut self.flyout {
                            f.ctl.error = notice.clone();
                            if added {
                                if let Some(c) = shown {
                                    f.ctl.page = Page::Group(c);
                                }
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
                    }
                }
            }
        }
        true
    }

    /// The Add app menu: apps playing now, the catch-alls, or an exe file.
    fn pick_app(&mut self, c: usize) -> Option<crate::core::config::AppRule> {
        use crate::core::config::AppRule;
        let list = audio::sessions(&self.en, &mut self.names);
        let mut exes: Vec<String> = Vec::new();
        for s in &list {
            if !s.info.system
                && !exes.contains(&s.info.exe)
                && !self.config.channels[c]
                    .apps
                    .contains(&AppRule::Exe(s.info.exe.clone()))
            {
                exes.push(s.info.exe.clone());
            }
        }
        let owner_of = |rule: &AppRule| -> Option<String> {
            self.config
                .channels
                .iter()
                .enumerate()
                .find(|(i, ch)| *i != c && ch.apps.contains(rule))
                .map(|(_, ch)| ch.name.clone())
        };
        let label = |rule: &AppRule, text: String| match owner_of(rule) {
            Some(g) => format!("{text}  (moves from {g})"),
            None => text,
        };
        let mut items = vec![MenuItem::Item {
            id: 0,
            text: "Playing now".into(),
            checked: false,
            enabled: false,
        }];
        if exes.is_empty() {
            items.push(MenuItem::Item {
                id: 0,
                text: "Nothing else is playing".into(),
                checked: false,
                enabled: false,
            });
        }
        for (i, e) in exes.iter().enumerate() {
            items.push(MenuItem::Item {
                id: CMD_APP + i as u32,
                text: label(&AppRule::Exe(e.clone()), pretty_app(e)),
                checked: false,
                enabled: true,
            });
        }
        items.push(MenuItem::Separator);
        let here = &self.config.channels[c].apps;
        for (id, rule) in [
            (CMD_APP_OTHER, AppRule::Other),
            (CMD_APP_FOCUSED, AppRule::Focused),
            (CMD_APP_SYSTEM, AppRule::System),
        ] {
            items.push(MenuItem::Item {
                id,
                text: label(&rule, rule_label(&rule)),
                checked: here.contains(&rule),
                enabled: !here.contains(&rule),
            });
        }
        items.push(MenuItem::Separator);
        items.push(MenuItem::Item {
            id: CMD_APP_BROWSE,
            text: "Choose an app…".into(),
            checked: false,
            enabled: true,
        });
        let owner = self.flyout.as_ref().map(|f| f.hwnd).unwrap_or(self.hwnd);
        match ui::show_menu(owner, &items) {
            CMD_APP_OTHER => Some(AppRule::Other),
            CMD_APP_FOCUSED => Some(AppRule::Focused),
            CMD_APP_SYSTEM => Some(AppRule::System),
            CMD_APP_BROWSE => {
                ui::choose_exe(owner).map(|p| AppRule::Exe(crate::core::mixer::normalize_exe(&p)))
            }
            id if (CMD_APP..CMD_APP_OTHER).contains(&id) => exes
                .get((id - CMD_APP) as usize)
                .map(|e| AppRule::Exe(e.clone())),
            _ => None,
        }
    }
}

/// Device names are long ("Speakers (Realtek(R) Audio)"); the part before
/// the brackets is usually what people call it.
fn short(name: &str) -> String {
    name.split(" (").next().unwrap_or(name).to_string()
}

fn open_with(program: &str, arg: &str) {
    let p = wide(program);
    let a = wide(&format!("\"{arg}\""));
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            pcwstr(&p),
            pcwstr(&a),
            None,
            SW_SHOWNORMAL,
        );
    }
}

const RUN_KEY: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: windows::core::PCWSTR = w!("Fader");

fn startup_enabled() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, Some(0), KEY_READ, &mut key).is_err() {
            return false;
        }
        let found = RegQueryValueExW(key, RUN_VALUE, None, None, None, None).is_ok();
        let _ = RegCloseKey(key);
        found
    }
}

fn set_startup(on: bool) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, Some(0), KEY_SET_VALUE, &mut key).is_err() {
            return;
        }
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let v = wide(&format!("\"{}\"", exe.display()));
                let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
                let _ = RegSetValueExW(key, RUN_VALUE, Some(0), REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(key, RUN_VALUE);
        }
        let _ = RegCloseKey(key);
    }
}

// ---------------------------------------------------------------------------
// Command line, for checking setup from a terminal.

fn cli(args: &[String]) -> i32 {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    println!();
    match args[0].as_str() {
        "--check-update" => {
            let repo = std::fs::read_to_string(config_path())
                .ok()
                .and_then(|t| Config::parse(&t).ok())
                .map(|c| c.updates.repo)
                .unwrap_or_default();
            println!("{}", update::version_text());
            let Some(src) = update::source(&repo, win_update::token()) else {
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
            match update::check(&win_update::fetch, &src, update::current_build()) {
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
            let Ok(en) = audio::enumerator() else {
                println!("Windows audio isn't available.");
                return 1;
            };
            let default = audio::default_output_id(&en);
            for (d, _) in audio::outputs(&en).unwrap_or_default() {
                let mark = if Some(&d.id) == default.as_ref() {
                    "  (default)"
                } else {
                    ""
                };
                println!("{}{mark}", d.name);
            }
            0
        }
        "--apps" => {
            let Ok(en) = audio::enumerator() else {
                return 1;
            };
            let path = config_path();
            let config = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| Config::parse(&t).ok())
                .unwrap_or_else(|| Config::parse(DEFAULT_CONFIG).expect("default is valid"));
            let mut names = NameCache::default();
            let m = Matcher::new(&config.channels);
            for s in audio::sessions(&en, &mut names) {
                let (lvl, muted) = get_level(&s);
                let channels: Vec<&str> = config
                    .channels
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| m.channel_matches(*i, &s.info, Some(&s.info.exe)))
                    .map(|(_, c)| c.name.as_str())
                    .collect();
                let name = if s.info.system {
                    "(Windows sounds)".to_string()
                } else {
                    format!("{}.exe", s.info.exe)
                };
                println!(
                    "{name:<28} pid {:<6} {:>4}%{}  {}",
                    s.info.pid,
                    (lvl * 100.0).round(),
                    if muted { " muted" } else { "" },
                    if channels.is_empty() {
                        "-".to_string()
                    } else {
                        channels.join(", ")
                    }
                );
            }
            println!("\n(Channels with @focused are shown as if that app were in front.)");
            0
        }
        "--check" => {
            let path = args.get(1).map(PathBuf::from).unwrap_or_else(config_path);
            match std::fs::read_to_string(&path) {
                Err(e) => {
                    println!("Couldn't read {}: {e}", path.display());
                    1
                }
                Ok(t) => match Config::parse(&t) {
                    Ok(c) => {
                        println!(
                            "{} is fine: {} channels, {} hotkeys.",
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
        "--check-mirror" => {
            let Ok(en) = audio::enumerator() else {
                return 1;
            };
            let config = std::fs::read_to_string(config_path())
                .ok()
                .and_then(|t| Config::parse(&t).ok())
                .unwrap_or_else(|| Config::parse(DEFAULT_CONFIG).expect("default is valid"));
            let devs: Vec<DeviceInfo> = audio::outputs(&en)
                .unwrap_or_default()
                .into_iter()
                .map(|(d, _)| d)
                .collect();
            let default = audio::default_output_id(&en);
            let from = pick_device(&devs, &config.mirror.from, default.as_deref());
            let to = pick_device(&devs, &config.mirror.to, default.as_deref());
            match (from, to) {
                (Some(f), Some(t)) if f.id != t.id => match mirror::probe(&f.id, &t.id) {
                    Ok(s) => {
                        println!("Dual output can copy {} to {}: {s}", f.name, t.name);
                        0
                    }
                    Err(e) => {
                        println!("Dual output from {} to {} won't work: {e}", f.name, t.name);
                        1
                    }
                },
                (Some(_), Some(t)) => {
                    println!("mirror.from and mirror.to both point at {}.", t.name);
                    1
                }
                _ => {
                    println!(
                        "Couldn't find both devices (from \"{}\", to \"{}\"). Run fader --devices.",
                        config.mirror.from, config.mirror.to
                    );
                    1
                }
            }
        }
        "--export" | "--import" => {
            let Some(file) = args.get(1) else {
                println!("Give a file, e.g. fader {} fader-settings.toml", args[0]);
                return 2;
            };
            let path = config_path();
            if args[0] == "--export" {
                match std::fs::copy(&path, file) {
                    Ok(_) => {
                        println!("Exported {} to {file}.", path.display());
                        0
                    }
                    Err(e) => {
                        println!("Couldn't export: {e}");
                        1
                    }
                }
            } else {
                let text = std::fs::read_to_string(file).unwrap_or_default();
                match crate::core::edit::import_settings(&text) {
                    Ok(c) => {
                        if path.exists() {
                            let _ = std::fs::copy(&path, path.with_file_name("fader.backup.toml"));
                        }
                        match std::fs::write(&path, &text) {
                            Ok(()) => {
                                println!(
                                    "{} If Fader is running, pick Reload settings.",
                                    crate::core::edit::describe(&c)
                                );
                                0
                            }
                            Err(e) => {
                                println!("Couldn't save the settings: {e}");
                                1
                            }
                        }
                    }
                    Err(msg) => {
                        println!("{msg}");
                        1
                    }
                }
            }
        }
        "--quit" => {
            // Used by the installer and uninstaller to close a running Fader.
            match unsafe { FindWindowW(w!("FaderMain"), None) } {
                Ok(h) => {
                    let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                    println!("Fader is closing.");
                }
                Err(_) => println!("Fader isn't running."),
            }
            0
        }
        "--key" => {
            for k in &args[1..] {
                match Hotkey::parse(k) {
                    Ok(h) => println!("{k} -> {h}"),
                    Err(e) => println!("{k}: {e}"),
                }
            }
            0
        }
        _ => {
            println!(
                "Fader {}: per-app volume, hotkeys and dual output.\n",
                env!("CARGO_PKG_VERSION")
            );
            println!("  fader                 run in the tray");
            println!("  fader --devices       list output devices");
            println!("  fader --apps          list apps playing sound and their channels");
            println!("  fader --check [file]  check the settings file");
            println!("  fader --quit          close the running Fader");
            println!("  fader --check-update  look for a newer version");
            println!("  fader --check-mirror  try opening the dual output devices");
            println!("  fader --export <file> save your settings to a file");
            println!(
                "  fader --import <file> use settings from a file (the old ones are backed up)"
            );
            println!("\nSettings: {}", config_path().display());
            0
        }
    }
}
