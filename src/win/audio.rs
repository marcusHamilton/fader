//! Devices, app sessions and the two undocumented-but-stable Windows audio
//! policy interfaces (the ones EarTrumpet and SoundSwitch rely on).
#![allow(non_snake_case)]

use crate::core::devices::{per_app_device_id, DeviceInfo};
use crate::core::mixer::{exe_from_session_id, normalize_exe, SessionInfo};
use crate::win::util::{pcwstr, take_pwstr, wide};
use std::collections::HashMap;
use std::ffi::c_void;
use windows::core::{IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, eRender, AudioSessionStateExpired, EDataFlow, ERole,
    IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

pub fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub fn device_info(d: &IMMDevice) -> windows::core::Result<DeviceInfo> {
    unsafe {
        let id = take_pwstr(d.GetId()?);
        let store = d.OpenPropertyStore(STGM_READ)?;
        let name = store
            .GetValue(&PKEY_Device_FriendlyName)
            .map(|v| v.to_string())
            .unwrap_or_default();
        Ok(DeviceInfo { id, name })
    }
}

/// Every active output device.
pub fn outputs(en: &IMMDeviceEnumerator) -> windows::core::Result<Vec<(DeviceInfo, IMMDevice)>> {
    unsafe {
        let col = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut v = Vec::new();
        for i in 0..col.GetCount()? {
            let d = col.Item(i)?;
            if let Ok(info) = device_info(&d) {
                v.push((info, d));
            }
        }
        Ok(v)
    }
}

pub fn default_output_id(en: &IMMDeviceEnumerator) -> Option<String> {
    unsafe {
        en.GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .map(|d| take_pwstr(d.GetId().unwrap_or(PWSTR::null())))
    }
}

/// The Windows master volume of the default output: (level, muted).
pub fn master(
    en: &IMMDeviceEnumerator,
) -> windows::core::Result<(IEndpointVolumeHandle, f32, bool)> {
    unsafe {
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let v: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
        let level = v.GetMasterVolumeLevelScalar()?;
        let muted = v.GetMute()?.as_bool();
        Ok((IEndpointVolumeHandle(v), level, muted))
    }
}

pub struct IEndpointVolumeHandle(IAudioEndpointVolume);

impl IEndpointVolumeHandle {
    pub fn set(&self, level: f32, muted: bool) {
        unsafe {
            let _ = self
                .0
                .SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null::<GUID>());
            let _ = self.0.SetMute(muted, std::ptr::null::<GUID>());
        }
    }
}

pub fn device_by_id(en: &IMMDeviceEnumerator, id: &str) -> windows::core::Result<IMMDevice> {
    let w = wide(id);
    unsafe { en.GetDevice(pcwstr(&w)) }
}

/// One app's sound stream on one device.
pub struct LiveSession {
    pub info: SessionInfo,
    pub key: String,
    pub volume: ISimpleAudioVolume,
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

pub fn process_exe(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        ok.ok()?;
        Some(normalize_exe(&String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }
}

/// Exe of the app that owns the window in front, if any. If Windows won't
/// say (some anti-cheat blocks it), the app's own sound session tells us.
pub fn foreground_exe(names: &mut NameCache, sessions: &[LiveSession]) -> Option<String> {
    unsafe {
        let hwnd: HWND = GetForegroundWindow();
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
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
}

/// All app sessions on all active output devices, skipping finished ones.
pub fn sessions(en: &IMMDeviceEnumerator, names: &mut NameCache) -> Vec<LiveSession> {
    let mut out = Vec::new();
    let Ok(devices) = outputs(en) else { return out };
    for (_, dev) in devices {
        let r: windows::core::Result<()> = (|| unsafe {
            let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
            let list = mgr.GetSessionEnumerator()?;
            for i in 0..list.GetCount()? {
                let Ok(ctl) = list.GetSession(i) else {
                    continue;
                };
                if ctl
                    .GetState()
                    .map(|s| s == AudioSessionStateExpired)
                    .unwrap_or(true)
                {
                    continue;
                }
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(volume) = ctl.cast::<ISimpleAudioVolume>() else {
                    continue;
                };
                let pid = ctl2.GetProcessId().unwrap_or(0);
                // Fader's own dual-output stream isn't an app to mix.
                if pid == std::process::id() {
                    continue;
                }
                let system = ctl2.IsSystemSoundsSession() == windows::Win32::Foundation::S_OK;
                let key = ctl2
                    .GetSessionInstanceIdentifier()
                    .map(take_pwstr)
                    .unwrap_or_default();
                let exe = if system {
                    String::new()
                } else {
                    let id = ctl2
                        .GetSessionIdentifier()
                        .map(take_pwstr)
                        .unwrap_or_default();
                    exe_from_session_id(&id).unwrap_or_else(|| names.exe(pid))
                };
                if !system && exe.is_empty() {
                    continue;
                }
                out.push(LiveSession {
                    info: SessionInfo { pid, exe, system },
                    key,
                    volume,
                });
            }
            Ok(())
        })();
        if let Err(e) = r {
            crate::win::util::log(format!("Couldn't read the apps on a device: {e}"));
        }
    }
    let pids: Vec<u32> = out.iter().map(|s| s.info.pid).collect();
    names.retain(&pids);
    out
}

pub fn get_level(s: &LiveSession) -> (f32, bool) {
    unsafe {
        (
            s.volume.GetMasterVolume().unwrap_or(1.0),
            s.volume.GetMute().map(|b| b.as_bool()).unwrap_or(false),
        )
    }
}

pub fn set_level(s: &LiveSession, level: f32) {
    unsafe {
        let _ = s
            .volume
            .SetMasterVolume(level.clamp(0.0, 1.0), std::ptr::null::<GUID>());
    }
}

pub fn set_mute(s: &LiveSession, mute: bool) {
    unsafe {
        let _ = s.volume.SetMute(mute, std::ptr::null::<GUID>());
    }
}

// ---------------------------------------------------------------------------
// IPolicyConfig: sets the Windows default device. Undocumented, but its layout
// has been the same since Windows 7 and the Sound control panel uses it.

#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn Unused1(&self) -> HRESULT;
    fn Unused2(&self) -> HRESULT;
    fn Unused3(&self) -> HRESULT;
    fn Unused4(&self) -> HRESULT;
    fn Unused5(&self) -> HRESULT;
    fn Unused6(&self) -> HRESULT;
    fn Unused7(&self) -> HRESULT;
    fn Unused8(&self) -> HRESULT;
    fn GetPropertyValue(&self) -> HRESULT;
    fn SetPropertyValue(&self) -> HRESULT;
    fn SetDefaultEndpoint(&self, device_id: PCWSTR, role: ERole) -> HRESULT;
    fn SetEndpointVisibility(&self, device_id: PCWSTR, visible: i16) -> HRESULT;
}

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// Makes `id` the Windows default output for games and media. The
/// "communications" default is left alone, so a headset kept for calls stays.
pub fn set_default_output(id: &str) -> windows::core::Result<()> {
    unsafe {
        let pc: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        let w = wide(id);
        pc.SetDefaultEndpoint(pcwstr(&w), eConsole).ok()?;
        pc.SetDefaultEndpoint(pcwstr(&w), eMultimedia).ok()?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Per-app output device: the setting behind Settings > Sound > Volume mixer
// > app > Output device. Two interface ids exist (Windows 10 21H2 and later,
// and earlier builds) with the same layout.

macro_rules! audio_policy_factory {
    ($name:ident, $iid:literal) => {
        #[windows::core::interface($iid)]
        unsafe trait $name: IUnknown {
            fn GetIids(&self) -> HRESULT;
            fn GetRuntimeClassName(&self) -> HRESULT;
            fn GetTrustLevel(&self) -> HRESULT;
            fn AddCtxVolumeChange(&self) -> HRESULT;
            fn RemoveCtxVolumeChanged(&self) -> HRESULT;
            fn AddRingerVibrateStateChanged(&self) -> HRESULT;
            fn RemoveRingerVibrateStateChange(&self) -> HRESULT;
            fn SetVolumeGroupGainForId(&self) -> HRESULT;
            fn GetVolumeGroupGainForId(&self) -> HRESULT;
            fn GetActiveVolumeGroupForEndpointId(&self) -> HRESULT;
            fn GetVolumeGroupsForEndpoint(&self) -> HRESULT;
            fn GetCurrentVolumeContext(&self) -> HRESULT;
            fn SetVolumeGroupMuteForId(&self) -> HRESULT;
            fn GetVolumeGroupMuteForId(&self) -> HRESULT;
            fn SetRingerVibrateState(&self) -> HRESULT;
            fn GetRingerVibrateState(&self) -> HRESULT;
            fn SetPreferredChatApplication(&self) -> HRESULT;
            fn ResetPreferredChatApplication(&self) -> HRESULT;
            fn GetPreferredChatApplication(&self) -> HRESULT;
            fn GetCurrentChatApplications(&self) -> HRESULT;
            fn AddChatContextChanged(&self) -> HRESULT;
            fn RemoveChatContextChanged(&self) -> HRESULT;
            fn SetPersistedDefaultAudioEndpoint(
                &self,
                pid: u32,
                flow: EDataFlow,
                role: ERole,
                device_id: *mut c_void,
            ) -> HRESULT;
            fn GetPersistedDefaultAudioEndpoint(
                &self,
                pid: u32,
                flow: EDataFlow,
                role: ERole,
                device_id: *mut *mut c_void,
            ) -> HRESULT;
            fn ClearAllPersistedApplicationDefaultEndpoints(&self) -> HRESULT;
        }
    };
}
audio_policy_factory!(
    IAudioPolicyConfigFactory21H2,
    "ab3d4648-e242-459f-b02f-541c70306324"
);
audio_policy_factory!(
    IAudioPolicyConfigFactoryOld,
    "2a59116d-6c4f-45e0-a74f-707e3fef9258"
);

enum Factory {
    New(IAudioPolicyConfigFactory21H2),
    Old(IAudioPolicyConfigFactoryOld),
}

pub struct PerAppRouting(Factory);

impl PerAppRouting {
    pub fn new() -> windows::core::Result<Self> {
        let class = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        unsafe {
            match RoGetActivationFactory::<IAudioPolicyConfigFactory21H2>(&class) {
                Ok(f) => Ok(PerAppRouting(Factory::New(f))),
                Err(_) => RoGetActivationFactory::<IAudioPolicyConfigFactoryOld>(&class)
                    .map(|f| PerAppRouting(Factory::Old(f))),
            }
        }
    }

    /// Sends process `pid`'s sound to `endpoint_id`, or back to the Windows
    /// default when `None`. Windows remembers this per app.
    pub fn set(&self, pid: u32, endpoint_id: Option<&str>) -> windows::core::Result<()> {
        let h = endpoint_id.map(|id| HSTRING::from(per_app_device_id(id)));
        // An HSTRING is one pointer; null means "no override".
        let raw: *mut c_void = match &h {
            Some(h) => unsafe { std::mem::transmute_copy::<HSTRING, *mut c_void>(h) },
            None => std::ptr::null_mut(),
        };
        unsafe {
            for role in [eConsole, eMultimedia] {
                match &self.0 {
                    Factory::New(f) => f
                        .SetPersistedDefaultAudioEndpoint(pid, eRender, role, raw)
                        .ok()?,
                    Factory::Old(f) => f
                        .SetPersistedDefaultAudioEndpoint(pid, eRender, role, raw)
                        .ok()?,
                }
            }
        }
        Ok(())
    }
}
