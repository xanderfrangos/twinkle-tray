//! DDC/CI feature sliders (contrast, volume, custom VCP codes): conversion
//! between slider percent and raw values, from `src/feature-utils.js`,
//! `src/volume-utils.js` and `applyLinkedFeatures` in `src/electron.js`.
//!
//! Inputs stay loosely typed JSON, as they come from the worker (`feature` is
//! the `[current, maximum]` pair) and the settings file (`settings` is the
//! feature's entry in `monitorFeaturesSettings`), and are read with JS rules.

use crate::brightness::normalize_brightness;
use serde_json::{Map, Value};
use tt_settings::js::{self, number_opt, number_or, round, truthy_opt};

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key)
}

fn item(value: &Value, index: usize) -> Option<&Value> {
    match value {
        Value::Array(items) => items.get(index),
        _ => None,
    }
}

/// The reported maximum, or 100 when the display reports none.
fn feature_maximum(feature: &Value) -> f64 {
    let reported = number_opt(item(feature, 1));
    if reported.is_finite() && reported > 0.0 {
        reported
    } else {
        100.0
    }
}

/// `getFeatureRawRange`: the raw values at the slider's two ends. Min rounds
/// up and Max rounds down, so the slider never sends a value outside them.
pub fn feature_raw_range(feature: &Value, settings: &Value) -> (f64, f64) {
    let mut min = number_or(field(settings, "min"), 0.0);
    let mut max = number_or(field(settings, "max"), 100.0);
    if !(min.is_finite() && max.is_finite() && min >= 0.0 && max <= 100.0 && min <= max) {
        min = 0.0;
        max = 100.0;
    }
    let maximum = feature_maximum(feature);
    let low = maximum.min((min * maximum / 100.0).ceil());
    let high = low.max((max * maximum / 100.0).floor());
    (low, high)
}

/// `scaleFeature`: slider percent to raw value.
pub fn scale_feature(value: f64, feature: &Value, settings: &Value) -> f64 {
    let (low, high) = feature_raw_range(feature, settings);
    let percent = js::clamp(value, 0.0, 100.0);
    round(low + percent * (high - low) / 100.0)
}

/// `unscaleFeature`: raw value to slider percent.
pub fn unscale_feature(value: f64, feature: &Value, settings: &Value) -> f64 {
    let (low, high) = feature_raw_range(feature, settings);
    if high == low || !value.is_finite() {
        return 0.0;
    }
    js::clamp((value - low) * 100.0 / (high - low), 0.0, 100.0)
}

/// `getVolumeMaximum`: the user's override, else the reported maximum, except
/// that a reported 65535 with a current value of 100 or less means 100.
pub fn volume_maximum(feature: &Value, settings: &Value) -> f64 {
    let over = number_opt(field(settings, "maxRawValue"));
    if over.fract() == 0.0 && (1.0..=65535.0).contains(&over) {
        return over;
    }
    let reported = number_opt(item(feature, 1));
    if reported == 65535.0 && number_opt(item(feature, 0)) <= 100.0 {
        return 100.0;
    }
    if reported.is_finite() && reported > 0.0 {
        reported
    } else {
        100.0
    }
}

fn volume_range(settings: &Value) -> (f64, f64) {
    let min = number_or(field(settings, "min"), 0.0);
    let max = number_or(field(settings, "max"), 100.0);
    if min.is_finite() && max.is_finite() && min >= 0.0 && max <= 100.0 && min <= max {
        (min, max)
    } else {
        (0.0, 100.0)
    }
}

/// `scaleVolume`: slider percent to raw volume.
pub fn scale_volume(value: f64, feature: &Value, settings: &Value) -> f64 {
    let (min, max) = volume_range(settings);
    let percent = js::clamp(value, 0.0, 100.0);
    round((min + percent * (max - min) / 100.0) * volume_maximum(feature, settings) / 100.0)
}

/// `unscaleVolume`: raw volume to slider percent.
pub fn unscale_volume(value: f64, feature: &Value, settings: &Value) -> f64 {
    let (min, max) = volume_range(settings);
    if min == max {
        return 0.0;
    }
    let percent = value * 100.0 / volume_maximum(feature, settings);
    js::clamp((percent - min) * 100.0 / (max - min), 0.0, 100.0)
}

/// The VCP code for volume, which converts through [`scale_volume`].
pub const VOLUME: &str = "0x62";

/// A write `applyLinkedFeatures` makes when the brightness slider moves.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkedWrite {
    /// The feature's VCP code, e.g. "0x12".
    pub vcp: String,
    /// The raw value to send.
    pub raw: f64,
}

/// `applyLinkedFeatures` (`src/electron.js:3283`): the features that follow
/// the brightness slider, and the raw value each gets for `level`.
///
/// - `features`: the display's `monitor.features`, VCP code to `[current, max]`.
/// - `feature_settings`: `settings.monitorFeaturesSettings[hwid[1]]`.
/// - `enabled`: `settings.monitorFeatures[hwid[1]]`.
pub fn linked_feature_writes(
    features: &Map<String, Value>,
    feature_settings: Option<&Value>,
    enabled: Option<&Value>,
    level: f64,
) -> Vec<LinkedWrite> {
    let Some(feature_settings) = feature_settings.filter(|v| js::truthy(v)) else {
        return Vec::new();
    };
    let mut writes = Vec::new();
    for (vcp, feature) in features {
        let settings = feature_settings.get(vcp).unwrap_or(&Value::Null);
        if !truthy_opt(settings.get("linked")) || !truthy_opt(enabled.and_then(|e| e.get(vcp))) {
            continue;
        }
        let max_visual = number_or(settings.get("maxVisual"), 100.0);
        let processed = if level > max_visual {
            max_visual
        } else {
            level
        };
        let capped =
            js::parse_int_number(normalize_brightness(processed, true, 0.0, max_visual, &[]));
        let raw = if vcp == VOLUME {
            scale_volume(capped, feature, settings)
        } else {
            scale_feature(capped, feature, settings)
        };
        writes.push(LinkedWrite {
            vcp: vcp.clone(),
            raw,
        });
    }
    writes
}
