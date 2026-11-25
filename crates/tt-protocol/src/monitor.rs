//! The display record the worker builds and the host keeps, sends to the
//! pages (`monitors-updated`) and lists over the pipe.
//!
//! The worker starts every record from a template (`updateDisplay`,
//! `src/Monitors.js:1735`) and merges in what each detection method finds.
//! The host adds a few fields of its own. Every field is optional because a
//! record is built in pieces; unknown fields are kept in `extra`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::value::{Maybe, Num, ObjectMap};

/// How the display's brightness is controlled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MonitorType {
    /// No brightness control found. The template's default.
    #[serde(rename = "none")]
    None,
    /// DDC/CI, or the Windows high-level monitor API.
    #[serde(rename = "ddcci")]
    Ddcci,
    /// The internal panel, through WMI.
    #[serde(rename = "wmi")]
    Wmi,
    /// Apple Studio Display over USB.
    #[serde(rename = "studio-display")]
    StudioDisplay,
    /// No hardware control; brightness is a gamma ramp
    /// (`useSoftwareBrightnessFallback`, `src/Monitors.js:99`).
    #[serde(rename = "software")]
    Software,
}

/// HDR state from `windows-hdr` (`src/Monitors.js:1221`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HdrState {
    Active,
    Supported,
    Unsupported,
}

/// The VCP code that drives brightness, or `false` when DDC/CI is blocked
/// or no code was found (`src/Monitors.js:860`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BrightnessType {
    Code(Num),
    None(bool),
}

/// One reading of a VCP feature, as `checkVCP` returns it
/// (`src/Monitors.js:1867`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FeatureValue {
    /// `[current, maximum]` in the display's raw units. Empty when the
    /// input list (0x60) could not be read.
    Values(Vec<Num>),
    /// Input source (0x60): `[current input, [available inputs]]`
    /// (`getMonitorInputs`, `src/modules/node-ddcci/ddcci.cc:1620`).
    Inputs(Num, Vec<Num>),
    /// `false`: the read failed or the code is not supported.
    Unavailable(bool),
    /// Anything else, kept as it came.
    Other(Value),
}

impl FeatureValue {
    /// `(current, maximum)` for an ordinary feature reading.
    pub fn current_and_max(&self) -> Option<(f64, f64)> {
        match self {
            FeatureValue::Values(v) if v.len() >= 2 => Some((v[0].0, v[1].0)),
            _ => None,
        }
    }
}

/// Whether the Windows high-level monitor API can set brightness and
/// contrast (`src/Monitors.js:1500`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HighLevelSupported {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness: Maybe<bool>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub contrast: Maybe<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Position of a display's source mode on the desktop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub x: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub y: Maybe<Num>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The display's source mode from `win32-displayconfig`, stored as
/// `bounds` (`src/Monitors.js:1399`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceMode {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub width: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub height: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub pixel_format: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub position: Maybe<Position>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A calibration point from the user's remap settings
/// (`Utils.getCalibratedValue`, `src/Utils.js:302`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CalibrationPoint {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub input: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub output: Maybe<Num>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A display. Field order follows the worker's template.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    /// Device path, for example `\\?\DISPLAY#GSM7707#5&7a9822e&1&UID4355`.
    /// Win32 detection leaves out the `\\?\` prefix.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub id: Maybe<String>,
    /// The third part of `hwid` (`UID4355`); the key of the monitors map.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub key: Maybe<String>,
    /// Position in detection order, from 0.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub num: Maybe<Num>,
    /// Slider level, 0–100, after the user's min/max and calibration.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness: Maybe<Num>,
    /// Raw maximum the display reports.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness_max: Maybe<Num>,
    /// Raw level the display reports.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness_raw: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent", rename = "type")]
    pub kind: Maybe<MonitorType>,
    /// Output technology from `win32-displayconfig` (`hdmi`, `internal`, …),
    /// `unknown` by default.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub connector: Maybe<String>,
    /// User's minimum, 0–100 (remaps).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub min: Maybe<Num>,
    /// User's maximum, 0–100 (remaps).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub max: Maybe<Num>,
    /// The id split on `#`: `["\\?\DISPLAY", "GSM7707", "UID4355"]`.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub hwid: Maybe<Vec<String>>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub name: Maybe<String>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub serial: Maybe<String>,

    // DDC/CI (`src/Monitors.js:876`)
    /// The DDC/CI device name that DDC/CI calls take.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub path: Maybe<String>,
    #[serde(
        default,
        skip_serializing_if = "Maybe::is_absent",
        rename = "ddcciSupported"
    )]
    pub ddcci_supported: Maybe<bool>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub high_level_supported: Maybe<HighLevelSupported>,
    /// Feature readings keyed by VCP code (`"0x12"`).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub features: Maybe<ObjectMap<FeatureValue>>,
    /// VCP codes from the capabilities string, each with its allowed values
    /// (empty for a continuous range).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub vcp_codes: Maybe<ObjectMap<Vec<Num>>>,
    /// Set when a fast refresh skipped the feature scan; the features come
    /// with capabilities enrichment.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub features_pending: Maybe<bool>,
    /// Set by the host while enrichment is reading features
    /// (`src/Monitors.js:499`, `src/electron.js`).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub features_refreshing: Maybe<bool>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness_type: Maybe<BrightnessType>,
    /// `[current, maximum]` for the brightness VCP.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness_values: Maybe<Vec<Num>>,
    /// Only on light reads that asked for it (`src/Monitors.js:1723`).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness_read_failed: Maybe<bool>,

    // Win32 display config (`src/Monitors.js:1392`)
    #[serde(default, skip_serializing_if = "Maybe::is_absent", rename = "sourceID")]
    pub source_id: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub scaling: Maybe<String>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub bounds: Maybe<SourceMode>,

    // HDR (`src/Monitors.js:1213`)
    /// SDR white level in nits.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub sdr_nits: Maybe<Num>,
    /// SDR white level as a slider level: `(nits - 80) / 4`.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub sdr_level: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub hdr: Maybe<HdrState>,

    // Gamma ramps (`src/Monitors.js:63`)
    /// GDI device name whose gamma ramp this display uses.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub software_path: Maybe<String>,
    /// Gamma ramp level, 20–100.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub gamma_brightness: Maybe<Num>,

    // Added by the host
    /// Position in the user's order (`applyOrder`, `src/electron.js:2162`).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub order: Maybe<Num>,
    /// User's calibration points (`applyRemap`, `src/electron.js:2186`).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub calibration: Maybe<Vec<CalibrationPoint>>,

    /// Fields not listed above, kept so they survive a round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One display's entry in a light brightness read (`knownBrightness`,
/// `src/Monitors.js:727`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownBrightness {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness_raw: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub brightness_max: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub gamma_brightness: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub sdr_level: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub hdr: Maybe<HdrState>,
    /// Only when the request asked for features.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub features: Maybe<ObjectMap<FeatureValue>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
