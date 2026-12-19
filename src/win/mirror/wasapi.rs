//! Safe owners for the WASAPI pieces dual output uses: the mix format, the
//! loopback recorder, the player on the second device, and the per-thread
//! setup audio threads need.

use crate::win::util::wide;
use windows::core::{Interface, Result, GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, E_POINTER, HANDLE, WAIT_EVENT, WAIT_OBJECT_0};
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

/// WASAPI times are in units of 100 ns.
const HNS_PER_SECOND: u64 = 10_000_000;
/// 100 ms of loopback buffer: packets arrive every ~10 ms.
const LOOPBACK_BUFFER_HNS: i64 = 1_000_000;
/// Bytes in one 32-bit float sample.
const SAMPLE_BYTES: usize = 4;

/// How many frames `hns` (100 ns units, at least 1 ms) is at `rate`.
pub fn frames_in(hns: i64, rate: u32) -> u32 {
    (hns.max(10_000) as u64 * u64::from(rate) / HNS_PER_SECOND) as u32
}

/// COM set up for this thread until dropped.
pub struct ComThread {
    ready: bool,
}

impl ComThread {
    pub fn start() -> ComThread {
        // SAFETY: takes no pointers. A failure (the thread already chose
        // another mode) is recorded so drop doesn't undo what it didn't do.
        let ready = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        ComThread { ready }
    }
}

impl Drop for ComThread {
    fn drop(&mut self) {
        if self.ready {
            // SAFETY: pairs with the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Windows' "Pro Audio" thread priority, which keeps audio smooth while a
/// game uses every core. Put back on drop.
pub struct ProAudioPriority(Option<HANDLE>);

impl ProAudioPriority {
    pub fn start() -> ProAudioPriority {
        let task = wide("Pro Audio");
        let mut index = 0u32;
        // SAFETY: `task` is a NUL-terminated wide string and `index` a
        // writable local, both alive for the call.
        let handle = unsafe { AvSetMmThreadCharacteristicsW(PCWSTR(task.as_ptr()), &mut index) };
        ProAudioPriority(handle.ok())
    }
}

impl Drop for ProAudioPriority {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            // SAFETY: the handle came from AvSetMmThreadCharacteristicsW on
            // this same thread and is reverted once.
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(handle);
            }
        }
    }
}

/// An auto-reset event the second device signals when it wants more audio.
pub struct Event(HANDLE);

impl Event {
    pub fn new() -> Result<Event> {
        // SAFETY: no pointers; the new handle is owned and closed on drop.
        unsafe { CreateEventW(None, false, false, None) }.map(Event)
    }

    /// Waits up to `ms`; true if the event fired.
    pub fn wait(&self, ms: u32) -> bool {
        // SAFETY: the handle is open for as long as `self` lives.
        let woke: WAIT_EVENT = unsafe { WaitForSingleObject(self.0, ms) };
        woke == WAIT_OBJECT_0
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle was created for this value and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A device's shared-mode mix format, freed on drop.
pub struct MixFormat(*mut WAVEFORMATEX);

impl MixFormat {
    pub fn of(client: &IAudioClient) -> Result<MixFormat> {
        // SAFETY: a live client; the returned block is owned by this value.
        let format = unsafe { client.GetMixFormat()? };
        if format.is_null() {
            return Err(E_POINTER.into());
        }
        Ok(MixFormat(format))
    }

    fn header(&self) -> &WAVEFORMATEX {
        // SAFETY: non-null (checked in `of`), allocated by WASAPI and valid
        // until this value frees it.
        unsafe { &*self.0 }
    }

    pub fn as_ptr(&self) -> *const WAVEFORMATEX {
        self.0
    }

    pub fn channels(&self) -> usize {
        usize::from(self.header().nChannels)
    }

    pub fn rate(&self) -> u32 {
        self.header().nSamplesPerSec
    }

    /// Whether samples are 32-bit floats, the only format the copy handles.
    pub fn is_float32(&self) -> bool {
        let header = self.header();
        if header.wBitsPerSample != 32 {
            return false;
        }
        match u32::from(header.wFormatTag) {
            WAVE_FORMAT_IEEE_FLOAT => true,
            WAVE_FORMAT_EXTENSIBLE if header.cbSize >= 22 => {
                // SAFETY: an extensible format with cbSize >= 22 is a full
                // WAVEFORMATEXTENSIBLE; the field is read unaligned because
                // the struct is packed.
                let sub: GUID = unsafe {
                    let ext = self.0.cast::<WAVEFORMATEXTENSIBLE>();
                    std::ptr::read_unaligned(std::ptr::addr_of!((*ext).SubFormat))
                };
                sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
            }
            _ => false,
        }
    }

    /// Same layout as `other`, so samples can be copied without converting.
    pub fn matches(&self, other: &MixFormat) -> bool {
        self.is_float32() && self.channels() == other.channels() && self.rate() == other.rate()
    }
}

impl Drop for MixFormat {
    fn drop(&mut self) {
        // SAFETY: WASAPI allocated the block with the COM allocator, and it
        // is freed once, here.
        unsafe { CoTaskMemFree(Some(self.0.cast_const().cast())) }
    }
}

/// What one loopback packet held.
pub enum Packet<'a> {
    Audio(&'a [f32]),
    Silence(usize),
}

/// A device to record from, before recording starts: its mix format
/// decides whether the copy can run at all.
pub struct Source {
    client: IAudioClient,
    pub format: MixFormat,
}

impl Source {
    pub fn open(device: &IMMDevice) -> Result<Source> {
        let client = activate(device)?;
        let format = MixFormat::of(&client)?;
        Ok(Source { client, format })
    }

    /// Starts loopback recording in the device's own mix format.
    pub fn record(self) -> Result<Recorder> {
        let Source { client, format } = self;
        let mut period_hns = 0i64;
        // SAFETY: `format` stays alive through the call (Initialize copies
        // it); `period_hns` is a writable local.
        let capture = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                LOOPBACK_BUFFER_HNS,
                0,
                format.as_ptr(),
                None,
            )?;
            client.GetDevicePeriod(Some(&mut period_hns), None)?;
            client.GetService::<IAudioCaptureClient>()?
        };
        Ok(Recorder {
            client,
            capture,
            period: frames_in(period_hns, format.rate()),
            format,
        })
    }
}

/// Records what a device is playing.
pub struct Recorder {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    /// The recorded audio's format; the player uses it too.
    pub format: MixFormat,
    /// How often the device delivers audio, in frames.
    pub period: u32,
}

impl Recorder {
    pub fn start(&self) -> Result<()> {
        // SAFETY: a live, initialised client.
        unsafe { self.client.Start() }
    }

    /// Hands every waiting packet to `take`, oldest first.
    pub fn drain(&self, mut take: impl FnMut(Packet<'_>)) -> Result<()> {
        // SAFETY: a live, initialised capture client.
        while unsafe { self.capture.GetNextPacketSize()? } > 0 {
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            // SAFETY: all out-parameters are writable locals. WASAPI keeps
            // `frames * channels` floats valid at `data` until ReleaseBuffer,
            // and the slice handed to `take` can't outlive this iteration.
            unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                if silent || data.is_null() {
                    take(Packet::Silence(frames as usize));
                } else {
                    let len = frames as usize * self.format.channels();
                    take(Packet::Audio(std::slice::from_raw_parts(
                        data.cast::<f32>(),
                        len,
                    )));
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // SAFETY: stopping a stopped client is harmless.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

/// Plays audio on the second device, woken by `event` when it wants more.
pub struct Player {
    client: IAudioClient,
    render: IAudioRenderClient,
    channels: usize,
    /// How often the device asks for audio, in frames.
    pub period: u32,
    /// Whether Windows' low-latency mode (IAudioClient3) is in use.
    pub low_latency: bool,
    /// The device's whole buffer, in frames.
    pub capacity: u32,
}

impl Player {
    /// Opens `device` for playback of `format`. Where Windows allows it (10
    /// and later, same format on both devices) this asks for a short audio
    /// period of about 5 ms; otherwise the normal shared mode.
    pub fn open(device: &IMMDevice, format: &MixFormat, event: &Event) -> Result<Player> {
        let (client, period, low_latency) = match open_low_latency(device, format) {
            Some((client, period)) => (client, period, true),
            None => {
                let (client, period) = open_shared(device, format)?;
                (client, period, false)
            }
        };
        // SAFETY: a live, initialised client and an open event handle that
        // outlives the client (both are owned by the copy loop).
        let (render, capacity) = unsafe {
            client.SetEventHandle(event.0)?;
            (
                client.GetService::<IAudioRenderClient>()?,
                client.GetBufferSize()?,
            )
        };
        Ok(Player {
            client,
            render,
            channels: format.channels(),
            period,
            low_latency,
            capacity,
        })
    }

    pub fn start(&self) -> Result<()> {
        // SAFETY: a live, initialised client.
        unsafe { self.client.Start() }
    }

    /// Frames already queued at the device.
    pub fn queued(&self) -> Result<u32> {
        // SAFETY: a live, initialised client.
        unsafe { self.client.GetCurrentPadding() }
    }

    /// Queues interleaved samples, whole frames only.
    pub fn write(&self, samples: &[f32]) -> Result<()> {
        let frames = (samples.len() / self.channels) as u32;
        let len = frames as usize * self.channels;
        self.with_buffer(frames, |out| {
            // SAFETY: `out` has room for `frames` frames of `channels`
            // floats, which is `len` floats, and can't overlap `samples`.
            unsafe { std::ptr::copy_nonoverlapping(samples.as_ptr(), out, len) }
        })
    }

    /// Queues `frames` of silence.
    pub fn write_silence(&self, frames: u32) -> Result<()> {
        let len = frames as usize * self.channels;
        self.with_buffer(frames, |out| {
            // SAFETY: `out` has room for `len` floats; zero bits are 0.0.
            unsafe { std::ptr::write_bytes(out, 0, len) }
        })
    }

    fn with_buffer(&self, frames: u32, fill: impl FnOnce(*mut f32)) -> Result<()> {
        if frames == 0 {
            return Ok(());
        }
        // SAFETY: WASAPI returns room for `frames` frames in the stream's
        // format (32-bit float, `channels` wide, so SAMPLE_BYTES each), valid
        // until ReleaseBuffer, which follows straight after `fill`.
        unsafe {
            let out = self.render.GetBuffer(frames)?;
            debug_assert_eq!(out as usize % SAMPLE_BYTES, 0);
            fill(out.cast::<f32>());
            self.render.ReleaseBuffer(frames, 0)
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: stopping a stopped client is harmless.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

fn activate(device: &IMMDevice) -> Result<IAudioClient> {
    // SAFETY: a live device; the client is a new owned COM object.
    unsafe { device.Activate(CLSCTX_ALL, None) }
}

/// The smallest supported period of at least 5 ms: short enough to keep the
/// copy close, long enough not to busy the CPU.
pub fn short_period(rate: u32, default: u32, fundamental: u32, min: u32, max: u32) -> u32 {
    let want = rate / 200;
    (want.div_ceil(fundamental) * fundamental)
        .clamp(min, max.max(min))
        .min(default.max(min))
}

fn open_low_latency(device: &IMMDevice, format: &MixFormat) -> Option<(IAudioClient, u32)> {
    let client = activate(device).ok()?;
    let own = MixFormat::of(&client).ok()?;
    if !own.matches(format) {
        return None;
    }
    let client3 = client.cast::<IAudioClient3>().ok()?;
    let (mut default, mut fundamental, mut min, mut max) = (0u32, 0u32, 0u32, 0u32);
    // SAFETY: all out-parameters are writable locals and the format lives
    // through both calls.
    unsafe {
        client3
            .GetSharedModeEnginePeriod(
                own.as_ptr(),
                &mut default,
                &mut fundamental,
                &mut min,
                &mut max,
            )
            .ok()?;
        if fundamental == 0 {
            return None;
        }
        let period = short_period(own.rate(), default, fundamental, min, max);
        client3
            .InitializeSharedAudioStream(
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                period,
                own.as_ptr(),
                None,
            )
            .ok()?;
        Some((client, period))
    }
}

fn open_shared(device: &IMMDevice, format: &MixFormat) -> Result<(IAudioClient, u32)> {
    // A client can only be set up once, so this always starts fresh.
    let client = activate(device)?;
    let mut period_hns = 0i64;
    // SAFETY: the format lives through the call (Initialize copies it) and
    // `period_hns` is a writable local.
    unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            0,
            0,
            format.as_ptr(),
            None,
        )?;
        client.GetDevicePeriod(Some(&mut period_hns), None)?;
    }
    Ok((client, frames_in(period_hns, format.rate())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_ms_at_48k_is_480_frames() {
        assert_eq!(frames_in(100_000, 48_000), 480);
        assert_eq!(frames_in(0, 48_000), 48, "never under 1 ms");
    }

    #[test]
    fn short_period_is_the_first_step_past_5_ms_within_limits() {
        // 48 kHz: 5 ms is 240 frames; steps of 48 frames.
        assert_eq!(short_period(48_000, 480, 48, 144, 480), 240);
        // Steps of 128: rounds up to 256.
        assert_eq!(short_period(48_000, 480, 128, 128, 480), 256);
        // Never shorter than the device's minimum or longer than its default.
        assert_eq!(short_period(48_000, 480, 48, 320, 480), 320);
        assert_eq!(short_period(48_000, 200, 48, 48, 480), 200);
    }
}
