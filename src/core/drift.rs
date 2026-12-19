//! The buffer between the two sound cards when the same audio plays on both.
//!
//! Two devices never run at exactly the same speed: one card's 48 kHz is the
//! other's 48.003 kHz. Left alone, the copy for the second device slowly
//! fills up (growing delay) or runs dry (clicks). This buffer reads a hair
//! faster or slower than it is written, steering itself back to a fixed,
//! small amount of buffered audio. The speed change is a fraction of a
//! percent, far below what anyone can hear.

/// How strongly the read speed reacts to being off target.
const KP: f64 = 0.005;
/// How fast a lasting offset is trimmed away, per `pull` call (made every
/// 5–10 ms). Without it a fast or slow card would settle away from target.
const KI: f64 = 0.000_001_5;
/// The most the read speed may differ from normal (0.2%, about 3.5 cents).
const MAX_ADJUST: f64 = 0.002;
/// How quickly the read speed follows the target per `pull` call.
const SMOOTH: f64 = 0.02;

/// How much audio the copy keeps queued, in frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncPlan {
    /// Kept in the buffer between the cards.
    pub ring_target: usize,
    /// Kept queued at the second card.
    pub render_queue: u32,
    /// The most the buffer may grow to after repeated gaps.
    pub max_target: usize,
}

/// Plans the smallest safe buffering from the two devices' audio periods.
/// The copy arrives one source period at a time, and the second card takes
/// one of its own periods at a time, so the buffer needs a bit over one of
/// each; the second card gets two of its periods queued.
pub fn sync_plan(rate: u32, capture_period: u32, render_period: u32) -> SyncPlan {
    let ms = |m: u32| (rate as usize * m as usize / 1000).max(1);
    let ring_target = capture_period as usize + render_period as usize / 2 + ms(1);
    SyncPlan {
        ring_target,
        render_queue: render_period * 2,
        // Long device periods (Bluetooth) can need more than 60 ms; the
        // limit must never sit below the starting target.
        max_target: ms(60).max(ring_target * 2),
    }
}

impl SyncPlan {
    /// After a gap, keep a little more (1 ms) buffered, up to the limit.
    pub fn after_gap(&self, current: usize, rate: u32) -> usize {
        (current + (rate as usize / 1000).max(1)).min(self.max_target)
    }
}

/// How long without a real gap before the buffer gives back 1 ms.
pub const SHRINK_AFTER_MS: u64 = 30_000;
/// A gap only counts when audio was arriving this recently. When nothing
/// plays, Windows sends no audio at all, and that silence isn't a problem
/// the buffer should grow for.
pub const ACTIVE_WITHIN_MS: u64 = 100;

/// Decides how much the buffer keeps: a little more after a real gap, and
/// back down 1 ms at a time once things have been calm, so the delay never
/// creeps up over a long session.
#[derive(Debug, Clone)]
pub struct Slack {
    plan: SyncPlan,
    rate: u32,
    target: usize,
    calm_since_ms: u64,
}

impl Slack {
    pub fn new(plan: SyncPlan, rate: u32) -> Slack {
        Slack {
            plan,
            rate,
            target: plan.ring_target,
            calm_since_ms: 0,
        }
    }

    pub fn target(&self) -> usize {
        self.target
    }

    /// The buffer ran dry at `now_ms`; `last_audio_ms` is when audio last
    /// arrived. Returns the new target if it changed.
    pub fn on_gap(&mut self, now_ms: u64, last_audio_ms: u64) -> Option<usize> {
        if now_ms.saturating_sub(last_audio_ms) > ACTIVE_WITHIN_MS {
            return None; // nothing was playing
        }
        self.calm_since_ms = now_ms;
        let next = self.plan.after_gap(self.target, self.rate);
        (next != self.target).then(|| {
            self.target = next;
            next
        })
    }

    /// Called regularly. Returns a smaller target after a calm stretch.
    pub fn on_tick(&mut self, now_ms: u64) -> Option<usize> {
        if self.target <= self.plan.ring_target
            || now_ms.saturating_sub(self.calm_since_ms) < SHRINK_AFTER_MS
        {
            return None;
        }
        self.calm_since_ms = now_ms;
        let one_ms = (self.rate as usize / 1000).max(1);
        self.target = self
            .target
            .saturating_sub(one_ms)
            .max(self.plan.ring_target);
        Some(self.target)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DriftStats {
    pub underruns: u64,
    pub overflows: u64,
}

pub struct DriftBuffer {
    ch: usize,
    ring: Vec<f32>,
    cap: usize,
    read: usize,
    len: usize,
    prev: Vec<f32>,
    frac: f64,
    step: f64,
    integral: f64,
    target: usize,
    primed: bool,
    pub stats: DriftStats,
}

impl DriftBuffer {
    /// `target` is how many frames to keep buffered, `capacity` the most it
    /// will hold before dropping the oldest audio.
    pub fn new(channels: usize, target: usize, capacity: usize) -> Self {
        assert!(channels > 0);
        let target = target.max(4);
        let cap = capacity.max(target * 2);
        DriftBuffer {
            ch: channels,
            ring: vec![0.0; cap * channels],
            cap,
            read: 0,
            len: 0,
            prev: vec![0.0; channels],
            frac: 0.0,
            step: 1.0,
            integral: 0.0,
            target,
            primed: false,
            stats: DriftStats::default(),
        }
    }

    pub fn channels(&self) -> usize {
        self.ch
    }
    pub fn buffered(&self) -> usize {
        self.len
    }
    pub fn target(&self) -> usize {
        self.target
    }
    /// Current read speed; above 1.0 means the writer is running fast.
    pub fn speed(&self) -> f64 {
        self.step
    }
    pub fn is_primed(&self) -> bool {
        self.primed
    }

    /// Changes how much audio to keep buffered. The room was set when the
    /// buffer was made, so this never allocates (safe on the audio thread);
    /// a target past half the room is held there.
    pub fn set_target(&mut self, target: usize) {
        self.target = target.max(4).min(self.cap / 2);
    }

    pub fn reset(&mut self) {
        self.read = 0;
        self.len = 0;
        self.frac = 0.0;
        self.step = 1.0;
        self.integral = 0.0;
        self.primed = false;
        self.prev.iter_mut().for_each(|x| *x = 0.0);
    }

    fn drop_oldest(&mut self, n: usize) {
        let n = n.min(self.len);
        if n == 0 {
            return;
        }
        let last = (self.read + n - 1) % self.cap;
        self.prev
            .copy_from_slice(&self.ring[last * self.ch..(last + 1) * self.ch]);
        self.read = (self.read + n) % self.cap;
        self.len -= n;
    }

    /// Adds interleaved samples from the source device.
    pub fn push(&mut self, data: &[f32]) {
        let mut data = &data[..data.len() - data.len() % self.ch];
        let mut frames = data.len() / self.ch;
        if frames > self.cap {
            data = &data[(frames - self.cap) * self.ch..];
            frames = self.cap;
        }
        if self.len + frames > self.cap {
            // Way behind: jump forward to the target rather than play stale audio.
            self.stats.overflows += 1;
            let keep = self.target.saturating_sub(frames).min(self.len);
            self.drop_oldest(self.len - keep);
        }
        let mut w = (self.read + self.len) % self.cap;
        for f in data.chunks_exact(self.ch) {
            self.ring[w * self.ch..(w + 1) * self.ch].copy_from_slice(f);
            w = (w + 1) % self.cap;
        }
        self.len += frames;
    }

    /// Adds silence, for when the source reports a silent packet.
    /// No allocation: this runs on the audio thread.
    pub fn push_silence(&mut self, frames: usize) {
        let frames = frames.min(self.cap);
        if self.len + frames > self.cap {
            self.stats.overflows += 1;
            let keep = self.target.saturating_sub(frames).min(self.len);
            self.drop_oldest(self.len - keep);
        }
        let mut w = (self.read + self.len) % self.cap;
        for _ in 0..frames {
            self.ring[w * self.ch..(w + 1) * self.ch].fill(0.0);
            w = (w + 1) % self.cap;
        }
        self.len += frames;
    }

    #[inline]
    fn at(&self, offset: usize, c: usize) -> f32 {
        self.ring[((self.read + offset) % self.cap) * self.ch + c]
    }

    /// Fills `out` (interleaved) for the second device, scaled by `gain`.
    pub fn pull(&mut self, out: &mut [f32], gain: f32) {
        let frames = out.len() / self.ch;
        if !self.primed {
            if self.len >= self.target {
                self.primed = true;
            } else {
                out.iter_mut().for_each(|x| *x = 0.0);
                return;
            }
        }
        let err = (self.len as f64 - self.target as f64) / self.target as f64;
        self.integral = (self.integral + err * KI).clamp(-MAX_ADJUST, MAX_ADJUST);
        let desired = 1.0 + (err * KP + self.integral).clamp(-MAX_ADJUST, MAX_ADJUST);
        self.step += (desired - self.step) * SMOOTH;

        for i in 0..frames {
            if self.len < 3 {
                self.stats.underruns += 1;
                self.primed = false;
                self.frac = 0.0;
                self.step = 1.0;
                out[i * self.ch..].iter_mut().for_each(|x| *x = 0.0);
                return;
            }
            let t = self.frac as f32;
            for c in 0..self.ch {
                let xm1 = self.prev[c];
                let x0 = self.at(0, c);
                let x1 = self.at(1, c);
                let x2 = self.at(2, c);
                // 4-point Hermite: exact at t = 0, smooth between samples.
                let c1 = 0.5 * (x1 - xm1);
                let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
                let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
                out[i * self.ch + c] = (((c3 * t + c2) * t + c1) * t + x0) * gain;
            }
            self.frac += self.step;
            let whole = self.frac.floor();
            if whole >= 1.0 {
                self.frac -= whole;
                self.drop_oldest(whole as usize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slack_grows_on_real_gaps_and_shrinks_when_calm() {
        let plan = sync_plan(48_000, 480, 240);
        let mut s = Slack::new(plan, 48_000);
        let base = s.target();
        assert_eq!(
            s.on_gap(10_000, 9_990),
            Some(base + 48),
            "a gap while playing"
        );
        assert_eq!(s.on_gap(20_000, 15_000), None, "silence isn't a gap");
        assert_eq!(s.on_tick(30_000), None, "not calm for long enough yet");
        assert_eq!(
            s.on_tick(40_001),
            Some(base),
            "back down after a calm stretch"
        );
        assert_eq!(s.on_tick(90_000), None, "never below the plan");
    }

    fn ramp(start: usize, n: usize, ch: usize) -> Vec<f32> {
        (start..start + n)
            .flat_map(|i| std::iter::repeat_n(i as f32, ch))
            .collect()
    }

    #[test]
    fn silent_until_primed_then_exact_passthrough() {
        let mut b = DriftBuffer::new(2, 100, 1000);
        let mut out = vec![1.0; 2 * 50];
        b.push(&ramp(0, 60, 2));
        b.pull(&mut out, 1.0);
        assert!(out.iter().all(|&x| x == 0.0), "not enough buffered yet");
        b.push(&ramp(60, 60, 2));
        b.pull(&mut out, 1.0);
        assert!(b.is_primed());
        // Buffer is above target, so the speed nudges up a little; still
        // within a tiny fraction of a sample of the input ramp.
        for (i, f) in out.chunks(2).enumerate() {
            assert!((f[0] - i as f32).abs() < 0.01, "frame {i}: {}", f[0]);
            assert_eq!(f[0], f[1]);
        }
    }

    #[test]
    fn exact_at_nominal_speed() {
        let mut b = DriftBuffer::new(1, 50, 400);
        b.push(&ramp(0, 50, 1));
        let mut got = Vec::new();
        let mut out = vec![0.0; 10];
        let mut next = 50;
        for _ in 0..100 {
            b.push(&ramp(next, 10, 1));
            next += 10;
            b.pull(&mut out, 1.0);
            got.extend_from_slice(&out);
        }
        // With the buffer held steady the reads stay on whole samples.
        let max_err = got
            .iter()
            .enumerate()
            .map(|(i, &x)| (x - i as f32).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err < 1.0, "max error {max_err}");
    }

    /// The core job: a source clock 0.1% fast must not make the buffer grow
    /// without bound, and a slow one must not make it run dry.
    fn run_with_clock_ratio(ratio: f64) -> (DriftBuffer, Vec<usize>) {
        let ch = 2;
        let target = 1200; // 25 ms at 48 kHz
        let mut b = DriftBuffer::new(ch, target, 9600);
        let mut produced = 0.0f64;
        let mut written = 0usize;
        let mut out = vec![0.0; 240 * ch]; // 5 ms render chunks
        let mut fill = Vec::new();
        // 120 simulated seconds: capture packets of 480 frames (10 ms).
        for tick in 0..(120 * 200) {
            if tick % 2 == 0 {
                produced += 480.0 * ratio;
                let n = produced as usize - written;
                let sig: Vec<f32> = (written..written + n)
                    .flat_map(|i| {
                        let v = (i as f32 * 0.05).sin() * 0.5;
                        [v, v]
                    })
                    .collect();
                b.push(&sig);
                written += n;
            }
            b.pull(&mut out, 1.0);
            fill.push(b.buffered());
        }
        (b, fill)
    }

    #[test]
    fn tracks_fast_and_slow_sources() {
        for ratio in [1.001, 0.999, 1.0001, 1.0] {
            let (b, fill) = run_with_clock_ratio(ratio);
            assert_eq!(b.stats.overflows, 0, "ratio {ratio}");
            assert_eq!(b.stats.underruns, 0, "ratio {ratio}");
            let late = &fill[fill.len() - 2000..];
            let avg = late.iter().sum::<usize>() as f64 / late.len() as f64;
            assert!(
                (avg - 1200.0).abs() < 300.0,
                "ratio {ratio}: settled at {avg} frames"
            );
            assert!(
                (b.speed() - ratio).abs() < 0.0005,
                "ratio {ratio}: speed {}",
                b.speed()
            );
        }
    }

    #[test]
    fn output_stays_smooth_while_correcting() {
        // A sine from a source clock 0.1% fast, read while the speed adjusts,
        // must come out without jumps between samples.
        let mut b = DriftBuffer::new(1, 480, 4800);
        let sig: Vec<f32> = (0..96_096)
            .map(|i| (i as f32 * 0.02 / 1.001).sin())
            .collect();
        let mut out = vec![0.0; 240];
        let mut all = Vec::new();
        for chunk in sig.chunks(481) {
            b.push(chunk);
            b.pull(&mut out, 1.0);
            all.extend_from_slice(&out);
            b.pull(&mut out, 1.0);
            all.extend_from_slice(&out);
        }
        assert_eq!(b.stats.overflows, 0);
        let primed_at = all.iter().position(|&x| x != 0.0).unwrap();
        let worst = all[primed_at..]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        // A sine at this pitch never moves more than 0.02 per sample.
        assert!(worst < 0.03, "largest step between samples {worst}");
    }

    #[test]
    fn underrun_gives_silence_and_reprimes() {
        let mut b = DriftBuffer::new(1, 20, 200);
        b.push(&[0.5; 25]);
        let mut out = vec![1.0; 40];
        b.pull(&mut out, 1.0);
        assert!(out[..20].iter().all(|&x| (x - 0.5).abs() < 1e-6));
        assert!(out[30..].iter().all(|&x| x == 0.0));
        assert_eq!(b.stats.underruns, 1);
        assert!(!b.is_primed());
        b.push(&[0.25; 10]);
        b.pull(&mut out, 1.0);
        assert!(out.iter().all(|&x| x == 0.0), "waits for the target again");
    }

    #[test]
    fn overflow_drops_old_audio_back_to_target() {
        let mut b = DriftBuffer::new(1, 100, 200);
        b.push(&ramp(0, 150, 1));
        b.push(&ramp(150, 100, 1));
        assert_eq!(b.stats.overflows, 1);
        assert!(b.buffered() <= 200);
        let mut out = vec![0.0; 1];
        b.pull(&mut out, 1.0);
        assert!(out[0] >= 140.0, "oldest audio was dropped, got {}", out[0]);
    }

    #[test]
    fn gain_and_odd_lengths() {
        let mut b = DriftBuffer::new(2, 4, 64);
        b.push(&[1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 9.0]); // stray sample ignored
        assert_eq!(b.buffered(), 5);
        let mut out = vec![0.0; 4];
        b.pull(&mut out, 0.5);
        assert_eq!(out, vec![0.5, -0.5, 0.5, -0.5]);
        b.pull(&mut out, 0.0);
        assert_eq!(out, vec![0.0; 4]);
    }

    #[test]
    fn silence_pushes_like_zeros() {
        let mut a = DriftBuffer::new(2, 10, 40);
        let mut b = DriftBuffer::new(2, 10, 40);
        a.push(&ramp(0, 30, 2));
        b.push(&ramp(0, 30, 2));
        a.push_silence(25);
        b.push(&[0.0; 50]);
        assert_eq!((a.buffered(), a.stats), (b.buffered(), b.stats));
        let (mut oa, mut ob) = (vec![1.0; 20], vec![2.0; 20]);
        a.pull(&mut oa, 1.0);
        b.pull(&mut ob, 1.0);
        assert_eq!(oa, ob);
    }

    #[test]
    fn a_gap_never_shrinks_the_buffer_with_long_periods() {
        // 40 ms periods, as some Bluetooth devices use.
        let p = sync_plan(48_000, 1920, 1920);
        assert!(p.max_target >= p.ring_target);
        assert!(p.after_gap(p.ring_target, 48_000) > p.ring_target);
    }

    #[test]
    fn sync_plan_is_tighter_than_before() {
        // 48 kHz, 10 ms source period, 5 ms low-latency output period.
        let p = sync_plan(48_000, 480, 240);
        let total_ms = (p.ring_target as f32 + p.render_queue as f32) / 48.0;
        assert!(total_ms <= 25.0, "{total_ms} ms queued");
        // The old fixed setup queued 20 ms + 30 ms.
        assert!(total_ms < 50.0 / 2.0 + 0.1);
        assert_eq!(p.after_gap(p.ring_target, 48_000), p.ring_target + 48);
        assert_eq!(p.after_gap(p.max_target, 48_000), p.max_target);
    }

    #[test]
    fn tight_plan_runs_without_gaps() {
        // Simulate the planned sizes: 10 ms packets in, 5 ms pulls out, a slightly fast source.
        let p = sync_plan(48_000, 480, 240);
        let mut b = DriftBuffer::new(1, p.ring_target, p.ring_target * 8);
        let mut out = vec![0.0; 240];
        let mut produced = 0.0f64;
        let mut written = 0usize;
        for tick in 0..(60 * 200) {
            if tick % 2 == 0 {
                produced += 480.0 * 1.0003;
                let n = produced as usize - written;
                b.push(&vec![0.1; n]);
                written += n;
            }
            b.pull(&mut out, 1.0);
        }
        assert_eq!(b.stats.underruns, 0);
        assert_eq!(b.stats.overflows, 0);
    }

    #[test]
    fn set_target_stays_within_the_room() {
        let mut b = DriftBuffer::new(2, 10, 40);
        b.set_target(15);
        assert_eq!(b.target(), 15);
        b.set_target(100);
        assert_eq!(b.target(), 20, "held at half the room, never reallocated");
    }

    #[test]
    fn huge_push_keeps_the_newest() {
        let mut b = DriftBuffer::new(1, 10, 40);
        b.push(&ramp(0, 100, 1));
        assert!(b.buffered() <= 40);
        let mut out = vec![0.0; 1];
        b.pull(&mut out, 1.0);
        assert!(out[0] >= 60.0, "{}", out[0]);
    }
}
