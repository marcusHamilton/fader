//! Dual output: records what one device is playing (WASAPI loopback, the
//! same thing screen recorders use) and plays it on a second device, through
//! the drift buffer so the two cards' clocks can't pull them apart.

mod wasapi;

use crate::core::drift::{sync_plan, DriftBuffer, Slack};
use crate::win::audio::{device_by_id, enumerator};
use crate::win::util::log;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wasapi::{ComThread, Event, Packet, Player, ProAudioPriority, Recorder, Source};

/// How long one wait for the second device may take before checking for stop.
const WAIT_MS: u32 = 200;
/// Retry backoff steps, so an unplugged device isn't hammered.
const RETRY_STEP: Duration = Duration::from_millis(500);
const MAX_RETRY_STEPS: u32 = 10;
const STOP_POLL: Duration = Duration::from_millis(100);
/// How long turning dual output off waits for the copy to finish before
/// leaving it to end on its own (a driver can hang in a call for seconds).
const STOP_WAIT: Duration = Duration::from_secs(1);
/// A copy that ran this long was healthy, so the retry backoff starts over.
const HEALTHY_RUN: Duration = Duration::from_secs(30);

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

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn fail(&self, why: impl Into<String>) {
        self.set_status(why);
        self.failed.store(true, Ordering::Relaxed);
    }

    /// Records what the copy is doing. The log gets a line only when that
    /// changes, so an unplugged device doesn't fill it with retries.
    fn set_status(&self, s: impl Into<String>) {
        let s = s.into();
        if let Ok(mut status) = self.status.lock() {
            if *status != s {
                log(format!("Dual output: {s}"));
                *status = s;
            }
        }
    }
}

/// A running copy from one device to another, on its own thread.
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
        let (s, from, to) = (shared.clone(), from_id.clone(), to_id.clone());
        let thread = std::thread::Builder::new()
            .name("fader-mirror".into())
            .spawn(move || copy_until_stopped(&s, &from, &to));
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(e) => {
                shared.fail(format!("couldn't start: {e}"));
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

    /// Whether the copy thread is still going. It ends early only if it
    /// couldn't start or panicked.
    pub fn running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Turns dual output off.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for Mirror {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        let Some(thread) = self.thread.take() else {
            return;
        };
        let until = Instant::now() + STOP_WAIT;
        while !thread.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
        // Otherwise the thread owns all it uses and ends once the driver
        // call it's stuck in returns.
    }
}

/// The copy thread: runs the copy, and starts it again after errors (a
/// device unplugged, the format changed) until told to stop.
fn copy_until_stopped(shared: &MirrorShared, from: &str, to: &str) {
    let _com = ComThread::start();
    let _priority = ProAudioPriority::start();
    let mut failures = 0u32;
    while !shared.stopping() {
        let started = Instant::now();
        match copy(shared, from, to) {
            Ok(()) => break,
            Err(e) => {
                if started.elapsed() >= HEALTHY_RUN {
                    failures = 0;
                }
                failures += 1;
                shared.set_status(format!("paused, will retry ({e})"));
                sleep_unless_stopped(shared, RETRY_STEP * failures.min(MAX_RETRY_STEPS));
            }
        }
    }
}

fn sleep_unless_stopped(shared: &MirrorShared, wait: Duration) {
    let until = Instant::now() + wait;
    while Instant::now() < until && !shared.stopping() {
        std::thread::sleep(STOP_POLL);
    }
}

/// Runs until asked to stop (Ok) or something goes wrong (Err, retried).
fn copy(shared: &MirrorShared, from: &str, to: &str) -> windows::core::Result<()> {
    let devices = enumerator()?;
    let source = Source::open(&device_by_id(&devices, from)?)?;
    if !source.format.is_float32() {
        shared.fail("The first device uses a sound format Fader can't copy.");
        return Ok(());
    }
    let recorder = source.record()?;
    let event = Event::new()?;
    let player = Player::open(&device_by_id(&devices, to)?, &recorder.format, &event)?;
    let mut copier = Copier::new(recorder, player);
    copier.log_timing();
    copier.prime()?;
    copier.recorder.start()?;
    copier.player.start()?;
    shared.set_status("on");
    let result = copier.run(shared, &event);
    copier.log_gaps();
    result
}

/// The state of one running copy.
struct Copier {
    recorder: Recorder,
    player: Player,
    buffer: DriftBuffer,
    slack: Slack,
    /// Frames kept queued at the second device: the fewer, the closer it
    /// stays to the first.
    queue: u32,
    /// Reused for every write; never grows after this.
    scratch: Vec<f32>,
    gaps_seen: u64,
    started: Instant,
    last_audio_ms: u64,
}

impl Copier {
    fn new(recorder: Recorder, player: Player) -> Copier {
        let channels = recorder.format.channels();
        let rate = recorder.format.rate();
        let plan = sync_plan(rate, recorder.period, player.period);
        let queue = plan.render_queue.min(player.capacity);
        let slack = Slack::new(plan, rate);
        // Room for 8x the target, so the buffer never has to reallocate here.
        let buffer = DriftBuffer::new(channels, slack.target(), plan.max_target * 8);
        Copier {
            scratch: vec![0.0; queue as usize * channels],
            recorder,
            player,
            buffer,
            slack,
            queue,
            gaps_seen: 0,
            started: Instant::now(),
            last_audio_ms: 0,
        }
    }

    fn ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn log_timing(&self) {
        let rate = self.recorder.format.rate() as f32;
        let to_ms = |frames: f32| frames * 1000.0 / rate;
        let behind = self.recorder.period as usize + self.slack.target() + self.queue as usize;
        log(format!(
            "Dual output timing: source every {:.1} ms, second device every {:.1} ms{}, about {:.0} ms behind",
            to_ms(self.recorder.period as f32),
            to_ms(self.player.period as f32),
            if self.player.low_latency { " (low-latency mode)" } else { "" },
            to_ms(behind as f32),
        ));
    }

    /// Starts with a little silence queued so the first period doesn't run dry.
    fn prime(&self) -> windows::core::Result<()> {
        self.player.write_silence(self.queue)
    }

    fn run(&mut self, shared: &MirrorShared, event: &Event) -> windows::core::Result<()> {
        while !shared.stopping() {
            // Wakes every audio period (~10 ms) when the second card wants more.
            let wanted = event.wait(WAIT_MS);
            self.take_recorded()?;
            if wanted {
                self.refill(shared.gain())?;
            }
        }
        Ok(())
    }

    /// Moves everything the first device played since last time into the buffer.
    fn take_recorded(&mut self) -> windows::core::Result<()> {
        let mut heard = false;
        let buffer = &mut self.buffer;
        self.recorder.drain(|packet| {
            heard = true;
            match packet {
                Packet::Audio(samples) => buffer.push(samples),
                Packet::Silence(frames) => buffer.push_silence(frames),
            }
        })?;
        if heard {
            self.last_audio_ms = self.ms();
        }
        Ok(())
    }

    /// Tops the second device's queue back up from the buffer.
    fn refill(&mut self, gain: f32) -> windows::core::Result<()> {
        let room = self.queue.saturating_sub(self.player.queued()?);
        if room == 0 {
            return Ok(());
        }
        self.adjust_slack();
        let samples = &mut self.scratch[..room as usize * self.recorder.format.channels()];
        self.buffer.pull(samples, gain);
        self.player.write(samples)
    }

    /// Grows the delay after a real gap, and gives it back once things are calm.
    fn adjust_slack(&mut self) {
        let now = self.ms();
        let new_target = if self.buffer.stats.underruns > self.gaps_seen {
            self.gaps_seen = self.buffer.stats.underruns;
            self.slack.on_gap(now, self.last_audio_ms)
        } else {
            self.slack.on_tick(now)
        };
        if let Some(target) = new_target {
            self.buffer.set_target(target);
        }
    }

    fn log_gaps(&self) {
        let stats = &self.buffer.stats;
        if stats.underruns + stats.overflows > 0 {
            log(format!(
                "Dual output stopped: {} gaps, {} catch-ups",
                stats.underruns, stats.overflows
            ));
        }
    }
}

/// For the --check-mirror command: opens both devices the way the copy does
/// and starts nothing.
pub fn probe(from: &str, to: &str) -> Result<String, String> {
    let devices = enumerator().map_err(|e| e.to_string())?;
    let source = device_by_id(&devices, from)
        .and_then(|d| Source::open(&d))
        .map_err(|e| format!("first device: {e}"))?;
    if !source.format.is_float32() {
        return Err("the first device doesn't use 32-bit float".into());
    }
    let recorder = source
        .record()
        .map_err(|e| format!("couldn't record the first device: {e}"))?;
    let event = Event::new().map_err(|e| e.to_string())?;
    let player = device_by_id(&devices, to)
        .and_then(|d| Player::open(&d, &recorder.format, &event))
        .map_err(|e| format!("couldn't play on the second device: {e}"))?;
    Ok(format!(
        "{} channels at {} Hz, second device buffer {} frames{}",
        recorder.format.channels(),
        recorder.format.rate(),
        player.capacity,
        if player.low_latency {
            ", low-latency mode"
        } else {
            ""
        }
    ))
}
