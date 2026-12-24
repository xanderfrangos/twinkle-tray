//! The upgrades `readSettings` applies (`src/electron.js:1041`), ported step
//! for step on the raw JSON so the file comes out as the old app would write it.
//!
//! Each `try` block in the JS is one function here. Where the JS throws part
//! way through, the changes made before the throw stay, as they do in JS.

use crate::defaults::Env;
use crate::js::{self, number_opt, to_js_string, truthy, truthy_opt, version_value};
use serde_json::{Map, Value, json};

/// What loading found and did, for the log and for the caller to act on.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LoadReport {
    /// There was no settings file. The old app wrote `{}` in its place.
    pub file_missing: bool,
    /// The file could not be read or parsed; the backup or the defaults were used.
    pub read_error: Option<String>,
    /// The settings came from the `.bak` copy because the file was unreadable.
    pub from_backup: bool,
    /// Where the unreadable file was copied before anything could overwrite it.
    pub kept_aside: Option<std::path::PathBuf>,
    /// `showConsole` is on outside dev mode: the old app relaunched itself
    /// with a console window.
    pub show_console: bool,
    /// Settings from before 1.16 reset the known-displays file, because of a
    /// bug in earlier versions.
    pub reset_known_displays: bool,
    /// The upgrade steps that ran, in order, for the log.
    pub steps: Vec<&'static str>,
}

type Doc = Map<String, Value>;

/// Applies the overrides and upgrades to settings already merged over the
/// defaults, then stamps the current version as `processSettings` does.
pub fn migrate(doc: &mut Doc, env: &mut Env, report: &mut LoadReport) {
    // Overrides
    doc.insert("isDev".into(), json!(env.is_dev));
    doc.insert("killWhenIdle".into(), json!(false));
    report.show_console = !env.is_dev && truthy_opt(doc.get("showConsole"));

    if matches!(doc.get("updateInterval"), Some(Value::Number(n)) if n.as_f64() == Some(999.0)) {
        doc.insert("updateInterval".into(), json!(100));
    }

    // A version that isn't a string made the JS throw here and the app fail to
    // start. Treat it as unreadable instead, which skips the upgrades.
    let settings_version = match doc.get("settingsVer") {
        Some(Value::String(s)) => version_value(s),
        None => version_value("v1.0.0"),
        Some(_) => f64::NAN,
    };
    let app_version = version_value(&format!("v{}", env.app_version));

    if settings_version < version_value("v1.15.0") {
        if upgrade_adjustment_times(doc).is_ok() {
            report.steps.push("adjustment times to v1.15.0");
        }
        upgrade_idle(doc);
        report.steps.push("idle settings to v1.15.0");
    } else if app_version < version_value("v1.16.0") && settings_version >= version_value("v1.16.0")
    {
        let restored = match doc.get("hotkeysPre1160") {
            Some(v) if truthy(v) => v.clone(),
            _ => json!({}),
        };
        doc.insert("hotkeys".into(), restored);
        report.steps.push("downgrade from v1.16.0");
    }

    if settings_version < version_value("v1.16.0") {
        report.reset_known_displays = true;
        if upgrade_hotkeys(doc, env).is_ok() {
            report.steps.push("hotkeys to v1.16.0");
        }
        if add_sun_calc_fields(doc).is_ok() {
            report.steps.push("adjustment times to v1.16.0");
        }
        upgrade_monitor_features(doc);
        report.steps.push("monitor features to v1.16.0");
        remove_disable_overlay(doc);
    }

    // v1.18.0: the order is a list of IDs. Checked by shape as well as
    // version, because prereleases share the final release's number.
    let order = doc.get("order").cloned().unwrap_or(Value::Null);
    let normalized = Value::Array(
        normalize_monitor_order(&order)
            .into_iter()
            .map(Value::String)
            .collect(),
    );
    if order != normalized {
        doc.insert("order".into(), normalized);
        report.steps.push("monitor order to v1.18.0");
    }

    add_profile_uuids(doc, env);

    // v1.18.0: undo the old automatic, permanent WMI disable
    if truthy_opt(doc.get("autoDisabledWMI")) {
        if truthy_opt(doc.get("disableWMI")) {
            doc.insert("disableWMI".into(), json!(false));
            report.steps.push("re-enabled WMI");
        }
        doc.shift_remove("autoDisabledWMI");
    }

    if truthy_opt(doc.get("rawSettings")) {
        doc.shift_remove("rawSettings");
    }

    if (js::loose_eq_str(doc.get("settingsVer"), "v1.17.0-beta1")
        || settings_version < version_value("v1.16.8"))
        && truthy_opt(doc.get("hdrDisplays"))
    {
        doc.shift_remove("hdrDisplays");
    }

    // processSettings
    doc.insert("settingsVer".into(), json!(format!("v{}", env.app_version)));
    match &env.app_build {
        Some(build) => {
            doc.insert("settingsBuild".into(), json!(build));
        }
        None => {
            doc.shift_remove("settingsBuild");
        }
    }
}

/// A JS `TypeError`: the rest of the `try` block is skipped.
struct Thrown;

/// `Utils.upgradeAdjustmentTimes` (`src/Utils.js:236`): 12-hour times with
/// separate hour, minute and am/pm fields become "HH:MM".
fn upgrade_adjustment_times(doc: &mut Doc) -> Result<(), Thrown> {
    // `times = []` applies only to undefined; null and objects throw on forEach
    let times = match doc.get("adjustmentTimes") {
        None => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(_) => return Err(Thrown),
    };
    let mut upgraded = Vec::with_capacity(times.len());
    for time in times {
        let fields = match &time {
            Value::Null => return Err(Thrown),
            Value::Object(m) => Some(m),
            _ => None,
        };
        let get = |k: &str| fields.and_then(|m| m.get(k));
        if truthy_opt(get("time")) {
            upgraded.push(time.clone());
            continue;
        }
        let or_50 = |v: Option<&Value>| match v {
            Some(v) if truthy(v) => v.clone(),
            _ => json!(50),
        };
        let hour = js::parse_int_opt(get("hour"));
        let pm = match get("am") {
            Some(Value::String(s)) => s.to_lowercase() == "pm",
            _ => return Err(Thrown),
        };
        let fixed_hour = hour
            + if hour == 12.0 {
                if pm { 0.0 } else { -12.0 }
            } else if pm {
                12.0
            } else {
                0.0
            };
        let minute = get("minute");
        let hour_text = if fixed_hour < 10.0 {
            format!("0{}", js::number_to_string(fixed_hour))
        } else {
            js::number_to_string(fixed_hour)
        };
        let minute_raw = minute.map_or_else(|| "undefined".to_owned(), to_js_string);
        let minute_text = if number_opt(minute) < 10.0 {
            format!("0{minute_raw}")
        } else {
            minute_raw
        };
        upgraded.push(json!({
            "brightness": or_50(get("brightness")),
            "monitors": or_50(get("monitors")),
            "time": format!("{hour_text}:{minute_text}"),
        }));
    }
    doc.insert("adjustmentTimes".into(), Value::Array(upgraded));
    Ok(())
}

/// v1.15.0: `detectIdleTime` in seconds becomes enabled, minutes and seconds.
fn upgrade_idle(doc: &mut Doc) {
    if !truthy_opt(doc.get("detectIdleTime")) {
        return;
    }
    let seconds = number_opt(doc.get("detectIdleTime"));
    if seconds > 0.0 {
        doc.insert("detectIdleTimeEnabled".into(), json!(true));
        doc.insert(
            "detectIdleTimeSeconds".into(),
            js::to_json_number(seconds % 60.0),
        );
        doc.insert(
            "detectIdleTimeMinutes".into(),
            js::to_json_number((seconds / 60.0).floor()),
        );
    }
    doc.shift_remove("detectIdleTime");
}

/// v1.16.0: each `{ accelerator, monitor, direction }` hotkey becomes a hotkey
/// with one action. The old list is kept as `hotkeysPre1160` for a downgrade.
fn upgrade_hotkeys(doc: &mut Doc, env: &mut Env) -> Result<(), Thrown> {
    let hotkeys = match doc.get("hotkeys") {
        Some(v) if truthy(v) => v.clone(),
        _ => return Ok(()),
    };
    let Some(old) = js::object_values(&hotkeys) else {
        return Ok(());
    };
    doc.insert("hotkeysPre1160".into(), hotkeys);
    let percent = number_opt(doc.get("hotkeyPercent"));

    let mut upgraded = Vec::with_capacity(old.len());
    for hotkey in old {
        let fields = match &hotkey {
            Value::Null => return Err(Thrown),
            Value::Object(m) => Some(m),
            _ => None,
        };
        let get = |k: &str| fields.and_then(|m| m.get(k));
        let mut action = Map::new();
        action.insert("monitors".into(), json!({}));
        action.insert("target".into(), json!("brightness"));
        action.insert("values".into(), json!([0]));
        action.insert("value".into(), json!(0));
        action.insert("allMonitors".into(), json!(false));

        let mut new = Map::new();
        if let Some(accelerator) = get("accelerator") {
            new.insert("accelerator".into(), accelerator.clone());
        }
        new.insert("id".into(), json!((env.new_uuid)()));

        let monitor = get("monitor");
        if monitor == Some(&json!("turn_off_displays")) {
            action.insert("type".into(), json!("off"));
            new.insert("actions".into(), json!([action]));
        } else {
            if monitor == Some(&json!("all")) {
                action.insert("allMonitors".into(), json!(true));
            } else {
                let key = monitor.map_or_else(|| "undefined".to_owned(), to_js_string);
                action["monitors"][key] = json!(true);
            }
            action.insert("type".into(), json!("offset"));
            action.insert(
                "value".into(),
                js::to_json_number(percent * number_opt(get("direction"))),
            );
            new.insert("actions".into(), json!([action]));
            new.insert("monitors".into(), json!({}));
        }
        upgraded.push(Value::Object(new));
    }
    doc.insert("hotkeys".into(), Value::Array(upgraded));
    Ok(())
}

/// v1.16.0: adjustment times gain the sun-position fields, switched off.
fn add_sun_calc_fields(doc: &mut Doc) -> Result<(), Thrown> {
    let Some(Value::Array(times)) = doc.get_mut("adjustmentTimes") else {
        // for...of throws on anything that isn't iterable
        return match doc.get("adjustmentTimes") {
            Some(Value::String(_)) => Ok(()),
            _ => Err(Thrown),
        };
    };
    for time in times.iter_mut() {
        match time {
            Value::Null => return Err(Thrown),
            Value::Object(m) => {
                m.insert("useSunCalc".into(), json!(false));
                m.insert("sunCalc".into(), json!("sunrise"));
                m.insert("offset".into(), json!(0));
            }
            // Setting a property on a primitive does nothing
            _ => {}
        }
    }
    Ok(())
}

/// v1.16.0: features are keyed by VCP code instead of name. Features other
/// than these three are dropped, as in the JS.
fn upgrade_monitor_features(doc: &mut Doc) {
    let features = doc.get("monitorFeatures").cloned().unwrap_or(Value::Null);
    let mut upgraded = Map::new();
    for id in js::for_in_keys(&features) {
        let monitor = member(&features, &id);
        let mut codes = Map::new();
        for name in js::for_in_keys(&monitor) {
            let code = match name.as_str() {
                "contrast" => "0x12",
                "volume" => "0x62",
                "powerState" => "0xD6",
                _ => continue,
            };
            codes.insert(code.into(), member(&monitor, &name));
        }
        upgraded.insert(id, Value::Object(codes));
    }
    doc.insert("monitorFeatures".into(), Value::Object(upgraded));
}

/// `value[key]` for objects, arrays and strings.
fn member(value: &Value, key: &str) -> Value {
    match value {
        Value::Object(m) => m.get(key).cloned().unwrap_or(Value::Null),
        Value::Array(items) => key
            .parse::<usize>()
            .ok()
            .and_then(|i| items.get(i).cloned())
            .unwrap_or(Value::Null),
        Value::String(s) => {
            let units: Vec<u16> = s.encode_utf16().collect();
            key.parse::<usize>()
                .ok()
                .and_then(|i| units.get(i))
                .map_or(Value::Null, |u| {
                    Value::String(String::from_utf16_lossy(&[*u]))
                })
        }
        _ => Value::Null,
    }
}

/// v1.16.0: `disableOverlay` became `defaultOverlayType: "disabled"`.
fn remove_disable_overlay(doc: &mut Doc) {
    if doc.get("disableOverlay") == Some(&json!(true)) {
        doc.insert("defaultOverlayType".into(), json!("disabled"));
    }
    doc.shift_remove("disableOverlay");
}

/// `normalizeMonitorOrder` (`src/electron.js:1019`): before v1.18.0 the order
/// was a list of `{ id, order }`; now it is the IDs in order.
pub fn normalize_monitor_order(order: &Value) -> Vec<String> {
    let Value::Array(items) = order else {
        return Vec::new();
    };
    if items.iter().all(Value::is_string) {
        return items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
    let mut legacy: Vec<(&str, f64)> = items
        .iter()
        .filter_map(|entry| {
            let id = entry.get("id")?.as_str()?;
            Some((id, number_opt(entry.get("order"))))
        })
        .collect();
    // A comparator result of NaN counts as equal
    legacy.sort_by(|a, b| {
        let d = a.1 - b.1;
        if d < 0.0 {
            std::cmp::Ordering::Less
        } else if d > 0.0 {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    let mut seen = std::collections::HashSet::new();
    legacy
        .into_iter()
        .filter(|(id, _)| seen.insert(*id))
        .map(|(id, _)| id.to_owned())
        .collect()
}

/// Profiles saved without a `uuid` get one.
fn add_profile_uuids(doc: &mut Doc, env: &mut Env) {
    let has_items = match doc.get("profiles") {
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        _ => false,
    };
    if !has_items {
        return;
    }
    if let Some(Value::Array(profiles)) = doc.get_mut("profiles") {
        for profile in profiles.iter_mut() {
            match profile {
                Value::Object(m) => {
                    if !truthy_opt(m.get("uuid")) {
                        m.insert("uuid".into(), json!((env.new_uuid)()));
                    }
                }
                // The JS reads `null.uuid` here and fails to start; skip it
                Value::Null => {}
                // A primitive has no uuid, so the JS made one and dropped it
                _ => {
                    (env.new_uuid)();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_order_is_sorted_and_deduplicated() {
        let order = json!([{ "id": "b", "order": 2 }, { "id": "a", "order": "1" }, { "id": "b", "order": 3 }, null]);
        assert_eq!(normalize_monitor_order(&order), ["a", "b"]);
        assert_eq!(normalize_monitor_order(&json!(["x", "y"])), ["x", "y"]);
        assert!(normalize_monitor_order(&json!("x")).is_empty());
    }
}
