//! DDC/CI Features (checklist SF1 to SF20), from the `features` page of
//! `SettingsWindow.jsx` and `MonitorFeatures.jsx`: a block per display with
//! its feature cards, "+ Add Feature" and its dialog, then Check Current
//! Values, the power state signal and the DDC/CI block list.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, ClickEvent, CursorStyle, FontWeight, KeyDownEvent,
    Role, SharedString, anchored, deferred, div, point, px, rgba,
};
use gpui_component::checkbox::Checkbox;
use serde_json::{Map, Value, json};

use crate::json::{parse_int, str_field, to_number, truthy};
use crate::model::Message;
use crate::settings::controls::{ChildRow, Choice, Row};
use crate::settings::model::{SettingsModel, change, value_text};
use crate::settings::window::{SettingsWindow, Ui};

use super::monitors::{
    BoxEvent, BoxSpec, TextBoxes, display_switches, monitor_key, no_notice, num, subtitle, text_box,
};

/// Codes with cards of their own, never shown as custom features
/// (`ignoreCodes`, SF13).
const BUILT_IN_CODES: [&str; 6] = ["0x10", "0x12", "0x13", "0x62", "0xD6", "0x60"];

/// The default settings of a feature (`MonitorFeaturesSettings`, SF10).
fn feature_defaults() -> Value {
    json!({
        "icon": "e897",
        "iconType": "windows",
        "iconText": "",
        "iconPath": "",
        "min": 0,
        "max": 100,
        "maxVisual": 100,
        "linked": false,
    })
}

/// The glyphs a custom feature's slider can show (`windowsIcons`, SF11).
pub const SLIDER_ICONS: [&str; 52] = [
    "e897", "e706", "e70c", "e71d", "e727", "e733", "e734", "e73a", "e772", "e767", "e760", "e761",
    "e781", "e783", "e793", "e794", "e7a1", "e7b3", "e7e8", "e7f4", "e7f7", "e82f", "e836", "ea61",
    "ea80", "eb67", "ebaa", "edb1", "edb5", "f08c", "f093", "f094", "f095", "f096", "f0ce", "f1db",
    "f1e8", "f4a5", "f736", "f78b", "f785", "f78d", "f0b2", "e8be", "e88e", "e839", "e7fc", "e78b",
    "e713", "eb9f", "ed39", "ed3a",
];

/// `src/vcp-codes.js`: MCCS v2.2a code names, in the file's order.
const VCP_NAMES: &[(u32, &str)] = &[
    (0x00, "CODE_PAGE"),
    (0x08, "RESTORE_FACTORY_COLOR_DEFAULTS"),
    (0x04, "RESTORE_FACTORY_DEFAULTS"),
    (0x06, "RESTORE_FACTORY_GEOMETRY_DEFAULTS"),
    (0x05, "RESTORE_FACTORY_LUMINANCE_CONTRAST_DEFAULTS"),
    (0x0A, "RESTORE_FACTORY_TV_DEFAULTS"),
    (0xB0, "SAVE_RESTORE_SETTINGS"),
    (0x9F, "SIX_AXIS_HUE_CONTROL_BLUE"),
    (0x9E, "SIX_AXIS_HUE_CONTROL_CYAN"),
    (0x9D, "SIX_AXIS_HUE_CONTROL_GREEN"),
    (0xA0, "SIX_AXIS_HUE_CONTROL_MAGENTA"),
    (0x9B, "SIX_AXIS_HUE_CONTROL_RED"),
    (0x9C, "SIX_AXIS_HUE_CONTROL_YELLOW"),
    (0x5D, "SIX_AXIS_SATURATION_CONTROL_BLUE"),
    (0x5C, "SIX_AXIS_SATURATION_CONTROL_CYAN"),
    (0x5B, "SIX_AXIS_SATURATION_CONTROL_GREEN"),
    (0x5E, "SIX_AXIS_SATURATION_CONTROL_MAGENTA"),
    (0x59, "SIX_AXIS_SATURATION_CONTROL_RED"),
    (0x5A, "SIX_AXIS_SATURATION_CONTROL_YELLOW"),
    (0x7C, "ADJUST_ZOOM"),
    (0x1F, "AUTO_COLOR_SETUP"),
    (0x1E, "AUTO_SETUP"),
    (0xA2, "AUTO_SETUP_ON_OFF"),
    (0x13, "BACKLIGHT_CONTROL"),
    (0x71, "BACKLIGHT_LEVEL_BLUE"),
    (0x6F, "BACKLIGHT_LEVEL_GREEN"),
    (0x6D, "BACKLIGHT_LEVEL_RED"),
    (0x6B, "BACKLIGHT_LEVEL_WHITE"),
    (0x75, "BLOCK_LUT_OPERATION"),
    (0x0E, "CLOCK"),
    (0x3E, "CLOCK_PHASE"),
    (0x8A, "COLOR_SATURATION"),
    (0x0B, "COLOR_TEMPERATURE_INCREMENT"),
    (0x0C, "COLOR_TEMPERATURE_REQUEST"),
    (0x12, "CONTRAST"),
    (0xDC, "DISPLAY_APPLICATION"),
    (0x11, "FLESH_TONE_ENHANCEMENT"),
    (0x1C, "FOCUS"),
    (0x72, "GAMMA"),
    (0x2E, "GRAY_SCALE_EXPANSION"),
    (0x56, "HORIZONTAL_MOIRE"),
    (0x90, "HUE"),
    (0x10, "LUMINANCE"),
    (0x73, "LUT_SIZE"),
    (0xAA, "SCREEN_ORIENTATION"),
    (0x14, "SELECT_COLOR_PRESET"),
    (0x87, "SHARPNESS"),
    (0x74, "SINGLE_POINT_LUT_OPERATION"),
    (0xD4, "STEREO_VIDEO_MODE"),
    (0x92, "TV_BLACK_LEVEL_LUMINANCE"),
    (0x8E, "TV_CONTRAST"),
    (0x8C, "TV_SHARPNESS"),
    (0x17, "USER_COLOR_VISION_COMPENSATION"),
    (0x88, "VELOCITY_SCAN_MODULATION"),
    (0x58, "VERTICAL_MOIRE"),
    (0x70, "VIDEO_BLACK_LEVEL_BLUE"),
    (0x6E, "VIDEO_BLACK_LEVEL_GREEN"),
    (0x6C, "VIDEO_BLACK_LEVEL_RED"),
    (0x1A, "VIDEO_GAIN_BLUE"),
    (0x18, "VIDEO_GAIN_GREEN"),
    (0x16, "VIDEO_GAIN_RED"),
    (0x9A, "WINDOW_BACKGROUND"),
    (0xA4, "WINDOW_CONTROL_ON_OFF"),
    (0xA5, "WINDOW_SELECT"),
    (0xA6, "WINDOW_SIZE"),
    (0xA7, "WINDOW_TRANSPARENCY"),
    (0xC8, "DISPLAY_CONTROLLER_ID"),
    (0xC9, "DISPLAY_FIRMWARE_LEVEL"),
    (0xC6, "DISPLAY_USAGE_TIME"),
    (0xAC, "HORIZONTAL_FREQUENCY"),
    (0xDB, "IMAGE_MODE"),
    (0xCA, "OSD_BUTTON_LEVEL_CONTROL"),
    (0xCC, "OSD_LANGUAGE"),
    (0xD6, "POWER_MODE"),
    (0xB5, "SOURCE_COLOR_CODING"),
    (0xB4, "SOURCE_TIMING_MODE"),
    (0xDF, "VERSION"),
    (0xAE, "VERTICAL_FREQUENCY"),
    (0x4A, "BOTTOM_CORNER_FLARE"),
    (0x4C, "BOTTOM_CORNER_HOOK"),
    (0x86, "DISPLAY_SCALING"),
    (0x29, "HORIZONTAL_CONVERGENCE_M_G"),
    (0x28, "HORIZONTAL_CONVERGENCE_R_B"),
    (0x42, "HORIZONTAL_KEYSTONE"),
    (0x2A, "HORIZONTAL_LINEARITY"),
    (0x2C, "HORIZONTAL_LINEARITY_BALANCE"),
    (0x82, "HORIZONTAL_MIRROR"),
    (0x40, "HORIZONTAL_PARALLELOGRAM"),
    (0x24, "HORIZONTAL_PINCUSHION"),
    (0x26, "HORIZONTAL_PINCUSHION_BALANCE"),
    (0x20, "HORIZONTAL_POSITION"),
    (0x22, "HORIZONTAL_SIZE"),
    (0x44, "ROTATION"),
    (0xDA, "SCAN_MODE"),
    (0x46, "TOP_CORNER_FLARE"),
    (0x48, "TOP_CORNER_HOOK"),
    (0x39, "VERTICAL_CONVERGENCE_M_G"),
    (0x38, "VERTICAL_CONVERGENCE_R_B"),
    (0x43, "VERTICAL_KEYSTONE"),
    (0x3A, "VERTICAL_LINEARITY"),
    (0x3C, "VERTICAL_LINEARITY_BALANCE"),
    (0x84, "VERTICAL_MIRROR"),
    (0x41, "VERTICAL_PARALLELOGRAM"),
    (0x34, "VERTICAL_PINCUSHION"),
    (0x36, "VERTICAL_PINCUSHION_BALANCE"),
    (0x30, "VERTICAL_POSITION"),
    (0x32, "VERTICAL_SIZE"),
    (0x97, "WINDOW_POSITION_BR_X"),
    (0x98, "WINDOW_POSITION_BR_Y"),
    (0x95, "WINDOW_POSITION_TL_X"),
    (0x96, "WINDOW_POSITION_TL_Y"),
    (0x52, "ACTIVE_CONTROL"),
    (0x66, "AMBIENT_LIGHT_SENSOR"),
    (0xC6, "APPLICATION_ENABLE_KEY"),
    (0xD2, "ASSET_TAG"),
    (0xCF, "AUXILIARY_DISPLAY_DATA"),
    (0xCE, "AUXILIARY_DISPLAY_SIZE"),
    (0xD7, "AUXILIARY_POWER_OUTPUT"),
    (0x01, "DEGAUSS"),
    (0xC2, "DISPLAY_DESCRIPTOR_LENGTH"),
    (0x87, "DISPLAY_IDENTIFICATION_DATA_OPERATION"),
    (0xB6, "DISPLAY_TECHNOLOGY_TYPE"),
    (0xC4, "ENABLE_DISPLAY_OF_DISPLAY_DESCRIPTOR"),
    (0xB2, "FLAT_PANEL_SUB_PIXEL_LAYOUT"),
    (0x60, "INPUT_SOURCE"),
    (0x02, "NEW_CONTROL_VALUE"),
    (0xD0, "OUTPUT_SELECT"),
    (0x54, "PERFORMANCE_PRESERVATION"),
    (0x76, "REMOTE_PROCEDURE_CALL"),
    (0xDE, "SCRATCH_PAD"),
    (0x03, "SOFT_CONTROLS"),
    (0xCD, "STATUS_INDICATORS"),
    (0xC3, "TRANSMIT_DISPLAY_DESCRIPTOR"),
    (0x8B, "TV_CHANNEL_UP_DOWN"),
    (0x93, "AUDIO_BALANCE_L_R"),
    (0x91, "AUDIO_BASS"),
    (0x65, "AUDIO_JACK_CONNECTION_STATUS"),
    (0x64, "AUDIO_MICROPHONE_VOLUME"),
    (0x8D, "AUDIO_MUTE"),
    (0x94, "AUDIO_PROCESSOR_MODE"),
    (0x63, "AUDIO_SPEAKER_SELECT"),
    (0x62, "AUDIO_SPEAKER_VOLUME"),
    (0x8F, "AUDIO_TREBLE"),
    (0xBC, "BODY_CRC_ERROR_COUNT"),
    (0xBD, "CLIENT_ID"),
    (0xBB, "HEADER_ERROR_COUNT"),
    (0xBE, "LINK_CONTROL"),
    (0xB7, "MONITOR_STATUS"),
    (0xB9, "MONITOR_X_ORIGIN"),
    (0xBA, "MONITOR_Y_ORIGIN"),
    (0xB8, "PACKET_COUNT"),
];

/// `findVCPCodeName` (SF14): the first name whose code equals `code` as
/// JavaScript's `==` compares a number with a string ("0x1A" is 26).
pub fn vcp_name(code: &str) -> Option<&'static str> {
    let value = to_number(&Value::String(code.to_owned()));
    VCP_NAMES
        .iter()
        .find(|(c, _)| f64::from(*c) == value)
        .map(|(_, name)| *name)
}

/// `vcpStr(code)`: `0x` and `parseInt(code)` in upper-case hex. Text that
/// isn't a number gives `0xNAN`, as in JavaScript.
pub fn vcp_str(text: &str) -> String {
    match parse_int(text) {
        Some(n) if n < 0 => format!("0x-{:X}", n.unsigned_abs()),
        Some(n) => format!("0x{n:X}"),
        None => "0xNAN".to_owned(),
    }
}

/// A glyph from a hex code such as `"e897"`.
fn glyph(hex: &str) -> Option<String> {
    u32::from_str_radix(hex, 16)
        .ok()
        .and_then(char::from_u32)
        .map(String::from)
}

/// The Add Feature dialog while it is open (SF15, SF16).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AddFeature {
    /// The display's model id (`hwid[1]`).
    pub monitor: String,
    pub text: String,
    /// "This feature is already active." shows.
    pub error: bool,
}

const ADD_FEATURE: &str = "features.addFeature";

impl SettingsModel {
    /// `rawSettings.monitorFeatures[hwid]`: which codes are on for a model.
    pub fn monitor_features(&self, hwid: &str) -> Option<&Map<String, Value>> {
        self.per_display("monitorFeatures", hwid)
            .and_then(Value::as_object)
    }

    /// `toggleFeature` (SF3): code `raw` flipped for the model `hwid`, and
    /// the whole `monitorFeatures` sent. Brightness codes and codes that
    /// aren't numbers are refused.
    ///
    /// React's check for "not a number" compared with `"0xNaN"` while the
    /// code reads `"0xNAN"`, so it let `"0xNAN": true` through. SF17 says
    /// nothing happens, and so it is here.
    pub fn toggle_feature(&mut self, hwid: &str, raw: &str, now: Instant) -> Vec<Message> {
        let feature = vcp_str(raw);
        if feature == "0x10" || feature == "0x13" {
            return Vec::new();
        }
        if parse_int(raw).is_none() {
            return Vec::new();
        }
        let mut features = match self.setting("monitorFeatures") {
            Some(Value::Object(map)) => map.clone(),
            _ => Map::new(),
        };
        let entry = features.entry(hwid.to_owned()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        let on = !truthy(entry.get(&feature));
        entry[&feature] = Value::Bool(on);
        let features = Value::Object(features);
        self.apply_local("monitorFeatures", features.clone());
        self.send_settings(change("monitorFeatures", features), now)
    }

    /// `deleteFeature` (SF13): the code taken out of `monitorFeatures` and
    /// `monitorFeaturesSettings`, both sent whole.
    pub fn delete_feature(&mut self, hwid: &str, vcp: &str, now: Instant) -> Vec<Message> {
        let mut changes = Map::new();
        for key in ["monitorFeatures", "monitorFeaturesSettings"] {
            let mut all = self.setting(key).cloned().unwrap_or(Value::Null);
            if let Some(Value::Object(codes)) = all.get_mut(hwid) {
                codes.shift_remove(vcp);
            }
            if !all.is_null() {
                self.apply_local(key, all.clone());
            }
            changes.insert(key.to_owned(), all);
        }
        self.send_settings(changes, now)
    }

    /// A feature's settings with the defaults under them (SF10).
    pub fn feature_settings(&self, hwid: &str, vcp: &str) -> Value {
        let mut merged = feature_defaults();
        if let Some(Value::Object(saved)) = self
            .per_display("monitorFeaturesSettings", hwid)
            .and_then(|s| s.get(vcp))
        {
            for (k, v) in saved {
                merged[k] = v.clone();
            }
        }
        merged
    }

    /// The saved settings of a feature, without defaults.
    fn saved_feature_settings(&self, hwid: &str, vcp: &str) -> Option<&Value> {
        self.per_display("monitorFeaturesSettings", hwid)
            .and_then(|s| s.get(vcp))
    }

    /// `onChangeHandler` (SF10): one of a feature's settings written into
    /// `monitorFeaturesSettings[hwid][vcp]` (`None` removes it), and the
    /// whole `monitorFeaturesSettings` sent.
    pub fn set_feature_setting(
        &mut self,
        hwid: &str,
        vcp: &str,
        name: &str,
        value: Option<Value>,
        now: Instant,
    ) -> Vec<Message> {
        let mut all = match self.setting("monitorFeaturesSettings") {
            Some(Value::Object(map)) => map.clone(),
            _ => Map::new(),
        };
        let display = all.entry(hwid.to_owned()).or_insert_with(|| json!({}));
        if !display.is_object() {
            *display = json!({});
        }
        let feature = &mut display[vcp];
        if !feature.is_object() {
            *feature = json!({});
        }
        match value {
            Some(v) => feature[name] = v,
            None => {
                if let Value::Object(map) = feature {
                    map.shift_remove(name);
                }
            }
        }
        let all = Value::Object(all);
        self.apply_local("monitorFeaturesSettings", all.clone());
        self.send_settings(change("monitorFeaturesSettings", all), now)
    }

    /// The brightness code override for a model (`userDDCBrightnessVCPs`,
    /// SF5), or empty.
    pub fn brightness_vcp(&self, hwid: &str) -> String {
        match self.per_display("userDDCBrightnessVCPs", hwid) {
            Some(v) if truthy(Some(v)) => value_text(Some(v)),
            _ => String::new(),
        }
    }

    /// `commitVCPChange` (SF6): empty removes the override; one or two hex
    /// digits (with or without `0x`) from 0x01 to 0xFF are saved as
    /// `"0x6B"`. Invalid or unchanged input saves nothing (and the box goes
    /// back to the saved code).
    pub fn commit_brightness_vcp(&mut self, hwid: &str, text: &str, now: Instant) -> Vec<Message> {
        let value = text.trim();
        let mut codes = match self.setting("userDDCBrightnessVCPs") {
            Some(Value::Object(map)) => map.clone(),
            _ => Map::new(),
        };
        if value.is_empty() {
            if codes.shift_remove(hwid).is_none() {
                return Vec::new();
            }
        } else {
            let digits = value
                .strip_prefix("0x")
                .or_else(|| value.strip_prefix("0X"))
                .unwrap_or(value);
            let valid =
                (1..=2).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_hexdigit());
            let parsed = if valid {
                u32::from_str_radix(digits, 16).ok()
            } else {
                None
            };
            let Some(parsed) = parsed.filter(|p| (1..=0xFF).contains(p)) else {
                return Vec::new();
            };
            if parse_hex_like_js(&self.brightness_vcp(hwid)) == Some(parsed) {
                return Vec::new();
            }
            codes.insert(hwid.to_owned(), json!(format!("0x{parsed:02X}")));
        }
        let codes = Value::Object(codes);
        self.apply_local("userDDCBrightnessVCPs", codes.clone());
        self.send_settings(change("userDDCBrightnessVCPs", codes), now)
    }

    /// `commitMaxRawValue` (SF8): empty removes `maxRawValue`; a whole
    /// number from 1 to 65535 is saved as a number; anything else saves
    /// nothing (and the box goes back).
    pub fn commit_volume_maximum(&mut self, hwid: &str, text: &str, now: Instant) -> Vec<Message> {
        let input = text.trim();
        let parsed = if !input.is_empty() && input.chars().all(|c| c.is_ascii_digit()) {
            input.parse::<f64>().ok()
        } else {
            None
        };
        if !input.is_empty() && !parsed.is_some_and(|p| (1.0..=65535.0).contains(&p)) {
            return Vec::new();
        }
        let saved = self
            .feature_settings(hwid, "0x62")
            .get("maxRawValue")
            .cloned();
        let value = parsed.map(num);
        // `value === settingsObj.maxRawValue`
        if value == saved {
            return Vec::new();
        }
        self.set_feature_setting(hwid, "0x62", "maxRawValue", value, now)
    }

    /// The Add Feature dialog, when open.
    pub fn add_feature_dialog(&mut self) -> Option<AddFeature> {
        let state = self.scratch().get(ADD_FEATURE)?;
        Some(AddFeature {
            monitor: str_field(state, "monitor").unwrap_or_default().to_owned(),
            text: str_field(state, "text").unwrap_or_default().to_owned(),
            error: truthy(state.get("error")),
        })
    }

    fn set_add_feature(&mut self, dialog: Option<AddFeature>) {
        match dialog {
            Some(d) => {
                self.scratch().insert(
                    ADD_FEATURE.to_owned(),
                    json!({ "monitor": d.monitor, "text": d.text, "error": d.error }),
                );
            }
            None => {
                self.scratch().shift_remove(ADD_FEATURE);
            }
        }
    }

    /// "+ Add Feature" (SF15): the dialog opens for the model `hwid`,
    /// empty.
    pub fn open_add_feature(&mut self, hwid: &str) -> Vec<Message> {
        self.set_add_feature(Some(AddFeature {
            monitor: hwid.to_owned(),
            ..AddFeature::default()
        }));
        Vec::new()
    }

    /// Typing in the dialog's box.
    pub fn set_add_feature_text(&mut self, text: &str) -> Vec<Message> {
        if let Some(mut dialog) = self.add_feature_dialog() {
            dialog.text = text.to_owned();
            self.set_add_feature(Some(dialog));
        }
        Vec::new()
    }

    /// Cancel, or Esc in the box (SF15).
    pub fn cancel_add_feature(&mut self) -> Vec<Message> {
        self.set_add_feature(None);
        Vec::new()
    }

    /// Enter in the box: OK, when there is text (SF15).
    pub fn add_feature_enter(&mut self, now: Instant) -> Vec<Message> {
        match self.add_feature_dialog() {
            Some(d) if !d.text.is_empty() => self.confirm_add_feature(now),
            _ => Vec::new(),
        }
    }

    /// OK (SF16, SF17): a code already on shows the error and keeps the
    /// dialog open; otherwise it closes and the code is turned on.
    ///
    /// Fix (checklist SF17): the text was read with `parseInt`, so "12" was
    /// decimal (0x0C) and "D6" did nothing. It is now hex with or without
    /// "0x", as the brightness code box reads it (SF6). Text that isn't one
    /// byte of hex closes the dialog with nothing changed, as before.
    pub fn confirm_add_feature(&mut self, now: Instant) -> Vec<Message> {
        let Some(mut dialog) = self.add_feature_dialog() else {
            return Vec::new();
        };
        let Some(code) = parse_vcp_code(&dialog.text) else {
            self.set_add_feature(None);
            return Vec::new();
        };
        let vcp = format!("0x{code:X}");
        let active = self
            .monitor_features(&dialog.monitor)
            .is_some_and(|f| truthy(f.get(&vcp)));
        if active {
            dialog.error = true;
            self.set_add_feature(Some(dialog));
            return Vec::new();
        }
        self.set_add_feature(None);
        self.toggle_feature(&dialog.monitor, &vcp, now)
    }

    /// The displays the DDC/CI block list shows (SF20): not WMI, not Studio
    /// Displays, and with a model id.
    pub fn ddc_blockable_monitors(&self) -> Vec<Value> {
        self.monitor_list()
            .into_iter()
            .filter(|m| {
                let kind = str_field(m, "type");
                kind != Some("wmi")
                    && kind != Some("studio-display")
                    && truthy(m.get("hwid").and_then(|h| h.get(1)))
            })
            .cloned()
            .collect()
    }

    /// The custom feature codes of a model (SF13): every code in
    /// `monitorFeatures[hwid]` but the built-in ones, on or off.
    pub fn custom_features(&self, hwid: &str) -> Vec<String> {
        self.monitor_features(hwid)
            .map(|f| {
                f.keys()
                    .filter(|k| !BUILT_IN_CODES.contains(&k.as_str()))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A custom feature's card title and glyph (SF13): its slider text or
    /// "Custom Feature", and its icon or `E9E9`.
    pub fn custom_feature_label(&self, hwid: &str, vcp: &str) -> (String, String) {
        let saved = self.saved_feature_settings(hwid, vcp);
        let field = |k: &str| saved.and_then(|s| s.get(k));
        let text = field("iconText").and_then(Value::as_str).unwrap_or("");
        let name = if field("iconType").and_then(Value::as_str) == Some("text") && !text.is_empty()
        {
            text.to_owned()
        } else {
            "Custom Feature".to_owned()
        };
        let icon = match field("icon") {
            Some(icon) if field("iconType").and_then(Value::as_str) == Some("windows") => {
                value_text(Some(icon))
            }
            _ => String::new(),
        };
        let icon = if icon.is_empty() {
            "E9E9".to_owned()
        } else {
            icon
        };
        (format!("{name} ({vcp})"), icon)
    }
}

/// A VCP code typed into the add-feature dialog: one byte of hex, with or
/// without `0x`, and nothing else.
fn parse_vcp_code(text: &str) -> Option<u8> {
    let t = text.trim();
    let digits = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u8::from_str_radix(digits, 16).ok()
}

/// `parseInt(text, 16)`: hex digits after an optional `0x`, as many as
/// there are.
fn parse_hex_like_js(text: &str) -> Option<u32> {
    let t = text.trim_start();
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    let end = t
        .char_indices()
        .find(|(_, c)| !c.is_ascii_hexdigit())
        .map_or(t.len(), |(i, _)| i);
    u32::from_str_radix(&t[..end], 16).ok()
}

// MARK: Drawing

/// A feature card's title: (on Windows 10) the toggle, the glyph, the
/// title.
fn feature_title(ui: &Ui, glyph_hex: &str, title: &str, toggle: Option<AnyElement>) -> AnyElement {
    let look = ui.look;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .children(toggle)
        .child(
            div()
                .flex_none()
                .w(px(24.0))
                .flex()
                .justify_center()
                .font_family(look.icon_font)
                .text_size(px(20.0))
                .font_weight(FontWeight::NORMAL)
                .children(glyph(glyph_hex)),
        )
        .child(div().min_w_0().child(title.to_owned()))
        .into_any_element()
}

/// A feature card (`monitor-feature-item`, SF4): expandable, with the
/// Windows 10 background, and the toggle on the left of the title on
/// Windows 10.
fn feature_card(
    ui: &mut Ui,
    id: String,
    glyph_hex: &str,
    title: &str,
    input: Option<AnyElement>,
    children: Vec<AnyElement>,
) -> AnyElement {
    let windows11 = ui.look.windows11;
    let (title_el, input) = if windows11 {
        (feature_title(ui, glyph_hex, title, None), input)
    } else {
        (feature_title(ui, glyph_hex, title, input), None)
    };
    let mut row = Row::new(id)
        .title_element(title_el)
        .label(title.to_owned())
        .expandable()
        .win10_background()
        .children(children);
    if let Some(input) = input {
        row = row.input(input);
    }
    ui.row(row)
}

/// A feature's toggle (SF3).
fn feature_toggle(ui: &mut Ui, id: &str, hwid: &str, vcp: &'static str, label: &str) -> AnyElement {
    let enabled = ui
        .model()
        .monitor_features(hwid)
        .is_some_and(|f| truthy(f.get(vcp)));
    let hwid = hwid.to_owned();
    ui.switch(id, enabled, label.to_owned(), false, move |m, _, now| {
        m.toggle_feature(&hwid, vcp, now)
    })
}

/// A field's label (`.field label`).
fn field_label(text: String) -> AnyElement {
    div()
        .mb(px(6.0))
        .text_size(px(14.0))
        .child(text)
        .into_any_element()
}

/// A small description under a field (`p.description`).
fn small_text(text: String, opacity: f32) -> AnyElement {
    div()
        .my(px(8.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .opacity(opacity)
        .child(crate::settings::controls::description(text))
        .into_any_element()
}

/// `MonitorFeaturesSettings` (SF8, SF10, SF11): the slider icon or text for
/// custom codes, Min and Max, the volume maximum override, "Linked to
/// brightness" and, while linked, where to stop.
fn feature_settings(
    ui: &mut Ui,
    key: &str,
    hwid: &str,
    vcp: &str,
    reported_maximum: Option<f64>,
) -> AnyElement {
    let settings = ui.model().feature_settings(hwid, vcp);
    let id = format!("features.{key}.{vcp}");
    let mut parts: Vec<AnyElement> = Vec::new();
    let setter = |name: &'static str| {
        let (hwid, vcp) = (hwid.to_owned(), vcp.to_owned());
        move |m: &mut SettingsModel, value: Value, now: Instant| {
            m.set_feature_setting(&hwid, &vcp, name, Some(value), now)
        }
    };

    // SF11: custom codes only
    if !BUILT_IN_CODES.contains(&vcp) {
        let icon_type = value_text(settings.get("iconType"));
        let label = ui.t("GENERIC_SLIDER_INDICATOR_TYPE");
        let set = setter("iconType");
        let kind = ui.select(
            &format!("{id}.iconType"),
            vec![
                Choice::new("windows", ui.t("GENERIC_ICON")),
                Choice::new("text", ui.t("GENERIC_TEXT")),
            ],
            &icon_type,
            label.clone(),
            move |m, v, now| set(m, json!(v), now),
        );
        let mut row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(field_label(label))
                    .child(kind),
            );
        if icon_type == "windows" {
            let label = ui.t("GENERIC_SLIDER_ICON");
            let icon = value_text(settings.get("icon"));
            let choices = SLIDER_ICONS
                .iter()
                .map(|hex| Choice::new(*hex, glyph(hex).unwrap_or_default()))
                .collect();
            let set = setter("icon");
            let select = ui.select(
                &format!("{id}.icon"),
                choices,
                &icon,
                label.clone(),
                move |m, v, now| set(m, json!(v), now),
            );
            let look = ui.look;
            row = row.child(
                div()
                    .flex()
                    .flex_col()
                    .child(field_label(label))
                    // The glyphs are drawn in the icon font
                    .child(div().font_family(look.icon_font).child(select)),
            );
        } else if icon_type == "text" {
            let label = ui.t("GENERIC_SLIDER_TEXT");
            let text = value_text(settings.get("iconText"));
            let set = setter("iconText");
            let placeholder = ui.t("GENERIC_SLIDER_NAME");
            let input = ui.text_input(
                &format!("{id}.iconText"),
                &text,
                &placeholder,
                label.clone(),
                move |m, v, now| set(m, json!(v), now),
            );
            row = row.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(field_label(label))
                    .child(input),
            );
        }
        parts.push(row.mb(px(15.0)).into_any_element());
    }

    let set_min = setter("min");
    let min = super::monitors::labelled_slider(
        ui,
        &format!("{id}.min"),
        ui.t("GENERIC_MINIMUM"),
        to_number(&settings["min"]),
        move |m, v, now| set_min(m, num(v), now),
    );
    let set_max = setter("max");
    let max = super::monitors::labelled_slider(
        ui,
        &format!("{id}.max"),
        ui.t("GENERIC_MAXIMUM"),
        to_number(&settings["max"]),
        move |m, v, now| set_max(m, num(v), now),
    );
    parts.push(
        div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(10.0))
            .child(min)
            .child(max)
            .into_any_element(),
    );

    // SF8
    if vcp == "0x62" {
        let label = ui.t("SETTINGS_FEATURES_DDC_MAXIMUM");
        let placeholder = match reported_maximum {
            Some(max) => value_text(Some(&num(max))),
            None => ui.t("SETTINGS_FEATURES_DDC_MAXIMUM_PLACEHOLDER"),
        };
        let value = match settings.get("maxRawValue") {
            None | Some(Value::Null) => String::new(),
            Some(v) => value_text(Some(v)),
        };
        let commit_hwid = hwid.to_owned();
        let field = text_box(
            ui,
            BoxSpec {
                id: &format!("{id}.maxRawValue"),
                value: &value,
                placeholder: &placeholder,
                label: label.clone(),
                disabled: false,
                width: Some(120.0),
                commit_on_blur: true,
            },
            move |m, event, text, now| match event {
                BoxEvent::Commit => m.commit_volume_maximum(&commit_hwid, text, now),
                BoxEvent::Change => Vec::new(),
            },
        );
        parts.push(
            div()
                .mt(px(15.0))
                .flex()
                .flex_col()
                .child(field_label(label))
                .child(field)
                .into_any_element(),
        );
        parts.push(small_text(ui.t("SETTINGS_FEATURES_DDC_MAXIMUM_DESC"), 0.7));
    }

    let linked = truthy(settings.get("linked"));
    let set_linked = setter("linked");
    let on_linked = ui.on(move |m, checked: &bool, now| set_linked(m, json!(*checked), now));
    let label = ui.t("SETTINGS_FEATURES_LINKED_TO_BRIGHTNESS");
    parts.push(
        div()
            .mt(px(15.0))
            .py(px(6.0))
            .child(
                Checkbox::new(SharedString::from(format!("{id}.linked")))
                    .checked(linked)
                    .label(label.clone())
                    .accessibility_label(label)
                    .on_click(on_linked),
            )
            .into_any_element(),
    );
    if linked {
        let set_visual = setter("maxVisual");
        let visual = settings
            .get("maxVisual")
            .filter(|v| !v.is_null())
            .map_or(100.0, to_number);
        let slider = super::monitors::labelled_slider(
            ui,
            &format!("{id}.maxVisual"),
            ui.t("SETTINGS_FEATURES_STOP_ON_BRIGHTNESS"),
            visual,
            move |m, v, now| set_visual(m, num(v), now),
        );
        parts.push(div().mt(px(14.0)).child(slider).into_any_element());
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .children(parts)
        .into_any_element()
}

/// The brightness card's content (SF5, SF6).
fn brightness_settings(ui: &mut Ui, key: &str, hwid: &str) -> AnyElement {
    let info = small_text(ui.t("SETTINGS_FEATURES_BRIGHTNESS_VCP_INFO"), 0.8);
    let label = ui.t("SETTINGS_FEATURES_ADD_VCP");
    let value = ui.model().brightness_vcp(hwid);
    let commit_hwid = hwid.to_owned();
    let field = text_box(
        ui,
        BoxSpec {
            id: &format!("features.{key}.brightnessVCP"),
            value: &value,
            placeholder: "0x10",
            label: label.clone(),
            disabled: false,
            width: Some(120.0),
            commit_on_blur: true,
        },
        move |m, event, text, now| match event {
            BoxEvent::Commit => m.commit_brightness_vcp(&commit_hwid, text, now),
            BoxEvent::Change => Vec::new(),
        },
    );
    let desc = small_text(ui.t("SETTINGS_FEATURES_BRIGHTNESS_VCP_DESC"), 0.7);
    div()
        .w_full()
        .flex()
        .flex_col()
        .child(info)
        .child(field_label(label))
        .child(field)
        .child(desc)
        .into_any_element()
}

/// The list of codes the display reports (SF14).
fn vcp_list(ui: &mut Ui, codes: &Map<String, Value>) -> AnyElement {
    let mut lines = vec![
        div()
            .mb(px(19.0))
            .child(crate::settings::controls::description(format!(
                "⚠️ {}",
                ui.t("SETTINGS_FEATURES_VCP_LIST_DESC")
            )))
            .into_any_element(),
    ];
    let expected = ui.t("SETTINGS_FEATURES_VCP_EXPECTED");
    for (i, (code, values)) in codes.iter().enumerate() {
        let name = vcp_name(code).unwrap_or("???");
        let mut line = div().when(i > 0, |d| d.mt(px(10.0))).child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .child(div().font_weight(FontWeight::BOLD).child(code.clone()))
                .child(format!(": {name}")),
        );
        if let Some(list) = values.as_array().filter(|l| !l.is_empty()) {
            let text = list
                .iter()
                .map(|v| value_text(Some(v)))
                .collect::<Vec<_>>()
                .join(",");
            line = line.child(div().text_size(px(16.0)).opacity(0.7).child(
                crate::settings::controls::description(format!("{expected}: {text}")),
            ));
        }
        lines.push(line.into_any_element());
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .children(lines)
        .into_any_element()
}

/// A full-width button (the "+ Add Feature" link, SF15).
fn wide_button(
    ui: &mut Ui,
    id: String,
    label: String,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let look = ui.look;
    let focus = ui.focus_handle(&format!("button-{id}"));
    div()
        .id(SharedString::from(id))
        .track_focus(&focus)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(label.clone())
        .mb(px(20.0))
        .w_full()
        .p(px(20.0))
        .flex()
        .justify_center()
        .rounded(px(look.button_radius))
        .bg(look.button_bg)
        .border_1()
        .border_color(look.button_border)
        .focus_visible(move |s| s.border_color(look.focus))
        .text_size(px(14.0))
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(look.button_hover))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}

/// One display's block (SF2 to SF15).
fn display_block(ui: &mut Ui, monitor: &Value) -> AnyElement {
    let key = monitor_key(monitor);
    let hwid = monitor
        .get("hwid")
        .and_then(|h| h.get(1))
        .map_or("undefined".to_owned(), |v| value_text(Some(v)));
    let features = monitor.get("features").cloned().unwrap_or(Value::Null);
    let pending = truthy(monitor.get("featuresPending"));
    let mut parts = vec![subtitle(
        ui,
        str_field(monitor, "name").unwrap_or_default().to_owned(),
    )];
    // SF2: not translated
    let status = |text: &str| {
        div()
            .py(px(8.0))
            .text_size(px(13.0))
            .opacity(0.75)
            .child(text.to_owned())
            .into_any_element()
    };
    if pending {
        parts.push(status("Detecting display features…"));
    }
    if truthy(monitor.get("featuresRefreshing")) {
        parts.push(status("Refreshing display features…"));
    }

    if truthy(monitor.get("ddcciSupported")) && !pending {
        // SF5
        let content = brightness_settings(ui, &key, &hwid);
        let child = ui.child(ChildRow::new().content(content));
        let title = ui.t("PANEL_LABEL_BRIGHTNESS");
        parts.push(feature_card(
            ui,
            format!("features.{key}.brightness"),
            "e706",
            &title,
            None,
            vec![child],
        ));

        // SF7, SF8: contrast and volume
        for (vcp, glyph_hex, label_key) in [
            ("0x12", "E793", "PANEL_LABEL_CONTRAST"),
            ("0x62", "E767", "PANEL_LABEL_VOLUME"),
        ] {
            if !truthy(features.get(vcp)) {
                continue;
            }
            let title = ui.t(label_key);
            let toggle =
                feature_toggle(ui, &format!("features.{key}.{vcp}.on"), &hwid, vcp, &title);
            let reported = (vcp == "0x62")
                .then(|| tt_core::features::volume_maximum(&features[vcp], &json!({})));
            let content = feature_settings(ui, &key, &hwid, vcp, reported);
            let child = ui.child(ChildRow::new().content(content));
            parts.push(feature_card(
                ui,
                format!("features.{key}.{vcp}"),
                glyph_hex,
                &title,
                Some(toggle),
                vec![child],
            ));
        }

        // SF9: the input buttons did nothing (Dead), so only the warning
        let inputs = features.get("0x60");
        if inputs.is_some_and(|i| i.is_array() && truthy(i.get(1))) {
            let title = format!("{} ⚠️", ui.t("PANEL_LABEL_INPUTS"));
            let toggle = feature_toggle(
                ui,
                &format!("features.{key}.0x60.on"),
                &hwid,
                "0x60",
                &title,
            );
            let child = ui
                .child(ChildRow::new().description(format!("⚠️ {}", ui.t("GENERIC_DDC_WARNING"))));
            parts.push(feature_card(
                ui,
                format!("features.{key}.0x60"),
                "e839",
                &title,
                Some(toggle),
                vec![child],
            ));
        }

        // SF12
        if truthy(features.get("0xD6")) {
            let title = format!("{} ⚠️", ui.t("PANEL_LABEL_OFF_ON"));
            let toggle = feature_toggle(
                ui,
                &format!("features.{key}.0xD6.on"),
                &hwid,
                "0xD6",
                &title,
            );
            let child = ui
                .child(ChildRow::new().description(format!("⚠️ {}", ui.t("GENERIC_DDC_WARNING"))));
            parts.push(feature_card(
                ui,
                format!("features.{key}.0xD6"),
                "E7E8",
                &title,
                Some(toggle),
                vec![child],
            ));
        }

        // SF13
        for vcp in ui.model().custom_features(&hwid) {
            let (title, glyph_hex) = ui.model().custom_feature_label(&hwid, &vcp);
            let enabled = ui
                .model()
                .monitor_features(&hwid)
                .is_some_and(|f| truthy(f.get(&vcp)));
            let (toggle_hwid, toggle_vcp) = (hwid.clone(), vcp.clone());
            let toggle = ui.switch(
                &format!("features.{key}.{vcp}.on"),
                enabled,
                title.clone(),
                false,
                move |m, _, now| m.toggle_feature(&toggle_hwid, &toggle_vcp, now),
            );
            let (del_hwid, del_vcp) = (hwid.clone(), vcp.clone());
            let on_delete =
                ui.on(move |m, _: &ClickEvent, now| m.delete_feature(&del_hwid, &del_vcp, now));
            let look = ui.look;
            let delete = div()
                .id(SharedString::from(format!("features.{key}.{vcp}.delete")))
                .tab_index(0)
                .role(Role::Button)
                .aria_label(ui.t("GENERIC_DELETE"))
                .cursor(CursorStyle::PointingHand)
                .font_family(look.icon_font)
                .text_size(px(16.0))
                .child("\u{E74D}")
                .on_click(on_delete);
            let input = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(delete)
                .child(toggle)
                .into_any_element();
            let content = feature_settings(ui, &key, &hwid, &vcp, None);
            let child = ui.child(ChildRow::new().content(content));
            parts.push(feature_card(
                ui,
                format!("features.{key}.{vcp}"),
                &glyph_hex,
                &title,
                Some(input),
                vec![child],
            ));
        }

        // SF14
        if let Some(codes) = monitor
            .get("vcpCodes")
            .and_then(Value::as_object)
            .filter(|c| !c.is_empty())
        {
            let list = vcp_list(ui, codes);
            let child = ui.child(ChildRow::new().content(list));
            let row = Row::new(format!("features.{key}.vcpCodes"))
                .label(ui.t("SETTINGS_FEATURES_VCP_LIST_TITLE"))
                .description(ui.t("SETTINGS_FEATURES_VCP_LIST_TITLE"))
                .force_expandable()
                .child(child);
            parts.push(ui.row(row));
        }

        // SF15
        let open_hwid = hwid.clone();
        let on_click = ui.on_view(move |this: &mut SettingsWindow, _: &ClickEvent, _, cx| {
            this.page_state::<TextBoxes>().focus_next(ADD_FEATURE_BOX);
            this.apply(|m, _| m.open_add_feature(&open_hwid), cx);
        });
        parts.push(wide_button(
            ui,
            format!("features.{key}.add"),
            format!("+ {}", ui.t("SETTINGS_FEATURES_ADD")),
            on_click,
        ));
    } else if str_field(monitor, "type") == Some("studio-display") {
        // SF2: not translated
        parts.push(ui.paragraph(
            "Brightness is available for this Studio Display from the brightness panel. DDC/CI features are not supported.",
        ));
    } else {
        parts.push(ui.paragraph(ui.t("SETTINGS_FEATURES_UNSUPPORTED")));
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .children(parts)
        .into_any_element()
}

/// The Add Feature dialog's text box.
const ADD_FEATURE_BOX: &str = "features.add.vcp";

/// The Add Feature dialog over the whole window (SF15, SF16). The 5 px blur
/// behind it on Windows 11 is not drawn: GPUI has no backdrop filter.
fn add_feature_overlay(ui: &mut Ui, dialog: &AddFeature) -> AnyElement {
    let look = ui.look;
    let size = ui.window.viewport_size();
    let label = ui.t("SETTINGS_FEATURES_ADD_VCP");
    let placeholder = ui.t("SETTINGS_FEATURES_ADD_PLACEHOLDER");
    let field = text_box(
        ui,
        BoxSpec {
            id: ADD_FEATURE_BOX,
            value: &dialog.text,
            placeholder: &placeholder,
            label: label.clone(),
            disabled: false,
            width: None,
            commit_on_blur: false,
        },
        |m, event, text, now| match event {
            BoxEvent::Change => m.set_add_feature_text(text),
            BoxEvent::Commit => m.add_feature_enter(now),
        },
    );
    // Esc in the box presses Cancel
    let on_key = ui.on_view(|this: &mut SettingsWindow, e: &KeyDownEvent, _, cx| {
        if e.keystroke.key == "escape" {
            this.apply(|m, _| m.cancel_add_feature(), cx);
        }
    });
    // Fix (checklist SX3): "Cancel" and "OK" are translated
    let cancel = ui.button(
        "features.add.cancel",
        ui.t("GENERIC_CANCEL"),
        false,
        |m, _| m.cancel_add_feature(),
    );
    let ok = ui.button("features.add.ok", ui.t("GENERIC_OK"), false, |m, now| {
        m.confirm_add_feature(now)
    });
    let desc = div()
        .mb(px(14.0))
        .text_size(px(14.0))
        .line_height(px(19.0))
        .text_color(look.text_mid)
        .child(crate::settings::controls::description(
            ui.t("SETTINGS_FEATURES_ADD_DESC"),
        ));
    let inner = div()
        .id("features.add.dialog")
        .role(Role::Dialog)
        .aria_label(label.clone())
        .w_full()
        .max_w(px(500.0))
        .p(px(20.0))
        .rounded(px(3.0))
        .bg(look.solid_bg())
        .text_color(look.text)
        .flex()
        .flex_col()
        .child(desc)
        .child(field_label(label))
        .child(div().on_key_down(on_key).child(field))
        .when(dialog.error, |d| {
            d.child(
                div()
                    .mt(px(15.0))
                    .text_size(px(14.0))
                    .text_color(look.text_mid)
                    .font_weight(FontWeight::BOLD)
                    .child(ui.t("SETTINGS_FEATURES_ADD_EXISTS")),
            )
        })
        .child(
            div()
                .mt(px(15.0))
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(10.0))
                .child(cancel)
                .child(ok),
        );
    let backdrop = div()
        .id("features.add.overlay")
        .occlude()
        .w(size.width)
        .h(size.height)
        .flex()
        .items_center()
        .justify_center()
        .font_family(look.font)
        .text_size(px(14.0))
        .bg(rgba(0x323232f2))
        .child(inner)
        .with_animation(
            "features.add.fade",
            Animation::new(Duration::from_millis(300)),
            |el, delta| el.opacity(delta),
        );
    deferred(anchored().position(point(px(0.0), px(0.0))).child(backdrop))
        .with_priority(1)
        .into_any_element()
}

pub fn render(ui: &mut Ui) -> Vec<AnyElement> {
    let monitors = ui.model().monitor_values();

    // SF1
    let mut first = vec![ui.paragraph(ui.t("SETTINGS_FEATURES_DESCRIPTION"))];
    if monitors.is_empty() {
        first.push(ui.paragraph(ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS")));
    }
    for monitor in &monitors {
        first.push(display_block(ui, monitor));
    }
    let title = ui.t("SETTINGS_SIDEBAR_FEATURES");
    let first = ui.section(Some(title), first);

    let mut rows = Vec::new();
    // SF18
    let title = ui.t("SETTINGS_FEATURES_CUR_BRIGHTNESS_TITLE");
    let toggle = ui.toggle("getDDCBrightnessUpdates", title.clone(), false);
    let row = Row::new("features.current")
        .title(title)
        .description(ui.t("SETTINGS_FEATURES_CUR_BRIGHTNESS_DESC"))
        .input(toggle);
    rows.push(ui.row(row));

    // SF19: saved as a number (`parseInt`)
    let title = ui.t("SETTINGS_FEATURES_POWER_TITLE");
    let choices = vec![
        Choice::new(
            "4",
            format!("{} (4) ⚠️", ui.t("SETTINGS_FEATURES_POWER_STANDBY")),
        ),
        Choice::new("5", format!("{} (5)", ui.t("SETTINGS_FEATURES_POWER_OFF"))),
        Choice::new(
            "6",
            format!("{} (4 & 5)", ui.t("SETTINGS_FEATURES_POWER_COMPAT")),
        ),
    ];
    let current = value_text(ui.model().setting("ddcPowerOffValue"));
    let select = ui.select(
        "features.power",
        choices,
        &current,
        title.clone(),
        |m, v, now| {
            let value: i64 = v.parse().unwrap_or(5);
            m.set_setting("ddcPowerOffValue", json!(value), now)
        },
    );
    let warning = ui.child(ChildRow::new().description_element(div().italic().child(
        crate::settings::controls::description(format!(
            "⚠️ {}",
            ui.t("SETTINGS_FEATURES_POWER_WARNING")
        )),
    )));
    let row = Row::new("features.power")
        .title(title)
        .description(ui.t("SETTINGS_FEATURES_POWER_DESC"))
        .input(select)
        .child(warning);
    rows.push(ui.row(row));

    // SF20: keyed by the model id
    let blockable = ui.model().ddc_blockable_monitors();
    let children = display_switches(
        ui,
        "disableDDCDisplays",
        &blockable,
        |m| {
            m.get("hwid")
                .and_then(|h| h.get(1))
                .map(|v| value_text(Some(v)))
                .unwrap_or_default()
        },
        no_notice,
    );
    let row = Row::new("features.ddcBlock")
        .title(ui.t("SETTINGS_FEATURES_DDC_BLOCK_TITLE"))
        .description(ui.t("SETTINGS_FEATURES_DDC_BLOCK_DESC"))
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    let mut sections = vec![first, ui.section(None, rows)];
    if let Some(dialog) = ui.win.model.add_feature_dialog() {
        sections.push(add_feature_overlay(ui, &dialog));
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vcp_codes_read_like_parse_int() {
        assert_eq!(vcp_str("0x12"), "0x12");
        assert_eq!(vcp_str("12"), "0xC");
        assert_eq!(vcp_str("0xd6"), "0xD6");
        assert_eq!(vcp_str("D6"), "0xNAN");
        assert_eq!(vcp_str(""), "0xNAN");
        assert_eq!(vcp_str("-5"), "0x-5");
        assert_eq!(vcp_str("1e3"), "0x1");
    }

    #[test]
    fn vcp_names_match_hex_keys() {
        assert_eq!(vcp_name("0x10"), Some("LUMINANCE"));
        assert_eq!(vcp_name("0x1A"), vcp_name("26"));
        assert_eq!(vcp_name("0xE1"), None);
        assert_eq!(vcp_name("0x01"), Some("DEGAUSS"));
    }

    #[test]
    fn typed_vcp_codes_are_hex() {
        // Fix (checklist SF17)
        assert_eq!(parse_vcp_code("0x12"), Some(0x12));
        assert_eq!(parse_vcp_code("12"), Some(0x12));
        assert_eq!(parse_vcp_code(" d6 "), Some(0xD6));
        assert_eq!(parse_vcp_code("0XE0"), Some(0xE0));
        assert_eq!(parse_vcp_code(""), None);
        assert_eq!(parse_vcp_code("0x"), None);
        assert_eq!(parse_vcp_code("12g"), None);
        assert_eq!(parse_vcp_code("100"), None);
    }

    #[test]
    fn hex_like_parse_int_16() {
        assert_eq!(parse_hex_like_js("0x6B"), Some(0x6B));
        assert_eq!(parse_hex_like_js("6b"), Some(0x6B));
        assert_eq!(parse_hex_like_js(""), None);
    }
}
