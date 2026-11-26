//! A typed view of the settings. Every field reads leniently (see [`crate::js`])
//! and unknown fields are kept in `extra`, so reading never fails and writing
//! back never drops anything.

use crate::js::{de_bool, de_num, de_opt_num, de_or_default, de_string, ser_num, ser_opt_num};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Map keyed by display ID (`hwid[1]`, e.g. "GSM7707") or by the full key.
pub type PerDisplay<T> = BTreeMap<String, T>;

/// Every key of `defaultSettings` plus the seven the old app uses without
/// declaring. Field names are the file's keys.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    #[serde(deserialize_with = "de_bool")]
    pub is_dev: bool,
    #[serde(deserialize_with = "de_string")]
    pub settings_ver: String,
    #[serde(
        deserialize_with = "de_or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub settings_build: Option<String>,
    #[serde(deserialize_with = "de_bool")]
    pub user_closed_intro: bool,
    #[serde(deserialize_with = "de_string")]
    pub theme: String,
    #[serde(deserialize_with = "de_string")]
    pub icon: String,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub update_interval: f64,
    #[serde(deserialize_with = "de_bool")]
    pub open_at_login: bool,
    #[serde(deserialize_with = "de_bool")]
    pub brightness_at_startup: bool,
    #[serde(deserialize_with = "de_bool")]
    pub kill_when_idle: bool,
    /// Per-display remaps: the slider's min, max and calibration points.
    #[serde(deserialize_with = "de_or_default")]
    pub remaps: Map<String, Value>,
    #[serde(deserialize_with = "de_or_default")]
    pub hotkeys: Vec<Hotkey>,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub hotkey_percent: f64,
    #[serde(deserialize_with = "de_or_default")]
    pub adjustment_times: Vec<AdjustmentTime>,
    #[serde(deserialize_with = "de_bool")]
    pub adjustment_time_individual_displays: bool,
    #[serde(deserialize_with = "de_string")]
    pub adjustment_time_speed: String,
    #[serde(deserialize_with = "de_bool")]
    pub adjustment_time_animate: bool,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub adjustment_time_longitude: f64,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub adjustment_time_latitude: f64,
    #[serde(deserialize_with = "de_bool")]
    pub check_time_at_startup: bool,
    /// Monitor IDs in the user's order.
    #[serde(deserialize_with = "de_or_default")]
    pub order: Vec<String>,
    /// Which DDC/CI features each display shows, by VCP code ("0x12").
    #[serde(deserialize_with = "de_or_default")]
    pub monitor_features: PerDisplay<Map<String, Value>>,
    #[serde(deserialize_with = "de_or_default")]
    pub monitor_features_settings: PerDisplay<BTreeMap<String, FeatureSettings>>,
    #[serde(deserialize_with = "de_or_default")]
    pub hide_displays: Map<String, Value>,
    #[serde(deserialize_with = "de_or_default")]
    pub disable_ddc_displays: Map<String, Value>,
    #[serde(deserialize_with = "de_or_default")]
    pub hdr_displays: Map<String, Value>,
    #[serde(deserialize_with = "de_or_default")]
    pub gamma_as_main_slider_displays: Map<String, Value>,
    #[serde(deserialize_with = "de_or_default")]
    pub extend_minimum_displays: Map<String, Value>,
    /// Kept raw: the old app reads these with `parseInt`.
    #[serde(deserialize_with = "de_or_default")]
    pub extend_minimum_breakpoints: Map<String, Value>,
    #[serde(deserialize_with = "de_or_default")]
    pub sdr_as_main_slider_displays: Map<String, Value>,
    #[serde(deserialize_with = "de_bool")]
    pub sdr_as_main_slider: bool,
    #[serde(deserialize_with = "de_bool")]
    pub check_for_updates: bool,
    /// A version string, or `false` after a branch change.
    pub dismissed_update: Value,
    #[serde(deserialize_with = "de_string")]
    pub language: String,
    #[serde(deserialize_with = "de_or_default")]
    pub names: Map<String, Value>,
    #[serde(deserialize_with = "de_bool")]
    pub analytics: bool,
    #[serde(deserialize_with = "de_bool")]
    pub scroll_shortcut: bool,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub scroll_shortcut_amount: f64,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub scroll_flyout_amount: f64,
    #[serde(deserialize_with = "de_bool")]
    pub invert_scroll: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_acrylic: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_native_animation: bool,
    #[serde(deserialize_with = "de_string")]
    pub sleep_action: String,
    #[serde(deserialize_with = "de_bool")]
    pub hotkeys_break_linked_levels: bool,
    #[serde(deserialize_with = "de_bool")]
    pub enable_sun_valley: bool,
    #[serde(deserialize_with = "de_bool")]
    pub is_win11: bool,
    #[serde(deserialize_with = "de_string")]
    pub windows_style: String,
    #[serde(deserialize_with = "de_bool")]
    pub hide_closed_lid: bool,
    #[serde(rename = "getDDCBrightnessUpdates", deserialize_with = "de_bool")]
    pub get_ddc_brightness_updates: bool,
    #[serde(deserialize_with = "de_bool")]
    pub detect_idle_time_enabled: bool,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub detect_idle_time_seconds: f64,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub detect_idle_time_minutes: f64,
    #[serde(deserialize_with = "de_bool")]
    pub detect_idle_check_fullscreen: bool,
    #[serde(deserialize_with = "de_bool")]
    pub detect_idle_media: bool,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub idle_restore_seconds: f64,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub wake_restore_seconds: f64,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub hardware_restore_seconds: f64,
    #[serde(deserialize_with = "de_bool")]
    pub restart_on_wake: bool,
    #[serde(
        rename = "checkVCPWaitMS",
        deserialize_with = "de_num",
        serialize_with = "ser_num"
    )]
    pub check_vcp_wait_ms: f64,
    /// `false`, or a taskbar edge name.
    pub override_taskbar_position: Value,
    /// `false`, or a gap in pixels.
    pub override_taskbar_gap: Value,
    #[serde(deserialize_with = "de_bool")]
    pub disable_apple_studio: bool,
    #[serde(deserialize_with = "de_bool")]
    pub disable_high_level: bool,
    #[serde(rename = "disableWMIC", deserialize_with = "de_bool")]
    pub disable_wmic: bool,
    #[serde(rename = "disableWMI", deserialize_with = "de_bool")]
    pub disable_wmi: bool,
    #[serde(deserialize_with = "de_bool")]
    pub disable_win32: bool,
    #[serde(rename = "disableHDR", deserialize_with = "de_bool")]
    pub disable_hdr: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_software_brightness_fallback: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_win32_event: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_electron_events: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_wm_display_change_event: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_sc_monitor_power_event: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_guid_presence_event: bool,
    #[serde(deserialize_with = "de_bool")]
    pub use_guid_brightness_event: bool,
    #[serde(deserialize_with = "de_bool")]
    pub recreate_tray: bool,
    #[serde(deserialize_with = "de_bool")]
    pub recreate_flyout: bool,
    #[serde(deserialize_with = "de_string")]
    pub default_overlay_type: String,
    #[serde(deserialize_with = "de_bool")]
    pub disable_mouse_events: bool,
    #[serde(deserialize_with = "de_bool")]
    pub disable_throttling: bool,
    /// The user's brightness VCP code per display, as hex text ("13" is 0x13).
    #[serde(rename = "userDDCBrightnessVCPs", deserialize_with = "de_or_default")]
    pub user_ddc_brightness_vcps: Map<String, Value>,
    #[serde(deserialize_with = "de_or_default")]
    pub user_skip_reapply: Vec<Value>,
    #[serde(rename = "preferredDDCCIMethod", deserialize_with = "de_string")]
    pub preferred_ddcci_method: String,
    #[serde(rename = "lastDetectedDDCCIMethod", deserialize_with = "de_string")]
    pub last_detected_ddcci_method: String,
    /// Beta: the worker loads the Rust DDC/CI addon instead of the C++ one.
    #[serde(rename = "useRustDDCCI", deserialize_with = "de_bool")]
    pub use_rust_ddcci: bool,
    /// Beta: the host runs the Rust monitor worker instead of Monitors.js.
    #[serde(rename = "useRustMonitorWorker", deserialize_with = "de_bool")]
    pub use_rust_monitor_worker: bool,
    #[serde(rename = "forceLowPowerGPU", deserialize_with = "de_bool")]
    pub force_low_power_gpu: bool,
    #[serde(
        rename = "ddcPowerOffValue",
        deserialize_with = "de_num",
        serialize_with = "ser_num"
    )]
    pub ddc_power_off_value: f64,
    #[serde(deserialize_with = "de_bool")]
    pub disable_auto_refresh: bool,
    #[serde(deserialize_with = "de_bool")]
    pub disable_auto_apply: bool,
    #[serde(deserialize_with = "de_bool")]
    pub disable_on_lock_screen: bool,
    #[serde(deserialize_with = "de_bool")]
    pub udp_enabled: bool,
    #[serde(deserialize_with = "de_bool")]
    pub udp_remote: bool,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub udp_port_start: f64,
    #[serde(deserialize_with = "de_num", serialize_with = "ser_num")]
    pub udp_port_active: f64,
    #[serde(deserialize_with = "de_string")]
    pub udp_key: String,
    #[serde(deserialize_with = "de_bool")]
    pub show_console: bool,
    #[serde(deserialize_with = "de_bool")]
    pub logging: bool,
    #[serde(deserialize_with = "de_or_default")]
    pub profiles: Vec<Profile>,
    #[serde(deserialize_with = "de_string")]
    pub uuid: String,
    #[serde(deserialize_with = "de_string")]
    pub branch: String,
    #[serde(deserialize_with = "de_or_default")]
    pub light_sensor: LightSensorSettings,

    // Used but never declared in `defaultSettings`. Absent until set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_levels_active: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reload_flyout: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disable_power_notifications: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disable_theme_changes: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_taskbar_registry: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_transition_speed: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub udp_port: Option<Value>,

    /// Keys this build doesn't know, from older or newer versions. Filled and
    /// written by [`crate::SettingsFile`].
    #[serde(skip)]
    pub extra: Map<String, Value>,
}

/// A global hotkey and what it does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkey {
    /// Electron accelerator text, e.g. "Control+Shift+F12", or "BrightnessUp".
    #[serde(deserialize_with = "de_string")]
    pub accelerator: String,
    #[serde(deserialize_with = "de_string")]
    pub id: String,
    #[serde(deserialize_with = "de_or_default")]
    pub actions: Vec<HotkeyAction>,
    /// Whether registering it worked, written back for the settings window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One step of a hotkey: set, offset or cycle a value, or turn displays off.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyAction {
    /// "set", "offset", "cycle", "off", …
    #[serde(rename = "type", deserialize_with = "de_string")]
    pub kind: String,
    /// "brightness", "contrast", "volume", "powerState" or a VCP code.
    #[serde(deserialize_with = "de_string")]
    pub target: String,
    #[serde(deserialize_with = "de_or_default")]
    pub monitors: Map<String, Value>,
    #[serde(rename = "allMonitors", deserialize_with = "de_bool")]
    pub all_monitors: bool,
    /// Often saved as text ("5").
    #[serde(deserialize_with = "de_opt_num", serialize_with = "ser_opt_num")]
    pub value: Option<f64>,
    /// The list a "cycle" action steps through.
    #[serde(deserialize_with = "de_or_default")]
    pub values: Vec<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One time-of-day adjustment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdjustmentTime {
    /// "HH:MM", 24-hour, local time.
    #[serde(deserialize_with = "de_string")]
    pub time: String,
    /// Brightness for all displays when they are linked.
    pub brightness: Value,
    /// Brightness per display when `adjustmentTimeIndividualDisplays` is on.
    pub monitors: Value,
    #[serde(rename = "useSunCalc", deserialize_with = "de_bool")]
    pub use_sun_calc: bool,
    /// A SunCalc time name, e.g. "sunrise".
    #[serde(rename = "sunCalc", deserialize_with = "de_string")]
    pub sun_calc: String,
    /// Minutes added to the sun time.
    pub offset: Value,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Per-display settings for one DDC/CI feature slider.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeatureSettings {
    /// Percentages of the display's maximum. Kept raw: they are read with
    /// `Number()` and checked where used.
    pub min: Value,
    pub max: Value,
    #[serde(rename = "maxVisual")]
    pub max_visual: Value,
    /// Follows the brightness slider.
    #[serde(deserialize_with = "de_bool")]
    pub linked: bool,
    /// Volume only: the user's override of the reported maximum.
    #[serde(rename = "maxRawValue", skip_serializing_if = "Option::is_none")]
    pub max_raw_value: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A brightness profile, optionally tied to an app window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    #[serde(deserialize_with = "de_string")]
    pub uuid: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `lightSensor`: ambient light sensor options.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightSensorSettings {
    #[serde(deserialize_with = "de_bool")]
    pub enabled: bool,
    /// "fake", "yocto" or "windows".
    #[serde(deserialize_with = "de_string")]
    pub active: String,
    #[serde(
        rename = "sensorPollingInterval",
        deserialize_with = "de_num",
        serialize_with = "ser_num"
    )]
    pub sensor_polling_interval: f64,
    pub sensors: Value,
    #[serde(rename = "monitorSettings")]
    pub monitor_settings: Value,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for LightSensorSettings {
    // Built by hand: deserializing here would recurse, because serde's
    // container `default` calls this before reading the fields.
    fn default() -> Self {
        let d = crate::defaults::light_sensor();
        Self {
            enabled: false,
            active: "fake".into(),
            sensor_polling_interval: 10.0,
            sensors: d["sensors"].clone(),
            monitor_settings: d["monitorSettings"].clone(),
            extra: Map::new(),
        }
    }
}
