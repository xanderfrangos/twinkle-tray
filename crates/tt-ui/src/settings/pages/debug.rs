//! Debug (checklist SD1 to SD20), reached as SW38. The page is in English
//! except SD16 (SD1, SX2).
//!
//! Not ported: SD1's selectable text (GPUI text can't be selected) and SD6
//! (each display block asking for the strings again: the page has them).

use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, FontWeight, div, px, rgb};
use serde_json::{Value, json};
use tt_core::features::{scale_feature, scale_volume, unscale_feature, unscale_volume};

use crate::json::{parse_int, str_field, to_number, truthy};
use crate::model::{Message, num};
use crate::settings::controls::{ChildRow, Choice, Row, description};
use crate::settings::model::{SettingsModel, display_level, message};
use crate::settings::pages::general::per_display_rows;
use crate::settings::window::Ui;

/// A test slider in a display block (SD4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugSlider {
    Brightness,
    Contrast,
    Volume,
    Power,
    Gamma,
    Sdr,
}

impl DebugSlider {
    fn id(self) -> &'static str {
        match self {
            Self::Brightness => "brightness",
            Self::Contrast => "contrast",
            Self::Volume => "volume",
            Self::Power => "power",
            Self::Gamma => "gamma",
            Self::Sdr => "sdr",
        }
    }
}

/// One line of a display block (SD3): a label and its value in bold, and
/// for the communication method a glyph and whether it is green.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailLine {
    pub label: String,
    pub value: String,
    pub glyph: Option<(&'static str, bool)>,
}

/// A value as JSX shows it (`{value}`): text and numbers as JavaScript
/// writes them; `undefined`, `null` and booleans as nothing.
pub fn jsx_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null | Value::Bool(_)) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(_)) => num(to_number(value.unwrap())).to_string(),
        Some(other) => other.to_string(),
    }
}

/// A value inside a template string (`` `${value}` ``) or `+`:
/// `undefined`, `null`, `true` written out.
pub fn template_text(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Array(_)) => jsx_text(value),
        Some(Value::Object(_)) => "[object Object]".to_owned(),
        _ => jsx_text(value),
    }
}

/// `Number(value)`, written as `<input type="number" value={x * 1}>`
/// shows it: empty when not a number.
pub fn number_box_text(value: Option<&Value>) -> String {
    let n = crate::json::number(value);
    if n.is_finite() {
        num(n).to_string()
    } else {
        String::new()
    }
}

/// `displayLevel`, with a missing value shown as nothing.
fn level_text(value: Option<&Value>) -> String {
    match value {
        None => String::new(),
        Some(v) => display_level(v),
    }
}

/// `monitor.features[code]`, when truthy.
fn feature<'a>(monitor: &'a Value, code: &str) -> Option<&'a Value> {
    monitor
        .get("features")
        .and_then(|f| f.get(code))
        .filter(|f| truthy(Some(f)))
}

/// Entry `i` of a feature as a number (`features[code][i]`), NaN when
/// missing.
fn feature_at(feature: &Value, i: usize) -> f64 {
    crate::json::number(feature.get(i))
}

impl SettingsModel {
    /// `monitorFeaturesSettings[hwid[1]][code]`, or `null`.
    fn debug_feature_settings(&self, monitor: &Value, code: &str) -> Value {
        let hwid = monitor
            .get("hwid")
            .and_then(|h| h.get(1))
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.setting_at(&["monitorFeaturesSettings", hwid, code])
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `getGammaLevel` (SD3).
    pub fn gamma_level(&self, monitor: &Value) -> String {
        let gamma = crate::json::number(monitor.get("gammaBrightness"));
        if gamma >= 0.0 {
            return level_text(monitor.get("gammaBrightness"));
        }
        if !truthy(monitor.get("softwarePath")) && !truthy(monitor.get("path")) {
            return "Unsupported".to_owned();
        }
        // `gammaFeaturesActive`: ramps are read only while a gamma feature
        // is on
        let any_on = |key: &str| match self.setting(key) {
            Some(Value::Object(map)) => map.values().any(|v| truthy(Some(v))),
            _ => false,
        };
        let active = self.setting_bool("useSoftwareBrightnessFallback")
            || any_on("gammaAsMainSliderDisplays")
            || any_on("extendMinimumDisplays");
        if active { "Read failed" } else { "Not read" }.to_owned()
    }

    /// A display block's lines (SD3): SM2's (translated), then the debug
    /// ones (English).
    pub fn debug_details(&self, monitor: &Value) -> Vec<DetailLine> {
        let kind = str_field(monitor, "type");
        let none = kind == Some("none");
        let line = |label: String, value: String| DetailLine {
            label,
            value,
            glyph: None,
        };
        let not_supported = || self.t("GENERIC_NOT_SUPPORTED");

        let high_level = kind == Some("ddcci")
            && truthy(
                monitor
                    .get("highLevelSupported")
                    .and_then(|h| h.get("brightness")),
            );
        let (method, ok) = match (kind, high_level) {
            (Some("ddcci"), true) => ("DDC/CI (HL)".to_owned(), true),
            (Some("none"), _) => ("None".to_owned(), false),
            (Some("ddcci"), _) => ("DDC/CI".to_owned(), true),
            (Some("wmi"), _) => ("WMI".to_owned(), true),
            (Some("software"), _) => ("Software (Gamma)".to_owned(), true),
            (Some("studio-display"), _) => ("Studio Display".to_owned(), true),
            _ => (
                format!("Unknown ({})", template_text(monitor.get("type"))),
                false,
            ),
        };
        let hdr = match str_field(monitor, "hdr") {
            Some("active") => self.t("GENERIC_ACTIVE"),
            Some("supported") => self.t("GENERIC_SUPPORTED"),
            _ => self.t("GENERIC_UNSUPPORTED"),
        };
        let features = match monitor.get("features") {
            Some(f) if kind == Some("ddcci") && truthy(Some(f)) => f.to_string(),
            _ => "Unsupported".to_owned(),
        };
        let order = monitor.get("order").filter(|o| truthy(Some(o)));
        vec![
            line(
                self.t("SETTINGS_MONITORS_DETAILS_NAME"),
                self.monitor_name(monitor),
            ),
            line(
                self.t("SETTINGS_MONITORS_DETAILS_INTERNAL_NAME"),
                jsx_text(monitor.get("hwid").and_then(|h| h.get(1))),
            ),
            DetailLine {
                label: self.t("SETTINGS_MONITORS_DETAILS_COMMUNICATION"),
                value: method,
                glyph: Some((if ok { "\u{E73D}" } else { "\u{EB90}" }, ok)),
            },
            line(
                self.t("SETTINGS_MONITORS_DETAILS_BRIGHTNESS"),
                if none {
                    not_supported()
                } else {
                    level_text(monitor.get("brightness"))
                },
            ),
            line(
                self.t("SETTINGS_MONITORS_DETAILS_MAX_BRIGHTNESS"),
                if kind != Some("ddcci") && kind != Some("software") {
                    not_supported()
                } else {
                    jsx_text(monitor.get("brightnessMax"))
                },
            ),
            line(
                self.t("SETTINGS_MONITORS_DETAILS_BRIGHTNESS_NORMALIZATION"),
                if none {
                    not_supported()
                } else {
                    format!(
                        "{} - {}",
                        template_text(monitor.get("min")),
                        template_text(monitor.get("max"))
                    )
                },
            ),
            line(self.t("SETTINGS_MONITORS_DETAILS_HDR"), hdr),
            line(
                "Raw Brightness".to_owned(),
                if none {
                    "Not supported".to_owned()
                } else {
                    level_text(monitor.get("brightnessRaw"))
                },
            ),
            line("Features".to_owned(), features),
            line(
                "Order".to_owned(),
                order.map_or_else(|| "0".to_owned(), |o| jsx_text(Some(o))),
            ),
            line("Key".to_owned(), jsx_text(monitor.get("key"))),
            line("ID".to_owned(), jsx_text(monitor.get("id"))),
            line(
                "Connection Type".to_owned(),
                jsx_text(monitor.get("connector")),
            ),
            line("Gamma Level".to_owned(), self.gamma_level(monitor)),
        ]
    }

    /// The sliders a display block has (SD4), in order, with their range.
    pub fn debug_sliders(&self, monitor: &Value) -> Vec<(DebugSlider, f64, f64)> {
        let mut out = Vec::new();
        if feature(monitor, "0x10").is_some() {
            out.push((DebugSlider::Brightness, 0.0, 100.0));
        }
        if feature(monitor, "0x12").is_some() {
            out.push((DebugSlider::Contrast, 0.0, 100.0));
        }
        if feature(monitor, "0x62").is_some() {
            out.push((DebugSlider::Volume, 0.0, 100.0));
        }
        if let Some(power) = feature(monitor, "0xD6") {
            // `max || 100`
            let max = feature_at(power, 1);
            let max = if max.is_finite() && max != 0.0 {
                max
            } else {
                100.0
            };
            out.push((DebugSlider::Power, 0.0, max));
        }
        if truthy(monitor.get("softwarePath")) || truthy(monitor.get("path")) {
            out.push((DebugSlider::Gamma, 20.0, 100.0));
        }
        out.push((DebugSlider::Sdr, 0.0, 100.0));
        out
    }

    /// What a slider starts at (`useState`), and the display's value it
    /// follows, if it follows one (`useEffect`: volume and gamma).
    fn debug_slider_start(&self, monitor: &Value, slider: DebugSlider) -> (f64, Option<f64>) {
        let first = |code: &str| feature(monitor, code).map(|f| feature_at(f, 0));
        match slider {
            DebugSlider::Brightness => (first("0x10").unwrap_or(50.0), None),
            DebugSlider::Contrast => {
                let level = feature(monitor, "0x12").map_or(50.0, |f| {
                    let settings = self.debug_feature_settings(monitor, "0x12");
                    unscale_feature(feature_at(f, 0), f, &settings)
                });
                (level, None)
            }
            DebugSlider::Volume => {
                let volume = feature(monitor, "0x62").cloned().unwrap_or(Value::Null);
                let raw = match volume.get(0) {
                    None | Some(Value::Null) => 0.0,
                    Some(v) => to_number(v),
                };
                let settings = self.debug_feature_settings(monitor, "0x62");
                let level = unscale_volume(raw, &volume, &settings);
                (level, Some(level))
            }
            DebugSlider::Power => (first("0xD6").unwrap_or(50.0), None),
            DebugSlider::Gamma => {
                let gamma = crate::json::number(monitor.get("gammaBrightness"));
                if gamma >= 0.0 {
                    (gamma, Some(gamma))
                } else {
                    (100.0, None)
                }
            }
            DebugSlider::Sdr => {
                let sdr = crate::json::number(monitor.get("sdrLevel"));
                (if sdr >= 0.0 { sdr } else { 50.0 }, None)
            }
        }
    }

    /// Where a slider's level is kept between frames.
    fn debug_slider_key(monitor: &Value, slider: DebugSlider) -> String {
        format!(
            "debug.{}.{}",
            str_field(monitor, "key").unwrap_or_default(),
            slider.id()
        )
    }

    /// The level a slider shows: where it was dragged, else where it
    /// started; volume and gamma jump to the display's value when that
    /// changes, as MonitorInfo's effects did.
    pub fn debug_slider_level(&mut self, monitor: &Value, slider: DebugSlider) -> f64 {
        let key = Self::debug_slider_key(monitor, slider);
        let seen_key = format!("{key}.seen");
        let (start, follows) = self.debug_slider_start(monitor, slider);
        let scratch = self.scratch();
        if let Some(value) = follows
            && scratch.get(&seen_key).and_then(Value::as_f64) != Some(value)
        {
            scratch.insert(seen_key, json!(value));
            scratch.insert(key.clone(), json!(value));
        }
        match scratch.get(&key).and_then(Value::as_f64) {
            Some(level) => level,
            None => {
                scratch.insert(key, json!(start));
                start
            }
        }
    }

    /// A slider moved (SD4): keeps the level and sends its message. The
    /// view calls this on every move, but for the power slider only when
    /// the drag ends.
    pub fn move_debug_slider(
        &mut self,
        monitor: &Value,
        slider: DebugSlider,
        level: f64,
    ) -> Vec<Message> {
        let key = Self::debug_slider_key(monitor, slider);
        self.scratch().insert(key, json!(level));
        let id = monitor.get("id").cloned().unwrap_or(Value::Null);
        let vcp = |code: u32, value: f64, raw: bool| {
            message(
                "set-vcp",
                json!({ "monitor": id, "code": code, "value": num(value), "raw": raw }),
            )
        };
        let message = match slider {
            DebugSlider::Brightness => {
                let max = feature(monitor, "0x10").map_or(f64::NAN, |f| feature_at(f, 1));
                vcp(0x10, level * (max / 100.0), false)
            }
            DebugSlider::Contrast => {
                let f = feature(monitor, "0x12").cloned().unwrap_or(Value::Null);
                let settings = self.debug_feature_settings(monitor, "0x12");
                vcp(0x12, scale_feature(level, &f, &settings), true)
            }
            DebugSlider::Volume => {
                let f = feature(monitor, "0x62").cloned().unwrap_or(Value::Null);
                let settings = self.debug_feature_settings(monitor, "0x62");
                message(
                    "set-volume",
                    json!({ "monitor": id, "value": num(scale_volume(level, &f, &settings)) }),
                )
            }
            DebugSlider::Power => vcp(0xD6, level, false),
            DebugSlider::Gamma => message(
                "set-gamma-brightness",
                json!({ "monitor": id, "value": num(level) }),
            ),
            DebugSlider::Sdr => message(
                "set-sdr-brightness",
                json!({ "monitor": id, "value": num(level) }),
            ),
        };
        vec![message]
    }

    /// What the manual VCP boxes hold (SD5).
    pub fn manual_vcp_text(&mut self, monitor_key: &str, field: &str) -> String {
        let key = format!("debug.{monitor_key}.vcp.{field}");
        self.scratch()
            .get(&key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    /// A manual VCP box typed in (SD5).
    pub fn type_manual_vcp(&mut self, monitor_key: &str, field: &str, text: &str) -> Vec<Message> {
        let key = format!("debug.{monitor_key}.vcp.{field}");
        self.scratch().insert(key, json!(text));
        Vec::new()
    }

    /// "Send VCP" (SD5): `set-vcp` with `parseInt` of each box (`0x10` is
    /// hex, `16` decimal; NaN becomes `null`) and `raw: false`.
    pub fn send_manual_vcp(&mut self, monitor: &Value) -> Vec<Message> {
        let key = str_field(monitor, "key").unwrap_or_default().to_owned();
        let parse = |text: String| parse_int(&text).map_or(Value::Null, |v| json!(v));
        let code = parse(self.manual_vcp_text(&key, "code"));
        let value = parse(self.manual_vcp_text(&key, "value"));
        let id = monitor.get("id").cloned().unwrap_or(Value::Null);
        vec![message(
            "set-vcp",
            json!({ "monitor": id, "code": code, "value": value, "raw": false }),
        )]
    }

    /// `setHDRMonitor` (SD16): `hdrDisplays[key]` set and the whole map
    /// saved.
    pub fn set_hdr_display(&mut self, monitor: &Value, on: bool, now: Instant) -> Vec<Message> {
        let mut map = match self.setting("hdrDisplays") {
            Some(Value::Object(m)) => m.clone(),
            _ => serde_json::Map::new(),
        };
        let key = jsx_text(monitor.get("key"));
        map.insert(key, Value::Bool(on));
        self.set_setting("hdrDisplays", Value::Object(map), now)
    }

    /// The safety card's text (SD13), when safety mode is on.
    pub fn ddc_safety_text(&self) -> Option<String> {
        let status = self.ddc_safety()?;
        let stage = status
            .get("stage")
            .filter(|s| truthy(Some(s)))
            .map_or_else(|| "DDC/CI detection".to_owned(), |s| template_text(Some(s)));
        let monitor = status
            .get("monitor")
            .filter(|m| truthy(Some(m)))
            .map(|m| format!(" for {}", template_text(Some(m))))
            .unwrap_or_default();
        Some(format!(
            "A monitor worker stopped during {stage}{monitor}. Automatic detection is using the safer Fast method."
        ))
    }
}

/// A display block (SD3 to SD5).
fn display_block(ui: &mut Ui, monitor: &Value) -> AnyElement {
    let look = ui.look;
    let key = str_field(monitor, "key").unwrap_or_default().to_owned();
    let subtitle = div()
        .flex()
        .flex_row()
        .mt(px(19.0))
        .mb(px(10.0))
        .text_size(px(18.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .font_family(look.icon_font)
                .font_weight(FontWeight::NORMAL)
                .text_size(px(22.0))
                .child("\u{E7F4}"),
        )
        .child(div().ml(px(10.0)).child(jsx_text(monitor.get("name"))));

    let mut lines = div().flex().flex_col().my(px(14.0));
    for line in ui.model().debug_details(monitor) {
        let mut row = div()
            .flex()
            .flex_row()
            .child(div().flex_none().child(format!("{}: ", line.label)))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::BOLD)
                    .child(description(line.value)),
            );
        if let Some((glyph, ok)) = line.glyph {
            row = row.child(
                div()
                    .ml(px(4.0))
                    .font_family(look.icon_font)
                    .text_color(rgb(if ok { 0x008000 } else { 0xff0000 }))
                    .child(glyph),
            );
        }
        lines = lines.child(row);
    }

    let mut block = div().flex().flex_col().child(subtitle).child(lines);
    let slider_row = |icon: AnyElement, slider: AnyElement, level: f64| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .my(px(4.0))
            .child(
                // `.feature-icon`: as wide as its 28 px glyph or text
                div()
                    .flex_none()
                    .pr(px(18.0))
                    .flex()
                    .justify_center()
                    .child(icon),
            )
            .child(div().flex_1().min_w_0().child(slider))
            .child(
                div()
                    .flex_none()
                    .w(px(40.0))
                    .ml(px(10.0))
                    .child(format!("{}", crate::json::js_round(level))),
            )
            .into_any_element()
    };
    let icon = |glyph: &'static str, font: bool| {
        div()
            .text_size(px(28.0))
            .line_height(px(37.0))
            .when(font, |d| d.font_family(look.icon_font))
            .child(glyph)
            .into_any_element()
    };
    let sliders = ui.model().debug_sliders(monitor);
    let mut pending_manual = true;
    for (slider, min, max) in sliders {
        // The manual row sits after the power slider, before gamma (SD5)
        if pending_manual && matches!(slider, DebugSlider::Gamma | DebugSlider::Sdr) {
            pending_manual = false;
            block = block.child(manual_vcp(ui, monitor));
        }
        let level = ui.win.model.debug_slider_level(monitor, slider);
        let target = monitor.clone();
        let id = format!("debug.{key}.{}", slider.id());
        let label = format!("{} {}", slider.id(), jsx_text(monitor.get("name")));
        let on_change =
            move |m: &mut SettingsModel, value, _| m.move_debug_slider(&target, slider, value);
        // Fix (checklist SD4): dragging the power slider wrote every power
        // state on the way (standby, suspend, off). It now writes once, where
        // the drag ends.
        let element = if slider == DebugSlider::Power {
            ui.slider_on_release(&id, level, min, max, label, on_change)
        } else {
            ui.slider(&id, level, min, max, label, on_change)
        };
        let glyph = match slider {
            DebugSlider::Brightness => icon("\u{E706}", true),
            DebugSlider::Contrast => icon("\u{E793}", true),
            DebugSlider::Volume => icon("\u{E767}", true),
            DebugSlider::Power => icon("\u{E7E8}", true),
            DebugSlider::Gamma => icon("\u{3B3}", false),
            DebugSlider::Sdr => icon("SDR", false),
        };
        block = block.child(slider_row(glyph, element, level));
    }
    block.into_any_element()
}

/// The manual VCP row (SD5).
fn manual_vcp(ui: &mut Ui, monitor: &Value) -> AnyElement {
    let key = str_field(monitor, "key").unwrap_or_default().to_owned();
    let mut boxes = Vec::new();
    for (field, placeholder) in [("code", "VCP code"), ("value", "Value")] {
        let text = ui.win.model.manual_vcp_text(&key, field);
        let k = key.clone();
        let input = ui.text_input_min(
            &format!("debug.{key}.vcp.{field}"),
            &text,
            placeholder,
            placeholder,
            0.0,
            move |m, text, _| m.type_manual_vcp(&k, field, text),
        );
        boxes.push(div().w(px(150.0)).child(input).into_any_element());
    }
    let target = monitor.clone();
    let send = ui.button(
        format!("debug.{key}.vcp.send"),
        "Send VCP",
        false,
        move |m, _| m.send_manual_vcp(&target),
    );
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .my(px(6.0))
        .children(boxes)
        .child(send)
        .into_any_element()
}

/// A card with a toggle (SD10, SD14, SD15, SD18 to SD20).
fn toggle_row(ui: &mut Ui, key: &str, title: &str, desc: &str) -> AnyElement {
    let toggle = ui.toggle(key, title, false);
    let row = Row::new(format!("debug.{key}"))
        .title(title.to_owned())
        .description(desc.to_owned())
        .input(toggle);
    ui.row(row)
}

/// A card with a number box saved as text (SD17).
fn number_row(ui: &mut Ui, key: &str, title: &str, desc: &str) -> AnyElement {
    let value = number_box_text(ui.model().setting(key));
    let setting = key.to_owned();
    let input = ui.number_input(
        &format!("debug.{key}"),
        &value,
        title,
        move |m, text, now| m.set_setting(&setting, json!(text), now),
    );
    let row = Row::new(format!("debug.{key}"))
        .title(title.to_owned())
        .description(desc.to_owned())
        .input(input);
    ui.row(row)
}

/// A preformatted JSON dump.
fn json_dump(value: &Value, font: &'static str) -> AnyElement {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    div()
        .my(px(14.0))
        .font_family(font)
        .text_size(px(12.0))
        .child(description(text))
        .into_any_element()
}

pub fn render(ui: &mut Ui) -> Vec<AnyElement> {
    let mut rows = Vec::new();

    // SD2: `full-refresh` with no payload (MS18)
    let refresh = ui.button("debug.refresh", "Refresh Monitors", false, |m, _| {
        m.send("full-refresh", Value::Null)
    });
    let clear = ui.button("debug.cache", "Clear Cache", false, |m, _| {
        m.send("flush-vcp-cache", Value::Null)
    });
    let buttons = div()
        .flex()
        .flex_row()
        .gap(px(6.0))
        .child(refresh)
        .child(clear);
    // SD3: one block per display, in the child's description as React had it
    let monitors: Vec<Value> = ui.model().monitor_list().into_iter().cloned().collect();
    let mut blocks = div().flex().flex_col();
    if monitors.is_empty() {
        blocks = blocks.child(
            div()
                .mb(px(38.0))
                .child(description(ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS"))),
        );
    }
    for monitor in &monitors {
        blocks = blocks.child(display_block(ui, monitor));
    }
    let child = ui.child(ChildRow::new().description_element(blocks));
    let row = Row::new("debug.displays")
        .title("All Displays")
        .force_expandable()
        .input(buttons)
        .child(child);
    rows.push(ui.row(row));

    // SD7
    let button = ui.button("debug.report", "Generate Report", false, |m, _| {
        m.send("save-report", Value::Null)
    });
    let row = Row::new("debug.report")
        .title("Save Report")
        .description(
            "Save a text file with information about your monitors and settings for debugging.",
        )
        .input(button);
    rows.push(ui.row(row));

    // SD8
    let open = ui.button("debug.open-settings", "Open Settings", false, |m, _| {
        m.send("open-settings-file", Value::Null)
    });
    let dump = json_dump(ui.model().settings(), "Cascadia Code");
    let child = ui.child(ChildRow::new().content(dump));
    let path = ui.model().app().settings_path.clone();
    let row = Row::new("debug.settings")
        .title("Settings")
        .description(path)
        .force_expandable()
        .input(open)
        .child(child);
    rows.push(ui.row(row));

    // SD9
    let all = Value::Object(ui.model().monitors().clone());
    let dump = json_dump(&all, "Consolas");
    let child = ui.child(ChildRow::new().content(dump));
    let row = Row::new("debug.raw")
        .title("Raw Monitor Data")
        .force_expandable()
        .child(child);
    rows.push(ui.row(row));

    let first = ui.section(None, rows);
    let mut rows = Vec::new();

    // SD10
    rows.push(toggle_row(ui, "isDev", "Dev Mode", ""));

    // SD11
    let mut children = Vec::new();
    for (key, title) in [
        ("udpEnabled", "Enable UDP server"),
        ("udpRemote", "Enable UDP commands outside of localhost"),
    ] {
        let toggle = ui.toggle(key, title, false);
        children.push(ui.child(ChildRow::new().title(title).input(toggle)));
    }
    let port = number_box_text(ui.model().setting("udpPortStart"));
    let title = "Default port for UDP commands";
    let input = ui.number_input("debug.udpPortStart", &port, title, |m, text, now| {
        m.set_setting("udpPortStart", json!(text), now)
    });
    children.push(ui.child(ChildRow::new().title(title).input(input)));
    let active = template_text(ui.model().setting("udpPortActive"));
    children.push(ui.child(ChildRow::new().title(format!("Active port: {active}"))));
    let udp_key = template_text(ui.model().setting("udpKey"));
    children.push(ui.child(ChildRow::new().title(format!("UDP key: {udp_key}"))));
    let row = Row::new("debug.udp")
        .title("UDP Server")
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    // SD12: effects as SG15
    let choices = vec![
        Choice::new("auto", "Auto"),
        Choice::new("fast", "Fast"),
        Choice::new("accurate", "Accurate"),
        Choice::new("no-validation", "No validation"),
        Choice::new("legacy", "Legacy (v1.15.4 behavior)"),
    ];
    let method = ui.model().select_value("preferredDDCCIMethod", "auto");
    let select = ui.select(
        "debug.ddcMethod",
        choices,
        &method,
        "DDC/CI Scanning Mode",
        |m, v, now| m.set_setting("preferredDDCCIMethod", json!(v), now),
    );
    let last = template_text(ui.model().setting("lastDetectedDDCCIMethod"));
    let row = Row::new("debug.ddcMethod")
        .title("DDC/CI Scanning Mode")
        .description(format!("Last test result: {last}"))
        .input(select);
    rows.push(ui.row(row));

    // SD13: the button says "Accurate" but the host saves "auto" (kept)
    if let Some(text) = ui.model().ddc_safety_text() {
        let button = ui.button(
            "debug.retryDDC",
            "Retry Accurate Validation",
            true,
            |m, _| m.send("retry-ddc-validation", Value::Null),
        );
        let row = Row::new("debug.ddcSafety")
            .title("DDC/CI safety mode is active")
            .description(text)
            .input(button);
        rows.push(ui.row(row));
    }

    // SD14, SD15
    rows.push(toggle_row(
        ui,
        "useSoftwareBrightnessFallback",
        "Gamma ramp fallback",
        "Adjust brightness with the display's gamma ramp when no hardware brightness control (DDC/CI, WMI) is available. This dims the image instead of the backlight.",
    ));
    rows.push(toggle_row(
        ui,
        "useRustDDCCI",
        "Rust DDC/CI module (beta)",
        "Use the Rust version of the DDC/CI module, which finds displays and changes their brightness. Changing this restarts display detection. If the Rust module can't load, the current module is used.",
    ));
    rows.push(toggle_row(
        ui,
        "useRustMonitorWorker",
        "Rust monitor worker (beta)",
        "Use the Rust version of the background worker that finds displays and changes their brightness. Changing this restarts display detection. If the Rust worker can't start, the current worker is used.",
    ));

    // SD16: translated
    let children = per_display_rows(
        ui,
        "debug.hdrDisplays",
        |m, monitor| {
            let key = jsx_text(monitor.get("key"));
            truthy(m.per_display("hdrDisplays", &key))
        },
        |m, monitor, on, now| m.set_hdr_display(monitor, on, now),
    );
    let row = Row::new("debug.hdrDisplays")
        .title(ui.t("SETTINGS_MONITORS_HDR_DISPLAYS_TITLE"))
        .description(ui.t("SETTINGS_MONITORS_HDR_DISPLAYS_DESC"))
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    // SD17: saved as text
    for (key, title, desc) in [
        (
            "idleRestoreSeconds",
            "Idle restore time",
            "How long (in seconds) after going idle to rescan displays and apply last known brightness.",
        ),
        (
            "wakeRestoreSeconds",
            "Wake restore time",
            "How long (in seconds) after waking from sleep to rescan displays and apply last known brightness.",
        ),
        (
            "hardwareRestoreSeconds",
            "Hardware change time",
            "How long (in seconds) after detecting a hardware change to rescan displays and apply last known brightness.",
        ),
        (
            "checkVCPWaitMS",
            "VCP read delay",
            "How long (in miliseconds) to delay returning a VCP code value. This can help some displays not return random errors.",
        ),
        (
            "scrollFlyoutAmount",
            "Flyout scroll amount",
            "How large of steps to take when scrolling over a slider.",
        ),
    ] {
        rows.push(number_row(ui, key, title, desc));
    }

    // SD18 to SD20. "Disable theme update detection" is SG19's setting,
    // uninverted; "Reload tray icon…" saves `reloadTray`, which the host
    // doesn't read (SD20, kept)
    for (key, title, desc) in [
        (
            "disableThemeChanges",
            "Disable theme update detection",
            "Prevent the app from detecting theme/wallpaper changes from Windows. This may help if a 3rd party app is frequently changing the theme, increasing CPU usage.",
        ),
        ("restartOnWake", "Restart app on wake", ""),
        (
            "disableAutoRefresh",
            "Disable Auto Refresh",
            "Prevent last known brightness from read after certain hardware/user events.",
        ),
        ("useWin32Event", "Use Win32 hardware events", ""),
        ("useElectronEvents", "Use Electron hardware events", ""),
        ("useWmDisplayChangeEvent", "Use WM_DISPLAYCHANGE events", ""),
        ("useScMonitorPowerEvent", "Use SC_MONITORPOWER events", ""),
        (
            "useGuidPresenceEvent",
            "Use GUID_SESSION_USER_PRESENCE events",
            "",
        ),
        (
            "useGuidBrightnessEvent",
            "Use GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS events",
            "",
        ),
        ("reloadTray", "Reload tray icon on hardware events", ""),
        ("reloadFlyout", "Reload flyout panel on hardware events", ""),
        (
            "logging",
            "Save logs to file",
            "Write a log file each session for troubleshooting. The last few sessions are kept in the app's data folder.",
        ),
        ("showConsole", "Show console window (requires restart)", ""),
        ("useTaskbarRegistry", "Use Taskbar Registry", ""),
        (
            "disableMouseEvents",
            "Disable Mouse Events (requires restart)",
            "",
        ),
    ] {
        rows.push(toggle_row(ui, key, title, desc));
    }

    vec![first, ui.section(Some("Other".to_owned()), rows)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::model::AppInfo;

    /// The first monitor list a recorded worker session sent (later ones
    /// close the laptop's lid).
    fn recorded(session: &str) -> Value {
        let path = format!(
            "{}/../../fixtures/worker/{session}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        file["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e.get("out"))
            .find(|out| out["type"] == "refreshMonitors")
            .unwrap()["monitors"]
            .clone()
    }

    fn model() -> (SettingsModel, Value, Value) {
        let mut m = SettingsModel::new(
            AppInfo::default(),
            json!({ "names": {}, "monitorFeaturesSettings": {}, "hdrDisplays": {} }),
            Value::Null,
        );
        let monitors = recorded("fake-laptop");
        m.host_event("monitors-updated", &monitors, Instant::now());
        let laptop = monitors["4&2b1&0&UID8388688"].clone();
        let ddc = monitors["4&1&0&UID2"].clone();
        (m, laptop, ddc)
    }

    fn value_of<'a>(lines: &'a [DetailLine], label: &str) -> &'a str {
        &lines.iter().find(|l| l.label == label).unwrap().value
    }

    #[test]
    fn details_of_a_ddc_display() {
        // SD3
        let (m, laptop, ddc) = model();
        let lines = m.debug_details(&ddc);
        assert_eq!(value_of(&lines, "Name"), "Fake FAK0002");
        assert_eq!(value_of(&lines, "Internal Name"), "FAK0002");
        assert_eq!(value_of(&lines, "Communication Method"), "DDC/CI (HL)");
        assert_eq!(value_of(&lines, "Current Brightness"), "40");
        assert_eq!(value_of(&lines, "Max Brightness"), "100");
        assert_eq!(value_of(&lines, "Brightness Normalization"), "0 - 100");
        assert_eq!(value_of(&lines, "HDR"), "Unsupported");
        assert!(value_of(&lines, "Features").starts_with("{\"0x10\":[40,100,0]"));
        assert_eq!(value_of(&lines, "Order"), "0");
        assert_eq!(value_of(&lines, "Connection Type"), "displayport_external");
        // A path, no gamma feature on
        assert_eq!(value_of(&lines, "Gamma Level"), "Not read");

        let lines = m.debug_details(&laptop);
        assert_eq!(value_of(&lines, "Communication Method"), "WMI");
        assert_eq!(value_of(&lines, "Max Brightness"), "Not supported");
        assert_eq!(value_of(&lines, "Features"), "Unsupported");
        assert_eq!(value_of(&lines, "Raw Brightness"), "60");
    }

    #[test]
    fn gamma_level_states() {
        let (mut m, _, ddc) = model();
        let mut no_path = ddc.clone();
        no_path.as_object_mut().unwrap().remove("path");
        assert_eq!(m.gamma_level(&no_path), "Unsupported");
        m.apply_local("useSoftwareBrightnessFallback", json!(true));
        assert_eq!(m.gamma_level(&ddc), "Read failed");
        let mut read = ddc.clone();
        read["gammaBrightness"] = json!(71.6);
        assert_eq!(m.gamma_level(&read), "72");
    }

    #[test]
    fn sliders_send_scaled_values() {
        // SD4
        let (mut m, laptop, ddc) = model();
        let kinds: Vec<DebugSlider> = m.debug_sliders(&ddc).iter().map(|s| s.0).collect();
        use DebugSlider::*;
        assert_eq!(kinds, [Brightness, Contrast, Volume, Power, Gamma, Sdr]);
        assert_eq!(m.debug_sliders(&ddc)[3].2, 5.0);
        assert_eq!(
            m.debug_sliders(&laptop)
                .iter()
                .map(|s| s.0)
                .collect::<Vec<_>>(),
            [Gamma, Sdr]
        );

        assert_eq!(m.debug_slider_level(&ddc, Brightness), 40.0);
        assert_eq!(m.debug_slider_level(&ddc, Power), 1.0);
        assert_eq!(m.debug_slider_level(&ddc, Sdr), 0.0);
        assert_eq!(m.debug_slider_level(&ddc, Gamma), 100.0);

        let id = ddc["id"].clone();
        let sent = m.move_debug_slider(&ddc, Brightness, 70.0);
        assert_eq!(
            sent[0].data,
            json!({ "monitor": id, "code": 16, "value": 70, "raw": false })
        );
        assert_eq!(m.debug_slider_level(&ddc, Brightness), 70.0);
        let sent = m.move_debug_slider(&ddc, Contrast, 30.0);
        assert_eq!(sent[0].data["code"], json!(18));
        assert_eq!(sent[0].data["raw"], json!(true));
        assert_eq!(sent[0].data["value"], json!(30));
        let sent = m.move_debug_slider(&ddc, Volume, 50.0);
        assert_eq!(sent[0].channel, "set-volume");
        assert_eq!(sent[0].data["value"], json!(50));
        let sent = m.move_debug_slider(&ddc, Power, 4.0);
        assert_eq!(sent[0].data["code"], json!(214));
        let sent = m.move_debug_slider(&ddc, Gamma, 40.0);
        assert_eq!(sent[0].channel, "set-gamma-brightness");
        let sent = m.move_debug_slider(&ddc, Sdr, 20.0);
        assert_eq!(sent[0].data, json!({ "monitor": id, "value": 20 }));
    }

    #[test]
    fn volume_follows_the_display() {
        let (mut m, _, mut ddc) = model();
        assert_eq!(m.debug_slider_level(&ddc, DebugSlider::Volume), 20.0);
        m.move_debug_slider(&ddc, DebugSlider::Volume, 60.0);
        assert_eq!(m.debug_slider_level(&ddc, DebugSlider::Volume), 60.0);
        ddc["features"]["0x62"] = json!([35, 100]);
        assert_eq!(m.debug_slider_level(&ddc, DebugSlider::Volume), 35.0);
        // Brightness doesn't follow
        m.move_debug_slider(&ddc, DebugSlider::Brightness, 10.0);
        ddc["features"]["0x10"] = json!([80, 100, 0]);
        assert_eq!(m.debug_slider_level(&ddc, DebugSlider::Brightness), 10.0);
    }

    #[test]
    fn manual_vcp_parses_like_parse_int() {
        // SD5
        let (mut m, _, ddc) = model();
        let key = ddc["key"].as_str().unwrap().to_owned();
        m.type_manual_vcp(&key, "code", "0x10");
        m.type_manual_vcp(&key, "value", "50abc");
        let sent = m.send_manual_vcp(&ddc);
        assert_eq!(
            sent[0].data,
            json!({ "monitor": ddc["id"], "code": 16, "value": 50, "raw": false })
        );
        m.type_manual_vcp(&key, "code", "x");
        assert_eq!(m.send_manual_vcp(&ddc)[0].data["code"], Value::Null);
    }

    #[test]
    fn hdr_displays_keep_the_others() {
        // SD16
        let (mut m, laptop, ddc) = model();
        let t0 = Instant::now();
        m.set_hdr_display(&laptop, true, t0);
        m.set_hdr_display(&ddc, false, t0);
        let sent = m.flush(t0 + std::time::Duration::from_secs(1));
        assert_eq!(
            sent[0].data["newSettings"]["hdrDisplays"],
            json!({ "4&2b1&0&UID8388688": true, "4&1&0&UID2": false })
        );
    }

    #[test]
    fn safety_text() {
        // SD13
        let (mut m, _, _) = model();
        assert!(m.ddc_safety_text().is_none());
        let now = Instant::now();
        m.host_event(
            "ddc-safety-status",
            &json!({ "stage": "", "monitor": "DELL" }),
            now,
        );
        assert_eq!(
            m.ddc_safety_text().unwrap(),
            "A monitor worker stopped during DDC/CI detection for DELL. Automatic detection is using the safer Fast method."
        );
        m.host_event(
            "ddc-safety-status",
            &json!({ "stage": "capabilities" }),
            now,
        );
        assert!(
            m.ddc_safety_text()
                .unwrap()
                .contains("during capabilities.")
        );
    }

    #[test]
    fn text_like_javascript() {
        assert_eq!(template_text(None), "undefined");
        assert_eq!(template_text(Some(&json!(14715))), "14715");
        assert_eq!(jsx_text(Some(&json!(true))), "");
        assert_eq!(number_box_text(Some(&json!("20"))), "20");
        assert_eq!(number_box_text(None), "");
    }
}
