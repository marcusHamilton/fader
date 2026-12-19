//! Dual output: records what one device is playing (WASAPI loopback, the
//! same thing screen recorders use) and plays it on a second device, through
//! the drift buffer so the two cards' clocks can't pull them apart.

use crate::core::drift::DriftBuffer;
use crate::win::audio::{device_by_id, enumerator};
use crate::win::util::{log, wide};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::GUID;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    IAudioCaptureClient, IAudioClient, IAudioRenderClient, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    WaitForSingleObject,
};

/// How much audio the buffer between the cards holds (ms).
const BUFFER_MS: u32 = 20;
/// How much the second card is asked to queue (ms, in 100 ns units below).
const RENDER_MS: i64 = 30;

/// Settings the main thread can change while the copy runs.
pub struct MirrorShared {
    stop: AtomicBool,
    /// Can't run at all (not just a device unplugged): the app turns it off.
    failed: AtomicBool,
    gain_bits: AtomicU32,
    pub status: Mutex<String>,
}

impl MirrorShared {
    pub fn set_gain(&self, g: f32) {
        self.gain_bits.store(g.to_bits(), Ordering::Relaxed);
    }
    fn gain(&self) -> f32 {
        f32::from_bits(self.gain_bits.load(Ordering::Relaxed))
    }
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    fn set_status(&self, s: impl Into<String>) {
        let s = s.into();
        log(format!("Dual output: {s}"));
        if let Ok(mut st) = self.status.lock() {
            *st = s;
        }
    }
}

pub struct Mirror {
    pub shared: Arc<MirrorShared>,
    thread: Option<JoinHandle<()>>,
    pub from_id: String,
    pub to_id: String,
    pub to_name: String,
}

impl Mirror {
    pub fn start(from_id: String, to_id: String, to_name: String, gain: f32) -> Mirror {
        let shared = Arc::new(MirrorShared {
            stop: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            gain_bits: AtomicU32::new(gain.to_bits()),
            status: Mutex::new("starting".into()),
        });
        let (s, f, t) = (shared.clone(), from_id.clone(), to_id.clone());
        let thread = std::thread::Builder::new()
            .name("fader-mirror".into())
            .spawn(move || worker(s, f, t))
            .ok();
        Mirror {
            shared,
            thread,
            from_id,
            to_id,
            to_name,
        }
    }

    pub fn stop(mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn worker(shared: Arc<MirrorShared>, from: String, to: String) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut task_index = 0u32;
    let task_name = wide("Pro Audio");
    let mmcss = unsafe {
        AvSetMmThreadCharacteristicsW(windows::core::PCWSTR(task_name.as_ptr()), &mut task_index)
    }
    .ok();

    let mut failures = 0u32;
    while !shared.stop.load(Ordering::Relaxed) {
        match run_once(&shared, &from, &to) {
            Ok(()) => break,
            Err(e) => {
                failures += 1;
                shared.set_status(format!("paused, will retry ({e})"));
                // Back off a little each time, e.g. while a device is unplugged.
                let wait = Duration::from_millis((500 * failures.min(10)) as u64);
                let mut waited = Duration::ZERO;
                while waited < wait && !shared.stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                    waited += Duration::from_millis(100);
                }
            }
        }
    }

    if let Some(h) = mmcss {
        unsafe {
            let _ = AvRevertMmThreadCharacteristics(h);
        }
    }
    unsafe { CoUninitialize() };
}

struct OwnedFormat(*mut WAVEFORMATEX);
impl Drop for OwnedFormat {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0 as *const _)) }
    }
}

struct OwnedEvent(HANDLE);
impl Drop for OwnedEvent {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn is_float32(fmt: &WAVEFORMATEX) -> bool {
    if fmt.wBitsPerSample != 32 {
        return false;
    }
    if fmt.wFormatTag as u32 == WAVE_FORMAT_IEEE_FLOAT {
        return true;
    }
    if fmt.wFormatTag as u32 == WAVE_FORMAT_EXTENSIBLE && fmt.cbSize >= 22 {
        let ext = unsafe { &*(fmt as *const WAVEFORMATEX as *const WAVEFORMATEXTENSIBLE) };
        let sub: GUID = unsafe { std::ptr::read_unaligned(std::ptr::addr_of!(ext.SubFormat)) };
        return sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    }
    false
}

/// Runs until asked to stop (Ok) or something goes wrong (Err, retried).
fn run_once(shared: &MirrorShared, from: &str, to: &str) -> windows::core::Result<()> {
    unsafe {
        let en = enumerator()?;
        let src_dev = device_by_id(&en, from)?;
        let dst_dev = device_by_id(&en, to)?;

        let src: IAudioClient = src_dev.Activate(CLSCTX_ALL, None)?;
        let fmt = OwnedFormat(src.GetMixFormat()?);
        let f = &*fmt.0;
        if !is_float32(f) {
            shared.set_status("The first device uses a sound format Fader can't copy.");
            shared.failed.store(true, Ordering::Relaxed);
            return Ok(());
        }
        let channels = f.nChannels as usize;
        let rate = f.nSamplesPerSec;

        // 100 ms of loopback buffer is plenty; packets arrive every ~10 ms.
        src.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            1_000_000,
            0,
            fmt.0,
            None,
        )?;
        let capture: IAudioCaptureClient = src.GetService()?;

        let dst: IAudioClient = dst_dev.Activate(CLSCTX_ALL, None)?;
        // Same format as the source; Windows converts rate and channel count
        // for the second device if they differ.
        dst.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            RENDER_MS * 10_000,
            0,
            fmt.0,
            None,
        )?;
        let event = OwnedEvent(CreateEventW(None, false, false, None)?);
        dst.SetEventHandle(event.0)?;
        let render: IAudioRenderClient = dst.GetService()?;
        let render_cap = dst.GetBufferSize()?;

        let target = (rate * BUFFER_MS / 1000) as usize;
        let mut buf = DriftBuffer::new(channels, target, target * 8);
        let mut scratch: Vec<f32> = Vec::new();

        // Start with silence queued so the first period doesn't underrun.
        let p = render.GetBuffer(render_cap)?;
        std::ptr::write_bytes(p, 0, render_cap as usize * channels * 4);
        render.ReleaseBuffer(render_cap, 0)?;

        src.Start()?;
        dst.Start()?;
        shared.set_status("on");

        let result = (|| -> windows::core::Result<()> {
            while !shared.stop.load(Ordering::Relaxed) {
                // Wakes every audio period (~10 ms) when the second card wants more.
                let w = WaitForSingleObject(event.0, 200);
                // Drain everything the first device has played since last time.
                loop {
                    let next = capture.GetNextPacketSize()?;
                    if next == 0 {
                        break;
                    }
                    let mut data = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        buf.push_silence(frames as usize);
                    } else {
                        let s = std::slice::from_raw_parts(
                            data as *const f32,
                            frames as usize * channels,
                        );
                        buf.push(s);
                    }
                    capture.ReleaseBuffer(frames)?;
                }
                if w != WAIT_OBJECT_0 {
                    continue;
                }
                let padding = dst.GetCurrentPadding()?;
                let want = render_cap.saturating_sub(padding);
                if want == 0 {
                    continue;
                }
                scratch.resize(want as usize * channels, 0.0);
                buf.pull(&mut scratch, shared.gain());
                let p = render.GetBuffer(want)?;
                std::ptr::copy_nonoverlapping(scratch.as_ptr() as *const u8, p, scratch.len() * 4);
                render.ReleaseBuffer(want, 0)?;
            }
            Ok(())
        })();

        let _ = src.Stop();
        let _ = dst.Stop();
        if buf.stats.underruns + buf.stats.overflows > 0 {
            log(format!(
                "Dual output stopped: {} gaps, {} catch-ups",
                buf.stats.underruns, buf.stats.overflows
            ));
        }
        result
    }
}

/// For the --check-mirror command: makes sure both devices open with the
/// settings the copy uses, without leaving anything running.
pub fn probe(from: &str, to: &str) -> Result<String, String> {
    unsafe {
        let en = enumerator().map_err(|e| e.to_string())?;
        let src: IAudioClient = device_by_id(&en, from)
            .and_then(|d| d.Activate(CLSCTX_ALL, None))
            .map_err(|e| format!("first device: {e}"))?;
        let fmt = OwnedFormat(src.GetMixFormat().map_err(|e| e.to_string())?);
        let f = &*fmt.0;
        if !is_float32(f) {
            return Err("the first device doesn't use 32-bit float".into());
        }
        src.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            1_000_000,
            0,
            fmt.0,
            None,
        )
        .map_err(|e| format!("couldn't record the first device: {e}"))?;
        let dst: IAudioClient = device_by_id(&en, to)
            .and_then(|d| d.Activate(CLSCTX_ALL, None))
            .map_err(|e| format!("second device: {e}"))?;
        dst.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            RENDER_MS * 10_000,
            0,
            fmt.0,
            None,
        )
        .map_err(|e| format!("couldn't play on the second device: {e}"))?;
        let _ = f;
        Ok(format!(
            "{} channels at {} Hz, second device buffer {} frames",
            { f.nChannels },
            { f.nSamplesPerSec },
            dst.GetBufferSize().unwrap_or(0)
        ))
    }
}
