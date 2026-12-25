//! Time Adjustments (checklist ST1 to ST18): the list of times, each a
//! clock time or a sun event with its brightness for all displays or for
//! each one; the coordinates for sun times; the schedule's options; and idle
//! detection. The host side is `tt-host`'s `time_of_day.rs`; the sun times
//! are `tt_core::suncalc`.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::*;
use gpui::{AnyElement, SharedString, div, px};
use gpui_component::checkbox::Checkbox;
use serde_json::{Map, Value, json};
use tt_core::suncalc;

use crate::json::{parse_int, str_field, to_number, truthy};
use crate::model::Message;
use crate::settings::controls::{ChildRow, Choice, Row};
use crate::settings::model::{SettingsModel, change, display_level, value_text};
use crate::settings::window::Ui;

/// The sun events the picker offers, with the names it shows (ST6: not
/// translated).
pub const SUN_EVENTS: [(&str, &str); 8] = [
    ("dawn", "Dawn"),
    ("sunrise", "Sunrise"),
    ("solarNoon", "Solar Noon"),
    ("goldenHour", "Golden Hour"),
    ("sunsetStart", "Sunset Start"),
    ("sunset", "Sunset"),
    ("dusk", "Dusk"),
    ("night", "Night"),
];

/// What a new time starts as (ST9).
fn new_adjustment_time() -> Value {
    json!({
        "brightness": 50,
        "time": "12:30",
        "monitors": {},
        "useSunCalc": false,
        "sunCalc": "sunrise",
        "offset": 0,
    })
}

/// JavaScript's `parseFloat`: the longest leading decimal number, after
/// leading white space; NaN when there is none.
pub fn parse_float(text: &str) -> f64 {
    let t = text.trim_start();
    let (sign, rest) = match t.as_bytes().first() {
        Some(b'-') => (-1.0, &t[1..]),
        Some(b'+') => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    if rest.starts_with("Infinity") {
        return sign * f64::INFINITY;
    }
    let bytes = rest.as_bytes();
    let mut end = 0;
    let mut digits = 0;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
        digits += 1;
    }
    if end < bytes.len() && bytes[end] == b'.' {
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return f64::NAN;
    }
    // An exponent only counts with digits after it
    if end < bytes.len() && (bytes[end] == b'e' || bytes[end] == b'E') {
        let mut e = end + 1;
        if e < bytes.len() && (bytes[e] == b'-' || bytes[e] == b'+') {
            e += 1;
        }
        let start = e;
        while e < bytes.len() && bytes[e].is_ascii_digit() {
            e += 1;
        }
        if e > start {
            end = e;
        }
    }
    sign * rest[..end].parse::<f64>().unwrap_or(f64::NAN)
}

/// What an `<input type="number">` gives as its value: the text when it
/// reads as a number, else empty (a part-typed `-` gives `""`). The pages
/// saved this text as it was (ST6, ST12, ST17).
pub fn number_box_value(text: &str) -> String {
    let t = text.trim();
    let is_number = !t.is_empty()
        && !t.starts_with('+')
        && !t.contains(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
        && t.parse::<f64>().is_ok_and(f64::is_finite);
    if is_number {
        t.to_owned()
    } else {
        String::new()
    }
}

/// A number box showing `value * 1` (ST12, ST17): the number written out,
/// empty for NaN (a missing value, or text that isn't a number).
pub fn times_one_text(value: Option<&Value>) -> String {
    let number = value.map_or(f64::NAN, to_number);
    if number.is_finite() {
        value_text(Some(&json!(number)))
    } else {
        String::new()
    }
}

/// CSS `text-transform: capitalize`: the first letter of each word in
/// capitals, so "minutes" shows as "Minutes" and "Offset (minutes)" as
/// "Offset (Minutes)".
pub fn capitalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = true;
    for c in text.chars() {
        if c.is_whitespace() {
            start = true;
            out.push(c);
        } else if start && c.is_alphanumeric() {
            out.extend(c.to_uppercase());
            start = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// A level as JSON: whole numbers as integers, as the React sliders sent
/// them.
fn level_json(level: f64) -> Value {
    if level.fract() == 0.0 && level.abs() < 1e15 {
        json!(level as i64)
    } else {
        json!(level)
    }
}

/// The local time zone's offset from UTC at `epoch_ms`, in minutes east (as
/// JavaScript's `Date` knew it). UTC when the system's zone can't be read.
pub fn system_utc_offset(epoch_ms: f64) -> i64 {
    let Ok(timestamp) = jiff::Timestamp::from_millisecond(epoch_ms as i64) else {
        return 0;
    };
    i64::from(jiff::tz::TimeZone::system().to_offset(timestamp).seconds() / 60)
}

/// Now, in milliseconds since 1970 (`new Date()`).
fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// A sun time moved by `offset_minutes`, as `toLocaleTimeString([], {
/// hour: "2-digit", minute: "2-digit" })` gave it (ST6), from the host's
/// `"H:M"` (`tt_core::suncalc::format_sun_time`): `"07:05"`. A time that
/// doesn't happen that day (polar day or night) is `"Invalid Date"`.
///
/// Port: always 24-hour; the window doesn't know the system's 12-hour
/// preference.
pub fn sun_time_label(
    time_ms: Option<f64>,
    offset_minutes: i64,
    utc_offset: &dyn Fn(f64) -> i64,
) -> String {
    let zone = time_ms.map_or(0, |t| utc_offset(t + offset_minutes as f64 * 60_000.0));
    let text = suncalc::format_sun_time(time_ms, zone, offset_minutes);
    match text.split_once(':') {
        Some((hour, minute)) if hour != "NaN" => format!("{hour:0>2}:{minute:0>2}"),
        _ => "Invalid Date".to_owned(),
    }
}

/// `parseInt(offset) || 0`, with a missing offset as 0 (the preload's
/// default parameter).
pub fn offset_minutes(offset: Option<&Value>) -> i64 {
    offset
        .and_then(|v| parse_int(&value_text(Some(v))))
        .unwrap_or(0)
}

/// A time's brightness as its card shows it (ST7, ST8): with `monitor_id`,
/// the display's own level when it has one of 0 or more, else the shared
/// `brightness`. A missing or unreadable level shows as 50 (the middle of
/// the range, as the browser drew it); levels are kept within 0 to 100.
pub fn adjustment_level(entry: &Value, monitor_id: Option<&str>) -> f64 {
    let own = monitor_id
        .and_then(|id| entry.get("monitors").and_then(|m| m.get(id)))
        .filter(|v| to_number(v) >= 0.0);
    let level = match own {
        Some(v) => to_number(v),
        None => entry.get("brightness").map_or(f64::NAN, to_number),
    };
    if level.is_nan() {
        50.0
    } else {
        level.clamp(0.0, 100.0)
    }
}

impl SettingsModel {
    /// The time adjustments (`adjustmentTimes`, default none).
    pub fn adjustment_times(&self) -> Vec<Value> {
        match self.setting("adjustmentTimes") {
            Some(Value::Array(list)) => list.clone(),
            _ => Vec::new(),
        }
    }

    /// `adjustmentTimesUpdated`: shown at once, sent once edits stop for
    /// 2 s (ST10). Fix (checklist ST10): edits still waiting when the
    /// window closes are sent then ([`SettingsModel::close_messages`]).
    pub fn set_adjustment_times(&mut self, times: Vec<Value>, now: Instant) -> Vec<Message> {
        let times = Value::Array(times);
        self.apply_local("adjustmentTimes", times.clone());
        self.send_settings_debounced(change("adjustmentTimes", times), now);
        Vec::new()
    }

    /// `updateAdjustmentTime`: the sun checkbox, sun event and offset save
    /// the whole list at once through `sendSettings` instead (ST5, ST6,
    /// ST10). The list sent holds every edit so far, so an older list still
    /// waiting in the 2 s debounce is dropped: sent later, it would undo
    /// this change.
    pub fn save_adjustment_times_now(&mut self, times: Vec<Value>, now: Instant) -> Vec<Message> {
        let times = Value::Array(times);
        self.apply_local("adjustmentTimes", times.clone());
        self.drop_debounced("adjustmentTimes");
        self.send_settings(change("adjustmentTimes", times), now)
    }

    /// Changes the time at `index`, then saves through the debounce or at
    /// once. Nothing happens for a position that isn't there, or an entry
    /// that isn't an object (React threw there).
    fn edit_adjustment_time(
        &mut self,
        index: usize,
        at_once: bool,
        now: Instant,
        edit: impl FnOnce(&mut Map<String, Value>),
    ) -> Vec<Message> {
        let mut times = self.adjustment_times();
        let Some(Value::Object(entry)) = times.get_mut(index) else {
            return Vec::new();
        };
        edit(entry);
        if at_once {
            self.save_adjustment_times_now(times, now)
        } else {
            self.set_adjustment_times(times, now)
        }
    }

    /// `setAdjustmentTimeValue` (ST3): a time's new `HH:MM`.
    ///
    /// Fix (checklist ST3): React refused only a time whose first two
    /// characters weren't digits, so clearing the picker saved an empty
    /// time. Now anything but a real `H:MM` or `HH:MM` is refused.
    pub fn set_adjustment_time(&mut self, index: usize, time: &str, now: Instant) -> Vec<Message> {
        if !is_clock_time(time) {
            return Vec::new();
        }
        let time = time.to_owned();
        self.edit_adjustment_time(index, false, now, |entry| {
            entry.insert("time".into(), Value::String(time));
        })
    }

    /// `addAdjustmentTime` (ST9).
    pub fn add_adjustment_time(&mut self, now: Instant) -> Vec<Message> {
        let mut times = self.adjustment_times();
        times.push(new_adjustment_time());
        self.set_adjustment_times(times, now)
    }

    /// "Remove time" (ST9).
    pub fn remove_adjustment_time(&mut self, index: usize, now: Instant) -> Vec<Message> {
        let mut times = self.adjustment_times();
        if index >= times.len() {
            return Vec::new();
        }
        times.remove(index);
        self.set_adjustment_times(times, now)
    }

    /// "Use sun position" (ST5), saved at once.
    pub fn set_adjustment_use_sun(&mut self, index: usize, on: bool, now: Instant) -> Vec<Message> {
        self.edit_adjustment_time(index, true, now, |entry| {
            entry.insert("useSunCalc".into(), Value::Bool(on));
        })
    }

    /// The sun event (ST6), saved at once.
    pub fn set_adjustment_sun_event(
        &mut self,
        index: usize,
        name: &str,
        now: Instant,
    ) -> Vec<Message> {
        let name = name.to_owned();
        self.edit_adjustment_time(index, true, now, |entry| {
            entry.insert("sunCalc".into(), Value::String(name));
        })
    }

    /// "Offset (minutes)" (ST6): the number box's text, saved at once.
    pub fn set_adjustment_offset(
        &mut self,
        index: usize,
        text: &str,
        now: Instant,
    ) -> Vec<Message> {
        let offset = number_box_value(text);
        self.edit_adjustment_time(index, true, now, |entry| {
            entry.insert("offset".into(), Value::String(offset));
        })
    }

    /// The "All Displays" slider (ST7).
    pub fn set_adjustment_brightness(
        &mut self,
        index: usize,
        level: f64,
        now: Instant,
    ) -> Vec<Message> {
        self.edit_adjustment_time(index, false, now, |entry| {
            entry.insert("brightness".into(), level_json(level));
        })
    }

    /// A display's slider in per-display mode (ST7).
    ///
    /// Fix (checklist ST8): an entry with no `monitors` object (older
    /// settings have none, or a number) gets one here instead of throwing.
    /// React gave every display with no level the shared one while drawing
    /// the card, and saved that; now drawing changes nothing, and the
    /// levels the card showed for the other displays are saved with the
    /// first edit, so the saved schedule matches the card.
    pub fn set_adjustment_display_brightness(
        &mut self,
        index: usize,
        monitor_id: &str,
        level: f64,
        now: Instant,
    ) -> Vec<Message> {
        let displays: Vec<String> = self
            .adjustable_monitors()
            .into_iter()
            .filter_map(|m| str_field(m, "id").map(str::to_owned))
            .collect();
        let monitor_id = monitor_id.to_owned();
        self.edit_adjustment_time(index, false, now, |entry| {
            let shared = entry.get("brightness").cloned();
            if !entry.get("monitors").is_some_and(Value::is_object) {
                entry.insert("monitors".into(), json!({}));
            }
            let Some(Value::Object(monitors)) = entry.get_mut("monitors") else {
                return;
            };
            if let Some(shared) = shared {
                for id in displays {
                    let has_own = monitors.get(&id).is_some_and(|v| to_number(v) >= 0.0);
                    if !has_own {
                        monitors.insert(id, shared.clone());
                    }
                }
            }
            monitors.insert(monitor_id, level_json(level));
        })
    }

    /// The saved latitude and longitude, as `parseFloat` reads them.
    pub fn sun_coordinates(&self) -> (f64, f64) {
        let read = |key: &str| match self.setting(key) {
            None | Some(Value::Null) => f64::NAN,
            Some(v) => parse_float(&value_text(Some(v))),
        };
        (
            read("adjustmentTimeLatitude"),
            read("adjustmentTimeLongitude"),
        )
    }

    /// "Use sun position" shows only when the latitude and longitude are
    /// both set and not 0 (ST5).
    pub fn can_use_sun_position(&self) -> bool {
        let (lat, long) = self.sun_coordinates();
        // `lat > 0 || lat < 0`: false for 0 and NaN
        let set = |v: f64| !v.is_nan() && v != 0.0;
        set(lat) && set(long)
    }

    /// The sun picker's events with today's times at the saved place, moved
    /// by `offset` (ST6): `("sunrise", "Sunrise (07:12)")`. `now_ms` is
    /// today (`new Date()`), `utc_offset` the local zone's offset at a time.
    pub fn sun_event_choices(
        &self,
        offset: Option<&Value>,
        now_ms: f64,
        utc_offset: &dyn Fn(f64) -> i64,
    ) -> Vec<(String, String)> {
        let (lat, long) = self.sun_coordinates();
        let times = suncalc::get_times(now_ms, lat, long);
        let offset = offset_minutes(offset);
        SUN_EVENTS
            .iter()
            .map(|(name, label)| {
                let time = times.get(name).flatten();
                let shown = sun_time_label(time, offset, utc_offset);
                ((*name).to_owned(), format!("{label} ({shown})"))
            })
            .collect()
    }
}

/// A named slider (`Slider` with `name`): the display icon and name, then
/// the bar and the level. It doesn't take the mouse wheel (ST7).
fn level_slider(
    ui: &mut Ui,
    id: &str,
    name: String,
    level: f64,
    on_change: impl Fn(&mut SettingsModel, f64, Instant) -> Vec<Message> + 'static,
) -> AnyElement {
    let look = ui.look;
    let bar = ui.slider(id, level, 0.0, 100.0, name.clone(), on_change);
    let name_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .font_family(look.icon_font)
                .text_size(px(16.0))
                .child("\u{E7F4}"),
        )
        .child(div().text_size(px(14.0)).child(name));
    let bar_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(div().flex_1().min_w_0().child(bar))
        .child(
            div()
                .flex_none()
                .w(px(36.0))
                .text_size(px(14.0))
                .child(display_level(&json!(level))),
        );
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .py(px(6.0))
        .child(name_row)
        .child(bar_row)
        .into_any_element()
}

/// A label above a control (`<label>` then the box, ST6, ST12, ST17).
fn labelled(label: String, control: AnyElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(div().text_size(px(14.0)).child(label))
        .child(control)
}

/// One time's card (ST2 to ST8).
fn time_card(
    ui: &mut Ui,
    index: usize,
    entry: &Value,
    can_sun: bool,
    individual: bool,
    now: f64,
) -> AnyElement {
    let id = format!("time.{index}");
    let use_sun = truthy(entry.get("useSunCalc"));

    // ST3, ST6
    let picker = if use_sun {
        let choices = ui
            .model()
            .sun_event_choices(entry.get("offset"), now, &system_utc_offset)
            .into_iter()
            .map(|(value, label)| Choice::new(value, label))
            .collect();
        // An unset event shows as solar noon
        let selected = match entry.get("sunCalc") {
            None | Some(Value::Null) => "solarNoon".to_owned(),
            Some(v) => value_text(Some(v)),
        };
        let select = ui.select(
            &format!("{id}.sun"),
            choices,
            &selected,
            ui.t("SETTINGS_TIME_USE_SUN_POSITION"),
            move |m, v, now| m.set_adjustment_sun_event(index, v, now),
        );
        let offset_label = capitalize(&ui.t("SETTINGS_TIME_SUN_OFFSET"));
        let offset = match entry.get("offset") {
            None | Some(Value::Null) => "0".to_owned(),
            Some(v) => value_text(Some(v)),
        };
        let offset_box = ui.number_input(
            &format!("{id}.offset"),
            &offset,
            offset_label.clone(),
            move |m, text, now| m.set_adjustment_offset(index, text, now),
        );
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_end()
            .gap(px(10.0))
            // The offset goes under the event when they don't fit
            .child(div().flex_1().min_w(px(200.0)).child(select))
            .child(labelled(offset_label, offset_box).flex_none())
            .into_any_element()
    } else {
        let time = str_field(entry, "time").unwrap_or("").to_owned();
        ui.time_field(
            &format!("{id}.time"),
            &time,
            ui.t("SETTINGS_TIME_TITLE"),
            move |m, t, now| m.set_adjustment_time(index, t, now),
        )
    };
    // ST9
    let remove = ui.button(
        format!("{id}.remove"),
        ui.t("SETTINGS_TIME_REMOVE"),
        true,
        move |m, now| m.remove_adjustment_time(index, now),
    );
    let content = div()
        .flex()
        .flex_row()
        .items_end()
        .gap(px(10.0))
        .child(picker)
        .child(remove);

    // ST7, ST8
    let mut sliders = Vec::new();
    if individual {
        let displays: Vec<(String, String)> = ui
            .model()
            .adjustable_monitors()
            .into_iter()
            .map(|m| {
                let monitor_id = str_field(m, "id").unwrap_or_default().to_owned();
                (monitor_id, ui.model().monitor_name(m))
            })
            .collect();
        for (monitor_id, name) in displays {
            let level = adjustment_level(entry, Some(&monitor_id));
            let target = monitor_id.clone();
            sliders.push(level_slider(
                ui,
                &format!("{id}.monitor.{monitor_id}"),
                name,
                level,
                move |m, v, now| m.set_adjustment_display_brightness(index, &target, v, now),
            ));
        }
    } else {
        let level = adjustment_level(entry, None);
        sliders.push(level_slider(
            ui,
            &format!("{id}.brightness"),
            ui.t("GENERIC_ALL_DISPLAYS"),
            level,
            move |m, v, now| m.set_adjustment_brightness(index, v, now),
        ));
    }
    let levels = div().w_full().flex().flex_col().children(sliders);
    let child = ui.child(ChildRow::new().content(levels));

    let mut row = Row::new(id.clone())
        .win10_background()
        .content(content)
        .child(child);
    // ST5
    if can_sun {
        let label = ui.t("SETTINGS_TIME_USE_SUN_POSITION");
        let handler =
            ui.on(move |m, checked: &bool, now| m.set_adjustment_use_sun(index, *checked, now));
        let checkbox = Checkbox::new(SharedString::from(format!("{id}.useSun")))
            .checked(use_sun)
            .label(label.clone())
            .accessibility_label(label)
            .on_click(handler);
        row = row.input(checkbox);
    }
    ui.row(row)
}

pub fn render(ui: &mut Ui) -> Vec<AnyElement> {
    // ST1: the list of times
    let mut items = vec![ui.paragraph(ui.t("SETTINGS_TIME_DESC"))];
    let can_sun = ui.model().can_use_sun_position();
    let individual = ui.model().setting_bool("adjustmentTimeIndividualDisplays");
    let now = now_ms();
    for (index, entry) in ui.model().adjustment_times().iter().enumerate() {
        items.push(time_card(ui, index, entry, can_sun, individual, now));
    }
    // ST9
    let add = ui.button(
        "time.add",
        format!("+ {}", ui.t("SETTINGS_TIME_ADD")),
        false,
        |m, now| m.add_adjustment_time(now),
    );
    items.push(div().my(px(14.0)).flex().child(add).into_any_element());
    let times = ui.section(Some(ui.t("SETTINGS_TIME_TITLE")), items);

    let mut rows = Vec::new();

    // ST12, ST13
    let lat_label = capitalize(&ui.t("SETTINGS_TIME_LAT"));
    let lat = times_one_text(ui.model().setting("adjustmentTimeLatitude"));
    let lat_box = ui.text_input_min(
        "time.latitude",
        &lat,
        "",
        lat_label.clone(),
        0.0,
        |m, text, now| {
            m.set_setting(
                "adjustmentTimeLatitude",
                Value::String(number_box_value(text)),
                now,
            )
        },
    );
    let long_label = capitalize(&ui.t("SETTINGS_TIME_LONG"));
    let long = times_one_text(ui.model().setting("adjustmentTimeLongitude"));
    let long_box = ui.text_input_min(
        "time.longitude",
        &long,
        "",
        long_label.clone(),
        0.0,
        |m, text, now| {
            m.set_setting(
                "adjustmentTimeLongitude",
                Value::String(number_box_value(text)),
                now,
            )
        },
    );
    // Fix (checklist ST13): the Store build skips the lookup, so the button
    // did nothing there. It is left out of that build.
    let get = (!ui.model().app().store).then(|| {
        ui.button(
            "time.getCoordinates",
            ui.t("SETTINGS_TIME_SUN_GET"),
            false,
            |m, _| m.send("get-coordinates", Value::Null),
        )
    });
    let coordinates = div()
        .w_full()
        .flex()
        .flex_row()
        .items_end()
        .gap(px(6.0))
        .child(labelled(lat_label, lat_box).flex_1().min_w_0())
        .child(labelled(long_label, long_box).flex_1().min_w_0())
        .children(get.map(|get| div().flex_none().child(get)));
    let title = ui.t("SETTINGS_TIME_SUN_TITLE");
    let child = ui.child(ChildRow::new().content(coordinates));
    let row = Row::new("time.coordinates")
        .title(title)
        .description(ui.t("SETTINGS_TIME_SUN_DESC"))
        .expandable()
        .child(child);
    rows.push(ui.row(row));

    // ST14, ST15
    for (key, title, desc) in [
        (
            "adjustmentTimeIndividualDisplays",
            "SETTINGS_TIME_INDIVIDUAL_TITLE",
            "SETTINGS_TIME_INDIVIDUAL_DESC",
        ),
        (
            "adjustmentTimeAnimate",
            "SETTINGS_TIME_ANIMATE_TITLE",
            "SETTINGS_TIME_ANIMATE_DESC",
        ),
    ] {
        let title = ui.t(title);
        let toggle = ui.toggle(key, title.clone(), false);
        let row = Row::new(format!("time.{key}"))
            .title(title)
            .description(ui.t(desc))
            .input(toggle);
        rows.push(ui.row(row));
    }

    // ST16: "faster" and "fastest" as today (plan section 11)
    let title = ui.t("SETTINGS_TIME_TRANSITON_TITLE");
    let choices = [
        ("slowest", "GENERIC_SPEED_VERY_SLOW"),
        ("slow", "GENERIC_SPEED_SLOW"),
        ("normal", "GENERIC_SPEED_NORMAL"),
        ("faster", "GENERIC_SPEED_FAST"),
        ("fastest", "GENERIC_SPEED_VERY_FAST"),
        ("instant", "GENERIC_SPEED_INSTANT"),
    ]
    .into_iter()
    .map(|(value, key)| Choice::new(value, ui.t(key)))
    .collect();
    let select = ui.select_setting("adjustmentTimeSpeed", choices, title.clone());
    let row = Row::new("time.speed")
        .title(title)
        .description(ui.t("SETTINGS_TIME_TRANSITON_DESC"))
        .input(select);
    rows.push(ui.row(row));
    let title = ui.t("SETTINGS_TIME_STARTUP_TITLE");
    let toggle = ui.toggle("checkTimeAtStartup", title.clone(), false);
    let row = Row::new("time.checkTimeAtStartup")
        .title(title)
        .description(ui.t("SETTINGS_TIME_STARTUP_DESC"))
        .input(toggle);
    rows.push(ui.row(row));
    let options = ui.section(None, rows);

    // ST17: the boxes always show
    let mut rows = Vec::new();
    let minutes_label = capitalize(&ui.t("GENERIC_MINUTES"));
    let minutes = times_one_text(ui.model().setting("detectIdleTimeMinutes"));
    let minutes_box = ui.number_input(
        "time.idle.minutes",
        &minutes,
        minutes_label.clone(),
        |m, text, now| {
            m.set_setting(
                "detectIdleTimeMinutes",
                Value::String(number_box_value(text)),
                now,
            )
        },
    );
    let seconds_label = capitalize(&ui.t("GENERIC_SECONDS"));
    let seconds = times_one_text(ui.model().setting("detectIdleTimeSeconds"));
    let seconds_box = ui.number_input(
        "time.idle.seconds",
        &seconds,
        seconds_label.clone(),
        |m, text, now| {
            m.set_setting(
                "detectIdleTimeSeconds",
                Value::String(number_box_value(text)),
                now,
            )
        },
    );
    let boxes = div()
        .flex()
        .flex_row()
        .gap(px(6.0))
        .child(labelled(minutes_label, minutes_box))
        .child(labelled(seconds_label, seconds_box));
    let title = ui.t("SETTINGS_TIME_IDLE_TITLE");
    let toggle = ui.toggle("detectIdleTimeEnabled", title.clone(), false);
    let child = ui.child(ChildRow::new().content(boxes));
    let row = Row::new("time.idle")
        .title(title.clone())
        .description(ui.t("SETTINGS_TIME_IDLE_DESC"))
        .input(toggle)
        .child(child);
    rows.push(ui.row(row));

    // ST18
    for (key, title, desc) in [
        (
            "detectIdleCheckFullscreen",
            "SETTINGS_TIME_IDLE_FS_TITLE",
            "SETTINGS_TIME_IDLE_FS_DESC",
        ),
        (
            "detectIdleMedia",
            "SETTINGS_TIME_IDLE_MEDIA_TITLE",
            "SETTINGS_TIME_IDLE_MEDIA_DESC",
        ),
    ] {
        let title = ui.t(title);
        let toggle = ui.toggle(key, title.clone(), false);
        let row = Row::new(format!("time.{key}"))
            .title(title)
            .description(ui.t(desc))
            .input(toggle);
        rows.push(ui.row(row));
    }
    let idle = ui.section(Some(title), rows);

    vec![times, options, idle]
}

/// `H:MM` or `HH:MM`, from 0:00 to 23:59.
fn is_clock_time(text: &str) -> bool {
    let Some((hours, minutes)) = text.split_once(':') else {
        return false;
    };
    let digits = |part: &str, len: std::ops::RangeInclusive<usize>, max: u32| {
        len.contains(&part.len())
            && part.chars().all(|c| c.is_ascii_digit())
            && part.parse::<u32>().is_ok_and(|n| n <= max)
    };
    digits(hours, 1..=2, 23) && digits(minutes, 2..=2, 59)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::model::AppInfo;
    use std::time::Duration;

    fn model(settings: Value) -> SettingsModel {
        SettingsModel::new(AppInfo::default(), settings, Value::Null)
    }

    #[test]
    fn time_edits_wait_and_are_sent_on_close() {
        let mut m = model(json!({ "adjustmentTimes": [{ "time": "08:00" }] }));
        let t0 = Instant::now();
        assert!(m.set_adjustment_time(0, "09:15", t0).is_empty());
        assert_eq!(m.adjustment_times()[0]["time"], "09:15");
        assert!(m.flush(t0 + Duration::from_secs(1)).is_empty());
        let closing = m.close_messages(t0 + Duration::from_secs(1));
        assert_eq!(
            closing[0].data["newSettings"]["adjustmentTimes"][0]["time"],
            "09:15"
        );
        assert_eq!(
            closing.last().unwrap().channel,
            "set-native-hotkey-recording"
        );
    }

    #[test]
    fn parse_float_reads_a_leading_number() {
        assert_eq!(parse_float("40.7"), 40.7);
        assert_eq!(parse_float("  -73.9abc"), -73.9);
        assert_eq!(parse_float(".5"), 0.5);
        assert_eq!(parse_float("1e3x"), 1000.0);
        assert_eq!(parse_float("1e"), 1.0);
        assert!(parse_float("").is_nan());
        assert!(parse_float("-").is_nan());
        assert!(parse_float("abc").is_nan());
    }

    #[test]
    fn number_boxes_give_empty_for_part_typed_numbers() {
        assert_eq!(number_box_value("-"), "");
        assert_eq!(number_box_value("-12.5"), "-12.5");
        assert_eq!(number_box_value("1e2"), "1e2");
        assert_eq!(number_box_value("abc"), "");
        assert_eq!(number_box_value("inf"), "");
        assert_eq!(times_one_text(Some(&json!("40.70"))), "40.7");
        assert_eq!(times_one_text(Some(&json!(""))), "0");
        assert_eq!(times_one_text(Some(&json!("-"))), "");
        assert_eq!(times_one_text(None), "");
        assert_eq!(times_one_text(Some(&json!(5))), "5");
    }

    #[test]
    fn labels_are_capitalised() {
        assert_eq!(capitalize("minutes"), "Minutes");
        assert_eq!(capitalize("Offset (minutes)"), "Offset (Minutes)");
        assert_eq!(capitalize("latitude"), "Latitude");
    }

    #[test]
    fn sun_labels_have_two_digits() {
        let utc = |_: f64| 0;
        // 1970-01-01 06:05 UTC
        let t = Some((6 * 60 + 5) as f64 * 60_000.0);
        assert_eq!(sun_time_label(t, 0, &utc), "06:05");
        assert_eq!(sun_time_label(t, -10, &utc), "05:55");
        assert_eq!(sun_time_label(t, 0, &|_| 60), "07:05");
        assert_eq!(sun_time_label(None, 0, &utc), "Invalid Date");
        assert_eq!(offset_minutes(Some(&json!("30.9"))), 30);
        assert_eq!(offset_minutes(Some(&json!(""))), 0);
        assert_eq!(offset_minutes(None), 0);
    }
}
