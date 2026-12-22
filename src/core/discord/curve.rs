//! Discord's User Volume slider runs on a curve: how its percent and the
//! volume Fader sends over RPC turn into each other.

// Discord's User Volume slider isn't the volume itself. Over RPC a
// person's volume is a level from 0 to 200 (100 is normal), while the
// slider shows a number that rises fast at first: slider% = 100 ×
// (volume/100)^SLIDER_POWER. Fader shows and sets the slider's number, so
// its percent and Discord's agree.
//
// The power is fitted to readings from Discord's slider: volumes 67, 50 and
// 25 showed as 87%, 78% and 61%, which every power from 0.351 to 0.362 gives
// once rounded, and no decibel or log curve does. Below 25% the curve is
// carried on, not measured.

/// The curve between Discord's volume and its slider's percent.
const SLIDER_POWER: f64 = 0.356;

/// Where Discord's User Volume slider sits (1.0 = 100%) for a volume as RPC
/// gives it (100 = normal). Above 100 it only matters that it's past 100%.
pub fn slider_from_volume(volume: f64) -> f64 {
    if volume <= 0.0 {
        0.0
    } else if volume >= 100.0 {
        volume / 100.0
    } else {
        (volume / 100.0).powf(SLIDER_POWER)
    }
}

/// The volume to send over RPC for a slider position up to 100% (1.0).
pub fn volume_from_slider(slider: f64) -> f64 {
    if slider <= 0.0 {
        0.0
    } else {
        100.0 * slider.min(1.0).powf(1.0 / SLIDER_POWER)
    }
}

/// Someone's Discord volume as a Fader level: the slider's own percent,
/// whole, so a hotkey step lands on the number Discord shows. Above 100%
/// shows as full, since a group's slider stops at Discord's normal.
pub fn level_from_volume(volume: f64) -> f32 {
    let percent = (slider_from_volume(volume) * 100.0).round();
    (percent.clamp(0.0, 100.0) / 100.0) as f32
}

/// The volume to send Discord for a Fader level, exact enough that
/// reading it back gives the same percent. Quiet levels need tiny volumes
/// (10% is about 0.15, 1% about 0.0002), and nothing but 0 is silence.
pub fn volume_from_level(level: f32) -> f64 {
    let want = (level.clamp(0.0, 1.0) as f64 * 100.0).round() / 100.0;
    if want == 0.0 {
        return 0.0;
    }
    let v = volume_from_slider(want);
    // Six significant figures keeps the number short on the wire.
    let scale = 10f64.powi(5 - v.log10().floor() as i32);
    (v * scale).round() / scale
}

/// The same as a whole number, for a Discord that only takes whole volumes
/// (its documentation says so; the app may be kinder). Whole volumes are
/// coarse at the quiet end, so this is the one Discord shows nearest the
/// level, and never silence for a level above 0.
pub fn whole_volume_from_level(level: f32) -> u32 {
    let want = (level.clamp(0.0, 1.0) as f64 * 100.0).round();
    if want == 0.0 {
        return 0;
    }
    let exact = volume_from_slider(want / 100.0);
    let shown = |v: u32| (slider_from_volume(v as f64) * 100.0).round();
    // Nearest in what Discord shows, then nearest to the exact volume.
    let miss = |v: u32| ((shown(v) - want).abs(), (v as f64 - exact).abs());
    (1..=100)
        .min_by(|a, b| {
            let (x, y) = (miss(*a), miss(*b));
            x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1))
        })
        .unwrap_or(1)
}
