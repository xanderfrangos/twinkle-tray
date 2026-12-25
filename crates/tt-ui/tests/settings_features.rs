//! The DDC/CI Features page's behaviour against recorded data: settings as
//! the app writes them (`fixtures/settings-load.json`) and displays as the
//! worker sent them (`fixtures/worker/real-startup-accurate.json`). Row ids
//! are rows of `FEATURE_CHECKLIST.md`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tt_ui::settings::{AppInfo, SettingsModel};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const LG: &str = "GSM7707";

fn default_settings() -> Value {
    let text = std::fs::read_to_string(format!("{ROOT}/fixtures/settings-load.json")).unwrap();
    let cases: Value = serde_json::from_str(&text).unwrap();
    serde_json::from_str(cases["cases"][0]["output"].as_str().unwrap()).unwrap()
}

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

fn model_with(settings: Value) -> SettingsModel {
    let mut m = SettingsModel::new(AppInfo::default(), settings, Value::Null);
    m.host_event("monitors-updated", &recorded_monitors(), Instant::now());
    m
}

fn model() -> SettingsModel {
    model_with(default_settings())
}

fn sent(messages: &[tt_ui::model::Message]) -> &Value {
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].channel, "send-settings");
    &messages[0].data["newSettings"]
}

#[test]
fn toggling_flips_a_code_and_sends_every_display() {
    // SF3
    let mut m = model();
    let t = Instant::now();
    let out = m.toggle_feature(LG, "0x12", t);
    assert_eq!(
        sent(&out)["monitorFeatures"],
        json!({ LG: { "0x12": true } })
    );
    m.toggle_feature("GBT2729", "0x62", t);
    m.toggle_feature(LG, "0x12", t);
    let later = m.flush(t + Duration::from_secs(1));
    assert_eq!(
        sent(&later)["monitorFeatures"],
        json!({ LG: { "0x12": false }, "GBT2729": { "0x62": true } })
    );
    // Brightness and codes that aren't numbers are refused
    for code in ["0x10", "0x13", "16", "D6", "", "0xNAN", "0x-5"] {
        assert!(m.toggle_feature(LG, code, t).is_empty(), "{code}");
    }
}

#[test]
fn deleting_a_custom_code_drops_its_settings() {
    // SF13
    let mut settings = default_settings();
    settings["monitorFeatures"] = json!({ LG: { "0x12": true, "0xE0": true } });
    settings["monitorFeaturesSettings"] =
        json!({ LG: { "0xE0": { "iconType": "text", "iconText": "Sharpness" } } });
    let mut m = model_with(settings);
    assert_eq!(m.custom_features(LG), ["0xE0"]);
    assert_eq!(
        m.custom_feature_label(LG, "0xE0"),
        ("Sharpness (0xE0)".to_owned(), "E9E9".to_owned())
    );
    let out = m.delete_feature(LG, "0xE0", Instant::now());
    assert_eq!(
        sent(&out),
        &json!({
            "monitorFeatures": { LG: { "0x12": true } },
            "monitorFeaturesSettings": { LG: {} },
        })
    );
    assert!(m.custom_features(LG).is_empty());
}

#[test]
fn feature_settings_have_defaults_and_save_whole() {
    // SF10
    let mut m = model();
    let s = m.feature_settings(LG, "0x12");
    assert_eq!(s["icon"], json!("e897"));
    assert_eq!(s["maxVisual"], json!(100));
    let out = m.set_feature_setting(LG, "0x12", "min", Some(json!(15)), Instant::now());
    assert_eq!(
        sent(&out)["monitorFeaturesSettings"],
        json!({ LG: { "0x12": { "min": 15 } } })
    );
    assert_eq!(m.feature_settings(LG, "0x12")["min"], json!(15));
}

#[test]
fn brightness_code_box() {
    // SF6
    let mut m = model();
    let t = Instant::now();
    assert!(m.commit_brightness_vcp(LG, "", t).is_empty());
    assert!(m.commit_brightness_vcp(LG, "0x100", t).is_empty());
    assert!(m.commit_brightness_vcp(LG, "zz", t).is_empty());
    assert!(m.commit_brightness_vcp(LG, "0x00", t).is_empty());
    let out = m.commit_brightness_vcp(LG, " 6b ", t);
    assert_eq!(sent(&out)["userDDCBrightnessVCPs"], json!({ LG: "0x6B" }));
    assert_eq!(m.brightness_vcp(LG), "0x6B");
    let later = t + Duration::from_secs(1);
    m.flush(later);
    assert!(m.commit_brightness_vcp(LG, "0X6B", later).is_empty());
    let out = m.commit_brightness_vcp(LG, "", later);
    assert_eq!(sent(&out)["userDDCBrightnessVCPs"], json!({}));
}

#[test]
fn volume_maximum_box() {
    // SF8
    let mut m = model();
    let t = Instant::now();
    assert!(m.commit_volume_maximum(LG, "", t).is_empty());
    assert!(m.commit_volume_maximum(LG, "70000", t).is_empty());
    assert!(m.commit_volume_maximum(LG, "1.5", t).is_empty());
    assert!(m.commit_volume_maximum(LG, "0", t).is_empty());
    let out = m.commit_volume_maximum(LG, "50", t);
    assert_eq!(
        sent(&out)["monitorFeaturesSettings"][LG]["0x62"],
        json!({ "maxRawValue": 50 })
    );
    let later = t + Duration::from_secs(1);
    m.flush(later);
    assert!(m.commit_volume_maximum(LG, "50", later).is_empty());
    let out = m.commit_volume_maximum(LG, " ", later);
    assert_eq!(sent(&out)["monitorFeaturesSettings"][LG]["0x62"], json!({}));
}

#[test]
fn add_feature_dialog() {
    // SF15, SF16, SF17
    let mut settings = default_settings();
    settings["monitorFeatures"] = json!({ LG: { "0x12": true } });
    let mut m = model_with(settings);
    let t = Instant::now();
    assert!(m.add_feature_dialog().is_none());
    m.open_add_feature(LG);
    // Enter does nothing without text
    assert!(m.add_feature_enter(t).is_empty());
    m.set_add_feature_text("0x12");
    assert!(m.confirm_add_feature(t).is_empty());
    assert!(m.add_feature_dialog().unwrap().error);
    // Fix (checklist SF17): "12" is hex, so 0x12 again; it was 0x0C
    m.set_add_feature_text("12");
    assert!(m.add_feature_enter(t).is_empty());
    assert!(m.add_feature_dialog().unwrap().error);
    // Hex without "0x" works; it did nothing
    m.set_add_feature_text("d6");
    let out = m.add_feature_enter(t);
    assert_eq!(sent(&out)["monitorFeatures"][LG]["0xD6"], json!(true));
    assert!(m.add_feature_dialog().is_none());
    // Text that isn't a code: the dialog closes, nothing is saved
    m.open_add_feature(LG);
    m.set_add_feature_text("brightness");
    assert!(m.confirm_add_feature(t + Duration::from_secs(1)).is_empty());
    assert!(m.add_feature_dialog().is_none());
    // Cancel
    m.open_add_feature(LG);
    m.cancel_add_feature();
    assert!(m.add_feature_dialog().is_none());
}

#[test]
fn ddc_block_list_leaves_out_internal_panels() {
    // SF20
    let mut monitors = recorded_monitors();
    monitors["laptop"] = json!({ "key": "laptop", "type": "wmi", "hwid": ["D", "BOE0900", "x"] });
    monitors["studio"] =
        json!({ "key": "studio", "type": "studio-display", "hwid": ["D", "AAPL", "y"] });
    let mut m = model();
    m.host_event("monitors-updated", &monitors, Instant::now());
    let listed: Vec<String> = m
        .ddc_blockable_monitors()
        .iter()
        .map(|d| d["hwid"][1].as_str().unwrap().to_owned())
        .collect();
    // The TV is type "none" and stays listed
    assert_eq!(listed, ["GSM81CD", "GBT2729", "GSM7707", "DELA0B8"]);
    let out = m.set_per_display("disableDDCDisplays", "DELA0B8", json!(true), Instant::now());
    assert_eq!(sent(&out)["disableDDCDisplays"], json!({ "DELA0B8": true }));
}
