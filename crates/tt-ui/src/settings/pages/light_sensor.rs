//! Light Sensor (checklist SL1 to SL8): "Enable feature" with the sensor
//! type and polling interval, then, while on, the chosen sensor's card
//! (Windows, Yocto or the fake one) and each display's lux range.
//!
//! SL1's re-sending of the cached monitors when the page opens isn't
//! needed: the model always has the last list. The sensor statuses
//! (`light-sensor--windows`, `--yocto`) are the model's last ones; React
//! threw them away each time a sensor's card was drawn anew.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyElement, FontWeight, Task, div, px, rgb};
use serde_json::{Map, Value, json};

use crate::json::{str_field, to_number};
use crate::model::{Message, num};
use crate::settings::controls::{ChildRow, Choice, Row, description};
use crate::settings::model::{SettingsModel, change, value_text};
use crate::settings::window::Ui;

/// How long the polling interval waits for typing to stop (SL3).
pub const POLLING_WAIT: Duration = Duration::from_secs(1);

/// Where the polling interval being typed is kept, and a count of its
/// edits, in [`SettingsModel::scratch`].
const POLLING_DRAFT: &str = "lightSensor.pollingDraft";
const POLLING_EDITS: &str = "lightSensor.pollingEdits";

const VIRTUALHUB_GUIDE: &str =
    "https://www.yoctopuce.com/EN/article/for-the-beginners/the-virtualhub-a-multi-purpose-tool";
const YOCTO_MANUAL: &str =
    "https://www.yoctopuce.com/EN/products/yocto-light-v5/doc/LIGHTMK5.usermanual.html";
const YOCTO_DEFAULT_URL: &str = "http://127.0.0.1:4444";

/// A display's lux range (SL7, SL8).
#[derive(Debug, Clone, PartialEq)]
pub struct LuxRange {
    pub enabled: bool,
    pub min: Value,
    pub max: Value,
}

/// What the Windows sensor card shows (SL4).
#[derive(Debug, Clone, PartialEq)]
pub struct WindowsSensorStatus {
    pub found: bool,
    /// "12.3", when found and read.
    pub lux: Option<String>,
    /// Each sensor's name, else its device id, else "Sensor N".
    pub sensors: Vec<String>,
}

/// What the Yocto card shows (SL5).
#[derive(Debug, Clone, PartialEq)]
pub enum YoctoStatus {
    NoHub,
    NoSensor,
    Found { lux: Option<String> },
}

/// `Number(text)`, as JSON (NaN becomes `null`).
fn number_value(text: &str) -> Value {
    num(to_number(&Value::String(text.to_owned())))
}

impl SettingsModel {
    /// `settings.lightSensor`, or the page's own defaults when missing
    /// (SL2: they differ from the host's).
    pub fn light_sensor(&self) -> Value {
        match self.setting("lightSensor") {
            Some(v @ Value::Object(_)) => v.clone(),
            _ => json!({
                "enabled": true,
                "active": "windows",
                "sensors": {
                    "yocto": { "hubUrl": "user:password@localhost" },
                    "fake": { "overriddenLux": 2 },
                    "windows": {}
                },
                "monitorSettings": {}
            }),
        }
    }

    /// The whole `lightSensor` object sent with one field changed (SL2).
    pub fn set_light_sensor(&mut self, field: &str, value: Value, now: Instant) -> Vec<Message> {
        let mut sensor = self.light_sensor();
        sensor[field] = value;
        self.apply_local("lightSensor", sensor.clone());
        self.send_settings(change("lightSensor", sensor), now)
    }

    /// The sensor in use (`active ?? "fake"`).
    pub fn active_light_sensor(&self) -> String {
        match self.light_sensor().get("active") {
            None | Some(Value::Null) => "fake".to_owned(),
            Some(v) => value_text(Some(v)),
        }
    }

    /// The polling interval the box shows (SL3): what is being typed, else
    /// `sensorPollingInterval || 5`.
    pub fn polling_interval_text(&mut self) -> String {
        if let Some(Value::String(draft)) = self.scratch().get(POLLING_DRAFT) {
            return draft.clone();
        }
        let saved = self.light_sensor().get("sensorPollingInterval").cloned();
        if crate::json::truthy(saved.as_ref()) {
            value_text(saved.as_ref())
        } else {
            "5".to_owned()
        }
    }

    /// How many edits the polling box has had: the page starts a 1 s wait
    /// each time this changes.
    pub fn polling_edits(&mut self) -> u64 {
        self.scratch()
            .get(POLLING_EDITS)
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    /// The polling box typed in (SL3): kept, and sent once typing stops
    /// for [`POLLING_WAIT`] ([`Self::send_polling_interval`]).
    pub fn type_polling_interval(&mut self, text: &str) -> Vec<Message> {
        let edits = self.polling_edits() + 1;
        let scratch = self.scratch();
        scratch.insert(POLLING_DRAFT.to_owned(), Value::String(text.to_owned()));
        scratch.insert(POLLING_EDITS.to_owned(), json!(edits));
        Vec::new()
    }

    /// The wait after edit number `edits` ended: saves
    /// `sensorPollingInterval` as a number, unless another edit came since.
    /// A wait still running when the window closes is dropped, as today.
    pub fn send_polling_interval(&mut self, edits: u64, now: Instant) -> Vec<Message> {
        if self.polling_edits() != edits {
            return Vec::new();
        }
        let Some(Value::String(text)) = self.scratch().remove(POLLING_DRAFT) else {
            return Vec::new();
        };
        self.set_light_sensor("sensorPollingInterval", number_value(&text), now)
    }

    /// A display's range (SL8: no entry shows unticked, 5 and 250).
    pub fn lux_range(&self, monitor_key: &str) -> LuxRange {
        let entry = self
            .light_sensor()
            .get("monitorSettings")
            .and_then(|m| m.get(monitor_key))
            .filter(|e| crate::json::truthy(Some(e)))
            .cloned();
        match entry {
            Some(e) => LuxRange {
                enabled: crate::json::truthy(e.get("enabled")),
                min: e.get("minLux").cloned().unwrap_or(Value::Null),
                max: e.get("maxLux").cloned().unwrap_or(Value::Null),
            },
            None => LuxRange {
                enabled: false,
                min: json!(5),
                max: json!(250),
            },
        }
    }

    /// `monitorSettings[key]` with one field changed. A display with no
    /// entry gets `{ minLux: 5, maxLux: 250, enabled: false }` first.
    /// Fix (checklist SL8): it was `enabled: true`, so changing a lux value
    /// turned the display on without it being ticked.
    fn set_lux_field(
        &mut self,
        monitor_key: &str,
        field: &str,
        value: Value,
        now: Instant,
    ) -> Vec<Message> {
        let sensor = self.light_sensor();
        let mut all = match sensor.get("monitorSettings") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let mut entry = match all.get(monitor_key) {
            Some(e) if crate::json::truthy(Some(e)) => e.clone(),
            _ => json!({ "minLux": 5, "maxLux": 250, "enabled": false }),
        };
        entry[field] = value;
        all.insert(monitor_key.to_owned(), entry);
        self.set_light_sensor("monitorSettings", Value::Object(all), now)
    }

    /// "0% at" or "100% at" typed in (SL7): saved as a number.
    pub fn set_lux(
        &mut self,
        monitor_key: &str,
        max: bool,
        text: &str,
        now: Instant,
    ) -> Vec<Message> {
        let field = if max { "maxLux" } else { "minLux" };
        self.set_lux_field(monitor_key, field, number_value(text), now)
    }

    /// A display's checkbox (SL7).
    pub fn set_lux_enabled(&mut self, monitor_key: &str, on: bool, now: Instant) -> Vec<Message> {
        self.set_lux_field(monitor_key, "enabled", Value::Bool(on), now)
    }

    /// `lightSensor.sensors` with one sensor's field changed (SL5, SL6).
    fn set_sensor_field(
        &mut self,
        sensor: &str,
        fallback: Value,
        field: &str,
        value: Value,
        now: Instant,
    ) -> Vec<Message> {
        let mut sensors = match self.light_sensor().get("sensors") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let mut entry = match sensors.get(sensor) {
            Some(e) if crate::json::truthy(Some(e)) && !e.is_null() => e.clone(),
            _ => fallback,
        };
        entry[field] = value;
        sensors.insert(sensor.to_owned(), entry);
        self.set_light_sensor("sensors", Value::Object(sensors), now)
    }

    /// The fake sensor's lux (SL6): `sensors.fake.overriddenLux`, default 100.
    pub fn fake_lux_text(&self) -> String {
        let sensor = self.light_sensor();
        match sensor.get("sensors").and_then(|s| s.get("fake")) {
            Some(fake) if crate::json::truthy(Some(fake)) => value_text(fake.get("overriddenLux")),
            _ => "100".to_owned(),
        }
    }

    /// The fake sensor's lux typed in (SL6), saved as a number.
    pub fn set_fake_lux(&mut self, text: &str, now: Instant) -> Vec<Message> {
        let fallback = json!({ "overriddenLux": 100 });
        self.set_sensor_field("fake", fallback, "overriddenLux", number_value(text), now)
    }

    /// The VirtualHub address the box shows (SL5): `hubUrl ||` the default.
    pub fn yocto_url(&self) -> String {
        let url = self
            .setting_at(&["lightSensor", "sensors", "yocto", "hubUrl"])
            .cloned();
        if crate::json::truthy(url.as_ref()) {
            value_text(url.as_ref())
        } else {
            YOCTO_DEFAULT_URL.to_owned()
        }
    }

    /// The VirtualHub address typed in (SL5), saved on every keystroke.
    pub fn set_yocto_url(&mut self, text: &str, now: Instant) -> Vec<Message> {
        let fallback = json!({ "hubUrl": YOCTO_DEFAULT_URL });
        self.set_sensor_field("yocto", fallback, "hubUrl", json!(text), now)
    }

    /// The Windows sensor card's state (SL4), from the last
    /// `light-sensor--windows`.
    pub fn windows_sensor_status(&self) -> WindowsSensorStatus {
        let status = self.light_sensor_windows();
        let count = status.get("sensorCount");
        // Before any status React's state had `sensorCount: 0`
        // (`sensorCount === 0`)
        let found = !(status.is_null() || count.and_then(Value::as_f64) == Some(0.0));
        let lux = status
            .get("currentLux")
            .and_then(Value::as_f64)
            .filter(|_| count.is_some_and(|c| to_number(c) > 0.0))
            .map(|l| format!("{l:.1}"));
        let sensors = match status.get("sensorsAvailable") {
            Some(Value::Array(list)) => list
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let field = |k: &str| s.get(k).filter(|v| !v.is_null());
                    match field("name").or_else(|| field("deviceId")) {
                        Some(v) => value_text(Some(v)),
                        None => self.t_args(
                            "SETTINGS_LIGHT_SENSOR_WINDOWS_SENSOR_INDEX",
                            &[&(i + 1).to_string()],
                        ),
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        WindowsSensorStatus {
            found,
            lux,
            sensors,
        }
    }

    /// The Yocto card's state (SL5), from the last `light-sensor--yocto`.
    pub fn yocto_status(&self) -> YoctoStatus {
        let status = self.light_sensor_yocto();
        if !crate::json::truthy(status.get("hubConnected")) {
            YoctoStatus::NoHub
        } else if !crate::json::truthy(status.get("sensorConnected")) {
            YoctoStatus::NoSensor
        } else {
            let lux = status
                .get("lux")
                .filter(|l| !l.is_null())
                .map(|l| value_text(Some(l)));
            YoctoStatus::Found { lux }
        }
    }
}

/// The polling interval's 1 s wait (SL3).
#[derive(Default)]
struct PollingWait {
    edits: u64,
    _task: Option<Task<()>>,
}

/// Starts the 1 s wait after the latest polling edit; replacing the task
/// cancels the earlier wait.
fn schedule_polling(ui: &mut Ui) {
    let edits = ui.win.model.polling_edits();
    if ui.page_state::<PollingWait>().edits == edits {
        return;
    }
    let task = ui.cx.spawn(async move |this, cx| {
        cx.background_executor().timer(POLLING_WAIT).await;
        this.update(cx, |this, cx| {
            let messages = this.model.send_polling_interval(edits, Instant::now());
            this.dispatch(messages, cx);
        })
        .ok();
    });
    *ui.page_state::<PollingWait>() = PollingWait {
        edits,
        _task: Some(task),
    };
}

/// A glyph in the icon font, coloured.
fn glyph(ui: &Ui, glyph: &'static str, color: u32) -> AnyElement {
    div()
        .font_family(ui.look.icon_font)
        .text_color(rgb(color))
        .child(glyph)
        .into_any_element()
}

/// A line of text with a glyph after it.
fn text_and_glyph(ui: &Ui, text: String, icon: &'static str, color: u32) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .my(px(14.0))
        .child(text)
        .child(glyph(ui, icon, color))
        .into_any_element()
}

/// SL4
fn windows_card(ui: &mut Ui) -> AnyElement {
    let status = ui.model().windows_sensor_status();
    let mut first = div().flex().flex_col();
    first = if status.found {
        let text = ui.t("SETTINGS_LIGHT_SENSOR_WINDOWS_FOUND");
        first.child(text_and_glyph(ui, text, "\u{E73E}", 0x008000))
    } else {
        let text = ui.t("SETTINGS_LIGHT_SENSOR_WINDOWS_NOT_FOUND");
        first.child(text_and_glyph(ui, text, "\u{E783}", 0xff0000))
    };
    if let Some(lux) = &status.lux {
        first = first.child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.0))
                .mb(px(14.0))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(ui.t("SETTINGS_LIGHT_SENSOR_WINDOWS_CURRENT")),
                )
                .child(format!("{lux} {}", ui.t("GENERIC_LUX"))),
        );
    }
    let mut row = Row::new("light.windows")
        .title(ui.t("SETTINGS_LIGHT_SENSOR_WINDOWS_TITLE"))
        .description(ui.t("SETTINGS_LIGHT_SENSOR_WINDOWS_DESC"))
        .child(ui.child(ChildRow::new().content(first)));
    if !status.sensors.is_empty() {
        let mut list = div().flex().flex_col().my(px(14.0)).child(
            div()
                .mb(px(14.0))
                .font_weight(FontWeight::BOLD)
                .child(ui.t("SETTINGS_LIGHT_SENSOR_WINDOWS_AVAILABLE")),
        );
        for name in status.sensors {
            list = list.child(div().pl(px(20.0)).child(description(format!("•  {name}"))));
        }
        row = row.child(ui.child(ChildRow::new().content(list)));
    }
    ui.row(row)
}

/// SL5
fn yocto_card(ui: &mut Ui) -> AnyElement {
    let status = ui.model().yocto_status();
    let state = match &status {
        YoctoStatus::NoHub => {
            let label = format!("{}:", ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_HUB_NOT_FOUND"));
            let link = ui.link("light.yocto.guide", VIRTUALHUB_GUIDE, VIRTUALHUB_GUIDE);
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.0))
                .my(px(14.0))
                .child(label)
                .child(link)
                .into_any_element()
        }
        YoctoStatus::NoSensor => {
            let text = ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_NOT_FOUND");
            text_and_glyph(ui, text, "\u{E783}", 0xff0000)
        }
        YoctoStatus::Found { lux } => {
            let mut text = ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_FOUND");
            if let Some(lux) = lux {
                text.push_str(&format!(" {lux} {}", ui.t("GENERIC_LUX")));
            }
            div().my(px(14.0)).child(text).into_any_element()
        }
    };
    let first = ui.child(ChildRow::new().content(state));

    let manual = ui.link("light.yocto.manual", YOCTO_MANUAL, YOCTO_MANUAL);
    let url_label = ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_URL_LABEL");
    let url = ui.model().yocto_url();
    let input = ui.text_input(
        "light.yocto.url",
        &url,
        YOCTO_DEFAULT_URL,
        url_label.clone(),
        |m, text, now| m.set_yocto_url(text, now),
    );
    let connection = if matches!(status, YoctoStatus::NoHub) {
        div()
            .flex()
            .flex_row()
            .gap(px(4.0))
            .child(glyph(ui, "\u{E783}", 0xff0000))
            .child(ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_DISCONNECTED"))
            .into_any_element()
    } else {
        div()
            .font_family(ui.look.icon_font)
            .child("\u{E73E}")
            .into_any_element()
    };
    let help = div()
        .flex()
        .flex_col()
        .child(div().my(px(14.0)).child(description(
            ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_INSTALL_DESC"),
        )))
        .child(
            div()
                .child(description(format!(
                    "{} {}",
                    ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_IMPORTANT"),
                    ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_AUTOSTART")
                )))
                .child(
                    div()
                        .italic()
                        .child(format!("{}: ", ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_SERVICE"))),
                )
                .child(manual),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .my(px(14.0))
                .child(url_label)
                .child(div().flex_1().max_w(px(300.0)).child(input))
                .child(connection),
        );
    let second = ui.child(ChildRow::new().content(help));
    let row = Row::new("light.yocto")
        .title(ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_TITLE"))
        .description(ui.t("SETTINGS_LIGHT_SENSOR_YOCTO_DESC"))
        .child(first)
        .child(second);
    ui.row(row)
}

/// SL6
fn fake_card(ui: &mut Ui) -> AnyElement {
    let label = ui.t("SETTINGS_LIGHT_SENSOR_FAKE_LUX_LABEL");
    let lux = ui.model().fake_lux_text();
    let input = ui.number_input("light.fake.lux", &lux, label.clone(), |m, text, now| {
        m.set_fake_lux(text, now)
    });
    let content = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(label)
        .child(input)
        .child(ui.t("GENERIC_LUX"));
    let child = ui.child(
        ChildRow::new()
            .title(ui.t("SETTINGS_LIGHT_SENSOR_FAKE_LUX_TITLE"))
            .description(ui.t("SETTINGS_LIGHT_SENSOR_FAKE_LUX_DESC"))
            .content(content),
    );
    let row = Row::new("light.fake")
        .title(ui.t("SETTINGS_LIGHT_SENSOR_FAKE_TITLE"))
        .description(ui.t("SETTINGS_LIGHT_SENSOR_FAKE_DESC"))
        .child(child);
    ui.row(row)
}

/// SL7, SL8
fn monitors_card(ui: &mut Ui) -> AnyElement {
    let mut desc = div()
        .flex()
        .flex_col()
        .child(description(ui.t("SETTINGS_LIGHT_SENSOR_MONITORS_DESC")));
    for key in ["_MIN", "_MAX", "_INTERPOLATE"] {
        let text = ui.t(&format!("SETTINGS_LIGHT_SENSOR_MONITORS_DESC{key}"));
        desc = desc.child(div().pl(px(20.0)).child(description(format!("•  {text}"))));
    }
    let monitors: Vec<Value> = ui.model().monitor_list().into_iter().cloned().collect();
    let min_label = ui.t("SETTINGS_LIGHT_SENSOR_MONITORS_MIN_LABEL");
    let max_label = ui.t("SETTINGS_LIGHT_SENSOR_MONITORS_MAX_LABEL");
    let mut children = Vec::new();
    for monitor in monitors {
        let key = str_field(&monitor, "key").unwrap_or_default().to_owned();
        // The hardware name: React passed no renames
        let name = str_field(&monitor, "name").unwrap_or_default().to_owned();
        let range = ui.model().lux_range(&key);
        let k = key.clone();
        let check = ui.switch(
            &format!("light.monitor.{key}"),
            range.enabled,
            name.clone(),
            false,
            move |m, on, now| m.set_lux_enabled(&k, on, now),
        );
        let mut boxes = Vec::new();
        for (max, label, value) in [
            (false, &min_label, &range.min),
            (true, &max_label, &range.max),
        ] {
            let k = key.clone();
            let input = ui.number_input(
                &format!("light.monitor.{key}.{}", if max { "max" } else { "min" }),
                &value_text(Some(value)),
                format!("{name} {label}"),
                move |m, text, now| m.set_lux(&k, max, text, now),
            );
            boxes.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(div().text_size(px(12.0)).child(label.clone()))
                    .child(input),
            );
        }
        let [min_box, max_box] = <[_; 2]>::try_from(boxes).ok().expect("two boxes");
        let content = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .py(px(6.0))
            .child(div().pt(px(17.0)).child(check))
            .child(div().font_weight(FontWeight::BOLD).child(name))
            .child(div().ml_auto().child(min_box))
            .child(max_box)
            .child(div().pt(px(17.0)).child(ui.t("GENERIC_LUX")));
        children.push(ui.child(ChildRow::new().content(content)));
    }
    let row = Row::new("light.monitors")
        .title(ui.t("SETTINGS_LIGHT_SENSOR_MONITORS_TITLE"))
        .description_element(desc)
        .children(children);
    ui.row(row)
}

pub fn render(ui: &mut Ui) -> Vec<AnyElement> {
    schedule_polling(ui);
    let sensor = ui.model().light_sensor();
    let intro = ui.paragraph_joined(ui.t("SETTINGS_LIGHT_SENSOR_DESC"));

    // SL3
    let title = ui.t("SETTINGS_LIGHT_SENSOR_ENABLE");
    let enabled = crate::json::truthy(sensor.get("enabled"));
    let toggle = ui.switch(
        "light.enabled",
        enabled,
        title.clone(),
        true,
        |m, on, now| m.set_light_sensor("enabled", Value::Bool(on), now),
    );
    let type_title = ui.t("SETTINGS_LIGHT_SENSOR_TYPE_TITLE");
    let choices = vec![
        Choice::new("yocto", ui.t("SETTINGS_LIGHT_SENSOR_TYPE_YOCTO")),
        Choice::new("fake", ui.t("SETTINGS_LIGHT_SENSOR_TYPE_FAKE")),
        Choice::new("windows", ui.t("SETTINGS_LIGHT_SENSOR_TYPE_WINDOWS")),
    ];
    let active = ui.model().active_light_sensor();
    let select = ui.select(
        "light.active",
        choices,
        &active,
        type_title.clone(),
        |m, v, now| m.set_light_sensor("active", Value::String(v.to_owned()), now),
    );
    let type_row = ui.child(
        ChildRow::new()
            .title(type_title)
            .description(ui.t("SETTINGS_LIGHT_SENSOR_TYPE_DESC"))
            .input(select),
    );
    let polling_title = ui.t("SETTINGS_LIGHT_SENSOR_POLLING_TITLE");
    let polling = ui.win.model.polling_interval_text();
    let input = ui.number_input(
        "light.polling",
        &polling,
        polling_title.clone(),
        |m, text, _| m.type_polling_interval(text),
    );
    let polling_row = ui.child(
        ChildRow::new()
            .title(polling_title)
            .description(ui.t("SETTINGS_LIGHT_SENSOR_POLLING_DESC"))
            .input(input),
    );
    let row = Row::new("light.enable")
        .title(title)
        .input(toggle)
        .child(type_row)
        .child(polling_row);
    let mut items = vec![intro, div().h(px(19.0)).into_any_element(), ui.row(row)];

    // SL1
    if enabled {
        match active.as_str() {
            "yocto" => items.push(yocto_card(ui)),
            "fake" => items.push(fake_card(ui)),
            "windows" => items.push(windows_card(ui)),
            _ => {}
        }
        items.push(monitors_card(ui));
    }

    vec![ui.section(Some(ui.t("SETTINGS_LIGHT_SENSOR_TITLE")), items)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::model::AppInfo;

    /// The host's defaults (`fixtures/settings-load.json`).
    fn model() -> SettingsModel {
        let path = format!(
            "{}/../../fixtures/settings-load.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let settings = serde_json::from_str(file["cases"][0]["output"].as_str().unwrap()).unwrap();
        SettingsModel::new(AppInfo::default(), settings, Value::Null)
    }

    fn sent_sensor(messages: &[Message]) -> Value {
        messages[0].data["newSettings"]["lightSensor"].clone()
    }

    #[test]
    fn polling_waits_for_the_last_edit() {
        // SL3
        let mut m = model();
        assert_eq!(m.polling_interval_text(), "10");
        assert!(m.type_polling_interval("3").is_empty());
        let first = m.polling_edits();
        m.type_polling_interval("30");
        assert_eq!(m.polling_interval_text(), "30");
        // The first wait ends after a second edit: nothing
        assert!(m.send_polling_interval(first, Instant::now()).is_empty());
        let edits = m.polling_edits();
        let sent = m.send_polling_interval(edits, Instant::now());
        let sensor = sent_sensor(&sent);
        assert_eq!(sensor["sensorPollingInterval"], json!(30));
        // The rest of the object goes too
        assert_eq!(sensor["active"], json!("fake"));
        assert_eq!(m.polling_interval_text(), "30");
    }

    #[test]
    fn an_empty_polling_box_saves_zero_and_shows_five() {
        let mut m = model();
        m.type_polling_interval("");
        let edits = m.polling_edits();
        let sent = m.send_polling_interval(edits, Instant::now());
        assert_eq!(sent_sensor(&sent)["sensorPollingInterval"], json!(0));
        assert_eq!(m.polling_interval_text(), "5");
    }

    #[test]
    fn a_new_display_stays_off_when_its_lux_changes() {
        // Fix (checklist SL8): it was turned on without being ticked
        let mut m = model();
        let key = "4&1&0&UID2";
        assert_eq!(
            m.lux_range(key),
            LuxRange {
                enabled: false,
                min: json!(5),
                max: json!(250)
            }
        );
        let sent = m.set_lux(key, true, "300", Instant::now());
        assert_eq!(
            sent_sensor(&sent)["monitorSettings"][key],
            json!({ "minLux": 5, "maxLux": 300, "enabled": false })
        );
        assert!(!m.lux_range(key).enabled);
        let later = Instant::now() + Duration::from_secs(1);
        m.set_lux_enabled(key, true, later);
        assert!(m.lux_range(key).enabled);
        m.set_lux_enabled(key, false, later);
        m.set_lux(key, false, "abc", later);
        let range = m.lux_range(key);
        assert!(!range.enabled);
        assert_eq!(range.min, Value::Null);
    }

    #[test]
    fn sensor_fields_keep_the_others() {
        // SL5, SL6
        let mut m = model();
        assert_eq!(m.fake_lux_text(), "50");
        assert_eq!(m.yocto_url(), "user:password@localhost");
        let t0 = Instant::now();
        m.set_fake_lux("120", t0);
        m.set_yocto_url("", t0);
        let sensors = m.light_sensor()["sensors"].clone();
        assert_eq!(sensors["fake"], json!({ "overriddenLux": 120 }));
        assert_eq!(sensors["yocto"], json!({ "hubUrl": "" }));
        assert_eq!(sensors["windows"], json!({}));
        assert_eq!(m.yocto_url(), "http://127.0.0.1:4444");
    }

    #[test]
    fn windows_status() {
        // SL4
        let mut m = model();
        assert!(!m.windows_sensor_status().found);
        m.host_event(
            "light-sensor--windows",
            &json!({
                "sensorsAvailable": [{ "name": "ALS" }, { "deviceId": "\\\\?\\X" }, {}],
                "sensorCount": 3,
                "currentLux": 123.456
            }),
            Instant::now(),
        );
        let status = m.windows_sensor_status();
        assert!(status.found);
        assert_eq!(status.lux.as_deref(), Some("123.5"));
        assert_eq!(status.sensors, ["ALS", "\\\\?\\X", "Sensor 3"]);
        m.host_event(
            "light-sensor--windows",
            &json!({ "sensorsAvailable": [], "sensorCount": 0, "currentLux": null }),
            Instant::now(),
        );
        assert!(!m.windows_sensor_status().found);
    }

    #[test]
    fn yocto_status() {
        // SL5
        let mut m = model();
        assert_eq!(m.yocto_status(), YoctoStatus::NoHub);
        let now = Instant::now();
        m.host_event(
            "light-sensor--yocto",
            &json!({ "hubConnected": true, "sensorConnected": false, "lux": null }),
            now,
        );
        assert_eq!(m.yocto_status(), YoctoStatus::NoSensor);
        m.host_event(
            "light-sensor--yocto",
            &json!({ "hubConnected": true, "sensorConnected": true, "lux": 42 }),
            now,
        );
        assert_eq!(
            m.yocto_status(),
            YoctoStatus::Found {
                lux: Some("42".into())
            }
        );
    }

    #[test]
    fn missing_settings_use_the_page_defaults() {
        // SL2
        let m = SettingsModel::new(AppInfo::default(), json!({}), Value::Null);
        assert_eq!(m.active_light_sensor(), "windows");
        assert!(m.light_sensor()["enabled"].as_bool().unwrap());
    }
}
