//! The gamma-ramp brightness curve, ported literally from
//! `windows_display_brightness.cc`. A ramp is 768 values: 256 each for red,
//! green and blue.

/// The lowest level the curve goes to.
pub const MINIMUM_BRIGHTNESS: i32 = 20;
/// Windows rejects linear ramps much darker than this peak (percent).
pub const MINIMUM_DRIVER_SCALE: i32 = 70;
/// Level 20 maps to this curve brightness (percent).
pub const MINIMUM_RELIABLE_CURVE: i32 = 60;
pub const CHANNEL_ENTRIES: usize = 256;
pub const RAMP_LEN: usize = 3 * CHANNEL_ENTRIES;
const GREEN_CHANNEL: usize = CHANNEL_ENTRIES;
/// Setting a ramp is tried this many times.
pub const SET_ATTEMPTS: u32 = 3;
/// How far a read-back entry may be from the one set and still match.
pub const RAMP_VERIFICATION_TOLERANCE: i32 = 256;

/// `std::lround` then a cast to WORD, for values already within 0-65535.
fn to_word(x: f64) -> u16 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let word = x.round() as u16;
    word
}

/// `std::lround` to an int.
fn to_int(x: f64) -> i32 {
    #[allow(clippy::cast_possible_truncation)]
    let int = x.round() as i32;
    int
}

/// The curve for one level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrightnessCurve {
    pub requested_scale: f64,
    pub peak_scale: f64,
    pub exponent: f64,
}

/// `curveForBrightness`.
pub fn curve_for_brightness(brightness: i32) -> BrightnessCurve {
    let curve_brightness = f64::from(MINIMUM_RELIABLE_CURVE)
        + (f64::from(brightness - MINIMUM_BRIGHTNESS)
            * (100.0 - f64::from(MINIMUM_RELIABLE_CURVE))
            / (100.0 - f64::from(MINIMUM_BRIGHTNESS)));
    let requested_scale = curve_brightness / 100.0;
    let peak_scale = curve_brightness.max(f64::from(MINIMUM_DRIVER_SCALE)) / 100.0;
    // Windows rejects very dark linear ramps. Below the driver-safe peak, keep
    // that peak and darken mid-tones enough to match the requested level at
    // 50% input. This stays monotonic and passes the GDI safeguard.
    let exponent = if curve_brightness < f64::from(MINIMUM_DRIVER_SCALE) {
        ((requested_scale * 0.5) / peak_scale).ln() / 0.5f64.ln()
    } else {
        1.0
    };
    BrightnessCurve {
        requested_scale,
        peak_scale,
        exponent,
    }
}

/// `buildBrightnessRamp`: the base ramp with the curve for `brightness` applied.
pub fn build_brightness_ramp(base_ramp: &[u16], brightness: i32) -> Vec<u16> {
    let curve = curve_for_brightness(brightness);
    base_ramp
        .iter()
        .map(|&entry| {
            let normalized = f64::from(entry) / 65535.0;
            let adjusted = curve.peak_scale * normalized.powf(curve.exponent);
            to_word(adjusted.min(1.0) * 65535.0)
        })
        .collect()
}

/// `defaultRamp`: the identity ramp.
pub fn default_ramp() -> Vec<u16> {
    let mut ramp = vec![0u16; RAMP_LEN];
    for channel in 0..3 {
        for i in 0..CHANNEL_ENTRIES {
            #[allow(clippy::cast_possible_truncation)]
            let value = (i * 257).min(65535) as u16;
            ramp[channel * CHANNEL_ENTRIES + i] = value;
        }
    }
    ramp
}

/// `rampsMatch`: same length and every entry within the tolerance.
pub fn ramps_match(expected: &[u16], actual: &[u16]) -> bool {
    expected.len() == actual.len()
        && expected
            .iter()
            .zip(actual)
            .all(|(&e, &a)| (i32::from(e) - i32::from(a)).abs() <= RAMP_VERIFICATION_TOLERANCE)
}

/// `midToneIndex`: the green entry closest to half output. The curve pins
/// it to an exact multiple of the requested scale, so the level can be
/// measured back out there.
pub fn mid_tone_index(base_ramp: &[u16]) -> usize {
    let mut closest = CHANNEL_ENTRIES / 2;
    let mut smallest = i32::MAX;
    for i in 0..CHANNEL_ENTRIES {
        let difference = (i32::from(base_ramp[GREEN_CHANNEL + i]) - 32768).abs();
        if difference < smallest {
            smallest = difference;
            closest = i;
        }
    }
    closest
}

/// `brightnessFromRamp`: the level measured at the mid-tone entry.
pub fn brightness_from_ramp(base_ramp: &[u16], ramp: &[u16]) -> i32 {
    if base_ramp.len() != ramp.len() || ramp.len() < RAMP_LEN {
        return 100;
    }
    let index = GREEN_CHANNEL + mid_tone_index(base_ramp);
    let base_mid_tone = f64::from(base_ramp[index]) / 65535.0;
    if base_mid_tone <= 0.0 {
        return 100;
    }
    let curve_brightness = ((f64::from(ramp[index]) / 65535.0) / base_mid_tone) * 100.0;
    let brightness = f64::from(MINIMUM_BRIGHTNESS)
        + ((curve_brightness - f64::from(MINIMUM_RELIABLE_CURVE))
            * (100.0 - f64::from(MINIMUM_BRIGHTNESS))
            / (100.0 - f64::from(MINIMUM_RELIABLE_CURVE)));
    MINIMUM_BRIGHTNESS.max(100.min(to_int(brightness)))
}

/// `restoreBaseRamp`: undoes the curve to recover the ramp a dimmed
/// display started out with.
pub fn restore_base_ramp(ramp: &[u16], brightness: i32) -> Vec<u16> {
    let curve = curve_for_brightness(brightness);
    if curve.peak_scale <= 0.0 || curve.exponent <= 0.0 {
        return ramp.to_vec();
    }
    ramp.iter()
        .map(|&entry| {
            let normalized = ((f64::from(entry) / 65535.0) / curve.peak_scale).min(1.0);
            to_word(normalized.powf(1.0 / curve.exponent) * 65535.0)
        })
        .collect()
}

/// `levelFromRamp`: the level when `ramp` is our curve over `base_ramp`.
/// Levels a little either side of the measured one are tried too, since
/// drivers that keep fewer bits per entry can move the measurement.
pub fn level_from_ramp(base_ramp: &[u16], ramp: &[u16]) -> Option<i32> {
    let measured = brightness_from_ramp(base_ramp, ramp);
    [
        measured,
        measured - 1,
        measured + 1,
        measured - 2,
        measured + 2,
    ]
    .into_iter()
    .filter(|c| (MINIMUM_BRIGHTNESS..=100).contains(c))
    .find(|&c| ramps_match(&build_brightness_ramp(base_ramp, c), ramp))
}

/// What is known about a display: the ramp it had before dimming, and the level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GammaState {
    pub base_ramp: Vec<u16>,
    pub brightness: i32,
}

/// `stateFromRamp`: a display seen for the first time may already be dimmed,
/// because gamma ramps outlive the process. Our curve lowers the peak of
/// every channel, while calibration and colour tools (f.lux, Night light)
/// leave at least one at full output. So only a ramp with every channel
/// short of full is taken to be ours.
pub fn state_from_ramp(ramp: &[u16]) -> GammaState {
    let mut state = GammaState {
        base_ramp: ramp.to_vec(),
        brightness: 100,
    };
    if ramp.len() < RAMP_LEN {
        return state;
    }
    let top = (0..3)
        .map(|c| ramp[c * CHANNEL_ENTRIES + CHANNEL_ENTRIES - 1])
        .max()
        .unwrap_or(0);
    let peak = (f64::from(top) / 65535.0) * 100.0;
    let tolerance = (f64::from(RAMP_VERIFICATION_TOLERANCE) / 65535.0) * 100.0;
    if peak >= 100.0 - tolerance || peak < f64::from(MINIMUM_DRIVER_SCALE) - tolerance {
        return state;
    }
    let level = if peak >= f64::from(MINIMUM_DRIVER_SCALE) + (tolerance / 2.0) {
        // Above the driver-safe peak the curve is a plain scale, so the peak is the level
        to_int(
            f64::from(MINIMUM_BRIGHTNESS)
                + ((peak - f64::from(MINIMUM_RELIABLE_CURVE))
                    * (100.0 - f64::from(MINIMUM_BRIGHTNESS))
                    / (100.0 - f64::from(MINIMUM_RELIABLE_CURVE))),
        )
    } else {
        // The peak is pinned, and only the mid-tones carry the level. With
        // no base to measure against, a default ramp stands in.
        brightness_from_ramp(&default_ramp(), ramp)
    };
    let level = MINIMUM_BRIGHTNESS.max(99.min(level));
    state.brightness = level;
    state.base_ramp = restore_base_ramp(ramp, level);
    state
}

/// `syncState`'s decision: given the stored state (if any) and the ramp the
/// display has now, the state to keep. If the ramp is still our curve over
/// the stored base, only the level is updated; otherwise something else
/// replaced the ramp, and the base is taken from it again.
pub fn sync_state(stored: Option<&GammaState>, current: &[u16]) -> GammaState {
    if let Some(stored) = stored
        && let Some(level) = level_from_ramp(&stored.base_ramp, current)
    {
        return GammaState {
            base_ramp: stored.base_ramp.clone(),
            brightness: level,
        };
    }
    state_from_ramp(current)
}
