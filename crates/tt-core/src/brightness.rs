//! Brightness maths from `src/electron.js` and `src/Utils.js`: calibration,
//! a display's min/max, the gamma slider and the extended minimum range.

use crate::util::min_max;
use serde_json::Value;
use tt_settings::js::{self, round};

/// The native gamma module won't go below this level, and Windows rejects
/// ramps much darker than it produces.
pub const GAMMA_BRIGHTNESS_MIN: f64 = 20.0;
pub const EXTENDED_MINIMUM_BREAKPOINT_DEFAULT: f64 = 20.0;
pub const EXTENDED_MINIMUM_BREAKPOINT_MAX: f64 = 90.0;
/// Hardware percent; below the usual 5-10% brightness key step.
pub const EXTENDED_MINIMUM_FLOOR_TOLERANCE: f64 = 4.0;

/// One point of a display's calibration curve: slider `input` gives hardware `output`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationPoint {
    pub input: f64,
    pub output: f64,
}

/// `Utils.getCalibratedValue` (`src/Utils.js:302`): maps a 0-100 value
/// through the calibration points, or back when `reverse` is set. Points at
/// 0 and 100 are added when missing.
pub fn calibrated_value(value: f64, calibration: &[CalibrationPoint], reverse: bool) -> f64 {
    let value = js::clamp(value, 0.0, 100.0);
    let mut points: Vec<CalibrationPoint> = calibration
        .iter()
        .map(|p| CalibrationPoint {
            input: js::clamp(p.input, 0.0, 100.0),
            output: p.output,
        })
        .collect();
    let has_min = points.iter().any(|p| p.input == 0.0);
    let has_max = points.iter().any(|p| p.input == 100.0);
    if !has_min {
        points.insert(
            0,
            CalibrationPoint {
                input: 0.0,
                output: 0.0,
            },
        );
    }
    if !has_max {
        points.push(CalibrationPoint {
            input: 100.0,
            output: 100.0,
        });
    }
    // Stable, and a NaN difference counts as equal, as in JS
    points.sort_by(|a, b| {
        (a.input - b.input)
            .partial_cmp(&0.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    if reverse {
        for pair in points.windows(2) {
            let (p1, p2) = (pair[0], pair[1]);
            let min_output = js_min(p1.output, p2.output);
            let max_output = js_max(p1.output, p2.output);
            if value >= min_output && value <= max_output {
                if p2.output == p1.output {
                    return (p1.input + p2.input) / 2.0;
                }
                let ratio = (value - p1.output) / (p2.output - p1.output);
                return p1.input + ratio * (p2.input - p1.input);
            }
        }
        value
    } else {
        if value == 0.0 && points[0].input == 0.0 {
            return points[0].output;
        }
        for pair in points.windows(2) {
            let (p1, p2) = (pair[0], pair[1]);
            if value >= p1.input && value <= p2.input {
                let ratio = (value - p1.input) / (p2.input - p1.input);
                return p1.output + ratio * (p2.output - p1.output);
            }
        }
        value
    }
}

/// `Math.min` of two numbers: NaN if either is NaN.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// `normalizeBrightness` (`src/electron.js:3566`): slider level to hardware
/// level (`normalize` false, when sending to a display) or back (`normalize`
/// true, when reading one), through the display's min, max and calibration.
pub fn normalize_brightness(
    brightness: f64,
    normalize: bool,
    min: f64,
    max: f64,
    calibration: &[CalibrationPoint],
) -> f64 {
    let mut points = calibration.to_vec();
    if min > 0.0 {
        points.push(CalibrationPoint {
            input: 0.0,
            output: min,
        });
    }
    if max < 100.0 {
        points.push(CalibrationPoint {
            input: 100.0,
            output: max,
        });
    }
    calibrated_value(brightness, &points, normalize)
}

/// `sliderLevelToGammaLevel`: the gamma slider spans the ramp's usable range.
pub fn slider_level_to_gamma_level(level: f64) -> f64 {
    round(min_max(
        GAMMA_BRIGHTNESS_MIN + (level * (100.0 - GAMMA_BRIGHTNESS_MIN) / 100.0),
        GAMMA_BRIGHTNESS_MIN,
        100.0,
    ))
}

/// `gammaLevelToSliderLevel`.
pub fn gamma_level_to_slider_level(gamma_level: f64) -> f64 {
    min_max(
        (gamma_level - GAMMA_BRIGHTNESS_MIN) * 100.0 / (100.0 - GAMMA_BRIGHTNESS_MIN),
        0.0,
        100.0,
    )
}

/// `canUseGammaRamp`: Windows ignores gamma ramps while HDR is on.
pub fn can_use_gamma_ramp(hdr: Option<&str>) -> bool {
    hdr != Some("active")
}

/// The parts of a display the gamma and extended-minimum rules look at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GammaState<'a> {
    /// `settings.gammaAsMainSliderDisplays[key]` is truthy.
    pub gamma_slider_opt_in: bool,
    /// `settings.extendMinimumDisplays[key]` is truthy.
    pub extended_minimum_opt_in: bool,
    /// `monitor.hdr`: "active", "supported", …
    pub hdr: Option<&'a str>,
    /// `monitor.gammaBrightness`, `None` when the worker reported none.
    pub gamma_brightness: Option<f64>,
    /// `monitor.type`: "ddcci", "wmi", "studio-display", "software", "none".
    pub kind: &'a str,
}

impl GammaState<'_> {
    fn has_gamma(&self) -> bool {
        self.gamma_brightness.is_some_and(|g| g >= 0.0)
    }

    /// `usesGammaSlider`: the primary slider drives the gamma ramp.
    pub fn uses_gamma_slider(&self) -> bool {
        self.gamma_slider_opt_in && can_use_gamma_ramp(self.hdr) && self.has_gamma()
    }

    /// `usesExtendedMinimum`: the bottom of the slider keeps hardware at its
    /// minimum and dims further with the gamma ramp.
    pub fn uses_extended_minimum(&self) -> bool {
        self.extended_minimum_opt_in
            && can_use_gamma_ramp(self.hdr)
            && !self.uses_gamma_slider()
            && self.has_gamma()
            && matches!(self.kind, "ddcci" | "wmi" | "studio-display")
    }

    /// `usesGammaRamp`: the display's brightness depends on its gamma ramp.
    pub fn uses_gamma_ramp(&self) -> bool {
        self.uses_extended_minimum() || self.uses_gamma_slider() || self.kind == "software"
    }
}

/// `getExtendedMinimumBreakpoint`: where the slider hands off from the gamma
/// ramp to hardware. `setting` is `settings.extendMinimumBreakpoints[key]`.
// `!(x > y)` on purpose: NaN must take the fallback, as in the JS
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn extended_minimum_breakpoint(setting: Option<&Value>) -> f64 {
    let breakpoint = js::parse_int_opt(setting);
    if !(breakpoint > 0.0) || breakpoint > EXTENDED_MINIMUM_BREAKPOINT_MAX {
        return EXTENDED_MINIMUM_BREAKPOINT_DEFAULT;
    }
    breakpoint
}

/// `isAtExtendedMinimumFloor`: some panels read back a little above 0 at
/// their floor. Readings this close count as the floor while it's ours: we
/// pinned it, or the ramp is dimmed.
// `!(x > y)` on purpose: NaN must take the fallback, as in the JS
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn is_at_extended_minimum_floor(
    hardware_level: f64,
    pinned: bool,
    gamma_brightness: f64,
) -> bool {
    if hardware_level <= 0.0 {
        return true;
    }
    if !(hardware_level <= EXTENDED_MINIMUM_FLOOR_TOLERANCE) {
        return false;
    }
    pinned || gamma_brightness < 100.0
}

/// `getExtendedMinimumLevel`: the slider level for a display using the
/// extended range, from its hardware level and ramp.
pub fn extended_minimum_level(
    breakpoint: f64,
    hardware_level: f64,
    pinned: bool,
    gamma_brightness: f64,
) -> f64 {
    let at_floor = is_at_extended_minimum_floor(hardware_level, pinned, gamma_brightness);
    // The ramp only means something while hardware sits at its floor
    if gamma_brightness < 100.0 && at_floor {
        return round(
            (gamma_brightness - GAMMA_BRIGHTNESS_MIN) * breakpoint / (100.0 - GAMMA_BRIGHTNESS_MIN),
        );
    }
    round(
        breakpoint + ((if at_floor { 0.0 } else { hardware_level }) * (100.0 - breakpoint) / 100.0),
    )
}

/// How `updateBrightness` splits a slider level on a display using the
/// extended range: above the breakpoint drives hardware, below it pins
/// hardware at 0 and dims with the ramp. Returns (hardware level before the
/// display's own min/max, unrounded ramp level).
pub fn extended_minimum_split(level: f64, breakpoint: f64) -> (f64, f64) {
    if level >= breakpoint {
        ((level - breakpoint) * 100.0 / (100.0 - breakpoint), 100.0)
    } else {
        (
            0.0,
            GAMMA_BRIGHTNESS_MIN + (level * (100.0 - GAMMA_BRIGHTNESS_MIN) / breakpoint),
        )
    }
}

/// `setTrackedGammaLevel`'s rounding: a ramp level is a whole number from 20 to 100.
pub fn tracked_gamma_level(level: f64) -> f64 {
    round(min_max(level, GAMMA_BRIGHTNESS_MIN, 100.0))
}

/// Calibration points from a display's remap (`monitor.calibration`), read
/// with JS number rules. Entries without both fields are skipped.
pub fn calibration_points(value: Option<&Value>) -> Vec<CalibrationPoint> {
    let Some(Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|p| {
            Some(CalibrationPoint {
                input: js::number(p.get("input")?),
                output: js::number(p.get("output")?),
            })
        })
        .collect()
}
