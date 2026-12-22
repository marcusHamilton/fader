//! Asking a headset's dongle whether the headset is on, through Windows'
//! HID driver. The dongle is opened shared, so SteelSeries GG and the like
//! keep working while Fader asks.

use crate::core::headset::{usb_id_in, Dongle, Model};
use crate::win::util::wide;
use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FlushQueue, HidD_FreePreparsedData, HidD_GetHidGuid, HidD_GetPreparsedData, HidP_GetCaps,
    HIDP_CAPS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::System::IO::{
    CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
};

/// How long to wait for the reply to one question, and for the question to go.
const ANSWER_WAIT_MS: u32 = 500;

/// Finds the model's dongle among the HID devices and opens it.
pub fn open(model: &Model) -> Result<Option<Box<dyn Dongle>>, String> {
    let interface = format!("&mi_{:02x}", model.interface);
    let mut last_error = None;
    for path in hid_paths() {
        let lower = path.to_lowercase();
        let ours =
            usb_id_in(&lower).is_some_and(|id| model.makes(id)) && lower.contains(&interface);
        if !ours {
            continue;
        }
        let hid = match Hid::open(&path) {
            Ok(hid) => hid,
            Err(e) => {
                // Logged, since a dongle Fader can't open is never asked.
                last_error = Some(format!("couldn't open its dongle: {e}"));
                continue;
            }
        };
        // An interface can hold several collections; only one has the usage.
        if hid.caps.UsagePage == model.usage_page && hid.caps.Usage == model.usage {
            if hid.caps.OutputReportByteLength == 0 || hid.caps.InputReportByteLength == 0 {
                return Err("its dongle doesn't take questions on this interface".into());
            }
            return Ok(Some(Box::new(hid)));
        }
    }
    last_error.map_or(Ok(None), Err)
}

/// The paths of every HID device plugged in.
fn hid_paths() -> Vec<String> {
    // SAFETY: plain calls into the configuration manager; the buffer is
    // sized from its own answer and only read within its length.
    unsafe {
        let guid = HidD_GetHidGuid();
        let mut len = 0u32;
        if CM_Get_Device_Interface_List_SizeW(
            &mut len,
            &guid,
            PCWSTR::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        ) != CR_SUCCESS
            || len == 0
        {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_Interface_ListW(
            &guid,
            PCWSTR::null(),
            &mut buf,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        ) != CR_SUCCESS
        {
            return Vec::new();
        }
        // A list of NUL-ended strings, ended by an empty one.
        buf.split(|c| *c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }
}

struct Hid {
    handle: HANDLE,
    event: HANDLE,
    caps: HIDP_CAPS,
}

// SAFETY: the handles are owned by this value and only used by whichever
// thread holds it.
unsafe impl Send for Hid {}

impl Hid {
    fn open(path: &str) -> Result<Hid, String> {
        let wpath = wide(path);
        // SAFETY: `wpath` is NUL-ended and alive for the call; the handles
        // made here are closed by Drop; the preparsed data is freed at once.
        unsafe {
            let handle = CreateFileW(
                PCWSTR(wpath.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .map_err(|e| e.message())?;
            let event = match CreateEventW(None, true, false, PCWSTR::null()) {
                Ok(e) => e,
                Err(e) => {
                    let _ = CloseHandle(handle);
                    return Err(e.message());
                }
            };
            // Owns the handles from here, so every way out closes them once.
            let mut hid = Hid {
                handle,
                event,
                caps: HIDP_CAPS::default(),
            };
            let mut data = PHIDP_PREPARSED_DATA::default();
            if HidD_GetPreparsedData(handle, &mut data) == 0 {
                return Err("Windows has no report details for it".into());
            }
            let ok = HidP_GetCaps(data, &mut hid.caps).is_ok();
            HidD_FreePreparsedData(data);
            if ok {
                Ok(hid)
            } else {
                Err("Windows couldn't read its capabilities".into())
            }
        }
    }

    /// Runs one overlapped read or write and waits for it, cancelling it
    /// when it takes too long. Returns the bytes moved, or None on timeout.
    fn wait(
        &self,
        overlapped: &mut OVERLAPPED,
        started: windows::core::Result<()>,
    ) -> Result<Option<u32>, String> {
        const IO_PENDING: i32 = 0x800703E5u32 as i32;
        if let Err(e) = started {
            if e.code().0 != IO_PENDING {
                return Err(e.message());
            }
        }
        let mut moved = 0u32;
        // SAFETY: `overlapped` and the buffer behind it outlive the I/O: on a
        // timeout the I/O is cancelled and waited for before returning.
        unsafe {
            match GetOverlappedResultEx(self.handle, overlapped, &mut moved, ANSWER_WAIT_MS, false)
            {
                Ok(()) => Ok(Some(moved)),
                Err(e) => {
                    let _ = CancelIoEx(self.handle, Some(overlapped));
                    let _ = GetOverlappedResult(self.handle, overlapped, &mut moved, true);
                    // Only running out of time is "no answer"; anything else
                    // (unplugged, say) drops the dongle to be looked for again.
                    const WAIT_TIMEOUT: i32 = 0x80070102u32 as i32;
                    if e.code().0 == WAIT_TIMEOUT {
                        Ok(None)
                    } else {
                        Err(e.message())
                    }
                }
            }
        }
    }

    fn overlapped(&self) -> OVERLAPPED {
        OVERLAPPED {
            hEvent: self.event,
            ..Default::default()
        }
    }
}

impl Dongle for Hid {
    fn ask(&mut self, model: &Model) -> Result<Option<Vec<u8>>, String> {
        let mut question = vec![0u8; self.caps.OutputReportByteLength as usize];
        // Report id 0 first, as Windows wants for a device without ids.
        let end = (1 + model.request.len()).min(question.len());
        question[1..end].copy_from_slice(&model.request[..end - 1]);
        // SAFETY: a live handle; drops replies nobody read, so the next
        // one answers this question.
        unsafe {
            let _ = HidD_FlushQueue(self.handle);
        }
        let mut ov = self.overlapped();
        // SAFETY: the buffer and `ov` live until `wait` has finished the I/O.
        let started = unsafe { WriteFile(self.handle, Some(&question), None, Some(&mut ov)) };
        if self.wait(&mut ov, started)?.is_none() {
            return Err("the dongle didn't take the question".into());
        }
        let mut other = None;
        for _ in 0..4 {
            let mut buf = vec![0u8; self.caps.InputReportByteLength as usize];
            let mut ov = self.overlapped();
            // SAFETY: as above.
            let started = unsafe { ReadFile(self.handle, Some(&mut buf), None, Some(&mut ov)) };
            let Some(n) = self.wait(&mut ov, started)? else {
                break;
            };
            // Leaves off the report id.
            let reply = buf.get(1..n as usize).unwrap_or_default().to_vec();
            if (model.read)(&reply).is_some() {
                return Ok(Some(reply));
            }
            other = Some(reply);
        }
        Ok(other)
    }
}

impl Drop for Hid {
    fn drop(&mut self) {
        // SAFETY: both handles are owned by this value and closed once.
        unsafe {
            let _ = CloseHandle(self.handle);
            let _ = CloseHandle(self.event);
        }
    }
}
