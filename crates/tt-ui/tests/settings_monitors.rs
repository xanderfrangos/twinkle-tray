//! The Monitor Settings page's behaviour against recorded data: settings as
//! the app writes them (`fixtures/settings-load.json`) and displays as the
//! worker sent them (`fixtures/worker/real-startup-accurate.json`). Row ids
//! are rows of `FEATURE_CHECKLIST.md`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tt_ui::settings::pages::monitors::{BREAKPOINT_DEFAULT, Bound};
use tt_ui::settings::{AppInfo, SettingsModel};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The settings a fresh install writes.
fn default_settings() -> Value {
    let text = std::fs::read_to_string(format!("{ROOT}/fixtures/settings-load.json")).unwrap();
    let cases: Value = serde_json::from_str(&text).unwrap();
    let output = cases["cases"][0]["output"].as_str().unwrap();
    serde_json::from_str(output).unwrap()
}

/// The last displays the recorded worker sent.
fn recorded_monitors() -> Value {
    let text =
        std::fs::read_to_string(format!("{ROOT}/fixtures/worker/real-startup-accurate.json"))
            .unwrap();
    let recording: Value = serde_json::from_str(&text).unwrap();
    let mut last = Value::Null;
    for event in recording["events"].as_array().unwrap() {
        if let Some(m) = event.get("out").and_then(|o| o.get("monitors")) {
            last = m.clone();
        }
    }
    last
}

const AORUS: &str = "5&7a9822e&1&UID4353";
const AORUS_ID: &str = "\\\\?\\DISPLAY#GBT2729#5&7a9822e&1&UID4353";
const TV: &str = "5&7a9822e&1&UID4352";

fn model() -> SettingsModel {
    let mut m = SettingsModel::new(AppInfo::default(), default_settings(), Value::Null);
    m.host_event("monitors-updated", &recorded_monitors(), Instant::now());
    m
}

fn sent_settings(messages: &[tt_ui::model::Message]) -> &Value {
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].channel, "send-settings");
    &messages[0].data["newSettings"]
}

#[test]
fn info_blocks_describe_each_display() {
    // SM2, SM3
    let m = model();
    let tv = m.monitor_info(&m.monitors()[TV]);
    assert_eq!(tv.title, "LG TV SSCR2");
    assert_eq!(tv.internal_name, "GSM81CD");
    assert_eq!(tv.method.label, "None");
    assert!(!tv.method.ok);
    assert_eq!(tv.brightness, "Not supported");
    assert_eq!(tv.hdr, "Unsupported");
    let aorus = m.monitor_info(&m.monitors()[AORUS]);
    assert_eq!(aorus.method.label, "DDC/CI (HL)");
    assert!(aorus.method.ok);
    assert_eq!(aorus.brightness, "41");
    assert_eq!(aorus.max_brightness, "100");
    assert_eq!(aorus.normalization, "0 - 100");

    let mut monitor = m.monitors()[AORUS].clone();
    monitor["brightnessType"] = Value::Null;
    monitor["highLevelSupported"] = json!({});
    let info = m.monitor_info(&monitor);
    assert_eq!(info.method.label, "DDC/CI");
    assert_eq!(
        (info.brightness.as_str(), info.max_brightness.as_str()),
        ("???", "???")
    );
}

#[test]
fn per_display_switches_save_the_whole_object() {
    // SM5, SM10, SM13
    let mut m = model();
    let now = Instant::now();
    let sent = m.set_per_display("hideDisplays", TV, json!(true), now);
    assert_eq!(
        sent_settings(&sent),
        &json!({ "hideDisplays": { TV: true } })
    );
    m.set_per_display("hideDisplays", AORUS, json!(true), now);
    let later = m.flush(now + Duration::from_secs(1));
    assert_eq!(
        sent_settings(&later)["hideDisplays"],
        json!({ TV: true, AORUS: true })
    );
    assert_eq!(m.per_display("hideDisplays", AORUS), Some(&json!(true)));
}

#[test]
fn breakpoints_are_read_held_and_saved_only_when_changed() {
    // SM12
    let mut m = model();
    let now = Instant::now();
    assert_eq!(
        m.extend_minimum_breakpoint(AORUS),
        json!(BREAKPOINT_DEFAULT)
    );
    assert!(
        m.commit_extend_minimum_breakpoint(AORUS, "20", now)
            .is_empty()
    );
    assert!(
        m.commit_extend_minimum_breakpoint(AORUS, "-4", now)
            .is_empty()
    );
    assert!(
        m.commit_extend_minimum_breakpoint(AORUS, "abc", now)
            .is_empty()
    );
    let sent = m.commit_extend_minimum_breakpoint(AORUS, "95", now);
    assert_eq!(
        sent_settings(&sent)["extendMinimumBreakpoints"],
        json!({ AORUS: 90 })
    );
    let later = now + Duration::from_secs(1);
    m.flush(later);
    let sent = m.commit_extend_minimum_breakpoint(AORUS, "3", later);
    assert_eq!(
        sent_settings(&sent)["extendMinimumBreakpoints"],
        json!({ AORUS: 5 })
    );
    assert_eq!(m.extend_minimum_breakpoint(AORUS), json!(5));
}

#[test]
fn remap_bounds_keep_ten_apart() {
    // SM15
    let mut m = model();
    let aorus = m.monitors()[AORUS].clone();
    assert_eq!(m.remap_bounds(&aorus), (0.0, 100.0));
    let t = Instant::now();
    let sent = m.change_remap_bound(AORUS_ID, Bound::Min, 95.0, t);
    assert_eq!(
        sent_settings(&sent)["remaps"][AORUS_ID],
        json!({ "min": 90, "max": 100, "calibration": [] })
    );
    m.change_remap_bound(AORUS_ID, Bound::Max, 5.0, t);
    assert_eq!(m.remap_bounds(&aorus), (0.0, 10.0));
    m.change_remap_bound(AORUS_ID, Bound::Max, 60.0, t);
    m.change_remap_bound(AORUS_ID, Bound::Min, 30.0, t);
    assert_eq!(m.remap_bounds(&aorus), (30.0, 60.0));
}

#[test]
fn name_keyed_remaps_are_read_but_not_carried_over() {
    // SM15, a bug kept: the id-keyed entry starts from 0 and 100
    let mut settings = default_settings();
    settings["remaps"] = json!({ "AORUS FO27Q2": { "min": 20, "max": 70 } });
    let mut m = SettingsModel::new(AppInfo::default(), settings, Value::Null);
    m.host_event("monitors-updated", &recorded_monitors(), Instant::now());
    let aorus = m.monitors()[AORUS].clone();
    assert_eq!(m.remap_bounds(&aorus), (20.0, 70.0));
    let sent = m.change_remap_bound(AORUS_ID, Bound::Min, 25.0, Instant::now());
    assert_eq!(
        sent_settings(&sent)["remaps"],
        json!({
            "AORUS FO27Q2": { "min": 20, "max": 70 },
            AORUS_ID: { "min": 25, "max": 100, "calibration": [] },
        })
    );
}

#[test]
fn calibration_points_add_change_and_delete() {
    // SM16
    let mut m = model();
    let t = Instant::now();
    assert!(
        m.update_calibration_point(AORUS_ID, 0, "input", 5.0, t)
            .is_empty()
    );
    m.add_calibration_point(AORUS_ID, t);
    m.add_calibration_point(AORUS_ID, t);
    assert_eq!(m.calibration_points(AORUS_ID), [(0.0, 100.0), (0.0, 100.0)]);
    m.update_calibration_point(AORUS_ID, 1, "output", 40.0, t);
    m.delete_calibration_point(AORUS_ID, 0, t);
    assert_eq!(m.calibration_points(AORUS_ID), [(0.0, 40.0)]);
    assert!(m.delete_calibration_point(AORUS_ID, 3, t).is_empty());
    let sent = m.flush(t + Duration::from_secs(1));
    assert_eq!(
        sent_settings(&sent)["remaps"][AORUS_ID],
        json!({ "min": 0, "max": 100, "calibration": [{ "input": 0, "output": 40 }] })
    );
}

#[test]
fn renaming_and_reordering_use_ids() {
    // SM7, SM9
    let mut m = model();
    let t = Instant::now();
    let sent = m.rename_monitor(AORUS_ID, "Left", t);
    assert_eq!(sent_settings(&sent)["names"], json!({ AORUS_ID: "Left" }));
    let later = t + Duration::from_secs(1);
    m.flush(later);
    // The TV is type "none", so it isn't in the list
    let sent = m.reorder_monitors(0, 2, later);
    let order = &sent_settings(&sent)["order"];
    assert_eq!(order.as_array().unwrap().len(), 3);
    assert_eq!(order[2], json!(AORUS_ID));
}
