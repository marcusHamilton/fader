//! Dual output: records what one device is playing (WASAPI loopback, the
//! same thing screen recorders use) and plays it on a second device, through
//! the drift buffer so the two cards' clocks can't pull them apart.

use crate::core::drift::{sync_plan, DriftBuffer, Slack};
use crate::win::audio::{device_by_id, enumerator};
use crate::win::util::{log, wide};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::{Interface, GUID};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    IAudioCaptureClient, IAudioClient, IAudioClient3, IAudioRenderClient, IMMDevice,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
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
        let thread = match std::thread::Builder::new()
            .name("fader-mirror".into())
            .spawn(move || worker(s, f, t))
        {
            Ok(t) => Some(t),
            Err(e) => {
                shared.set_status(format!("couldn't start: {e}"));
                shared.failed.store(true, Ordering::Relaxed);
                None
            }
        };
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

        // How often the first device delivers audio to the copy.
        let mut src_period_hns = 0i64;
        src.GetDevicePeriod(Some(&mut src_period_hns), None)?;
        let capture_period =
            ((src_period_hns.max(10_000) as u64 * rate as u64) / 10_000_000) as u32;

        let (dst, render_period, low_latency) = open_output(&dst_dev, fmt.0, rate)?;
        let event = OwnedEvent(CreateEventW(None, false, false, None)?);
        dst.SetEventHandle(event.0)?;
        let render: IAudioRenderClient = dst.GetService()?;
        let render_cap = dst.GetBufferSize()?;

        let plan = sync_plan(rate, capture_period, render_period);
        let queue = plan.render_queue.min(render_cap);
        let mut slack = Slack::new(plan, rate);
        let target = slack.target();
        // Room for 8x the target, so the buffer never has to reallocate here.
        let mut buf = DriftBuffer::new(channels, target, plan.max_target * 8);
        // Sized once; the loop never asks for more than `queue` frames.
        let mut scratch: Vec<f32> = vec![0.0; queue as usize * channels];
        let mut seen_gaps = 0u64;
        let started = std::time::Instant::now();
        let ms = || started.elapsed().as_millis() as u64;
        let mut last_audio_ms = 0u64;
        log(format!(
            "Dual output timing: source every {:.1} ms, second device every {:.1} ms{}, about {:.0} ms behind",
            capture_period as f32 * 1000.0 / rate as f32,
            render_period as f32 * 1000.0 / rate as f32,
            if low_latency { " (low-latency mode)" } else { "" },
            (capture_period as usize + target + queue as usize) as f32 * 1000.0 / rate as f32
        ));

        // Start with a little silence queued so the first period doesn't run dry.
        let p = render.GetBuffer(queue)?;
        std::ptr::write_bytes(p, 0, queue as usize * channels * 4);
        render.ReleaseBuffer(queue, 0)?;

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
                    last_audio_ms = ms();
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
                // Keep only a couple of periods queued at the second card: the
                // less queued there, the closer it stays to the first.
                let padding = dst.GetCurrentPadding()?;
                let want = queue.saturating_sub(padding);
                if want == 0 {
                    continue;
                }
                if buf.stats.underruns > seen_gaps {
                    // Ran dry while playing: this machine needs a little more slack.
                    seen_gaps = buf.stats.underruns;
                    if let Some(t) = slack.on_gap(ms(), last_audio_ms) {
                        buf.set_target(t);
                    }
                } else if let Some(t) = slack.on_tick(ms()) {
                    buf.set_target(t);
                }
                let scratch = &mut scratch[..want as usize * channels];
                buf.pull(scratch, shared.gain());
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

/// Opens the second device for playback. Where Windows allows it (Windows 10
/// and later, same format on both devices) this asks for a short audio period
/// of about 5 ms; otherwise the normal shared mode. Returns the client, its
/// period in frames, and whether the short period was used.
unsafe fn open_output(
    dev: &IMMDevice,
    fmt: *const WAVEFORMATEX,
    rate: u32,
) -> windows::core::Result<(IAudioClient, u32, bool)> {
    let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    let dst_fmt = OwnedFormat(client.GetMixFormat()?);
    let (s, d) = (&*fmt, &*dst_fmt.0);
    let same = is_float32(d) && d.nChannels == s.nChannels && d.nSamplesPerSec == s.nSamplesPerSec;
    if same {
        if let Ok(c3) = client.cast::<IAudioClient3>() {
            let (mut def, mut fund, mut min, mut max) = (0u32, 0u32, 0u32, 0u32);
            if c3
                .GetSharedModeEnginePeriod(dst_fmt.0, &mut def, &mut fund, &mut min, &mut max)
                .is_ok()
                && fund > 0
            {
                // The smallest supported period of at least 5 ms: short enough to
                // keep the copy close, long enough not to busy the CPU.
                let want = rate / 200;
                let period = (want.div_ceil(fund) * fund)
                    .clamp(min, max.max(min))
                    .min(def.max(min));
                if c3
                    .InitializeSharedAudioStream(
                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                        period,
                        dst_fmt.0,
                        None,
                    )
                    .is_ok()
                {
                    return Ok((client, period, true));
                }
            }
        }
    }
    // A client can only be set up once, so start over for the normal path.
    let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
    client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
        0,
        0,
        fmt,
        None,
    )?;
    let mut period_hns = 0i64;
    client.GetDevicePeriod(Some(&mut period_hns), None)?;
    let period = ((period_hns.max(10_000) as u64 * rate as u64) / 10_000_000) as u32;
    Ok((client, period, false))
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
            300_000,
            0,
            fmt.0,
            None,
        )
        .map_err(|e| format!("couldn't play on the second device: {e}"))?;
        Ok(format!(
            "{} channels at {} Hz, second device buffer {} frames",
            { f.nChannels },
            { f.nSamplesPerSec },
            dst.GetBufferSize().unwrap_or(0)
        ))
    }
}
