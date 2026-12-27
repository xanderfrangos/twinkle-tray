//! Hotkeys & Shortcuts, and profiles (checklist SH1 to SH29): the hotkeys
//! with their recorders and actions, "Hotkeys break linked levels", the tray
//! icon scroll shortcut, the Turn Off Displays action and the profiles.
//!
//! Host behaviour this page relies on: every save of `hotkeys` makes the
//! host register all of them again and mark each `active` (SH6). Fixed in
//! the host: while a recorder has focus no global hotkey is registered, so
//! its keys reach the recorder and half-typed ones never become system-wide
//! hotkeys; they come back as finally typed when it loses focus (SH6, SH7).
//! The window history (`window-history`) is kept by the model
//! and, as today, never shown (SH29). Profiles are matched to apps by the
//! host (`tt-host/src/profiles.rs`, SH28).

use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, CursorStyle, FontWeight, Role, SharedString, div, px, rgba};
use gpui_component::tooltip::Tooltip;
use serde_json::{Map, Value, json};

use crate::json::{parse_int, str_field, to_number, truthy};
use crate::model::Message;
use crate::settings::controls::{ChildRow, Choice, Row, description};
use crate::settings::model::{SettingsModel, change, new_id, value_text};
use crate::settings::window::Ui;

/// `defaultAction` (SH12). Fix (checklist SH13): a new object, with its own
/// `monitors`, `values` and `id`, each time; React copied one template
/// shallowly, so every action shared those.
pub fn default_action() -> Value {
    json!({
        "type": "set",
        "target": "brightness",
        "monitors": {},
        "allMonitors": false,
        "value": 0,
        "values": [0],
        "id": new_id(),
    })
}

/// The targets the "Action Target" dropdown offers (SH17), by the value the
/// dropdown stands for. `vcp` stands for any other target, typed in the
/// "VCP Code" box.
pub const ACTION_TARGETS: [(&str, &str); 5] = [
    ("brightness", "PANEL_LABEL_BRIGHTNESS"),
    ("contrast", "PANEL_LABEL_CONTRAST"),
    ("volume", "PANEL_LABEL_VOLUME"),
    ("vcp", "SETTINGS_FEATURES_ADD_VCP"),
    ("sdr", "SETTINGS_FEATURES_SDR_BRIGHTNESS"),
];

/// The action types (SH16).
pub const ACTION_TYPES: [(&str, &str); 5] = [
    ("set", "SETTINGS_HOTKEY_ACTION_SET"),
    ("offset", "SETTINGS_HOTKEY_ACTION_OFFSET"),
    ("cycle", "SETTINGS_HOTKEY_ACTION_CYCLE"),
    ("off", "PANEL_BUTTON_TURN_OFF_DISPLAYS"),
    ("refresh", "GENERIC_REFRESH_DISPLAYS"),
];

/// A profile's overlay types (SH25). Fix (plan section 11): the labels of
/// `"safe"` and `"disabled"` were swapped, so "Disable overlay" saved
/// `"safe"` and "Most compatible" saved `"disabled"`.
pub const OVERLAY_TYPES: [(&str, &str); 4] = [
    ("normal", "GENERIC_DEFAULT"),
    ("safe", "SETTINGS_GENERAL_ON_OVERLAY_TITLE"),
    ("disabled", "SETTINGS_GENERAL_DIS_OVERLAY_TITLE"),
    ("aggressive", "SETTINGS_GENERAL_FORCE_OVERLAY_TITLE"),
];

/// The Turn Off Displays choices (SH22).
pub const SLEEP_ACTIONS: [(&str, &str); 4] = [
    ("none", "SETTINGS_HOTKEYS_TOD_NONE"),
    ("ps", "SETTINGS_HOTKEYS_TOD_SOFT"),
    ("ddcci", "SETTINGS_HOTKEYS_TOD_HARD"),
    ("ps_ddcci", "SETTINGS_HOTKEYS_TOD_BOTH"),
];

/// What the dropdown of an action's target shows (SH17): the target when
/// the dropdown offers it, `"powerState"` as it is (understood but not
/// offered, so nothing shows as picked and the VCP box stays hidden), and
/// `"vcp"` for anything else.
pub fn target_choice(target: &str) -> &str {
    match target {
        "brightness" | "sdr" | "contrast" | "volume" | "powerState" => target,
        _ => "vcp",
    }
}

/// What a number box (`<input type="number">`) gives as its value: the text
/// when it is a valid number (`-`, digits, a fraction, an exponent), and
/// empty otherwise, so a part-typed `-` or `1e` gives `""`.
pub fn number_box_value(text: &str) -> String {
    let t = text.trim();
    let b = t.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    if b.first() == Some(&b'-') {
        i += 1;
    }
    let whole = digits(&mut i);
    let mut fraction = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        fraction = digits(&mut i);
        if fraction == 0 {
            return String::new();
        }
    }
    if whole == 0 && fraction == 0 {
        return String::new();
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return String::new();
        }
    }
    if i == b.len() {
        t.to_owned()
    } else {
        String::new()
    }
}

/// `String(value ?? 0)` as a number box shows it: a value saved by the
/// SH19 bug (`[0]`) shows as `0`.
fn number_box_text(value: Option<&Value>) -> String {
    fn js_string(value: &Value) -> String {
        match value {
            Value::Null => String::new(),
            Value::Array(items) => items.iter().map(js_string).collect::<Vec<_>>().join(","),
            other => value_text(Some(other)),
        }
    }
    let text = match value {
        None | Some(Value::Null) => "0".to_owned(),
        Some(v) => js_string(v),
    };
    number_box_value(&text)
}

/// What a `<select>` shows: its value, or when it has none (the setting is
/// missing) its first choice.
fn select_shown(value: String, first: &str) -> String {
    if value.is_empty() {
        first.to_owned()
    } else {
        value
    }
}

/// A whole number as JSON `5`, not `5.0`.
fn json_number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

/// A profile slider's level (`Slider.cap`): 0 to 100, a number box left
/// empty is 0.
fn profile_level(text: &str) -> f64 {
    let level = to_number(&Value::String(number_box_value(text)));
    if level.is_nan() {
        0.0
    } else {
        level.clamp(0.0, 100.0)
    }
}

impl SettingsModel {
    /// The hotkeys (`hotkeys`, default none).
    pub fn hotkeys(&self) -> Vec<Value> {
        match self.setting("hotkeys") {
            Some(Value::Array(list)) => list.clone(),
            _ => Vec::new(),
        }
    }

    /// The hotkeys as the page can change them (`settings.hotkeys || []`):
    /// `None` when the setting is something other than a list (the object
    /// of hotkeys from before v1.14), where React's `push` and `splice`
    /// failed and nothing happened.
    fn editable_hotkeys(&self) -> Option<Vec<Value>> {
        match self.setting("hotkeys") {
            Some(Value::Array(list)) => Some(list.clone()),
            value if !truthy(value) => Some(Vec::new()),
            _ => None,
        }
    }

    /// Shows the hotkeys and sends them all (`sendSettings({ hotkeys })`).
    fn save_hotkeys(&mut self, hotkeys: Vec<Value>, now: Instant) -> Vec<Message> {
        let hotkeys = Value::Array(hotkeys);
        self.apply_local("hotkeys", hotkeys.clone());
        self.send_settings(change("hotkeys", hotkeys), now)
    }

    /// "+ Add Hotkey" (SH12).
    pub fn add_hotkey(&mut self, now: Instant) -> Vec<Message> {
        let Some(mut hotkeys) = self.editable_hotkeys() else {
            return Vec::new();
        };
        hotkeys.push(json!({
            "accelerator": "",
            "actions": [default_action()],
            "id": new_id(),
        }));
        self.save_hotkeys(hotkeys, now)
    }

    /// A hotkey card's Delete (SH2).
    pub fn delete_hotkey(&mut self, index: usize, now: Instant) -> Vec<Message> {
        let Some(mut hotkeys) = self.editable_hotkeys() else {
            return Vec::new();
        };
        if index >= hotkeys.len() {
            return Vec::new();
        }
        hotkeys.remove(index);
        self.save_hotkeys(hotkeys, now)
    }

    /// "+ Add Action" (SH12): a new action at the end, making the list when
    /// the hotkey has none.
    pub fn add_hotkey_action(&mut self, index: usize, now: Instant) -> Vec<Message> {
        let Some(mut hotkeys) = self.editable_hotkeys() else {
            return Vec::new();
        };
        let Some(Value::Object(hotkey)) = hotkeys.get_mut(index) else {
            return Vec::new();
        };
        let actions = hotkey
            .entry("actions")
            .or_insert_with(|| Value::Array(Vec::new()));
        if !actions.as_array().is_some_and(|a| !a.is_empty()) {
            *actions = Value::Array(Vec::new());
        }
        if let Value::Array(list) = actions {
            list.push(default_action());
        }
        self.save_hotkeys(hotkeys, now)
    }

    /// "Action #N", the action's Delete (SH14).
    pub fn delete_hotkey_action(
        &mut self,
        index: usize,
        action: usize,
        now: Instant,
    ) -> Vec<Message> {
        let Some(mut hotkeys) = self.editable_hotkeys() else {
            return Vec::new();
        };
        let Some(Value::Array(actions)) = hotkeys.get_mut(index).and_then(|h| h.get_mut("actions"))
        else {
            return Vec::new();
        };
        if action >= actions.len() {
            return Vec::new();
        }
        actions.remove(action);
        self.save_hotkeys(hotkeys, now)
    }

    /// Changes one action and sends every hotkey (`updateHotkeyAction`,
    /// SH14). Does nothing when there is no such action.
    pub fn edit_hotkey_action(
        &mut self,
        index: usize,
        action: usize,
        now: Instant,
        edit: impl FnOnce(&mut Map<String, Value>),
    ) -> Vec<Message> {
        let Some(mut hotkeys) = self.editable_hotkeys() else {
            return Vec::new();
        };
        let Some(Value::Object(found)) = hotkeys
            .get_mut(index)
            .and_then(|h| h.get_mut("actions"))
            .and_then(|a| a.get_mut(action))
        else {
            return Vec::new();
        };
        edit(found);
        self.save_hotkeys(hotkeys, now)
    }

    /// A display ticked or unticked in an action (SH15).
    pub fn set_action_monitor(
        &mut self,
        index: usize,
        action: usize,
        monitor_id: &str,
        on: bool,
        now: Instant,
    ) -> Vec<Message> {
        let monitor_id = monitor_id.to_owned();
        self.edit_hotkey_action(index, action, now, move |a| {
            if !truthy(a.get("monitors")) || !a["monitors"].is_object() {
                a.insert("monitors".to_owned(), json!({}));
            }
            a["monitors"][monitor_id] = Value::Bool(on);
        })
    }

    /// The action's target dropdown (SH17): "VCP Code" empties the target
    /// for the box to fill.
    pub fn set_action_target_choice(
        &mut self,
        index: usize,
        action: usize,
        choice: &str,
        now: Instant,
    ) -> Vec<Message> {
        let target = if choice == "vcp" { "" } else { choice }.to_owned();
        self.edit_hotkey_action(index, action, now, move |a| {
            a.insert("target".to_owned(), Value::String(target));
        })
    }

    /// The "Value" box (SH18), saved as text.
    pub fn set_action_value(
        &mut self,
        index: usize,
        action: usize,
        text: &str,
        now: Instant,
    ) -> Vec<Message> {
        let value = number_box_value(text);
        self.edit_hotkey_action(index, action, now, move |a| {
            a.insert("value".to_owned(), Value::String(value));
        })
    }

    /// One of the cycle's "Values" boxes (SH19), saved as text.
    pub fn set_action_cycle_value(
        &mut self,
        index: usize,
        action: usize,
        entry: usize,
        text: &str,
        now: Instant,
    ) -> Vec<Message> {
        let value = number_box_value(text);
        self.edit_hotkey_action(index, action, now, move |a| {
            if let Some(Value::Array(values)) = a.get_mut("values")
                && let Some(slot) = values.get_mut(entry)
            {
                *slot = Value::String(value);
            }
        })
    }

    /// A cycle value's Delete (SH19).
    pub fn delete_action_cycle_value(
        &mut self,
        index: usize,
        action: usize,
        entry: usize,
        now: Instant,
    ) -> Vec<Message> {
        self.edit_hotkey_action(index, action, now, move |a| {
            if let Some(Value::Array(values)) = a.get_mut("values")
                && entry < values.len()
            {
                values.remove(entry);
            }
        })
    }

    /// "+ Add Value" (SH19). Fix (checklist SH19): appends `0`; React
    /// appended `[0]`, an array. As today, nothing happens when the action
    /// has no list of values.
    pub fn add_action_cycle_value(
        &mut self,
        index: usize,
        action: usize,
        now: Instant,
    ) -> Vec<Message> {
        self.edit_hotkey_action(index, action, now, |a| {
            if let Some(Value::Array(values)) = a.get_mut("values") {
                values.push(json!(0));
            }
        })
    }

    /// Whether any hotkey is a brightness key (SH11).
    pub fn has_native_brightness_hotkey(&self) -> bool {
        self.hotkeys().iter().any(|h| {
            matches!(
                str_field(h, "accelerator"),
                Some("BrightnessUp" | "BrightnessDown")
            )
        })
    }

    /// "Amount to scroll" (SH21): `parseInt` of the box. Fix (checklist
    /// SH21): an empty box (or text that isn't a number) saved NaN, which
    /// reached the settings file as `null`; it now saves nothing.
    pub fn set_scroll_amount(&mut self, text: &str, now: Instant) -> Vec<Message> {
        let Some(amount) = parse_int(&number_box_value(text)) else {
            return Vec::new();
        };
        self.set_setting("scrollShortcutAmount", json!(amount), now)
    }

    // MARK: Profiles

    /// The profiles (`profiles`); none when it isn't a list.
    pub fn profiles(&self) -> Vec<Value> {
        match self.setting("profiles") {
            Some(Value::Array(list)) => list.clone(),
            _ => Vec::new(),
        }
    }

    /// The profiles as the page saves them. React gave every profile it
    /// drew a `monitors: {}` when it had none, so every save carries one.
    fn editable_profiles(&self) -> Option<Vec<Value>> {
        let Some(Value::Array(list)) = self.setting("profiles") else {
            return None;
        };
        let mut list = list.clone();
        for profile in &mut list {
            if let Value::Object(p) = profile
                && !truthy(p.get("monitors"))
            {
                p.insert("monitors".to_owned(), json!({}));
            }
        }
        Some(list)
    }

    /// "+ New Profile" (SH27). Does nothing when there is no list of
    /// profiles. React showed the card when the host sent the settings
    /// back; it shows at once here.
    pub fn add_profile(&mut self, now: Instant) -> Vec<Message> {
        let Some(mut profiles) = self.editable_profiles() else {
            return Vec::new();
        };
        profiles.push(json!({
            "id": new_id(),
            "uuid": new_id(),
            "name": "",
            "overlayType": "normal",
            "setBrightness": false,
            "monitors": {},
            "showInMenu": false,
        }));
        let profiles = Value::Array(profiles);
        self.apply_local("profiles", profiles.clone());
        self.send_settings(change("profiles", profiles), now)
    }

    /// One field of a profile changed (SH26): the whole list is sent
    /// through the throttle.
    pub fn set_profile_value(
        &mut self,
        index: usize,
        key: &str,
        value: Value,
        now: Instant,
    ) -> Vec<Message> {
        let Some(mut profiles) = self.editable_profiles() else {
            return Vec::new();
        };
        let Some(Value::Object(profile)) = profiles.get_mut(index) else {
            return Vec::new();
        };
        profile.insert(key.to_owned(), value);
        let profiles = Value::Array(profiles);
        self.apply_local("profiles", profiles.clone());
        self.send_settings(change("profiles", profiles), now)
    }

    /// A profile's level for one display (SH24), sent with its other
    /// levels as `monitors`.
    pub fn set_profile_level(
        &mut self,
        index: usize,
        monitor_id: &str,
        level: f64,
        now: Instant,
    ) -> Vec<Message> {
        let Some(profile) = self.editable_profiles().and_then(|p| p.get(index).cloned()) else {
            return Vec::new();
        };
        let mut monitors = match profile.get("monitors") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        monitors.insert(monitor_id.to_owned(), json_number(level));
        self.set_profile_value(index, "monitors", Value::Object(monitors), now)
    }

    /// A profile's Delete (SH26): sent at once with `sendUpdate: false`
    /// (MS6).
    pub fn delete_profile(&mut self, index: usize, now: Instant) -> Vec<Message> {
        let Some(mut profiles) = self.editable_profiles() else {
            return Vec::new();
        };
        if index >= profiles.len() {
            return Vec::new();
        }
        profiles.remove(index);
        let profiles = Value::Array(profiles);
        self.apply_local("profiles", profiles.clone());
        // React's throttle held the same array the delete changed, so an
        // edit still waiting went out without the deleted profile. Put the
        // new list in its place; when nothing was waiting, this sends the
        // list at once, which the immediate send below stands in for.
        let _ = self.send_settings(change("profiles", profiles.clone()), now);
        self.send_settings_immediate(change("profiles", profiles))
    }
}

// MARK: Drawing

/// A checkbox (`.feature-toggle-row`): React's checkboxes are drawn as
/// switches, with the label after them.
fn checkbox(
    ui: &mut Ui,
    id: &str,
    checked: bool,
    label: String,
    on_change: impl Fn(&mut SettingsModel, bool, Instant) -> Vec<Message> + 'static,
) -> AnyElement {
    let switch = ui.switch(id, checked, label.clone(), false, on_change);
    div()
        .flex()
        .flex_row()
        .items_center()
        .py(px(6.0))
        .child(switch)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pl(px(15.0))
                .child(description(label)),
        )
        .into_any_element()
}

/// A label over its control (`.field`, `label + select`).
fn field(label: String, control: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(div().text_size(px(14.0)).child(label))
        .child(div().mt(px(8.0)).child(control))
        .into_any_element()
}

/// A button with the delete glyph before its label (`deleteIcon`).
fn delete_button(
    ui: &mut Ui,
    id: String,
    label: String,
    on_click: impl Fn(&mut SettingsModel, Instant) -> Vec<Message> + 'static,
) -> AnyElement {
    let look = ui.look;
    let focus = ui.focus_handle(&format!("button-{id}"));
    let handler = ui.on(move |m, _: &gpui::ClickEvent, now| on_click(m, now));
    let button = div()
        .id(SharedString::from(id))
        .track_focus(&focus)
        .tab_index(0)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(12.0))
        .h(px(if look.windows11 { 32.0 } else { 34.0 }))
        .rounded(px(look.button_radius))
        .bg(look.primary_bg)
        .text_color(look.primary_text)
        .text_size(px(14.0))
        .whitespace_nowrap()
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(look.primary_hover))
        .on_click(handler)
        .child(div().font_family(look.icon_font).child("\u{E74D}"))
        .child(label);
    if look.windows11 {
        button
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.focus))
            .into_any_element()
    } else {
        button
            .border_2()
            .border_color(look.primary_bg)
            .focus_visible(move |s| s.border_color(look.focus))
            .font_weight(FontWeight::MEDIUM)
            .into_any_element()
    }
}

/// An italic note (`<p><em>…</em></p>`), with ⚠️ before it when `warn`.
fn note(ui: &mut Ui, text: String, warn: bool) -> AnyElement {
    let text = if warn { format!("⚠️ {text}") } else { text };
    div()
        .w_full()
        .my(px(14.0))
        .text_size(px(14.0))
        .line_height(px(19.0))
        .text_color(ui.look.text_mid)
        .italic()
        .child(description(text))
        .into_any_element()
}

/// A display a hotkey action or a profile can set.
struct Display {
    id: String,
    key: String,
    /// The user's name and the display's (`getMonitorName`).
    name: String,
    /// The display's own name.
    hardware_name: String,
}

fn displays(ui: &Ui) -> (bool, Vec<Display>) {
    let model = ui.model();
    let any = !model.monitors().is_empty();
    let list = model
        .monitor_list()
        .into_iter()
        .filter(|m| model.is_adjustable(m))
        .map(|m| Display {
            id: str_field(m, "id").unwrap_or_default().to_owned(),
            key: str_field(m, "key").unwrap_or_default().to_owned(),
            name: model.monitor_name(m),
            hardware_name: str_field(m, "name").unwrap_or_default().to_owned(),
        })
        .collect();
    (any, list)
}

/// One hotkey action (`ActionItem`, SH14 to SH19).
fn action_block(
    ui: &mut Ui,
    index: usize,
    key: &str,
    number: usize,
    action: &Value,
    (any_display, list): &(bool, Vec<Display>),
) -> AnyElement {
    let look = ui.look;
    let id = format!("hotkey.{key}.action{number}");
    let kind = str_field(action, "type").unwrap_or_default().to_owned();
    let all = truthy(action.get("allMonitors"));

    // SH14
    let title = format!("{} #{}", ui.t("SETTINGS_HOTKEY_ACTION"), number + 1);
    let delete = delete_button(ui, format!("{id}.delete"), title, move |m, now| {
        m.delete_hotkey_action(index, number, now)
    });

    // SH15: hidden for "off" and "refresh"
    let mut display_box = None;
    if kind != "off" && kind != "refresh" {
        let all_label = ui.t("GENERIC_ALL_DISPLAYS");
        let mut rows = vec![checkbox(
            ui,
            &format!("{id}.all"),
            all,
            all_label,
            move |m, on, now| {
                m.edit_hotkey_action(index, number, now, |a| {
                    a.insert("allMonitors".to_owned(), Value::Bool(on));
                })
            },
        )];
        if !all {
            if !any_display {
                rows.push(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(16.0))
                        .opacity(0.75)
                        .child(description(ui.t("GENERIC_NO_COMPATIBLE_DISPLAYS")))
                        .into_any_element(),
                );
            }
            for display in list {
                let on = truthy(action.get("monitors").and_then(|m| m.get(&display.id)));
                let monitor_id = display.id.clone();
                rows.push(checkbox(
                    ui,
                    &format!("{id}.monitor.{}", display.key),
                    on,
                    display.name.clone(),
                    move |m, on, now| m.set_action_monitor(index, number, &monitor_id, on, now),
                ));
            }
        }
        display_box = Some(
            div()
                .flex_none()
                .w(px(200.0))
                .mt(px(-35.0))
                .p(px(25.0))
                .rounded(px(4.0))
                .bg(rgba(0x7a7a7a1a))
                .flex()
                .flex_col()
                .children(rows),
        );
    }

    // SH16
    let types = ACTION_TYPES
        .iter()
        .map(|(v, k)| Choice::new(*v, ui.t(k)))
        .collect();
    let label = ui.t("SETTINGS_HOTKEY_ACTION");
    let type_select = ui.select(
        &format!("{id}.type"),
        types,
        &select_shown(kind.clone(), "set"),
        label.clone(),
        move |m, value, now| {
            let value = value.to_owned();
            m.edit_hotkey_action(index, number, now, |a| {
                a.insert("type".to_owned(), Value::String(value));
            })
        },
    );
    let mut fields = vec![field(label, type_select)];

    let mut values_list = None;
    if kind == "off" {
        fields.push(
            div()
                .w_full()
                .line_height(px(16.0))
                .child(description(ui.t("SETTINGS_HOTKEY_OFF_WARN")))
                .into_any_element(),
        );
    } else if kind != "refresh" {
        // SH17
        let target = match action.get("target") {
            Some(Value::String(s)) => s.clone(),
            other => value_text(other),
        };
        let choice = target_choice(&target).to_owned();
        let targets = ACTION_TARGETS
            .iter()
            .map(|(v, k)| Choice::new(*v, ui.t(k)))
            .collect();
        let label = ui.t("SETTINGS_HOTKEY_TARGET");
        let select = ui.select(
            &format!("{id}.target"),
            targets,
            &choice,
            label.clone(),
            move |m, value, now| m.set_action_target_choice(index, number, value, now),
        );
        fields.push(field(label, select));
        if choice == "vcp" {
            let label = ui.t("SETTINGS_FEATURES_ADD_VCP");
            let input = ui.text_input(
                &format!("{id}.vcp"),
                &target,
                &ui.t("SETTINGS_FEATURES_ADD_PLACEHOLDER"),
                label.clone(),
                move |m, text, now| {
                    let text = text.to_owned();
                    m.edit_hotkey_action(index, number, now, |a| {
                        a.insert("target".to_owned(), Value::String(text));
                    })
                },
            );
            fields.push(field(label, input));
        }
        if kind == "cycle" {
            // SH19
            let label = ui.t("SETTINGS_HOTKEY_VALUES");
            let values = action
                .get("values")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut rows = vec![
                div()
                    .text_size(px(14.0))
                    .mb(px(8.0))
                    .child(label.clone())
                    .into_any_element(),
            ];
            for (entry, value) in values.iter().enumerate() {
                let input = ui.number_input(
                    &format!("{id}.values.{entry}"),
                    &number_box_text(Some(value)),
                    format!("{label} {}", entry + 1),
                    move |m, text, now| m.set_action_cycle_value(index, number, entry, text, now),
                );
                let mut row = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .mb(px(8.0))
                    .child(input);
                if entry > 0 {
                    row = row.child(ui.button(
                        format!("{id}.values.{entry}.delete"),
                        ui.t("GENERIC_DELETE"),
                        false,
                        move |m, now| m.delete_action_cycle_value(index, number, entry, now),
                    ));
                }
                rows.push(row.into_any_element());
            }
            rows.push(
                div()
                    .my(px(14.0))
                    .flex()
                    .child(ui.button(
                        format!("{id}.values.add"),
                        format!("+ {}", ui.t("SETTINGS_HOTKEY_ADD_VALUE")),
                        true,
                        move |m, now| m.add_action_cycle_value(index, number, now),
                    ))
                    .into_any_element(),
            );
            values_list = Some(div().w_full().pt(px(10.0)).flex().flex_col().children(rows));
        } else {
            // SH18
            let label = ui.t("SETTINGS_HOTKEY_VALUE");
            let input = ui.number_input(
                &format!("{id}.value"),
                &number_box_text(action.get("value")),
                label.clone(),
                move |m, text, now| m.set_action_value(index, number, text, now),
            );
            fields.push(field(label, input));
        }
    }

    let fields = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(15.0))
        .children(fields)
        .when_some(values_list, |d, list| d.child(list));
    div()
        .w_full()
        .py(px(10.0))
        .flex()
        .flex_col()
        .child(div().flex().mb(px(38.0)).child(delete))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.0))
                .child(fields)
                .when_some(display_box, |d, b| d.child(b)),
        )
        .text_color(look.text)
        .into_any_element()
}

/// One hotkey card (SH2, SH3, SH10).
fn hotkey_card(
    ui: &mut Ui,
    index: usize,
    hotkey: &Value,
    displays: &(bool, Vec<Display>),
) -> AnyElement {
    let look = ui.look;
    let hint = ui.t("SETTINGS_HOTKEYS_PRESS_KEYS_HINT");
    let id = str_field(hotkey, "id").unwrap_or_default().to_owned();
    // Element ids: the hotkey's id, and where it has none its place
    let key = if id.is_empty() {
        format!("#{index}")
    } else {
        id.clone()
    };
    let accelerator = match hotkey.get("accelerator") {
        Some(Value::String(s)) => s.clone(),
        other => value_text(other),
    };
    let recorder = ui.hotkey_field(&id, &accelerator, &hint, hint.clone());
    let clear_id = id.clone();
    let clear = ui.button(
        format!("hotkey.clear.{key}"),
        ui.t("GENERIC_CLEAR"),
        false,
        move |m, now| m.clear_hotkey(&clear_id, now),
    );
    // SH10
    let active = truthy(hotkey.get("active"));
    let brightness_key = matches!(accelerator.as_str(), "BrightnessUp" | "BrightnessDown");
    let check = ui.t("SETTINGS_HOTKEYS_NATIVE_BRIGHTNESS_CHECK");
    let status = div()
        .id(SharedString::from(format!("hotkey.status.{key}")))
        .w(px(20.0))
        .font_family(look.icon_font)
        .when(active, |d| d.child("\u{E73E}"))
        .when(active && brightness_key, |d| {
            d.tooltip(move |window, cx| Tooltip::new(check.clone()).build(window, cx))
        });
    let content = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .child(recorder)
        .child(clear)
        .child(status);
    let delete_label = ui.t("GENERIC_DELETE");
    let delete = delete_button(
        ui,
        format!("hotkey.delete.{key}"),
        delete_label,
        move |m, now| m.delete_hotkey(index, now),
    );

    let mut children = Vec::new();
    if let Some(actions) = hotkey.get("actions").and_then(Value::as_array) {
        for (number, action) in actions.iter().enumerate() {
            let block = action_block(ui, index, &key, number, action, displays);
            children.push(ui.child(ChildRow::new().content(block)));
        }
    }
    let add = ui.button(
        format!("hotkey.addAction.{key}"),
        format!("+ {}", ui.t("SETTINGS_HOTKEY_ADD_ACTION")),
        false,
        move |m, now| m.add_hotkey_action(index, now),
    );
    let add = div().w_full().py(px(10.0)).flex().flex_col().child(add);
    children.push(ui.child(ChildRow::new().content(add)));

    let label = if accelerator.is_empty() {
        hint
    } else {
        accelerator
    };
    let row = Row::new(format!("hotkey.{key}"))
        .label(label)
        .win10_background()
        .expandable()
        .content(content)
        .input(delete)
        .children(children);
    ui.row(row)
}

/// One profile card (SH24, SH25).
fn profile_card(
    ui: &mut Ui,
    index: usize,
    profile: &Value,
    displays: &(bool, Vec<Display>),
) -> AnyElement {
    let uuid = str_field(profile, "uuid").unwrap_or_default().to_owned();
    // `${idx}__${profile.uuid}`
    let key = format!("{index}__{uuid}");
    let id = format!("profile.{key}");
    let text = |key: &str| match profile.get(key) {
        Some(Value::String(s)) => s.clone(),
        other => value_text(other),
    };

    let name_label = ui.t("SETTINGS_PROFILES_NAME");
    let name = ui.text_input(
        &format!("{id}.name"),
        &text("name"),
        &name_label,
        name_label.clone(),
        move |m, text, now| m.set_profile_value(index, "name", json!(text), now),
    );
    let title = div().w_full().child(name);
    let delete_label = ui.t("GENERIC_DELETE");
    let delete = delete_button(ui, format!("{id}.delete"), delete_label, move |m, now| {
        m.delete_profile(index, now)
    });

    // SH24
    let set_brightness = truthy(profile.get("setBrightness"));
    let toggle_label = ui.t("SETTINGS_PROFILES_BRIGHTNESS_TOGGLE");
    let mut first = vec![checkbox(
        ui,
        &format!("{id}.setBrightness"),
        set_brightness,
        toggle_label,
        move |m, on, now| m.set_profile_value(index, "setBrightness", json!(on), now),
    )];
    if set_brightness {
        let mut sliders = Vec::new();
        for display in &displays.1 {
            let level = profile
                .get("monitors")
                .and_then(|m| m.get(&display.id))
                .filter(|v| !v.is_null())
                .map_or(50.0, to_number);
            let level = if level.is_nan() { 50.0 } else { level };
            let (slider_id, box_id) = (display.id.clone(), display.id.clone());
            let slider = ui.slider(
                &format!("{id}.level.{}", display.key),
                level.clamp(0.0, 100.0),
                0.0,
                100.0,
                display.hardware_name.clone(),
                move |m, level, now| m.set_profile_level(index, &slider_id, level, now),
            );
            let number = ui.number_input(
                &format!("{id}.levelBox.{}", display.key),
                &crate::settings::model::display_level(&json_number(level)),
                display.hardware_name.clone(),
                move |m, text, now| m.set_profile_level(index, &box_id, profile_level(text), now),
            );
            let look = ui.look;
            sliders.push(
                div()
                    .w_full()
                    .py(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().font_family(look.icon_font).child("\u{E7F4}"))
                            .child(display.hardware_name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().flex_1().child(slider))
                            .child(number),
                    )
                    .into_any_element(),
            );
        }
        if !sliders.is_empty() {
            first.push(div().my(px(13.0)).children(sliders).into_any_element());
        }
        let menu_label = ui.t("SETTINGS_PROFILES_SHOW_MENU");
        first.push(checkbox(
            ui,
            &format!("{id}.showInMenu"),
            truthy(profile.get("showInMenu")),
            menu_label,
            move |m, on, now| m.set_profile_value(index, "showInMenu", json!(on), now),
        ));
    }
    let first = div().w_full().flex().flex_col().children(first);

    // SH25
    let look = ui.look;
    let path_label = ui.t("SETTINGS_PROFILES_APP_PATH");
    let path = ui.text_input(
        &format!("{id}.path"),
        &text("path"),
        &path_label,
        path_label.clone(),
        move |m, text, now| m.set_profile_value(index, "path", json!(text), now),
    );
    let overlay_label = ui.t("SETTINGS_PROFILES_OVERLAY_TITLE");
    let overlays = OVERLAY_TYPES
        .iter()
        .map(|(v, k)| Choice::new(*v, ui.t(k)))
        .collect();
    let overlay = ui.select(
        &format!("{id}.overlayType"),
        overlays,
        // A missing type shows the first choice, as an unset <select> did
        &select_shown(text("overlayType"), "normal"),
        overlay_label.clone(),
        move |m, value, now| m.set_profile_value(index, "overlayType", json!(value), now),
    );
    let paragraph = |text: String| {
        div()
            .my(px(14.0))
            .line_height(px(19.0))
            .text_color(look.text_mid)
            .child(description(text))
    };
    let second = div()
        .w_full()
        .py(px(10.0))
        .flex()
        .flex_col()
        .child(div().text_size(px(16.0)).mb(px(19.0)).child(format!(
            "{} ({})",
            ui.t("SETTINGS_PROFILES_TRIGGER_TITLE"),
            ui.t("GENERIC_OPTIONAL")
        )))
        .child(path_label)
        .child(paragraph(ui.t("SETTINGS_PROFILES_APP_DESC")))
        .child(div().w_full().child(path))
        .child(div().mt(px(14.0)).child(overlay_label))
        .child(paragraph(ui.t("SETTINGS_PROFILES_OVERLAY_DESC")))
        .child(div().flex().child(overlay));

    let children = vec![
        ui.child(ChildRow::new().content(first)),
        ui.child(ChildRow::new().content(second)),
    ];
    let row = Row::new(id)
        .label(name_label)
        .win10_background()
        .expandable()
        .title_element(title)
        .input(delete)
        .children(children);
    ui.row(row)
}

pub fn render(ui: &mut Ui) -> Vec<AnyElement> {
    let displays = displays(ui);

    // SH1, SH11
    let mut items = vec![ui.paragraph_joined(ui.t("SETTINGS_HOTKEYS_DESC"))];
    if ui.model().has_native_brightness_hotkey() {
        let warn = ui.t("SETTINGS_HOTKEYS_NATIVE_BRIGHTNESS_WARN");
        items.push(note(ui, warn, true));
        let check = ui.t("SETTINGS_HOTKEYS_NATIVE_BRIGHTNESS_CHECK");
        items.push(note(ui, check, false));
    }
    // A hotkey that isn't an object (`[null]`) broke the React page; it is
    // left out here
    for (index, hotkey) in ui.model().hotkeys().iter().enumerate() {
        if hotkey.is_object() {
            items.push(hotkey_card(ui, index, hotkey, &displays));
        }
    }
    let add = ui.button(
        "hotkeys.add",
        format!("+ {}", ui.t("SETTINGS_HOTKEYS_ADD")),
        false,
        |m, now| m.add_hotkey(now),
    );
    items.push(div().my(px(14.0)).flex().child(add).into_any_element());
    let hotkeys = ui.section(Some(ui.t("SETTINGS_HOTKEYS_TITLE")), items);

    // SH20
    let title = ui.t("SETTINGS_HOTKEYS_BREAK_TITLE");
    let toggle = ui.toggle("hotkeysBreakLinkedLevels", title.clone(), false);
    let row = Row::new("hotkeys.break")
        .title(title)
        .description(ui.t("SETTINGS_HOTKEYS_BREAK_DESC"))
        .input(toggle);
    let rows = vec![ui.row(row)];
    let break_linked = ui.section(None, rows);

    // SH21
    let title = ui.t("SETTINGS_GENERAL_SCROLL_TITLE");
    let toggle = ui.toggle("scrollShortcut", title.clone(), false);
    let amount_title = ui.t("SETTINGS_HOTKEYS_SCROLL_AMOUNT");
    let amount_text = number_box_value(&ui.model().setting_text("scrollShortcutAmount"));
    let amount = ui.number_input(
        "hotkeys.scrollAmount",
        &amount_text,
        amount_title.clone(),
        |m, text, now| m.set_scroll_amount(text, now),
    );
    let amount = ui.child(ChildRow::new().title(amount_title).stack().input(amount));
    let invert_title = ui.t("SETTINGS_HOTKEYS_INVERT_SCROLL_TITLE");
    let invert_toggle = ui.toggle("invertScroll", invert_title.clone(), false);
    let invert = ui.child(
        ChildRow::new()
            .title(invert_title)
            .description(ui.t("SETTINGS_HOTKEYS_INVERT_SCROLL_DESC"))
            .input(invert_toggle),
    );
    let row = Row::new("hotkeys.scroll")
        .title(title.clone())
        .description(ui.t("SETTINGS_GENERAL_SCROLL_DESC"))
        .input(toggle)
        .child(amount)
        .child(invert);
    let rows = vec![ui.row(row)];
    let scroll = ui.section(Some(title), rows);

    // SH22
    let title = ui.t("SETTINGS_HOTKEYS_TOD_TITLE");
    let choices = SLEEP_ACTIONS
        .iter()
        .map(|(v, k)| Choice::new(*v, ui.t(k)))
        .collect();
    let select = ui.select_setting("sleepAction", choices, title.clone());
    let sleep_action = ui.model().setting_text("sleepAction");
    let mut note_lines = div()
        .flex()
        .flex_col()
        .italic()
        .child(description(ui.t("SETTINGS_HOTKEYS_TOD_NOTE")));
    if sleep_action == "ddcci" || sleep_action == "ps_ddcci" {
        note_lines = note_lines.child(
            div()
                .mt(px(17.0))
                .child(description(format!("⚠️ {}", ui.t("GENERIC_DDC_WARNING")))),
        );
    }
    let child = ui.child(ChildRow::new().description_element(note_lines));
    let row = Row::new("hotkeys.sleepAction")
        .title(title.clone())
        .description(ui.t("SETTINGS_HOTKEYS_TOD_DESC"))
        .input(select)
        .child(child);
    let rows = vec![ui.row(row)];
    let sleep = ui.section(Some(title), rows);

    // SH23
    let mut items = vec![ui.paragraph_joined(ui.t("SETTINGS_PROFILES_DESC"))];
    // A profile that isn't an object broke the React page; it is left out
    for (index, profile) in ui.model().profiles().iter().enumerate() {
        if profile.is_object() {
            items.push(profile_card(ui, index, profile, &displays));
        }
    }
    let add = ui.button(
        "profiles.add",
        format!("+ {}", ui.t("SETTINGS_PROFILES_ADD")),
        false,
        |m, now| m.add_profile(now),
    );
    items.push(div().my(px(14.0)).flex().child(add).into_any_element());
    let profiles = ui.section(Some(ui.t("SETTINGS_PROFILES_TITLE")), items);

    vec![hotkeys, break_linked, scroll, sleep, profiles]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::model::{AppInfo, SEND_THROTTLE};
    use std::time::Duration;

    /// The v1.18 settings of `fixtures/settings-load.json`, with a profile
    /// from its v1.17 case, and two displays as the worker reports them.
    fn model() -> SettingsModel {
        let mut m = SettingsModel::new(
            AppInfo::default(),
            json!({
                "hotkeys": [{
                    "accelerator": "Control+num9",
                    "actions": [{ "type": "offset", "target": "brightness", "monitors": {},
                        "allMonitors": true, "value": "5", "values": [0], "id": "a1" }],
                    "id": "h1", "active": true
                }],
                "profiles": [{ "name": "Game", "uuid": "p1" }],
                "scrollShortcut": true, "scrollShortcutAmount": 2, "invertScroll": false,
                "sleepAction": "ps", "hotkeysBreakLinkedLevels": true,
            }),
            Value::Null,
        );
        m.host_event(
            "monitors-updated",
            &json!({
                "UID4353": { "id": "\\\\?\\DISPLAY#DELA0FF#UID4353", "key": "UID4353",
                    "name": "DELL U2723QE", "type": "ddcci" },
                "UID8388688": { "id": "\\\\?\\DISPLAY#BOE0900#UID8388688", "key": "UID8388688",
                    "name": "Built-in Display", "type": "wmi" },
            }),
            Instant::now(),
        );
        m
    }

    fn sent_hotkeys(sent: &[Message]) -> Value {
        sent[0].data["newSettings"]["hotkeys"].clone()
    }

    #[test]
    fn recording_builds_the_accelerator() {
        let mut m = SettingsModel::new(AppInfo::default(), json!({ "hotkeys": [] }), Value::Null);
        let t0 = Instant::now();
        m.add_hotkey(t0);
        let id = m.hotkeys()[0]["id"].as_str().unwrap().to_owned();
        let start = m.start_hotkey_recording(&id);
        assert_eq!(start[0].channel, "set-native-hotkey-recording");
        assert_eq!(start[0].data, json!(true));
        m.hotkey_key_down("Control", t0);
        m.hotkey_key_down("Alt", t0);
        m.hotkey_key_down("Up", t0);
        assert_eq!(m.hotkeys()[0]["accelerator"], "Control+Alt+Up");
        let sent = m.flush(t0 + Duration::from_secs(1));
        assert_eq!(
            sent[0].data["newSettings"]["hotkeys"][0]["accelerator"],
            "Control+Alt+Up"
        );
        // SH9: a brightness key replaces it
        m.host_event("native-brightness-key", &json!("BrightnessUp"), t0);
        assert_eq!(m.hotkeys()[0]["accelerator"], "BrightnessUp");
        assert!(m.has_native_brightness_hotkey());
        m.stop_hotkey_recording();
        m.host_event("native-brightness-key", &json!("BrightnessDown"), t0);
        assert_eq!(m.hotkeys()[0]["accelerator"], "BrightnessUp");
        m.clear_hotkey(&id, t0);
        assert_eq!(m.hotkeys()[0]["accelerator"], "");
        assert!(!m.has_native_brightness_hotkey());
    }

    #[test]
    fn new_actions_share_nothing() {
        let (a, b) = (default_action(), default_action());
        assert_ne!(a["id"], b["id"]);
        // SH13: ticking a display in one new action leaves the next alone
        let mut m = model();
        let t0 = Instant::now();
        m.add_hotkey_action(0, t0);
        m.set_action_monitor(0, 1, "\\\\?\\DISPLAY#DELA0FF#UID4353", true, t0);
        m.add_hotkey_action(0, t0);
        let actions = m.hotkeys()[0]["actions"].clone();
        assert_eq!(actions.as_array().unwrap().len(), 3);
        assert_eq!(
            actions[1]["monitors"]["\\\\?\\DISPLAY#DELA0FF#UID4353"],
            true
        );
        assert_eq!(actions[2]["monitors"], json!({}));
        assert_ne!(actions[1]["id"], actions[2]["id"]);
    }

    #[test]
    fn hotkeys_are_added_and_deleted_whole() {
        let mut m = model();
        let t0 = Instant::now();
        let sent = m.add_hotkey(t0);
        let list = sent_hotkeys(&sent);
        assert_eq!(list.as_array().unwrap().len(), 2);
        assert_eq!(list[1]["accelerator"], "");
        assert_eq!(list[1]["actions"][0]["type"], "set");
        assert_eq!(list[1]["actions"][0]["values"], json!([0]));
        let later = t0 + SEND_THROTTLE;
        m.flush(later);
        let sent = m.delete_hotkey(0, later);
        assert_eq!(sent_hotkeys(&sent).as_array().unwrap().len(), 1);
        assert_ne!(m.hotkeys()[0]["id"], "h1");
        assert!(m.delete_hotkey(5, later).is_empty());
    }

    #[test]
    fn old_hotkey_objects_are_left_alone() {
        // SH12: the pre-v1.14 object (the "downgrade" case) can't be added to
        let mut m = SettingsModel::new(
            AppInfo::default(),
            json!({ "hotkeys": { "0": { "accelerator": "Ctrl+Alt+Up" } } }),
            Value::Null,
        );
        assert!(m.add_hotkey(Instant::now()).is_empty());
        assert!(m.hotkeys().is_empty());
        // A missing list starts one
        let mut m = SettingsModel::new(AppInfo::default(), json!({}), Value::Null);
        assert_eq!(m.add_hotkey(Instant::now()).len(), 1);
        assert_eq!(m.hotkeys().len(), 1);
    }

    #[test]
    fn actions_change_in_place() {
        let mut m = model();
        let t0 = Instant::now();
        m.edit_hotkey_action(0, 0, t0, |a| {
            a.insert("type".into(), json!("cycle"));
        });
        // SH19: the fix appends a number
        m.add_action_cycle_value(0, 0, t0);
        m.set_action_cycle_value(0, 0, 1, "25", t0);
        m.add_action_cycle_value(0, 0, t0);
        assert_eq!(m.hotkeys()[0]["actions"][0]["values"], json!([0, "25", 0]));
        m.delete_action_cycle_value(0, 0, 1, t0);
        assert_eq!(m.hotkeys()[0]["actions"][0]["values"], json!([0, 0]));
        // SH18: text, as the number box gives it
        m.set_action_value(0, 0, "-10", t0);
        assert_eq!(m.hotkeys()[0]["actions"][0]["value"], "-10");
        m.set_action_value(0, 0, "-", t0);
        assert_eq!(m.hotkeys()[0]["actions"][0]["value"], "");
        // SH17
        m.set_action_target_choice(0, 0, "vcp", t0);
        assert_eq!(m.hotkeys()[0]["actions"][0]["target"], "");
        m.set_action_target_choice(0, 0, "contrast", t0);
        assert_eq!(m.hotkeys()[0]["actions"][0]["target"], "contrast");
        // SH14
        m.add_hotkey_action(0, t0);
        m.delete_hotkey_action(0, 0, t0);
        let actions = m.hotkeys()[0]["actions"].clone();
        assert_eq!(actions.as_array().unwrap().len(), 1);
        assert_eq!(actions[0]["type"], "set");
        // Every change is one throttled send of the whole list
        let sent = m.flush(t0 + SEND_THROTTLE);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent_hotkeys(&sent), json!(m.hotkeys()));
    }

    #[test]
    fn add_action_makes_the_list() {
        let mut m = SettingsModel::new(
            AppInfo::default(),
            json!({ "hotkeys": [{ "id": "k", "accelerator": "F1" }] }),
            Value::Null,
        );
        m.add_hotkey_action(0, Instant::now());
        assert_eq!(m.hotkeys()[0]["actions"].as_array().unwrap().len(), 1);
        // SH19: no list of values, nothing to add to
        m.edit_hotkey_action(0, 0, Instant::now(), |a| {
            a.remove("values");
        });
        m.add_action_cycle_value(0, 0, Instant::now());
        assert!(m.hotkeys()[0]["actions"][0].get("values").is_none());
    }

    #[test]
    fn targets_and_number_boxes() {
        assert_eq!(target_choice("brightness"), "brightness");
        assert_eq!(target_choice("powerState"), "powerState");
        assert_eq!(target_choice("0x60"), "vcp");
        assert_eq!(target_choice(""), "vcp");
        for ok in ["5", "-5", "0.5", ".5", "1e3", "-1E-2"] {
            assert_eq!(number_box_value(ok), ok);
        }
        for bad in ["", "-", "1.", "1e", "abc", "+5", "5px"] {
            assert_eq!(number_box_value(bad), "", "{bad}");
        }
        assert_eq!(number_box_text(None), "0");
        assert_eq!(number_box_text(Some(&json!([0]))), "0");
        assert_eq!(number_box_text(Some(&json!("10"))), "10");
        assert_eq!(number_box_text(Some(&json!(-5))), "-5");
    }

    #[test]
    fn scroll_amount_follows_parse_int() {
        let mut m = model();
        let t0 = Instant::now();
        let sent = m.set_scroll_amount("7", t0);
        assert_eq!(sent[0].data["newSettings"]["scrollShortcutAmount"], 7);
        m.set_scroll_amount("2.9", t0);
        assert_eq!(m.setting("scrollShortcutAmount"), Some(&json!(2)));
        // Fix (checklist SH21): an empty box saved NaN (null)
        assert!(m.set_scroll_amount("", t0).is_empty());
        assert_eq!(m.setting("scrollShortcutAmount"), Some(&json!(2)));
    }

    #[test]
    fn profiles_are_added_edited_and_deleted() {
        let mut m = model();
        let t0 = Instant::now();
        // SH27
        let sent = m.add_profile(t0);
        let list = sent[0].data["newSettings"]["profiles"].clone();
        assert_eq!(list.as_array().unwrap().len(), 2);
        // React gave the drawn profile `monitors: {}`
        assert_eq!(
            list[0],
            json!({ "name": "Game", "uuid": "p1", "monitors": {} })
        );
        assert_eq!(list[1]["overlayType"], "normal");
        assert_ne!(list[1]["id"], list[1]["uuid"]);
        // SH24, SH26
        m.set_profile_value(1, "name", json!("Movie"), t0);
        m.set_profile_value(1, "setBrightness", json!(true), t0);
        m.set_profile_level(1, "\\\\?\\DISPLAY#DELA0FF#UID4353", 30.0, t0);
        m.set_profile_value(1, "overlayType", json!("aggressive"), t0);
        let profile = m.profiles()[1].clone();
        assert_eq!(profile["name"], "Movie");
        assert_eq!(profile["monitors"]["\\\\?\\DISPLAY#DELA0FF#UID4353"], 30);
        assert_eq!(profile["overlayType"], "aggressive");
        // Deleting goes at once without the echo, and the edit still
        // waiting in the throttle no longer brings the profile back
        let sent = m.delete_profile(0, t0);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].data["sendUpdate"], false);
        assert_eq!(sent[0].data["newSettings"]["profiles"][0]["name"], "Movie");
        let later = m.flush(t0 + SEND_THROTTLE);
        assert_eq!(
            later[0].data["newSettings"]["profiles"],
            json!(m.profiles())
        );
        assert_eq!(m.profiles().len(), 1);
    }

    #[test]
    fn deleting_with_nothing_waiting_sends_once() {
        let mut m = model();
        let t0 = Instant::now();
        let sent = m.delete_profile(0, t0);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].data["sendUpdate"], false);
        assert!(m.flush(t0 + SEND_THROTTLE).is_empty());
    }

    #[test]
    fn no_profile_list_no_new_profile() {
        let mut m = SettingsModel::new(AppInfo::default(), json!({}), Value::Null);
        assert!(m.add_profile(Instant::now()).is_empty());
        assert!(m.profiles().is_empty());
    }

    #[test]
    fn profile_number_boxes_cap() {
        assert_eq!(profile_level("150"), 100.0);
        assert_eq!(profile_level(""), 0.0);
        assert_eq!(profile_level("-3"), 0.0);
        assert_eq!(profile_level("41.5"), 41.5);
        assert_eq!(json_number(41.0), json!(41));
    }
}
