//! Per-app output device: the setting behind Settings > Sound > Volume
//! mixer > app > Output device. Two interface ids exist (Windows 10 21H2 and
//! later, and earlier builds) with the same layout. Only the method Fader
//! calls has a real signature; the rest keep the vtable in order and are
//! never called.
// COM method names keep their Windows spelling.
#![allow(non_snake_case)]

use crate::core::devices::per_app_device_id;
use std::ffi::c_void;
use windows::core::{IUnknown, Result, HRESULT, HSTRING};
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole,
};
use windows::Win32::System::WinRT::RoGetActivationFactory;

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

/// Sends one app's sound to a chosen device. Windows remembers it per app.
pub struct PerAppRouting(Factory);

impl PerAppRouting {
    pub fn new() -> Result<Self> {
        let class = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        // SAFETY: `class` is an HSTRING alive for both calls; each returns a
        // new owned factory, and its interface id picks the matching layout.
        unsafe {
            match RoGetActivationFactory::<IAudioPolicyConfigFactory21H2>(&class) {
                Ok(f) => Ok(PerAppRouting(Factory::New(f))),
                Err(_) => RoGetActivationFactory::<IAudioPolicyConfigFactoryOld>(&class)
                    .map(|f| PerAppRouting(Factory::Old(f))),
            }
        }
    }

    /// Sends process `pid`'s sound to `endpoint_id`, or back to the Windows
    /// default when `None`.
    pub fn set(&self, pid: u32, endpoint_id: Option<&str>) -> Result<()> {
        let device = endpoint_id.map(|id| HSTRING::from(per_app_device_id(id)));
        let raw = device.as_ref().map_or(std::ptr::null_mut(), hstring_handle);
        // All three roles, so a call app's voice stream goes there too.
        for role in [eConsole, eMultimedia, eCommunications] {
            // SAFETY: `raw` is null ("no override") or the handle of
            // `device`, which outlives the call; the method sits at the slot
            // declared above for both interface versions.
            let set = unsafe {
                match &self.0 {
                    Factory::New(f) => f.SetPersistedDefaultAudioEndpoint(pid, eRender, role, raw),
                    Factory::Old(f) => f.SetPersistedDefaultAudioEndpoint(pid, eRender, role, raw),
                }
            };
            set.ok()?;
        }
        Ok(())
    }
}

/// The raw handle inside an HSTRING, which this interface takes untyped.
fn hstring_handle(s: &HSTRING) -> *mut c_void {
    // SAFETY: HSTRING is `repr(transparent)` over a single pointer, so
    // copying its bits gives that pointer. The copy is only borrowed: `s`
    // still owns and frees the string.
    unsafe { std::mem::transmute_copy::<HSTRING, *mut c_void>(s) }
}
