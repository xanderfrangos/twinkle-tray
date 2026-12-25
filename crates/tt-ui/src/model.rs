//! The flyout panel's state and behaviour without a window: what
//! `BrightnessPanel.jsx`, `Slider.jsx`, `DDCCISliders.jsx`, `HDRSliders.jsx`
//! and `panel-preload.js` keep and do. The GPUI view ([`crate::Panel`]) draws
//! [`PanelModel::blocks`] and turns input into calls here; every call returns
//! the messages to send to the host.
//!
//! Times are passed in (`now`), so tests can run the 1 s "slider in use" rule,
//! the start-up delay and the brightness batching without waiting.
//!
//! Row ids in comments (C19, K8, …) are rows of `FEATURE_CHECKLIST.md`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tt_core::features::{scale_feature, scale_volume, unscale_feature, unscale_volume};

use crate::i18n::Translations;
use crate::json::{js_round, number, parse_int, path, str_field, to_number, truthy};
use crate::theme::{Fonts, Theme};

/// A slider stays the user's for this long after their last input: new
/// monitor data doesn't move it (C24, C37).
pub const SLIDER_IN_USE: Duration = Duration::from_millis(1000);
/// Brightness changes wait this long after the first monitor data (C21).
pub const INIT_DELAY: Duration = Duration::from_millis(333);
/// `open-settings` and `sleep-displays` follow `blur-panel` after this long
/// (C50, C51).
pub const AFTER_BLUR: Duration = Duration::from_millis(111);

/// The glyphs the React panel uses, in Segoe Fluent Icons and Segoe MDL2
/// Assets alike.
pub mod glyph {
    /// A laptop panel (`type: "wmi"`, C9).
    pub const LAPTOP: &str = "\u{E770}";
    /// Any other display (C9).
    pub const MONITOR: &str = "\u{E7F4}";
    /// The brightness feature row (C11).
    pub const BRIGHTNESS: &str = "\u{E706}";
    /// Contrast (C32).
    pub const CONTRAST: &str = "\u{E793}";
    /// Volume (C33).
    pub const VOLUME: &str = "\u{E767}";
    /// Input source (C34).
    pub const INPUTS: &str = "\u{E839}";
    /// A custom VCP code without an icon of its own (C36).
    pub const CUSTOM: &str = "\u{E897}";
    /// The power button next to a display's name (C44).
    pub const POWER: &str = "\u{E7E8}";
    /// Link levels (C27).
    pub const LINK: &str = "\u{E71B}";
    /// Turn off displays (C49).
    pub const TURN_OFF: &str = "\u{F71D}";
    /// Settings (C51).
    pub const SETTINGS: &str = "\u{E713}";
    /// Dismiss the update (C58).
    pub const DISMISS: &str = "\u{EF2C}";
}

/// The names `DDCCISliders.jsx` gives input source codes 1 to 18 (C35).
const INPUT_NAMES: [&str; 18] = [
    "VGA-1",
    "VGA-2",
    "DVI-1",
    "DVI-2",
    "Composite video 1",
    "Composite video 2",
    "S-Video-1",
    "S-Video-2",
    "Tuner-1",
    "Tuner-2",
    "Tuner-3",
    "Component video (YPrPb/YCrCb) 1",
    "Component video (YPrPb/YCrCb) 2",
    "Component video (YPrPb/YCrCb) 3",
    "DisplayPort-1",
    "DisplayPort-2",
    "HDMI-1",
    "HDMI-2",
];

/// The name of an input source code.
pub fn input_name(code: &Value) -> String {
    let n = to_number(code);
    if n.fract() == 0.0 && (1.0..=18.0).contains(&n) {
        INPUT_NAMES[n as usize - 1].to_owned()
    } else {
        // Fix (checklist C35): other codes (USB-C is often 0x1B) showed as
        // empty buttons; show the code instead.
        match code {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }
}

/// A message to the host: an ipc channel and its JSON payload, sent after
/// `delay`.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// The ipc channel, as `ipcMain.on` names it.
    pub channel: String,
    /// The payload (`null` for none).
    pub data: Value,
    /// How long to wait before sending; zero for at once.
    pub delay: Duration,
}

impl Message {
    fn now(channel: &str, data: Value) -> Self {
        Self::later(channel, data, Duration::ZERO)
    }

    fn later(channel: &str, data: Value, delay: Duration) -> Self {
        Self {
            channel: channel.to_owned(),
            data,
            delay,
        }
    }
}

/// The normal flyout, or the hotkey overlay (`display-mode`, M32).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayMode {
    /// The flyout panel.
    #[default]
    Normal,
    /// The hotkey overlay: the same sliders, smaller, with no title or
    /// buttons (O16, O19).
    Overlay,
}

/// One slider, by what it controls.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SliderId {
    /// A display's brightness, by its key.
    Brightness(String),
    /// "All Displays", while levels are linked (C29).
    Linked,
    /// A DDC/CI feature of a display: its key and VCP code ("0x12").
    Feature(String, String),
    /// The SDR content brightness of an HDR display, by its key.
    Sdr(String),
}

/// A slider to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct SliderView {
    /// What it controls.
    pub id: SliderId,
    /// Its level, 0 to 100; may have a fraction.
    pub level: f64,
    /// Its accessible name.
    pub label: String,
}

impl SliderView {
    /// The number shown next to the slider: rounded, no "%" (C17, L10).
    pub fn shown(&self) -> String {
        format!("{}", js_round(self.level))
    }
}

/// The icon of a feature row: a glyph from the icon font, or text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Icon {
    /// A glyph from Segoe Fluent Icons or Segoe MDL2 Assets.
    Glyph(String),
    /// Text in the text font ("SDR", or a custom feature's text icon).
    Text(String),
}

/// What a feature row controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureKind {
    /// The display's brightness, in the extended layout.
    Brightness,
    /// Contrast (VCP 0x12).
    Contrast,
    /// Volume (VCP 0x62).
    Volume,
    /// Another VCP code the user added.
    Custom,
    /// SDR content brightness.
    Sdr,
}

/// An input source button.
#[derive(Debug, Clone, PartialEq)]
pub struct InputOption {
    /// The code to send.
    pub code: Value,
    /// Its name.
    pub label: String,
    /// It is the current input (drawn at 50% and disabled).
    pub current: bool,
}

/// One row under a display's name in the extended layout.
#[derive(Debug, Clone, PartialEq)]
pub enum FeatureRow {
    /// A slider with an icon.
    Slider {
        /// What it controls.
        kind: FeatureKind,
        /// Its icon.
        icon: Icon,
        /// The slider.
        slider: SliderView,
    },
    /// Input source buttons (C34).
    Inputs {
        /// The display's key.
        monitor: String,
        /// Its icon.
        icon: Icon,
        /// Its accessible name.
        label: String,
        /// The buttons.
        options: Vec<InputOption>,
    },
}

impl FeatureRow {
    /// The row's slider, if it has one.
    pub fn slider(&self) -> Option<&SliderView> {
        match self {
            FeatureRow::Slider { slider, .. } => Some(slider),
            FeatureRow::Inputs { .. } => None,
        }
    }
}

/// The "Power off" / "Power on" button next to a display's name (C44).
#[derive(Debug, Clone, PartialEq)]
pub struct PowerButton {
    /// The display's key.
    pub monitor: String,
    /// "Power off" or "Power on".
    pub label: String,
}

/// A display's icon and name.
#[derive(Debug, Clone, PartialEq)]
pub struct NameRow {
    /// The display's icon glyph.
    pub icon: &'static str,
    /// Its name, or the user's name for it.
    pub name: String,
    /// The power button, when the user turned it on.
    pub power: Option<PowerButton>,
}

/// One part of the panel's list, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// "No compatible displays found…" or "Detecting displays…" (C52, C53).
    Message {
        /// The text, which may wrap.
        text: String,
        /// Centred (the "detecting" message).
        centered: bool,
    },
    /// A display with one slider under its name (C10).
    Simple {
        /// Its name row.
        name: NameRow,
        /// Its brightness slider.
        slider: SliderView,
    },
    /// A display with feature rows under its name (C11).
    Extended {
        /// Its name row.
        name: NameRow,
        /// Its rows: brightness, the DDC/CI features, SDR.
        rows: Vec<FeatureRow>,
    },
}

impl Block {
    /// The brightness slider, which the Windows 11 overlay shows alone (O17).
    pub fn brightness(&self) -> Option<&SliderView> {
        match self {
            Block::Simple { slider, .. } => Some(slider),
            Block::Extended { rows, .. } => rows.iter().find_map(|row| match row {
                FeatureRow::Slider {
                    kind: FeatureKind::Brightness,
                    slider,
                    ..
                } => Some(slider),
                _ => None,
            }),
            Block::Message { .. } => None,
        }
    }

    /// The first slider, which the Windows 10 overlay shows alone (O19).
    pub fn first_slider(&self) -> Option<&SliderView> {
        match self {
            Block::Simple { slider, .. } => Some(slider),
            Block::Extended { rows, .. } => rows.first().and_then(FeatureRow::slider),
            Block::Message { .. } => None,
        }
    }
}

/// The title and buttons (C2).
#[derive(Debug, Clone, PartialEq)]
pub struct Titlebar {
    /// "Adjust Brightness".
    pub title: String,
    /// The link button, shown with more than one display: whether levels are
    /// linked (C27).
    pub link: Option<bool>,
    /// Its name.
    pub link_label: String,
    /// The turn-off button's name, unless `sleepAction` is "none" (C49).
    pub turn_off: Option<String>,
    /// The settings button's name.
    pub settings: String,
}

/// The bar about a new version.
#[derive(Debug, Clone, PartialEq)]
pub enum UpdateBar {
    /// A version is available (C58).
    Available {
        /// "New version available (v1.2.3)".
        text: String,
        /// "Install".
        install: String,
        /// "Dismiss".
        dismiss: String,
    },
    /// It is downloading (C61).
    Downloading {
        /// Percent done.
        progress: f64,
    },
}

/// The values of one display's feature sliders (`DDCCISliders`' state).
#[derive(Debug, Clone, Default)]
struct FeatureState {
    values: Map<String, Value>,
    defaults_key: String,
    in_use_until: HashMap<String, Instant>,
}

/// Everything the panel knows.
#[derive(Debug, Clone)]
pub struct PanelModel {
    /// `monitors-updated`: by key, in the order received, with the user's
    /// levels written in.
    monitors: Map<String, Value>,
    /// `settings-updated`.
    settings: Value,
    linked: bool,
    update_interval: f64,
    update: Value,
    update_progress: f64,
    sliders_locked: bool,
    visible: bool,
    mode: DisplayMode,
    translations: Translations,
    registry: Value,
    colors: Value,
    fonts: Fonts,
    /// When brightness changes may first be sent (C21).
    init_at: Option<Instant>,
    /// When the batch timer was last set up again (C20).
    timer_reset: Option<Instant>,
    /// Displays whose level changed since the last send, in order.
    changed: Vec<String>,
    levels_changed: bool,
    background_event: bool,
    slider_in_use: HashMap<String, (f64, Instant)>,
    last_remaps: Option<Value>,
    features: HashMap<String, FeatureState>,
    /// The SDR sliders' levels: from the data, or the user's (C42).
    sdr: HashMap<String, f64>,
    /// Until when each SDR slider ignores new data, after the user moved it.
    sdr_in_use_until: HashMap<String, Instant>,
}

impl Default for PanelModel {
    fn default() -> Self {
        Self::new()
    }
}

/// A number as JSON, whole numbers without a fraction (`50`, not `50.0`).
pub fn num(value: f64) -> Value {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

/// `Slider.cap`: within 0 to 100. A missing level shows as 50 (C16).
fn cap(level: f64) -> f64 {
    if level.is_nan() {
        50.0
    } else {
        level.clamp(0.0, 100.0)
    }
}

impl PanelModel {
    /// An empty panel: no displays or settings yet, English labels, and the
    /// sliders locked, as the window starts (W2).
    pub fn new() -> Self {
        Self {
            monitors: Map::new(),
            settings: json!({}),
            linked: false,
            update_interval: 500.0,
            update: Value::Bool(false),
            update_progress: 0.0,
            sliders_locked: true,
            visible: false,
            mode: DisplayMode::Normal,
            translations: Translations::default(),
            registry: Value::Null,
            colors: Value::Null,
            fonts: Fonts {
                fluent_icons: true,
                variable: true,
            },
            init_at: None,
            timer_reset: None,
            changed: Vec::new(),
            levels_changed: false,
            background_event: false,
            slider_in_use: HashMap::new(),
            last_remaps: None,
            features: HashMap::new(),
            sdr: HashMap::new(),
            sdr_in_use_until: HashMap::new(),
        }
    }

    /// What the React panel asks for when it loads (M1 to M5). The repeated
    /// `request-localization` (L2) is not repeated.
    pub fn startup_messages(&self) -> Vec<Message> {
        [
            "request-settings",
            "request-colors",
            "get-sliders-locked",
            "request-monitors",
            "request-localization",
        ]
        .into_iter()
        .map(|channel| Message::now(channel, Value::Null))
        .collect()
    }

    /// A host-to-page event (`ipc.on` in `panel-preload.js`, M24 to M34).
    /// Dropped and unknown channels are ignored.
    pub fn host_event(&mut self, channel: &str, data: &Value, now: Instant) {
        match channel {
            "monitors-updated" => self.on_monitors(data, now),
            "settings-updated" => self.on_settings(data, now),
            "localization-updated" => self.translations.set(data),
            "theme-settings" => self.registry = data.clone(),
            "update-colors" => self.colors = data.clone(),
            "latest-version" => self.update = data.clone(),
            // C62: the React panel listened only outside the Store build,
            // where the host never downloads, so listening always is the same
            "updateProgress" => self.update_progress = to_number(data),
            "sliders-locked" => self.sliders_locked = truthy(Some(data)),
            "display-mode" => {
                self.mode = if data.as_str() == Some("overlay") {
                    DisplayMode::Overlay
                } else {
                    DisplayMode::Normal
                }
            }
            "tray-clicked" => self.visible = true,
            "panelBlur" => self.visible = false,
            _ => {}
        }
    }

    /// M24.
    fn on_monitors(&mut self, data: &Value, now: Instant) {
        let mut monitors = match data {
            Value::Object(map) => map.clone(),
            _ => Map::new(),
        };
        // C24: new data can be behind the slider the user is moving, so keep
        // their level for those displays
        for (key, monitor) in monitors.iter_mut() {
            if let Some(level) = self.in_use_level(key, now)
                && let Value::Object(m) = monitor
            {
                m.insert("brightness".into(), num(level));
            }
        }
        self.monitors = monitors;
        if self.init_at.is_none() {
            self.init_at = Some(now + INIT_DELAY);
        }
        self.timer_reset = Some(now);
        self.sync_features(now);
    }

    /// M25.
    fn on_settings(&mut self, data: &Value, now: Instant) {
        self.settings = if data.is_object() {
            data.clone()
        } else {
            json!({})
        };
        self.linked = truthy(data.get("linkedLevelsActive"));
        let interval = number(data.get("updateInterval"));
        self.update_interval = if interval.is_nan() || interval == 0.0 {
            500.0
        } else {
            interval
        };
        let remaps = match data.get("remaps") {
            Some(v) if truthy(Some(v)) => v.clone(),
            _ => json!({}),
        };
        self.update_min_max(remaps);
        self.timer_reset = Some(now);
        self.sync_features(now);
    }

    /// C25: re-send a display's level when its min/max remap changed, so the
    /// new limits apply. Other settings changes send nothing.
    fn update_min_max(&mut self, remaps: Value) {
        let previous = self.last_remaps.replace(remaps.clone());
        let Some(previous) = previous else { return };
        let remap = |remaps: &Value, m: &Value| -> Option<Value> {
            let by = |field: &str| {
                str_field(m, field)
                    .and_then(|k| remaps.get(k))
                    .filter(|v| !v.is_null())
            };
            by("id").or_else(|| by("name")).cloned()
        };
        let mut changed = false;
        for (key, m) in &self.monitors {
            if remap(&previous, m) != remap(&remaps, m) {
                if !self.changed.contains(key) {
                    self.changed.push(key.clone());
                }
                changed = true;
            }
        }
        if changed {
            self.levels_changed = true;
            self.background_event = true;
        }
    }

    fn in_use_level(&self, key: &str, now: Instant) -> Option<f64> {
        self.slider_in_use
            .get(key)
            .filter(|(_, until)| *until > now)
            .map(|(level, _)| *level)
    }

    /// C37: recomputes each display's feature values from its data when that
    /// changed, except the ones the user moved in the last second
    /// (`DDCCISliders`' effect). C42: the SDR level is taken once.
    fn sync_features(&mut self, now: Instant) {
        let entries: Vec<(String, Value)> = self
            .monitors
            .iter()
            .filter(|(_, m)| m.is_object())
            .map(|(k, m)| (k.clone(), m.clone()))
            .collect();
        for (key, monitor) in entries {
            let defaults = self.feature_defaults(&monitor);
            let defaults_key = Value::Object(defaults.clone()).to_string();
            let state = self
                .features
                .entry(key.clone())
                .or_insert_with(|| FeatureState {
                    values: defaults.clone(),
                    defaults_key: defaults_key.clone(),
                    in_use_until: HashMap::new(),
                });
            if state.defaults_key != defaults_key {
                state.defaults_key = defaults_key;
                for (vcp, value) in defaults {
                    if state
                        .in_use_until
                        .get(&vcp)
                        .is_some_and(|until| *until > now)
                    {
                        continue;
                    }
                    state.values.insert(vcp, value);
                }
            }
            // Fix (checklist C42): the SDR slider kept the first value it
            // saw. It now follows new data, as the feature sliders do,
            // except for a second after the user moved it.
            let in_use = self
                .sdr_in_use_until
                .get(&key)
                .is_some_and(|until| *until > now);
            let level = monitor.get("sdrLevel").filter(|v| v.is_number());
            match level {
                Some(level) if !in_use => {
                    self.sdr.insert(key, cap(to_number(level)));
                }
                _ => {
                    self.sdr
                        .entry(key)
                        .or_insert_with(|| cap(number(monitor.get("sdrLevel"))));
                }
            }
        }
    }

    /// `defaultValues` in `DDCCISliders.jsx`: each feature's raw value as a
    /// percent (C32, C33, C36), and the input source as `[current, [choices]]`.
    fn feature_defaults(&self, monitor: &Value) -> Map<String, Value> {
        let settings = self.feature_settings(monitor);
        let setting = |vcp: &str| {
            settings
                .and_then(|s| s.get(vcp))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let raw = |feature: &Value| {
            feature
                .get(0)
                .filter(|v| !v.is_null())
                .map_or(0.0, to_number)
        };
        let mut out = Map::new();
        let features = monitor.get("features").and_then(Value::as_object);
        for (vcp, feature) in features.into_iter().flatten() {
            let value = if vcp == "0x60" {
                if feature.is_null() {
                    json!(0)
                } else {
                    feature.clone()
                }
            } else {
                json!(unscale_feature(raw(feature), feature, &setting(vcp)))
            };
            out.insert(vcp.clone(), value);
        }
        let volume = features
            .and_then(|f| f.get("0x62"))
            .cloned()
            .unwrap_or(Value::Null);
        out.insert(
            "0x62".into(),
            json!(unscale_volume(raw(&volume), &volume, &setting("0x62"))),
        );
        out
    }

    /// `hwid[1]`, which the feature settings are keyed by.
    fn model_id(monitor: &Value) -> Option<&str> {
        monitor
            .get("hwid")
            .and_then(|h| h.get(1))
            .and_then(Value::as_str)
    }

    /// `settings.monitorFeatures[hwid[1]]`: which features the user turned on.
    fn monitor_features(&self, monitor: &Value) -> Option<&Value> {
        Self::model_id(monitor).and_then(|id| path(&self.settings, &["monitorFeatures", id]))
    }

    /// `settings.monitorFeaturesSettings[hwid[1]]`.
    fn feature_settings(&self, monitor: &Value) -> Option<&Value> {
        Self::model_id(monitor)
            .and_then(|id| path(&self.settings, &["monitorFeaturesSettings", id]))
    }

    fn per_display(&self, setting: &str, key: &str) -> Option<&Value> {
        path(&self.settings, &[setting, key])
    }

    /// `usesGammaSlider`: the main slider drives the display's gamma ramp.
    pub fn uses_gamma_slider(&self, monitor: &Value) -> bool {
        let key = str_field(monitor, "key").unwrap_or_default();
        if !truthy(self.per_display("gammaAsMainSliderDisplays", key)) {
            return false;
        }
        if str_field(monitor, "hdr") == Some("active") {
            return false;
        }
        monitor
            .get("gammaBrightness")
            .is_some_and(|g| to_number(g) >= 0.0)
    }

    /// `isAdjustableDisplay`.
    pub fn is_adjustable(&self, monitor: &Value) -> bool {
        str_field(monitor, "type") != Some("none") || self.uses_gamma_slider(monitor)
    }

    /// C5: the displays that get a slider.
    fn has_slider(&self, monitor: &Value) -> bool {
        match str_field(monitor, "type") {
            Some("wmi" | "studio-display" | "software") => true,
            Some("ddcci") if truthy(monitor.get("brightnessType")) => true,
            _ => str_field(monitor, "hdr") == Some("active") || self.uses_gamma_slider(monitor),
        }
    }

    /// C7.
    fn hidden(&self, key: &str) -> bool {
        self.per_display("hideDisplays", key) == Some(&Value::Bool(true))
    }

    /// C4: displays that can be adjusted (or have HDR on) and aren't hidden.
    pub fn num_monitors(&self) -> usize {
        self.monitors
            .iter()
            .filter(|(key, m)| {
                m.is_object()
                    && (self.is_adjustable(m) || str_field(m, "hdr") == Some("active"))
                    && !self.hidden(key)
            })
            .count()
    }

    /// C8: the user's name for the display, else its own.
    fn monitor_name(&self, monitor: &Value) -> String {
        let id = str_field(monitor, "id").unwrap_or_default();
        match path(&self.settings, &["names", id]).and_then(Value::as_str) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => str_field(monitor, "name").unwrap_or_default().to_owned(),
        }
    }

    /// C6: by `order`, missing last, ties in the order received.
    fn sorted(&self) -> Vec<(&String, &Value)> {
        let order = |m: &Value| {
            let o = m.get("order").map_or(999.0, to_number);
            if o.is_nan() { 999.0 } else { o }
        };
        let mut sorted: Vec<_> = self
            .monitors
            .iter()
            .filter(|(_, m)| m.is_object())
            .collect();
        sorted.sort_by(|a, b| order(a.1).total_cmp(&order(b.1)));
        sorted
    }

    /// The last display, in the order received, that gets a slider: the one
    /// the linked slider shows (C29). Fix (checklist C29): a hidden display
    /// is left out, as it is from moving.
    fn linked_monitor(&self) -> Option<(&String, &Value)> {
        self.monitors
            .iter()
            .rev()
            .find(|(key, m)| m.is_object() && self.has_slider(m) && !self.hidden(key))
    }

    /// The translation of a key (L1).
    pub fn t(&self, key: &str) -> String {
        self.translations.t(key)
    }

    /// What to draw, in order (`getMonitors()`).
    pub fn blocks(&self) -> Vec<Block> {
        if self.monitors.is_empty() || self.num_monitors() == 0 {
            return vec![if self.sliders_locked {
                // C52
                Block::Message {
                    text: self.t("GENERIC_DETECTING_DISPLAYS"),
                    centered: true,
                }
            } else {
                self.no_displays()
            }];
        }
        if self.linked {
            return match self.linked_monitor() {
                Some((_, m)) => vec![Block::Simple {
                    name: NameRow {
                        icon: Self::type_icon(m),
                        name: self.t("GENERIC_ALL_DISPLAYS"),
                        power: None,
                    },
                    slider: SliderView {
                        id: SliderId::Linked,
                        level: cap(number(m.get("brightness"))),
                        label: self.t("GENERIC_ALL_DISPLAYS"),
                    },
                }],
                None => vec![self.no_displays()],
            };
        }

        let sorted = self.sorted();
        // C12: the extended layout is used when any display has a feature
        // slider turned on
        let shown = |key: &str, m: &Value| {
            let hdr = str_field(m, "hdr");
            (self.is_adjustable(m) || hdr == Some("active"))
                && !self.hidden(key)
                && self.has_slider(m)
        };
        // C40
        let shows_hdr = |key: &str, m: &Value| {
            (str_field(m, "hdr") == Some("active") || truthy(self.per_display("hdrDisplays", key)))
                && !truthy(self.per_display("sdrAsMainSliderDisplays", key))
        };
        let use_features = sorted.iter().any(|(_, m)| {
            let enabled = self.monitor_features(m).and_then(Value::as_object);
            let settings = self.feature_settings(m);
            enabled.into_iter().flatten().any(|(vcp, on)| {
                !matches!(vcp.as_str(), "0x10" | "0x13" | "0xD6")
                    && truthy(Some(on))
                    && !truthy(settings.and_then(|s| path(s, &[vcp, "linked"])))
            })
        })
            // Fix (checklist C13): a display with an SDR row moves every
            // display to the extended layout. React set this during the
            // loop, so only the displays after it in the order moved.
            || sorted.iter().any(|(key, m)| shown(key, m) && shows_hdr(key, m));

        let mut blocks = Vec::new();
        for (key, m) in sorted {
            let hdr = str_field(m, "hdr");
            if !shown(key, m) {
                continue;
            }
            let show_hdr = shows_hdr(key, m);
            let name = self.monitor_name(m);
            let power = self.power_button(key, m);
            // C43
            let hdr_only_sdr = matches!(hdr, Some("active" | "supported"))
                && str_field(m, "type") == Some("none")
                && !self.uses_gamma_slider(m);

            if !use_features {
                if hdr_only_sdr {
                    blocks.push(Block::Extended {
                        name: NameRow {
                            icon: glyph::MONITOR,
                            name: name.clone(),
                            power,
                        },
                        rows: vec![self.sdr_row(key, &name)],
                    });
                } else {
                    blocks.push(Block::Simple {
                        name: NameRow {
                            icon: Self::type_icon(m),
                            name: name.clone(),
                            power,
                        },
                        slider: SliderView {
                            id: SliderId::Brightness(key.clone()),
                            level: cap(number(m.get("brightness"))),
                            label: name,
                        },
                    });
                }
                continue;
            }

            let mut rows = Vec::new();
            if !hdr_only_sdr {
                rows.push(FeatureRow::Slider {
                    kind: FeatureKind::Brightness,
                    icon: Icon::Glyph(glyph::BRIGHTNESS.into()),
                    slider: SliderView {
                        id: SliderId::Brightness(key.clone()),
                        level: cap(number(m.get("brightness"))),
                        label: format!("{name}: {}", self.t("PANEL_LABEL_BRIGHTNESS")),
                    },
                });
            }
            rows.extend(self.feature_rows(key, m, &name));
            if show_hdr {
                rows.push(self.sdr_row(key, &name));
            }
            blocks.push(Block::Extended {
                name: NameRow {
                    icon: Self::type_icon(m),
                    name,
                    power,
                },
                rows,
            });
        }
        blocks
    }

    /// C53.
    fn no_displays(&self) -> Block {
        Block::Message {
            text: self.t("GENERIC_NO_COMPATIBLE_DISPLAYS"),
            centered: false,
        }
    }

    /// C9.
    fn type_icon(monitor: &Value) -> &'static str {
        if str_field(monitor, "type") == Some("wmi") {
            glyph::LAPTOP
        } else {
            glyph::MONITOR
        }
    }

    /// C44, C45.
    fn power_button(&self, key: &str, m: &Value) -> Option<PowerButton> {
        let enabled = self.monitor_features(m).and_then(|f| f.get("0xD6"));
        let reported = path(m, &["features", "0xD6"]);
        let custom = self.feature_settings(m).and_then(|s| s.get("0xD6"));
        if !truthy(enabled) || !(truthy(reported) || truthy(custom)) {
            return None;
        }
        // Fix (checklist C48): with custom settings but no reported 0xD6 the
        // React panel threw here and went blank; that reads as "on" here
        let off = reported
            .and_then(|f| f.get(0))
            .is_some_and(|v| to_number(v) >= 4.0);
        Some(PowerButton {
            monitor: key.to_owned(),
            label: self.t(if off {
                "PANEL_LABEL_TURN_ON"
            } else {
                "PANEL_LABEL_TURN_OFF"
            }),
        })
    }

    /// C40, C41.
    fn sdr_row(&self, key: &str, name: &str) -> FeatureRow {
        FeatureRow::Slider {
            kind: FeatureKind::Sdr,
            icon: Icon::Text("SDR".into()),
            slider: SliderView {
                id: SliderId::Sdr(key.to_owned()),
                level: self.sdr.get(key).copied().unwrap_or(50.0),
                label: format!("{name}: SDR"),
            },
        }
    }

    /// `DDCCISliders` (C30, C31): a row for each feature the display reports,
    /// the user turned on, and isn't linked to brightness.
    fn feature_rows(&self, key: &str, m: &Value, name: &str) -> Vec<FeatureRow> {
        let enabled = self.monitor_features(m);
        let settings = self.feature_settings(m);
        let state = self.features.get(key);
        let value = |vcp: &str| {
            state
                .and_then(|s| s.values.get(vcp))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let mut rows = Vec::new();
        let features = m.get("features").and_then(Value::as_object);
        for (vcp, feature) in features.into_iter().flatten() {
            if matches!(vcp.as_str(), "0x10" | "0x13" | "0xD6") {
                continue;
            }
            let setting = settings.and_then(|s| s.get(vcp));
            if !truthy(Some(feature))
                || !truthy(enabled.and_then(|e| e.get(vcp)))
                || truthy(setting.and_then(|s| s.get("linked")))
            {
                continue;
            }
            let slider = |kind, icon: Icon, label: String| FeatureRow::Slider {
                kind,
                icon,
                slider: SliderView {
                    id: SliderId::Feature(key.to_owned(), vcp.clone()),
                    level: cap(to_number(&value(vcp))),
                    label: format!("{name}: {label}"),
                },
            };
            rows.push(match vcp.as_str() {
                "0x12" => slider(
                    FeatureKind::Contrast,
                    Icon::Glyph(glyph::CONTRAST.into()),
                    self.t("PANEL_LABEL_CONTRAST"),
                ),
                "0x62" => slider(
                    FeatureKind::Volume,
                    Icon::Glyph(glyph::VOLUME.into()),
                    self.t("PANEL_LABEL_VOLUME"),
                ),
                "0x60" => {
                    let current = value(vcp);
                    // The React panel threw on a display that reports 0x60
                    // with no list; that shows no buttons here
                    let choices = current
                        .get(1)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let now = current.get(0).cloned().unwrap_or(Value::Null);
                    FeatureRow::Inputs {
                        monitor: key.to_owned(),
                        icon: Icon::Glyph(glyph::INPUTS.into()),
                        label: format!("{name}: {}", self.t("PANEL_LABEL_INPUTS")),
                        options: choices
                            .iter()
                            .map(|code| InputOption {
                                code: code.clone(),
                                label: input_name(code),
                                current: *code == now,
                            })
                            .collect(),
                    }
                }
                _ => slider(
                    FeatureKind::Custom,
                    Self::custom_icon(setting),
                    format!("VCP {vcp}"),
                ),
            });
        }
        rows
    }

    /// C36: the user's Windows glyph, text, or the default glyph.
    fn custom_icon(setting: Option<&Value>) -> Icon {
        let default = Icon::Glyph(glyph::CUSTOM.into());
        let Some(s) = setting else { return default };
        match str_field(s, "iconType") {
            Some("windows") => str_field(s, "icon")
                .and_then(|h| u32::from_str_radix(h.trim(), 16).ok())
                .and_then(char::from_u32)
                .map_or(default, |c| Icon::Glyph(c.to_string())),
            Some("text") => str_field(s, "iconText")
                .filter(|t| !t.is_empty())
                .map_or(default, |t| Icon::Text(t.to_owned())),
            _ => default,
        }
    }

    /// The title and buttons.
    pub fn titlebar(&self) -> Titlebar {
        Titlebar {
            title: self.t("PANEL_TITLE"),
            link: (self.num_monitors() > 1).then_some(self.linked),
            link_label: self.t("PANEL_BUTTON_LINK_LEVELS"),
            turn_off: (str_field(&self.settings, "sleepAction") != Some("none"))
                .then(|| self.t("PANEL_BUTTON_TURN_OFF_DISPLAYS")),
            settings: self.t("GENERIC_SETTINGS"),
        }
    }

    /// The update bar, while a version is offered or downloading (C58, C61).
    pub fn update_bar(&self) -> Option<UpdateBar> {
        if truthy(self.update.get("show")) {
            let version = match self.update.get("version") {
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
                None => String::new(),
            };
            Some(UpdateBar::Available {
                // Fix (checklist C58): the React panel lost the space
                text: format!("{} ({version})", self.t("PANEL_UPDATE_AVAILABLE")),
                install: self.t("GENERIC_INSTALL"),
                dismiss: self.t("GENERIC_DISMISS"),
            })
        } else if truthy(self.update.get("downloading")) {
            Some(UpdateBar::Downloading {
                progress: self.update_progress,
            })
        } else {
            None
        }
    }

    /// The level a slider shows now.
    pub fn slider_level(&self, id: &SliderId) -> Option<f64> {
        let monitor_level = |key: &str| {
            self.monitors
                .get(key)
                .map(|m| cap(number(m.get("brightness"))))
        };
        match id {
            SliderId::Brightness(key) => monitor_level(key),
            SliderId::Linked => self.linked_monitor().and_then(|(k, _)| monitor_level(k)),
            SliderId::Feature(key, vcp) => self
                .features
                .get(key)
                .and_then(|s| s.values.get(vcp))
                .map(|v| cap(to_number(v))),
            SliderId::Sdr(key) => self.sdr.get(key).copied(),
        }
    }

    /// The user moved a slider to `level` (kept within 0 to 100), by drag,
    /// wheel, keys, the number box or the accessibility tree. A level that is
    /// already shown sends nothing.
    ///
    /// Fix (checklist C55): while the sliders are locked nothing moves. The
    /// React lock stopped only mouse presses on the bar, so the wheel, keys,
    /// input buttons and power button still worked.
    pub fn set_slider(&mut self, id: &SliderId, level: f64, now: Instant) -> Vec<Message> {
        if self.sliders_locked {
            return Vec::new();
        }
        let level = cap(level);
        if self.slider_level(id) == Some(level) {
            return Vec::new();
        }
        match id {
            SliderId::Brightness(key) => self.brightness_changed(Some(key), level, now),
            SliderId::Linked => self.brightness_changed(None, level, now),
            SliderId::Feature(key, vcp) => self.feature_changed(key, vcp, level, now),
            SliderId::Sdr(key) => self.sdr_changed(key, level, now),
        }
    }

    /// Text typed into a slider's number box (K7). Text that isn't a number
    /// is ignored.
    pub fn type_level(&mut self, id: &SliderId, text: &str, now: Instant) -> Vec<Message> {
        // Fix (checklist K8): an empty box counted as 0 and sent the display
        // to 0%; it is ignored here
        let text = text.trim();
        if text.is_empty() {
            return Vec::new();
        }
        let level = to_number(&Value::String(text.to_owned()));
        if level.is_nan() {
            return Vec::new();
        }
        self.set_slider(id, level, now)
    }

    /// `handleChange` (C18, C29): the level is kept, sent with the next batch
    /// (C19), and `pause-updates` goes at once.
    fn brightness_changed(
        &mut self,
        key: Option<&String>,
        level: f64,
        now: Instant,
    ) -> Vec<Message> {
        let count = self.num_monitors();
        let until = now + SLIDER_IN_USE;
        if count > 0 {
            let keys: Vec<String> = match key {
                Some(key) if !self.linked => self
                    .monitors
                    .contains_key(key)
                    .then(|| key.clone())
                    .into_iter()
                    .collect(),
                // Fix (checklist C29): linked moved every display, hidden
                // ones too
                _ => self
                    .monitors
                    .keys()
                    .filter(|key| !self.hidden(key))
                    .cloned()
                    .collect(),
            };
            for key in keys {
                if let Some(Value::Object(m)) = self.monitors.get_mut(&key) {
                    m.insert("brightness".into(), num(level));
                }
                if !self.changed.contains(&key) {
                    self.changed.push(key.clone());
                }
                self.slider_in_use.insert(key, (level, until));
            }
            self.levels_changed = true;
            self.timer_reset = Some(now);
        }
        vec![Message::now("pause-updates", Value::Null)]
    }

    /// C32, C33, C36: sent at once, while the panel is visible (C38).
    fn feature_changed(&mut self, key: &str, vcp: &str, level: f64, now: Instant) -> Vec<Message> {
        let Some(m) = self.monitors.get(key).cloned() else {
            return Vec::new();
        };
        let state = self.features.entry(key.to_owned()).or_default();
        state.values.insert(vcp.to_owned(), json!(level));
        state
            .in_use_until
            .insert(vcp.to_owned(), now + SLIDER_IN_USE);
        if !self.visible {
            return Vec::new();
        }
        let feature = path(&m, &["features", vcp]).cloned().unwrap_or(Value::Null);
        let setting = self
            .feature_settings(&m)
            .and_then(|s| s.get(vcp))
            .cloned()
            .unwrap_or(Value::Null);
        let id = m.get("id").cloned().unwrap_or(Value::Null);
        if vcp == "0x62" {
            vec![Message::now(
                "set-volume",
                json!({ "monitor": id, "value": num(scale_volume(level, &feature, &setting)) }),
            )]
        } else {
            vec![Message::now(
                "set-vcp",
                json!({
                    "monitor": id,
                    "code": parse_int(vcp).map_or(Value::Null, |c| json!(c)),
                    "value": num(scale_feature(level, &feature, &setting)),
                    "raw": true,
                }),
            )]
        }
    }

    /// C41: sent at once, even while hidden.
    fn sdr_changed(&mut self, key: &str, level: f64, now: Instant) -> Vec<Message> {
        let Some(id) = self.monitors.get(key).and_then(|m| m.get("id")).cloned() else {
            return Vec::new();
        };
        self.sdr.insert(key.to_owned(), level);
        self.sdr_in_use_until
            .insert(key.to_owned(), now + SLIDER_IN_USE);
        vec![Message::now(
            "set-sdr-brightness",
            json!({ "monitor": id, "value": num(level.trunc()) }),
        )]
    }

    /// An input source button (C34), sent while visible (C38).
    pub fn select_input(&mut self, key: &str, code: &Value, now: Instant) -> Vec<Message> {
        // Fix (checklist C55)
        if self.sliders_locked {
            return Vec::new();
        }
        let Some(id) = self.monitors.get(key).and_then(|m| m.get("id")).cloned() else {
            return Vec::new();
        };
        let state = self.features.entry(key.to_owned()).or_default();
        let choices = state
            .values
            .get("0x60")
            .and_then(|v| v.get(1))
            .cloned()
            .unwrap_or_else(|| json!([]));
        state.values.insert("0x60".into(), json!([code, choices]));
        state
            .in_use_until
            .insert("0x60".into(), now + SLIDER_IN_USE);
        if !self.visible {
            return Vec::new();
        }
        vec![Message::now(
            "set-vcp",
            json!({ "monitor": id, "code": 0x60, "value": code, "raw": false }),
        )]
    }

    /// The power button (C46, C47): `sleep-display`, and the stored state
    /// flips so the label does.
    pub fn toggle_power(&mut self, key: &str) -> Vec<Message> {
        // Fix (checklist C55)
        if self.sliders_locked {
            return Vec::new();
        }
        let off_value = self
            .settings
            .get("ddcPowerOffValue")
            .cloned()
            .unwrap_or(Value::Null);
        let Some(Value::Object(m)) = self.monitors.get_mut(key) else {
            return Vec::new();
        };
        let hwid = match m.get("hwid") {
            Some(Value::Array(parts)) => parts
                .iter()
                .map(|p| p.as_str().map_or_else(|| p.to_string(), str::to_owned))
                .collect::<Vec<_>>()
                .join("#"),
            _ => return Vec::new(),
        };
        if let Some(Value::Array(power)) = m.get_mut("features").and_then(|f| f.get_mut("0xD6"))
            && let Some(current) = power.first_mut()
        {
            *current = if to_number(current) >= 4.0 {
                json!(1)
            } else {
                off_value
            };
        }
        vec![Message::now("sleep-display", json!(hwid))]
    }

    /// The link button (C28): `send-settings` with the new
    /// `linkedLevelsActive`.
    pub fn toggle_link(&mut self) -> Vec<Message> {
        self.linked = !self.linked;
        vec![Message::now(
            "send-settings",
            json!({ "newSettings": { "linkedLevelsActive": self.linked }, "sendUpdate": true }),
        )]
    }

    /// The turn-off button (C50): hide, then `sleep-displays`.
    pub fn turn_off_displays(&mut self) -> Vec<Message> {
        self.visible = false;
        vec![
            Message::now("blur-panel", Value::Null),
            Message::later("sleep-displays", Value::Null, AFTER_BLUR),
        ]
    }

    /// The settings button (C51): hide, then `open-settings`.
    pub fn open_settings(&mut self) -> Vec<Message> {
        self.visible = false;
        vec![
            Message::now("blur-panel", Value::Null),
            Message::later("open-settings", Value::Null, AFTER_BLUR),
        ]
    }

    /// "Install" in the update bar (C59).
    pub fn install_update(&self) -> Vec<Message> {
        if !self.update.is_object() {
            return Vec::new();
        }
        let version = self.update.get("version").cloned().unwrap_or(Value::Null);
        vec![
            Message::now("get-update", self.update.clone()),
            Message::now("clear-update", version),
        ]
    }

    /// The dismiss button in the update bar (C60).
    pub fn dismiss_update(&self) -> Vec<Message> {
        if !self.update.is_object() {
            return Vec::new();
        }
        let version = self.update.get("version").cloned().unwrap_or(Value::Null);
        vec![Message::now("ignore-update", version)]
    }

    /// Esc (S16, K13).
    pub fn escape(&self) -> Vec<Message> {
        vec![Message::now("blur-panel", Value::Null)]
    }

    /// When the batch timer next fires (C20): it is set up again on every
    /// change to the displays, the settings or a level, and on the start-up
    /// delay ending, so a steady drag keeps pushing the send back.
    fn due(&self) -> Option<Instant> {
        let interval = Duration::from_secs_f64(self.update_interval.clamp(1.0, 600_000.0) / 1000.0);
        let reset = match (self.timer_reset, self.init_at) {
            (Some(reset), Some(init)) => reset.max(init),
            (reset, init) => reset.or(init)?,
        };
        Some(reset + interval)
    }

    /// `syncBrightness` (C19 to C22, C25): `update-brightness` for each
    /// display whose level changed, once the timer is due.
    pub fn flush(&mut self, now: Instant) -> Vec<Message> {
        let ready = self.init_at.is_some_and(|at| now >= at);
        let due = self.due().is_some_and(|due| now >= due);
        if !(ready
            && due
            && self.levels_changed
            && (self.visible || self.background_event)
            && self.num_monitors() > 0)
        {
            return Vec::new();
        }
        self.background_event = false;
        self.levels_changed = false;
        self.timer_reset = Some(now);
        let changed = std::mem::take(&mut self.changed);
        // C22: the preload dropped sends while hidden, which the check above
        // keeps for the user's changes. Fix (checklist C25): a remap change's
        // re-send now goes while hidden too; it was lost, so the new limits
        // waited for the next change.
        self.monitors
            .iter()
            .filter(|(key, m)| changed.contains(key) && m.is_object() && self.is_adjustable(m))
            .map(|(_, m)| {
                Message::now(
                    "update-brightness",
                    json!({
                        "index": m.get("id").cloned().unwrap_or(Value::Null),
                        "level": m.get("brightness").cloned().unwrap_or(Value::Null),
                    }),
                )
            })
            .collect()
    }

    /// How long until [`Self::flush`] has something to send, if it will.
    pub fn next_flush(&self, now: Instant) -> Option<Duration> {
        if !(self.levels_changed
            && (self.visible || self.background_event)
            && self.num_monitors() > 0)
        {
            return None;
        }
        self.due().map(|due| due.saturating_duration_since(now))
    }

    /// The panel was shown or hidden (`setPanelVisibility`, S8, S21).
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// Whether the panel is visible (`window.showPanel`).
    pub fn visible(&self) -> bool {
        self.visible
    }

    /// The display mode.
    pub fn mode(&self) -> DisplayMode {
        self.mode
    }

    /// Sets the display mode.
    pub fn set_mode(&mut self, mode: DisplayMode) {
        self.mode = mode;
    }

    /// Which newer fonts are installed (T15).
    pub fn set_fonts(&mut self, fonts: Fonts) {
        self.fonts = fonts;
    }

    /// The look, from the theme, colour and settings events.
    pub fn theme(&self) -> Theme {
        Theme::from_inputs(&self.registry, &self.colors, &self.settings, self.fonts)
    }

    /// Levels are linked.
    pub fn linked(&self) -> bool {
        self.linked
    }

    /// Sliders are locked while the list of displays may change (C54).
    pub fn sliders_locked(&self) -> bool {
        self.sliders_locked
    }

    /// How far one wheel notch moves a slider (K1: `scrollFlyoutAmount`, 1
    /// when unset).
    pub fn scroll_amount(&self) -> f64 {
        match self.settings.get("scrollFlyoutAmount") {
            None | Some(Value::Null) => 1.0,
            Some(v) => {
                let n = to_number(v);
                if n.is_nan() { 1.0 } else { n }
            }
        }
    }

    /// The last settings received.
    pub fn settings(&self) -> &Value {
        &self.settings
    }

    /// The displays, as last received with the user's levels written in.
    pub fn monitors(&self) -> &Map<String, Value> {
        &self.monitors
    }
}
