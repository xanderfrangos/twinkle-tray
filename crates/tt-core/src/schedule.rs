//! Time-of-day adjustments: which event applies now, which comes next, and
//! the blend between them. From `getCurrentAdjustmentEvent`,
//! `getNextAdjustmentEvent` and `getCurrentAdjustmentEventLERP` in
//! `src/electron.js:5863`.
//!
//! Events are the raw `adjustmentTimes` entries. Times are minutes after
//! local midnight; the caller supplies "now" and the sun times, so the logic
//! has no clock of its own.

use crate::util::{Thrown, lerp, num, parse_time};
use serde_json::{Map, Value};
use tt_settings::js::{self, round, truthy_opt};

/// An event's time in minutes. Sun-based events ask `sun_time(name, offset)`
/// for "H:M" text, as `getSunCalcTime` gives. A time that isn't text throws,
/// which ends the JS loop that asked for it.
pub fn event_minutes(
    event: &Value,
    sun_time: &mut impl FnMut(&Value, &Value) -> String,
) -> Result<f64, Thrown> {
    if truthy_opt(event.get("useSunCalc")) {
        let name = event.get("sunCalc").unwrap_or(&Value::Null);
        let offset = event.get("offset").unwrap_or(&Value::Null);
        return parse_time(&Value::String(sun_time(name, offset)));
    }
    parse_time(event.get("time").unwrap_or(&Value::Null))
}

/// An event picked from the list: its position and time in minutes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picked {
    pub index: usize,
    pub minutes: f64,
}

/// The events' times, in order, up to the first that throws.
pub fn event_times(
    events: &[Value],
    sun_time: &mut impl FnMut(&Value, &Value) -> String,
) -> Vec<f64> {
    let mut times = Vec::with_capacity(events.len());
    for event in events {
        match event_minutes(event, sun_time) {
            Ok(m) => times.push(m),
            Err(Thrown) => break,
        }
    }
    times
}

/// `getCurrentAdjustmentEvent`: the latest event at or before `now`. Of
/// events at the same time, the last in the list wins. Before the day's
/// first event there is none (the schedule doesn't wrap from yesterday).
pub fn current_event(times: &[f64], now: f64) -> Option<Picked> {
    let mut found: Option<Picked> = None;
    for (index, &minutes) in times.iter().enumerate() {
        if minutes <= now && found.is_none_or(|f| f.minutes <= minutes) {
            found = Some(Picked { index, minutes });
        }
    }
    found
}

/// `getNextAdjustmentEvent`: the earliest event after the current one, or
/// the day's first event when the current one is the last. `None` when
/// there is no current event. `times` must be every event's time; if an
/// event's time throws, the JS stops there, so pass the shortened list.
pub fn next_event(times: &[f64], now: f64) -> Option<Picked> {
    let current = current_event(times, now)?;
    let mut earliest: Option<Picked> = None;
    let mut closest: Option<Picked> = None;
    for (index, &minutes) in times.iter().enumerate() {
        if minutes > current.minutes && closest.is_none_or(|c| minutes < c.minutes) {
            closest = Some(Picked { index, minutes });
        }
        if earliest.is_none_or(|e| minutes < e.minutes) {
            earliest = Some(Picked { index, minutes });
        }
    }
    closest.or(earliest)
}

/// What an animated schedule applies now.
#[derive(Debug, Clone, PartialEq)]
pub enum Blend {
    /// Displays are linked: one level for all.
    Linked(f64),
    /// Per display: the current event's `monitors` with each level blended.
    PerDisplay(Map<String, Value>),
}

/// `Object.assign({}, value)`: a shallow copy as an object.
fn as_object(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(m)) => m.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        Some(Value::String(s)) => s
            .encode_utf16()
            .enumerate()
            .map(|(i, u)| (i.to_string(), Value::String(String::from_utf16_lossy(&[u]))))
            .collect(),
        _ => Map::new(),
    }
}

/// `getCurrentAdjustmentEventLERP`: blends between the current and next
/// events by how far `now` is between them, wrapping past midnight.
pub fn blend(
    events: &[Value],
    times: &[f64],
    now: f64,
    individual_displays: bool,
) -> Option<Blend> {
    let current = current_event(times, now)?;
    let next = next_event(times, now)?;
    let current_event = &events[current.index];
    let next_event = &events[next.index];

    let mut next_minutes = next.minutes;
    if current.minutes > next_minutes {
        next_minutes += 1440.0; // the next event is tomorrow
    }
    let span = next_minutes - current.minutes;
    let elapsed = now - current.minutes;
    let percent = 1.0 - ((span - elapsed) / span);

    if individual_displays {
        let mut monitors = as_object(current_event.get("monitors"));
        let from = monitors.clone();
        let to = as_object(next_event.get("monitors"));
        for key in to.keys() {
            if num(from.get(key)) > -1.0 {
                let level = round(lerp(num(from.get(key)), num(to.get(key)), percent));
                monitors.insert(key.clone(), js::to_json_number(level));
            }
        }
        Some(Blend::PerDisplay(monitors))
    } else {
        Some(Blend::Linked(round(lerp(
            num(current_event.get("brightness")),
            num(next_event.get("brightness")),
            percent,
        ))))
    }
}
