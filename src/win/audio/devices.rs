//! Output devices: listing them, the default one and its master volume.
// COM method names keep their Windows spelling.
#![allow(non_snake_case)]

use crate::core::devices::{communications_follow, DeviceInfo};
use crate::core::headset::{usb_id_in, UsbId};
use crate::win::util::{pcwstr, take_pwstr, wide};
use windows::core::{IUnknown, Result, GUID, HRESULT, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eMultimedia, eRender, ERole, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};

/// Windows' list of audio devices. Needs COM on the calling thread.
pub fn enumerator() -> Result<IMMDeviceEnumerator> {
    // SAFETY: creates a new owned COM object from a known class id.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// A device's id and the name Windows shows for it.
fn device_info(device: &IMMDevice) -> Result<DeviceInfo> {
    // SAFETY: a live device. GetId's string is taken (and freed) by
    // take_pwstr; the property value is copied out before the store drops.
    unsafe {
        let id = take_pwstr(device.GetId()?);
        let name = device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_FriendlyName)
            .map(|v| v.to_string())
            .unwrap_or_default();
        Ok(DeviceInfo { id, name })
    }
}

/// Every active output device.
pub fn outputs(devices: &IMMDeviceEnumerator) -> Result<Vec<(DeviceInfo, IMMDevice)>> {
    // SAFETY: a live enumerator; indexes stay below the collection's count.
    unsafe {
        let collection = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut found = Vec::new();
        for i in 0..collection.GetCount()? {
            let device = collection.Item(i)?;
            if let Ok(info) = device_info(&device) {
                found.push((info, device));
            }
        }
        Ok(found)
    }
}

/// Every active output device, without its name: for reading the apps on
/// each, where the name would be thrown away.
pub fn output_devices(devices: &IMMDeviceEnumerator) -> Result<Vec<IMMDevice>> {
    // SAFETY: a live enumerator; indexes stay below the collection's count.
    unsafe {
        let collection = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        (0..collection.GetCount()?)
            .map(|i| collection.Item(i))
            .collect()
    }
}

/// Every active output device, with the USB device it plays on when
/// Windows says.
pub fn outputs_with_usb(devices: &IMMDeviceEnumerator) -> Vec<(DeviceInfo, Option<UsbId>)> {
    // The audio endpoint's own hardware id, like
    // "{1}.USB\VID_1038&PID_2232&MI_00\...".
    const HARDWARE_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc),
        pid: 2,
    };
    let Ok(found) = outputs(devices) else {
        return Vec::new();
    };
    found
        .into_iter()
        .map(|(info, device)| {
            // SAFETY: a live device; the value is copied out before the store drops.
            let usb = unsafe {
                device
                    .OpenPropertyStore(STGM_READ)
                    .and_then(|s| s.GetValue(&HARDWARE_ID))
                    .ok()
                    .and_then(|v| usb_id_in(&v.to_string()))
            };
            (info, usb)
        })
        .collect()
}

/// The id of the device games and media play on by default.
pub fn default_output_id(devices: &IMMDeviceEnumerator) -> Option<String> {
    default_id(devices, eConsole)
}

/// The id of the default output for one role.
fn default_id(devices: &IMMDeviceEnumerator, role: ERole) -> Option<String> {
    // SAFETY: a live enumerator; the id string is freed by take_pwstr.
    unsafe {
        let device = devices.GetDefaultAudioEndpoint(eRender, role).ok()?;
        Some(take_pwstr(device.GetId().ok()?))
    }
}

/// The default output for one role, with its name.
fn default_device(devices: &IMMDeviceEnumerator, role: ERole) -> Option<DeviceInfo> {
    // SAFETY: a live enumerator; the device is a new owned COM object.
    let device = unsafe { devices.GetDefaultAudioEndpoint(eRender, role).ok()? };
    device_info(&device).ok()
}

/// Windows' two output defaults: the main one, for games and media, and
/// the one for calls ("communications").
pub struct Defaults {
    pub main: Option<DeviceInfo>,
    pub calls: Option<DeviceInfo>,
}

pub fn defaults(devices: &IMMDeviceEnumerator) -> Defaults {
    Defaults {
        main: default_device(devices, eConsole),
        calls: default_device(devices, eCommunications),
    }
}

/// The name Windows shows for the device `id`, plugged in or not.
pub fn device_name(devices: &IMMDeviceEnumerator, id: &str) -> Option<String> {
    let info = device_info(&device_by_id(devices, id).ok()?).ok()?;
    (!info.name.is_empty()).then_some(info.name)
}

/// The ids of Windows' main and calls defaults, without their names.
pub fn default_ids(devices: &IMMDeviceEnumerator) -> (Option<String>, Option<String>) {
    (
        default_id(devices, eConsole),
        default_id(devices, eCommunications),
    )
}

pub fn device_by_id(devices: &IMMDeviceEnumerator, id: &str) -> Result<IMMDevice> {
    let id = wide(id);
    // SAFETY: `id` is a NUL-terminated wide string alive for the call.
    unsafe { devices.GetDevice(pcwstr(&id)) }
}

/// The Windows master volume of the default output, and its level and mute.
pub fn master(devices: &IMMDeviceEnumerator) -> Result<(MasterVolume, f32, bool)> {
    // SAFETY: a live enumerator; the volume object is a new owned COM object.
    unsafe {
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        let level = volume.GetMasterVolumeLevelScalar()?;
        let muted = volume.GetMute()?.as_bool();
        Ok((MasterVolume(volume), level, muted))
    }
}

/// The default output's master volume control.
pub struct MasterVolume(IAudioEndpointVolume);

impl MasterVolume {
    pub fn set(&self, level: f32, muted: bool) {
        // SAFETY: a live volume object; a null event context is allowed.
        unsafe {
            let _ = self
                .0
                .SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null::<GUID>());
            let _ = self.0.SetMute(muted, std::ptr::null::<GUID>());
        }
    }
}

// IPolicyConfig sets the Windows default device. Undocumented, but its layout
// has been the same since Windows 7 and the Sound control panel uses it.
// Only the methods Fader calls have real signatures; the others are
// placeholders that keep the vtable in order and are never called.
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
/// default for calls moves too when it was on the same device, or on a
/// virtual mixer like Voicemeeter; a separate headset kept for calls stays
/// where it is.
pub fn set_default_output(id: &str) -> Result<()> {
    let devices = enumerator()?;
    let before = defaults(&devices);
    let calls_follow = communications_follow(
        before.main.as_ref().map(|d| d.id.as_str()),
        before.calls.as_ref(),
    );
    let mut roles = vec![eConsole, eMultimedia];
    if calls_follow {
        roles.push(eCommunications);
    }
    set_default_for(id, &roles)
}

/// Makes `id` the Windows default for calls only.
pub fn set_calls_output(id: &str) -> Result<()> {
    set_default_for(id, &[eCommunications])
}

fn set_default_for(id: &str, roles: &[ERole]) -> Result<()> {
    let id = wide(id);
    // SAFETY: a new owned COM object from a known class id; `id` is a
    // NUL-terminated wide string alive for every call; SetDefaultEndpoint
    // sits at the vtable slot declared above, unchanged since Windows 7.
    unsafe {
        let policy: IPolicyConfig =
            CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        for role in roles {
            policy.SetDefaultEndpoint(pcwstr(&id), *role).ok()?;
        }
    }
    Ok(())
}
