//! Monitor Settings (checklist SM1 to SM16), from the `monitors` page of
//! `SettingsWindow.jsx`: the display info blocks, the update rate, the
//! per-display lists (hide, gamma, extend minimum, SDR), renaming,
//! reordering and the min/max normalisation with calibration points.
//!
//! Also the pieces the DDC/CI Features page shares: the per-display switch
//! list ([`display_switches`]) and a text box that commits on blur or Enter
//! ([`text_box`]).

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, Entity, Focusable as _, FontWeight, SharedString, Subscription, div, px, rgb,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::tooltip::Tooltip;
use serde_json::{Map, Value, json};

use crate::json::{number, parse_int, str_field, truthy};
use crate::model::Message;
use crate::motion;
use crate::settings::controls::reorder::move_item;
use crate::settings::controls::{ChildRow, Choice, Row};
use crate::settings::model::{SettingsModel, change, display_level, value_text};
use crate::settings::window::{DISPLAYS_IN, SettingsWindow, Ui};

/// The monitor glyph before each display's name.
pub(super) const MONITOR_GLYPH: &str = "\u{E7F4}";

/// `EXTEND_MINIMUM_BREAKPOINT_DEFAULT`, `_MIN` and `_MAX` (SM12).
pub const BREAKPOINT_DEFAULT: i64 = 20;
pub const BREAKPOINT_MIN: i64 = 5;
pub const BREAKPOINT_MAX: i64 = 90;

/// A whole number as JavaScript would keep it (`5`, not `5.0`).
pub(super) fn num(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

/// A value put into a string with `+` or a template: `undefined` and
/// `null` written out.
fn js_text(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_owned(),
        Some(Value::Null) => "null".to_owned(),
        Some(v) => value_text(Some(v)),
    }
}

/// `monitor.key` as an object key: a missing key is `"undefined"`.
pub(super) fn monitor_key(monitor: &Value) -> String {
    str_field(monitor, "key").unwrap_or("undefined").to_owned()
}

/// The communication method line of an info block (SM3).
#[derive(Debug, Clone, PartialEq)]
pub struct Method {
    /// "DDC/CI", "WMI", … (not translated).
    pub label: String,
    /// A green tick (`E73D`), else a red cross (`EB90`).
    pub ok: bool,
}

/// What a display's info block says (SM2, SM3).
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    /// The subtitle: the hardware name.
    pub title: String,
    pub name: String,
    pub internal_name: String,
    pub method: Method,
    pub brightness: String,
    pub max_brightness: String,
    pub normalization: String,
    pub hdr: String,
}

/// `getDebugMonitorType` (SM3).
pub fn method(kind: Option<&str>) -> Method {
    let (label, ok) = match kind {
        Some("none") => ("None".to_owned(), false),
        Some("ddcci") => ("DDC/CI".to_owned(), true),
        Some("ddcci-hl") => ("DDC/CI (HL)".to_owned(), true),
        Some("wmi") => ("WMI".to_owned(), true),
        Some("software") => ("Software (Gamma)".to_owned(), true),
        Some("studio-display") => ("Studio Display".to_owned(), true),
        other => (format!("Unknown ({})", other.unwrap_or("undefined")), false),
    };
    Method { label, ok }
}

/// Which of a remap's bounds a slider moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    Min,
    Max,
}

impl SettingsModel {
    /// `monitorNameChange` (SM7): the display's new name, kept here and
    /// sent with every other name.
    pub fn rename_monitor(&mut self, monitor_id: &str, name: &str, now: Instant) -> Vec<Message> {
        let mut names = match self.setting("names") {
            Some(Value::Object(map)) => map.clone(),
            _ => Map::new(),
        };
        names.insert(monitor_id.to_owned(), Value::String(name.to_owned()));
        let names = Value::Object(names);
        self.apply_local("names", names.clone());
        self.send_settings(change("names", names), now)
    }

    /// `onDragEnd` (SM8, SM9): the adjustable displays, by `order`, with the
    /// one at `from` moved to `to`. Each gets its new `order` here, and the
    /// ids in that order are sent as `order`.
    pub fn reorder_monitors(&mut self, from: usize, to: usize, now: Instant) -> Vec<Message> {
        let mut ids: Vec<String> = self
            .sorted_adjustable_monitors()
            .into_iter()
            .map(|m| str_field(m, "id").unwrap_or_default().to_owned())
            .collect();
        if from >= ids.len() || to >= ids.len() || from == to {
            return Vec::new();
        }
        move_item(&mut ids, from, to);
        for monitor in self.monitors_mut().values_mut() {
            let id = monitor
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if let Some(index) = ids.iter().position(|i| i == id) {
                monitor["order"] = json!(index);
            }
        }
        self.send_settings(change("order", json!(ids)), now)
    }

    /// The displays as a list of owned values, for page code that changes
    /// the model while drawing them.
    pub fn monitor_values(&self) -> Vec<Value> {
        self.monitor_list().into_iter().cloned().collect()
    }

    /// `setHideMonitor`, `setGammaMonitor`, `setSDRMonitor`,
    /// `setExtendMinimumMonitor`, `setDDCBlockedMonitor` (SM5, SM10, SM11,
    /// SM13, SF20): `setting` (an object by display) with `key` set, saved
    /// whole with `setSetting`.
    pub fn set_per_display(
        &mut self,
        setting: &str,
        key: &str,
        value: Value,
        now: Instant,
    ) -> Vec<Message> {
        let mut map = match self.setting(setting) {
            Some(Value::Object(map)) => map.clone(),
            _ => Map::new(),
        };
        map.insert(key.to_owned(), value);
        self.set_setting(setting, Value::Object(map), now)
    }

    /// `getExtendMinimumBreakpoint` (SM12): the saved breakpoint, 20 when
    /// there is none.
    pub fn extend_minimum_breakpoint(&self, key: &str) -> Value {
        self.per_display("extendMinimumBreakpoints", key)
            .cloned()
            .unwrap_or(json!(BREAKPOINT_DEFAULT))
    }

    /// `setExtendMinimumBreakpoint` (SM12): the box's text read as a whole
    /// number (zero, negative or not a number is 20), held to 5..90, saved
    /// only if it changed.
    pub fn commit_extend_minimum_breakpoint(
        &mut self,
        key: &str,
        text: &str,
        now: Instant,
    ) -> Vec<Message> {
        let parsed = parse_int(text).filter(|p| *p > 0);
        let breakpoint = parsed
            .unwrap_or(BREAKPOINT_DEFAULT)
            .clamp(BREAKPOINT_MIN, BREAKPOINT_MAX);
        let current = parse_int(&value_text(Some(&self.extend_minimum_breakpoint(key))));
        if current == Some(breakpoint) {
            return Vec::new();
        }
        self.set_per_display("extendMinimumBreakpoints", key, json!(breakpoint), now)
    }

    /// What a display's info block says (SM2, SM3).
    pub fn monitor_info(&self, monitor: &Value) -> MonitorInfo {
        let kind = str_field(monitor, "type");
        let not_supported = || self.t("GENERIC_NOT_SUPPORTED");
        let mut brightness = match monitor.get("brightness") {
            None | Some(Value::Null) => String::new(),
            Some(v) => display_level(v),
        };
        let mut max = value_text(monitor.get("brightnessMax"));
        if kind == Some("ddcci") && !truthy(monitor.get("brightnessType")) {
            brightness = "???".to_owned();
            max = "???".to_owned();
        }
        let high_level = truthy(
            monitor
                .get("highLevelSupported")
                .and_then(|h| h.get("brightness")),
        );
        let method_kind = if kind == Some("ddcci") && high_level {
            Some("ddcci-hl")
        } else {
            kind
        };
        let internal_name = monitor
            .get("hwid")
            .and_then(|h| h.get(1))
            .map(|v| value_text(Some(v)))
            .unwrap_or_default();
        MonitorInfo {
            title: str_field(monitor, "name").unwrap_or_default().to_owned(),
            name: self.monitor_name(monitor),
            internal_name,
            method: method(method_kind),
            brightness: if kind == Some("none") {
                not_supported()
            } else {
                brightness
            },
            max_brightness: if kind != Some("ddcci") && kind != Some("software") {
                not_supported()
            } else {
                max
            },
            normalization: if kind == Some("none") {
                not_supported()
            } else {
                format!(
                    "{} - {}",
                    js_text(monitor.get("min")),
                    js_text(monitor.get("max"))
                )
            },
            hdr: self.t(match str_field(monitor, "hdr") {
                Some("active") => "GENERIC_ACTIVE",
                Some("supported") => "GENERIC_SUPPORTED",
                _ => "GENERIC_UNSUPPORTED",
            }),
        }
    }

    /// `remaps` as an object (React's `settings.remaps || {}`).
    fn remaps(&self) -> Map<String, Value> {
        match self.setting("remaps") {
            Some(Value::Object(map)) => map.clone(),
            _ => Map::new(),
        }
    }

    /// The Min and Max sliders' levels (SM15): `remaps[id]`, else
    /// `remaps[name]` (older files), else 0 and 100.
    pub fn remap_bounds(&self, monitor: &Value) -> (f64, f64) {
        let remaps = self.remaps();
        let id = str_field(monitor, "id").unwrap_or("undefined");
        let name = str_field(monitor, "name").unwrap_or("undefined");
        match remaps.get(id).or_else(|| remaps.get(name)) {
            Some(remap) => (number(remap.get("min")), number(remap.get("max"))),
            None => (0.0, 100.0),
        }
    }

    /// `minMaxChanged` (SM15): one bound moved, the other pushed to keep
    /// them 10 apart, the whole `remaps` saved. Keyed by id only: a display
    /// with only a name-keyed remap starts from 0 and 100 (a bug kept as
    /// today, SM15).
    pub fn change_remap_bound(
        &mut self,
        monitor_id: &str,
        bound: Bound,
        value: f64,
        now: Instant,
    ) -> Vec<Message> {
        let mut remaps = self.remaps();
        let remap = remaps
            .entry(monitor_id.to_owned())
            .or_insert_with(|| json!({ "min": 0, "max": 100, "calibration": [] }));
        if !remap.is_object() {
            *remap = json!({});
        }
        // NaN for a missing bound, so the comparisons fail as in JavaScript
        let mut min = number(remap.get("min"));
        let mut max = number(remap.get("max"));
        let (mut set_min, mut set_max) = (false, false);
        match bound {
            Bound::Min => {
                min = value;
                set_min = true;
                if min > max - 10.0 {
                    max = min + 10.0;
                    set_max = true;
                }
                if max > 100.0 {
                    max = 100.0;
                    set_max = true;
                }
                if min > max - 10.0 {
                    min = max - 10.0;
                }
            }
            Bound::Max => {
                max = value;
                set_max = true;
                if min > max - 10.0 {
                    min = max - 10.0;
                    set_min = true;
                }
                if min < 0.0 {
                    min = 0.0;
                    set_min = true;
                }
                if min > max - 10.0 {
                    max = min + 10.0;
                }
            }
        }
        if set_min {
            remap["min"] = num(min);
        }
        if set_max {
            remap["max"] = num(max);
        }
        self.set_setting("remaps", Value::Object(remaps), now)
    }

    /// A display's calibration points as `(input, output)` (SM16), read by
    /// id only.
    pub fn calibration_points(&self, monitor_id: &str) -> Vec<(f64, f64)> {
        let remaps = self.remaps();
        let Some(Value::Array(points)) = remaps.get(monitor_id).and_then(|r| r.get("calibration"))
        else {
            return Vec::new();
        };
        points
            .iter()
            .map(|p| (number(p.get("input")), number(p.get("output"))))
            .collect()
    }

    /// `addCalibrationPoint` (SM16): `{ input: 0, output: 100 }` added.
    pub fn add_calibration_point(&mut self, monitor_id: &str, now: Instant) -> Vec<Message> {
        let mut remaps = self.remaps();
        let remap = remaps
            .entry(monitor_id.to_owned())
            .or_insert_with(|| json!({ "min": 0, "max": 100, "calibration": [] }));
        let Value::Object(remap) = remap else {
            return Vec::new();
        };
        let points = remap.entry("calibration").or_insert_with(|| json!([]));
        if !points.is_array() {
            *points = json!([]);
        }
        if let Value::Array(points) = points {
            points.push(json!({ "input": 0, "output": 100 }));
        }
        self.set_setting("remaps", Value::Object(remaps), now)
    }

    /// `updateCalibrationPoint` (SM16): `field` (`input` or `output`) of
    /// point `index` set.
    pub fn update_calibration_point(
        &mut self,
        monitor_id: &str,
        index: usize,
        field: &str,
        value: f64,
        now: Instant,
    ) -> Vec<Message> {
        let mut remaps = self.remaps();
        let Some(point) = remaps
            .get_mut(monitor_id)
            .and_then(|r| r.get_mut("calibration"))
            .and_then(|c| c.get_mut(index))
            .filter(|p| p.is_object())
        else {
            return Vec::new();
        };
        point[field] = num(value);
        self.set_setting("remaps", Value::Object(remaps), now)
    }

    /// `deleteCalibrationPoint` (SM16).
    pub fn delete_calibration_point(
        &mut self,
        monitor_id: &str,
        index: usize,
        now: Instant,
    ) -> Vec<Message> {
        let mut remaps = self.remaps();
        let Some(Value::Array(points)) = remaps
            .get_mut(monitor_id)
            .and_then(|r| r.get_mut("calibration"))
        else {
            return Vec::new();
        };
        if index >= points.len() {
            return Vec::new();
        }
        points.remove(index);
        self.set_setting("remaps", Value::Object(remaps), now)
    }
}

// MARK: Shared pieces

/// A row per display with a switch saving `setting[key]`
/// (`getHideMonitors` and its kin). `key` is the display's key in the
/// setting; `notice` is a line under the name. With no displays at all, one
/// row says so.
pub(super) fn display_switches(
    ui: &mut Ui,
    setting: &'static str,
    monitors: &[Value],
    key: fn(&Value) -> String,
    notice: fn(&Ui, &Value) -> Option<String>,
) -> Vec<AnyElement> {
    if monitors.is_empty() {
        let none = ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS");
        return vec![ui.child(ChildRow::new().title(none))];
    }
    let mut rows = Vec::new();
    for monitor in monitors {
        let key = key(monitor);
        let name = ui.model().monitor_name(monitor);
        let checked = truthy(ui.model().per_display(setting, &key));
        let toggle_key = key.clone();
        let switch = ui.switch(
            &format!("{setting}.{key}"),
            checked,
            name.clone(),
            false,
            move |m, on, now| m.set_per_display(setting, &toggle_key, Value::Bool(on), now),
        );
        let mut row = ChildRow::new()
            .icon(MONITOR_GLYPH)
            .title(name)
            .input(switch);
        if let Some(text) = notice(ui, monitor) {
            row = row.description(text);
        }
        rows.push(ui.child(row));
    }
    rows
}

/// No line under a display's name.
pub(super) fn no_notice(_: &Ui, _: &Value) -> Option<String> {
    None
}

/// `getGammaHDRNotice` (SM10, SM11): gamma ramps don't apply in HDR.
fn gamma_hdr_notice(ui: &Ui, monitor: &Value) -> Option<String> {
    (str_field(monitor, "hdr") == Some("active"))
        .then(|| ui.t("SETTINGS_MONITORS_GAMMA_HDR_UNAVAILABLE"))
}

/// What happened in a [`text_box`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BoxEvent {
    /// The text was edited.
    Change,
    /// Enter, or (for boxes that commit on blur) focus left.
    Commit,
}

type BoxHandler = Rc<dyn Fn(&mut SettingsModel, BoxEvent, &str, Instant) -> Vec<Message>>;

struct TextBox {
    state: Entity<InputState>,
    placeholder: String,
    on_event: BoxHandler,
    _subscription: Subscription,
}

/// The [`text_box`]es, by id, and the one to focus when next drawn.
#[derive(Default)]
pub(super) struct TextBoxes {
    boxes: HashMap<String, TextBox>,
    focus: Option<String>,
}

impl TextBoxes {
    /// Focuses the box `id` when it is next drawn.
    pub(super) fn focus_next(&mut self, id: &str) {
        self.focus = Some(id.to_owned());
    }
}

/// How a [`text_box`] looks and acts.
pub(super) struct BoxSpec<'a> {
    pub id: &'a str,
    /// The saved value; the box shows it whenever it doesn't have focus.
    pub value: &'a str,
    pub placeholder: &'a str,
    pub label: String,
    pub disabled: bool,
    /// A fixed width; else the box fills its row.
    pub width: Option<f32>,
    /// Losing focus commits, and Enter commits and leaves the box (React's
    /// `onBlur` with `onKeyDown` Enter → `blur()`).
    pub commit_on_blur: bool,
}

/// A text box whose typing stays in the box until it is committed, for the
/// boxes React saved on blur or Enter (SM12, SF6, SF8) and the Add Feature
/// box (SF15). While it doesn't have focus it shows the saved value, so
/// input that wasn't saved goes back.
pub(super) fn text_box(
    ui: &mut Ui,
    spec: BoxSpec,
    on_event: impl Fn(&mut SettingsModel, BoxEvent, &str, Instant) -> Vec<Message> + 'static,
) -> AnyElement {
    let on_event: BoxHandler = Rc::new(on_event);
    let id = spec.id.to_owned();
    let commit_on_blur = spec.commit_on_blur;
    let exists = ui.page_state::<TextBoxes>().boxes.contains_key(&id);
    if !exists {
        let window = &mut *ui.window;
        let placeholder = spec.placeholder.to_owned();
        let value = spec.value.to_owned();
        let state = ui.cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value)
        });
        let key = id.clone();
        let subscription = ui.cx.subscribe_in(
            &state,
            ui.window,
            move |this: &mut SettingsWindow, state, event: &InputEvent, window, cx| {
                let event = match event {
                    InputEvent::Change => BoxEvent::Change,
                    InputEvent::PressEnter { .. } => BoxEvent::Commit,
                    InputEvent::Blur if commit_on_blur => BoxEvent::Commit,
                    _ => return,
                };
                let text = state.read(cx).value().to_string();
                let Some(handler) = this
                    .page_state::<TextBoxes>()
                    .boxes
                    .get(&key)
                    .map(|b| b.on_event.clone())
                else {
                    return;
                };
                let messages = handler(&mut this.model, event, &text, Instant::now());
                this.dispatch(messages, cx);
                if commit_on_blur
                    && event == BoxEvent::Commit
                    && state.read(cx).focus_handle(cx).is_focused(window)
                {
                    // React blurred the box on Enter; the commit above ran,
                    // so the second one from the blur finds nothing to save
                    window.blur(cx);
                }
            },
        );
        ui.page_state::<TextBoxes>().boxes.insert(
            id.clone(),
            TextBox {
                state,
                placeholder: spec.placeholder.to_owned(),
                on_event: on_event.clone(),
                _subscription: subscription,
            },
        );
    }
    let boxes = ui.page_state::<TextBoxes>();
    let focus_now = boxes.focus.as_deref() == Some(id.as_str());
    if focus_now {
        boxes.focus = None;
    }
    let text_box = boxes.boxes.get_mut(&id).expect("made above");
    text_box.on_event = on_event;
    let state = text_box.state.clone();
    let placeholder_changed = text_box.placeholder != spec.placeholder;
    if placeholder_changed {
        text_box.placeholder = spec.placeholder.to_owned();
    }
    let focused = state.read(ui.cx).focus_handle(ui.cx).is_focused(ui.window);
    let shown = state.read(ui.cx).value().to_string();
    if !focused && shown != spec.value {
        let value = spec.value.to_owned();
        state.update(ui.cx, |s, cx| s.set_value(value, ui.window, cx));
    }
    if placeholder_changed {
        let placeholder = spec.placeholder.to_owned();
        state.update(ui.cx, |s, cx| s.set_placeholder(placeholder, ui.window, cx));
    }
    if focus_now {
        let handle = state.read(ui.cx).focus_handle(ui.cx);
        ui.window.focus(&handle, ui.cx);
    }
    let look = ui.look;
    let focused = state.read(ui.cx).focus_handle(ui.cx).is_focused(ui.window);
    let input = Input::new(&state)
        .id(SharedString::from(format!("box-{id}")))
        .aria_label(spec.label)
        .disabled(spec.disabled)
        .bg(look.control_bg)
        .border_color(look.control_border)
        .w_full();
    let boxed = div().relative().child(input).when(look.windows11, |d| {
        d.child(crate::settings::controls::bottom_line(&look, focused))
    });
    match spec.width {
        Some(w) => boxed.w(px(w)).into_any_element(),
        None => boxed.w_full().into_any_element(),
    }
}

/// A label over a slider from 0 to 100, with its level beside it (the
/// `Slider` component with `name` or a `<label>`, `height="short"`).
pub(super) fn labelled_slider(
    ui: &mut Ui,
    id: &str,
    label: String,
    value: f64,
    on_change: impl Fn(&mut SettingsModel, f64, Instant) -> Vec<Message> + 'static,
) -> AnyElement {
    let shown = if value.is_finite() {
        display_level(&num(value.clamp(0.0, 100.0)))
    } else {
        String::new()
    };
    let slider_value = if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let slider = ui.slider(id, slider_value, 0.0, 100.0, label.clone(), on_change);
    div()
        .flex_1()
        .min_w(px(120.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(div().text_size(px(14.0)).child(label))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .child(div().flex_1().child(slider))
                // `.input--range[data-height="short"] .val`
                .child(
                    div()
                        .flex_none()
                        .w(px(32.0))
                        .text_size(px(16.0))
                        .child(shown),
                ),
        )
        .into_any_element()
}

/// A section subtitle (`sectionSubtitle`): the monitor glyph and a name,
/// 18 px semibold.
pub(super) fn subtitle(ui: &Ui, name: String) -> AnyElement {
    let look = ui.look;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        // The `<br />` before it: a 21 px line
        .mt(px(21.0))
        .mb(px(10.0))
        .text_size(px(18.0))
        .line_height(px(21.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .font_family(look.icon_font)
                .text_size(px(22.0))
                .font_weight(FontWeight::NORMAL)
                .child(MONITOR_GLYPH),
        )
        .child(div().min_w_0().child(name))
        .into_any_element()
}

// MARK: The page

/// One line of an info block: the label and the value in bold.
fn info_line(label: String, value: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0))
        .child(format!("{label}:"))
        .child(div().font_weight(FontWeight::BOLD).child(value))
        .into_any_element()
}

/// A display's info block (SM2, SM3), fading in as React's did.
fn info_block(ui: &mut Ui, monitor: &Value) -> AnyElement {
    let info = ui.model().monitor_info(monitor);
    let look = ui.look;
    let (glyph, colour) = if info.method.ok {
        ("\u{E73D}", rgb(0x008000))
    } else {
        ("\u{EB90}", rgb(0xff0000))
    };
    let method = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .child(info.method.label.clone())
        .child(
            div()
                .font_family(look.icon_font)
                .font_weight(FontWeight::NORMAL)
                .text_color(colour)
                .child(glyph),
        );
    let lines = vec![
        info_line(ui.t("SETTINGS_MONITORS_DETAILS_NAME"), info.name),
        info_line(
            ui.t("SETTINGS_MONITORS_DETAILS_INTERNAL_NAME"),
            info.internal_name,
        ),
        info_line(ui.t("SETTINGS_MONITORS_DETAILS_COMMUNICATION"), method),
        info_line(
            ui.t("SETTINGS_MONITORS_DETAILS_BRIGHTNESS"),
            info.brightness,
        ),
        info_line(
            ui.t("SETTINGS_MONITORS_DETAILS_MAX_BRIGHTNESS"),
            info.max_brightness,
        ),
        info_line(
            ui.t("SETTINGS_MONITORS_DETAILS_BRIGHTNESS_NORMALIZATION"),
            info.normalization,
        ),
        info_line(ui.t("SETTINGS_MONITORS_DETAILS_HDR"), info.hdr),
    ];
    let title = subtitle(ui, info.title);
    // `sliderFadeIn`: hidden for the first third of 0.4 s, then fading in
    div()
        .id(SharedString::from(format!(
            "monitors.info.{}",
            monitor_key(monitor)
        )))
        // As wide as its text, up to 320 px
        .max_w(px(320.0))
        .flex()
        .flex_col()
        .child(title)
        .child(
            div()
                // The paragraph's 14 px margin, which takes in the title's
                // 10 px one
                .mt(px(4.0))
                .mb(px(14.0))
                .text_size(px(14.0))
                .line_height(px(19.0))
                .text_color(look.text_mid)
                .children(lines),
        )
        // `sliderFadeIn`: hidden for the first third, then eased in, each
        // time the page appears
        .opacity({
            let t = ui.win.page_age().as_secs_f32() / DISPLAYS_IN.as_secs_f32();
            motion::ease(motion::stretch(t, 0.33, 1.0))
        })
        .into_any_element()
}

/// A display's Normalize Brightness card (SM14 to SM16).
fn normalize_card(ui: &mut Ui, monitor: &Value) -> AnyElement {
    let id = str_field(monitor, "id").unwrap_or("undefined").to_owned();
    let (min, max) = ui.model().remap_bounds(monitor);
    let min_id = id.clone();
    let min_slider = labelled_slider(
        ui,
        &format!("monitors.remap.{id}.min"),
        ui.t("GENERIC_MINIMUM"),
        min,
        move |m, v, now| m.change_remap_bound(&min_id, Bound::Min, v, now),
    );
    let max_id = id.clone();
    let max_slider = labelled_slider(
        ui,
        &format!("monitors.remap.{id}.max"),
        ui.t("GENERIC_MAXIMUM"),
        max,
        move |m, v, now| m.change_remap_bound(&max_id, Bound::Max, v, now),
    );
    let bounds = div()
        .w_full()
        .flex()
        .flex_row()
        .gap(px(10.0))
        .child(min_slider)
        .child(max_slider);

    // SM16: "Input" and "Output" are not translated
    let mut points = Vec::new();
    for (index, (input, output)) in ui.model().calibration_points(&id).into_iter().enumerate() {
        let (in_id, out_id, del_id) = (id.clone(), id.clone(), id.clone());
        let input_slider = labelled_slider(
            ui,
            &format!("monitors.calibration.{id}.{index}.input"),
            "Input".to_owned(),
            input,
            move |m, v, now| m.update_calibration_point(&in_id, index, "input", v, now),
        );
        let output_slider = labelled_slider(
            ui,
            &format!("monitors.calibration.{id}.{index}.output"),
            "Output".to_owned(),
            output,
            move |m, v, now| m.update_calibration_point(&out_id, index, "output", v, now),
        );
        let delete = ui.button(
            format!("monitors.calibration.{id}.{index}.delete"),
            ui.t("GENERIC_DELETE"),
            true,
            move |m, now| m.delete_calibration_point(&del_id, index, now),
        );
        points.push(
            div()
                .w_full()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .mb(px(15.0))
                .child(input_slider)
                .child(output_slider)
                .child(div().flex().items_end().child(delete))
                .into_any_element(),
        );
    }
    let add_id = id.clone();
    let add = ui.button(
        format!("monitors.calibration.{id}.add"),
        format!("+ {}", ui.t("GENERIC_CALIBRATION_POINT")),
        false,
        move |m, now| m.add_calibration_point(&add_id, now),
    );
    let calibration = div()
        .w_full()
        .flex()
        .flex_col()
        .children(points)
        .child(div().flex().flex_row().child(add));

    let bounds = ui.child(ChildRow::new().content(bounds));
    let calibration = ui.child(ChildRow::new().content(calibration));
    let name = ui.model().monitor_name(monitor);
    ui.row(
        Row::new(format!("monitors.normalize.{id}"))
            .icon(MONITOR_GLYPH)
            .title(name)
            .child(bounds)
            .child(calibration),
    )
}

/// The Extend Minimum Brightness rows (SM11, SM12): a breakpoint box with
/// "%" after it, then the toggle.
fn extend_minimum_rows(ui: &mut Ui, monitors: &[Value]) -> Vec<AnyElement> {
    if monitors.is_empty() {
        let none = ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS");
        return vec![ui.child(ChildRow::new().title(none))];
    }
    let mut rows = Vec::new();
    for monitor in monitors {
        let key = monitor_key(monitor);
        let enabled = truthy(ui.model().per_display("extendMinimumDisplays", &key));
        let name = ui.model().monitor_name(monitor);
        let value = value_text(Some(&ui.model().extend_minimum_breakpoint(&key)));
        let tooltip: SharedString = ui.t("SETTINGS_MONITORS_EXTEND_MINIMUM_BREAKPOINT").into();
        let commit_key = key.clone();
        let field = text_box(
            ui,
            BoxSpec {
                id: &format!("monitors.breakpoint.{key}"),
                value: &value,
                placeholder: "",
                label: tooltip.to_string(),
                disabled: !enabled,
                width: Some(74.0),
                commit_on_blur: true,
            },
            move |m, event, text, now| match event {
                BoxEvent::Commit => m.commit_extend_minimum_breakpoint(&commit_key, text, now),
                BoxEvent::Change => Vec::new(),
            },
        );
        let toggle_key = key.clone();
        let switch = ui.switch(
            &format!("extendMinimumDisplays.{key}"),
            enabled,
            name.clone(),
            false,
            move |m, on, now| {
                m.set_per_display("extendMinimumDisplays", &toggle_key, Value::Bool(on), now)
            },
        );
        let input = div()
            .flex()
            .flex_row()
            .items_center()
            .child(
                div()
                    .id(SharedString::from(format!(
                        "monitors.breakpoint-field.{key}"
                    )))
                    .flex()
                    .flex_row()
                    .items_center()
                    .mr(px(12.0))
                    .when(!enabled, |d| d.opacity(0.4))
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .child(field)
                    .child(
                        div()
                            .ml(px(4.0))
                            .text_size(px(14.0))
                            .opacity(0.75)
                            .child("%"),
                    ),
            )
            .child(switch);
        let mut row = ChildRow::new().icon(MONITOR_GLYPH).title(name).input(input);
        if let Some(text) = gamma_hdr_notice(ui, monitor) {
            row = row.description(text);
        }
        rows.push(ui.child(row));
    }
    rows
}

pub fn render(ui: &mut Ui) -> Vec<AnyElement> {
    let monitors = ui.model().monitor_values();

    // SM1, SM2: every display, `type: "none"` included
    let mut blocks: Vec<AnyElement> = Vec::new();
    if monitors.is_empty() {
        blocks.push(ui.paragraph(ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS")));
    }
    for monitor in &monitors {
        blocks.push(info_block(ui, monitor));
    }
    let list = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_start()
        .gap(px(30.0))
        .children(blocks)
        .into_any_element();
    let all = ui.section(Some(ui.t("GENERIC_ALL_DISPLAYS")), vec![list]);

    let mut rows = Vec::new();

    // SM4: saved as a number
    let title = ui.t("SETTINGS_MONITORS_RATE_TITLE");
    let choices = ["100", "250", "500", "1000", "2000"]
        .iter()
        .enumerate()
        .map(|(i, v)| Choice::new(*v, ui.t(&format!("SETTINGS_MONITORS_RATE_{i}"))))
        .collect();
    // `(settings.updateInterval || 500) * 1`
    let rate = ui.model().setting_number("updateInterval");
    let current = if rate.is_finite() && rate != 0.0 {
        value_text(Some(&num(rate)))
    } else {
        "500".to_owned()
    };
    let select = ui.select(
        "monitors.rate",
        choices,
        &current,
        title.clone(),
        |m, v, now| {
            let ms: f64 = v.parse().unwrap_or(500.0);
            m.set_setting("updateInterval", num(ms), now)
        },
    );
    let row = Row::new("monitors.rate")
        .title(title)
        .description(ui.t("SETTINGS_MONITORS_RATE_DESC"))
        .input(select);
    rows.push(ui.row(row));

    // SM5
    let children = display_switches(ui, "hideDisplays", &monitors, monitor_key, no_notice);
    let row = Row::new("monitors.hide")
        .title(ui.t("SETTINGS_MONITORS_HIDE_DISPLAYS_TITLE"))
        .description(ui.t("SETTINGS_MONITORS_HIDE_DISPLAYS_DESC"))
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    // SM6
    let title = ui.t("SETTINGS_MONITORS_HIDE_INTERNAL_TITLE");
    let toggle = ui.toggle("hideClosedLid", title.clone(), false);
    let row = Row::new("monitors.hideClosedLid")
        .title(title)
        .description(ui.t("SETTINGS_MONITORS_HIDE_INTERNAL_DESC"))
        .input(toggle);
    rows.push(ui.row(row));

    // SM7: one box per adjustable display; the "none" message only when
    // there are no displays at all
    let placeholder = ui.t("SETTINGS_MONITORS_ENTER_NAME");
    let mut children = Vec::new();
    if monitors.is_empty() {
        let none = ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS");
        children.push(ui.child(ChildRow::new().title(none)));
    }
    for monitor in &monitors {
        if !ui.model().is_adjustable(monitor) {
            continue;
        }
        let id = str_field(monitor, "id").unwrap_or_default().to_owned();
        let name = str_field(monitor, "name").unwrap_or_default().to_owned();
        let rename = ui
            .model()
            .per_display("names", &id)
            .filter(|v| truthy(Some(v)))
            .map(|v| value_text(Some(v)))
            .unwrap_or_default();
        let monitor_id = id.clone();
        let input = ui.text_input(
            &format!("monitors.name.{id}"),
            &rename,
            &placeholder,
            name.clone(),
            move |m, text, now| m.rename_monitor(&monitor_id, text, now),
        );
        children.push(ui.child(ChildRow::new().icon(MONITOR_GLYPH).title(name).input(input)));
    }
    let row = Row::new("monitors.rename")
        .title(ui.t("SETTINGS_MONITORS_RENAME_TITLE"))
        .description(ui.t("SETTINGS_MONITORS_RENAME_DESC"))
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    // SM8, SM9
    let items: Vec<(String, SharedString)> = ui
        .model()
        .sorted_adjustable_monitors()
        .into_iter()
        .map(|m| {
            (
                str_field(m, "id").unwrap_or_default().to_owned(),
                ui.model().monitor_name(m).into(),
            )
        })
        .collect();
    let list = if items.is_empty() {
        let none = ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS");
        ui.paragraph(none)
    } else {
        ui.reorder_list("monitors.order", items, |m, from, to, now| {
            m.reorder_monitors(from, to, now)
        })
    };
    let child = ui.child(ChildRow::new().content(list));
    let row = Row::new("monitors.reorder")
        .title(ui.t("SETTINGS_MONITORS_REORDER_TITLE"))
        .description(ui.t("SETTINGS_MONITORS_REORDER_DESC"))
        .expandable()
        .child(child);
    rows.push(ui.row(row));

    // SM10
    let children = display_switches(
        ui,
        "gammaAsMainSliderDisplays",
        &monitors,
        monitor_key,
        gamma_hdr_notice,
    );
    let row = Row::new("monitors.gamma")
        .title(ui.t("SETTINGS_MONITORS_GAMMA_SLIDER_TITLE"))
        .description(ui.t("SETTINGS_MONITORS_GAMMA_SLIDER_DESCRIPTION"))
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    // SM11, SM12
    let children = extend_minimum_rows(ui, &monitors);
    let row = Row::new("monitors.extendMinimum")
        .title(ui.t("SETTINGS_MONITORS_EXTEND_MINIMUM_TITLE"))
        .description(ui.t("SETTINGS_MONITORS_EXTEND_MINIMUM_DESCRIPTION"))
        .expandable()
        .children(children);
    rows.push(ui.row(row));

    // SM13
    let children = display_switches(
        ui,
        "sdrAsMainSliderDisplays",
        &monitors,
        monitor_key,
        no_notice,
    );
    let row = Row::new("monitors.sdr")
        .title(ui.t("SETTINGS_MONITORS_SDR_SLIDER_TITLE"))
        .description(ui.t("SETTINGS_MONITORS_SDR_SLIDER_DESCRIPTION"))
        .expandable()
        .children(children);
    rows.push(ui.row(row));
    let cards = ui.section(None, rows);

    // SM14: displays of type "none" get no card
    let mut normalize = vec![
        ui.paragraph_joined(ui.t("SETTINGS_MONITORS_NORMALIZE_DESC")),
        ui.paragraph_joined(ui.t("SETTINGS_MONITORS_CALIBRATION_DESC")),
    ];
    if monitors.is_empty() {
        normalize.push(ui.paragraph_joined(ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS")));
    }
    for monitor in &monitors {
        if str_field(monitor, "type") == Some("none") {
            continue;
        }
        normalize.push(normalize_card(ui, monitor));
    }
    let normalize = ui.section(Some(ui.t("SETTINGS_MONITORS_NORMALIZE_TITLE")), normalize);

    vec![all, cards, normalize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::model::AppInfo;

    fn model() -> SettingsModel {
        let mut m = SettingsModel::new(AppInfo::default(), json!({ "names": {} }), Value::Null);
        m.host_event(
            "monitors-updated",
            &json!({
                "a": { "id": "A", "key": "a", "name": "One", "type": "wmi", "order": 1 },
                "b": { "id": "B", "key": "b", "name": "Two", "type": "ddcci", "order": 0 },
                "c": { "id": "C", "key": "c", "name": "Off", "type": "none" },
            }),
            Instant::now(),
        );
        m
    }

    #[test]
    fn reorder_sends_the_ids_of_adjustable_displays() {
        let mut m = model();
        let sent = m.reorder_monitors(0, 1, Instant::now());
        assert_eq!(sent[0].data["newSettings"]["order"], json!(["A", "B"]));
        assert_eq!(m.monitors()["b"]["order"], json!(1));
        assert!(m.reorder_monitors(0, 5, Instant::now()).is_empty());
    }

    #[test]
    fn rename_keeps_other_names() {
        let mut m = model();
        m.rename_monitor("A", "Left", Instant::now());
        let later = Instant::now() + std::time::Duration::from_secs(1);
        m.rename_monitor("B", "Right", later);
        let sent = m.flush(later + std::time::Duration::from_secs(1));
        assert_eq!(
            sent[0].data["newSettings"]["names"],
            json!({ "A": "Left", "B": "Right" })
        );
        assert_eq!(m.monitor_name(&m.monitors()["a"].clone()), "Left (One)");
    }

    #[test]
    fn methods_are_named_as_react_did() {
        assert_eq!(method(Some("software")).label, "Software (Gamma)");
        assert!(!method(Some("none")).ok);
        let unknown = method(Some("usb"));
        assert_eq!(unknown.label, "Unknown (usb)");
        assert!(!unknown.ok);
        assert_eq!(method(None).label, "Unknown (undefined)");
    }

    #[test]
    fn whole_numbers_stay_whole() {
        assert_eq!(num(5.0), json!(5));
        assert_eq!(num(2.5), json!(2.5));
        assert_eq!(js_text(None), "undefined");
        assert_eq!(js_text(Some(&json!(0))), "0");
    }
}
