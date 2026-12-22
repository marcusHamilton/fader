//! Each app's sound session: who's playing, and their level and mute.

use super::devices::output_devices;
use crate::core::mixer::{exe_from_session_id, normalize_exe, SessionInfo};
use crate::win::util::{log, take_pwstr};
use std::collections::HashMap;
use windows::core::{Interface, Result, GUID, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, S_OK};
use windows::Win32::Media::Audio::{
    AudioSessionStateExpired, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2,
    IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Room for a process's full path, in UTF-16 units; well past MAX_PATH.
const PATH_ROOM: usize = 1024;

/// One app's sound stream on one device.
pub struct LiveSession {
    pub info: SessionInfo,
    /// Windows' id for this one stream, stable while it plays.
    pub key: String,
    volume: ISimpleAudioVolume,
}

impl LiveSession {
    /// The session's level (0.0–1.0) and whether it's muted.
    pub fn level(&self) -> (f32, bool) {
        // SAFETY: a live volume object.
        unsafe {
            (
                self.volume.GetMasterVolume().unwrap_or(1.0),
                self.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false),
            )
        }
    }

    pub fn set_level(&self, level: f32) {
        // SAFETY: a live volume object; a null event context is allowed.
        unsafe {
            let _ = self
                .volume
                .SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null::<GUID>());
        }
    }

    pub fn set_mute(&self, mute: bool) {
        // SAFETY: a live volume object; a null event context is allowed.
        unsafe {
            let _ = self.volume.SetMute(mute, std::ptr::null::<GUID>());
        }
    }
}

/// Remembers exe names by process id so we don't open every process each poll.
#[derive(Default)]
pub struct NameCache(HashMap<u32, String>);

impl NameCache {
    pub fn exe(&mut self, pid: u32) -> String {
        if pid == 0 {
            return String::new();
        }
        self.0
            .entry(pid)
            .or_insert_with(|| process_exe(pid).unwrap_or_default())
            .clone()
    }

    pub fn retain(&mut self, live: &[u32]) {
        self.0.retain(|pid, _| live.contains(pid));
    }
}

/// A process handle, closed on drop.
struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The exe name of process `pid`, e.g. "discord.exe".
fn process_exe(pid: u32) -> Option<String> {
    // SAFETY: plain values in; the handle is owned and closed by `Process`.
    let process =
        Process(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut path = [0u16; PATH_ROOM];
    let mut len = path.len() as u32;
    // SAFETY: `path` is writable for `len` units, and Windows writes back how
    // many it used, never more than it was given.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    let path = String::from_utf16_lossy(&path[..(len as usize).min(PATH_ROOM)]);
    Some(normalize_exe(&path))
}

/// Exe of the app that owns the window in front, if any. If Windows won't
/// say (some anti-cheat blocks it), the app's own sound session tells us.
pub fn foreground_exe(names: &mut NameCache, sessions: &[LiveSession]) -> Option<String> {
    let mut pid = 0u32;
    // SAFETY: `pid` is a writable local; an invalid window is checked first.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() {
            return None;
        }
        GetWindowThreadProcessId(window, Some(&mut pid));
    }
    if pid == 0 {
        return None;
    }
    let exe = names.exe(pid);
    if !exe.is_empty() {
        return Some(exe);
    }
    sessions
        .iter()
        .find(|s| s.info.pid == pid && !s.info.system)
        .map(|s| s.info.exe.clone())
}

/// All app sessions on all active output devices, skipping finished ones.
pub fn sessions(devices: &IMMDeviceEnumerator, names: &mut NameCache) -> Vec<LiveSession> {
    read_sessions(devices, names).list
}

/// What's playing, and whether every device could be read. A device can
/// refuse for a moment while the default changes or after sleep, so a list
/// that isn't complete says nothing about apps that seem to be gone.
pub struct Sessions {
    pub list: Vec<LiveSession>,
    pub complete: bool,
}

pub fn read_sessions(devices: &IMMDeviceEnumerator, names: &mut NameCache) -> Sessions {
    let mut list = Vec::new();
    let Ok(outputs) = output_devices(devices) else {
        return Sessions {
            list,
            complete: false,
        };
    };
    let mut complete = true;
    for device in outputs {
        if let Err(e) = sessions_on(&device, names, &mut list) {
            log(format!("Couldn't read the apps on a device: {e}"));
            complete = false;
        }
    }
    if complete {
        let pids: Vec<u32> = list.iter().map(|s| s.info.pid).collect();
        names.retain(&pids);
    }
    Sessions { list, complete }
}

fn sessions_on(
    device: &IMMDevice,
    names: &mut NameCache,
    found: &mut Vec<LiveSession>,
) -> Result<()> {
    // SAFETY: a live device; the manager and its list are new owned COM
    // objects, and indexes stay below the list's count.
    unsafe {
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            if let Some(session) = list
                .GetSession(i)
                .ok()
                .and_then(|c| read_session(&c, names))
            {
                found.push(session);
            }
        }
    }
    Ok(())
}

/// One session as Fader sees it, or None for finished sessions, Fader's own
/// dual-output stream, and sessions with no app behind them.
fn read_session(control: &IAudioSessionControl, names: &mut NameCache) -> Option<LiveSession> {
    // SAFETY: a live session control; the strings it hands out are taken
    // (and freed) by take_pwstr.
    unsafe {
        if control.GetState().ok()? == AudioSessionStateExpired {
            return None;
        }
        let details = control.cast::<IAudioSessionControl2>().ok()?;
        let volume = control.cast::<ISimpleAudioVolume>().ok()?;
        let pid = details.GetProcessId().unwrap_or(0);
        if pid == std::process::id() {
            return None;
        }
        let system = details.IsSystemSoundsSession() == S_OK;
        let key = details
            .GetSessionInstanceIdentifier()
            .map(take_pwstr)
            .unwrap_or_default();
        let exe = if system {
            String::new()
        } else {
            let id = details
                .GetSessionIdentifier()
                .map(take_pwstr)
                .unwrap_or_default();
            exe_from_session_id(&id).unwrap_or_else(|| names.exe(pid))
        };
        if !system && exe.is_empty() {
            return None;
        }
        Some(LiveSession {
            info: SessionInfo { pid, exe, system },
            key,
            volume,
        })
    }
}
