//! The Hotkeys & Shortcuts page's model on the settings the host loads from
//! real files (`fixtures/settings-load.json`).

use std::time::Instant;

use serde_json::{Value, json};
use tt_ui::settings::model::SEND_THROTTLE;
use tt_ui::settings::{AppInfo, SettingsModel};

/// The settings the host made of one fixture case.
fn loaded(case: &str) -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/settings-load.json"
    );
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let found = fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == case)
        .unwrap_or_else(|| panic!("no case {case}"));
    serde_json::from_str(found["output"].as_str().unwrap()).unwrap()
}

fn model(case: &str) -> SettingsModel {
    SettingsModel::new(AppInfo::default(), loaded(case), Value::Null)
}

#[test]
fn v1_15_hotkeys_keep_their_actions() {
    let mut m = model("v1.15 era");
    let before = m.hotkeys();
    let t0 = Instant::now();
    // SH15: tick a display in the second hotkey's action
    let sent = m.set_action_monitor(1, 0, "\\\\?\\DISPLAY#OTHER", true, t0);
    let hotkeys = &sent[0].data["newSettings"]["hotkeys"];
    assert_eq!(hotkeys.as_array().unwrap().len(), before.len());
    assert_eq!(
        hotkeys[1]["actions"][0]["monitors"]["\\\\?\\DISPLAY#OTHER"],
        true
    );
    // The display ticked before stays ticked
    let mut expected = before[1]["actions"][0]["monitors"].clone();
    expected["\\\\?\\DISPLAY#OTHER"] = json!(true);
    assert_eq!(expected.as_object().unwrap().len(), 2);
    assert_eq!(hotkeys[1]["actions"][0]["monitors"], expected);
    // SH12, SH13: two new actions share nothing
    m.add_hotkey_action(0, t0);
    m.add_hotkey_action(0, t0);
    m.edit_hotkey_action(0, 1, t0, |a| {
        a["values"].as_array_mut().unwrap().push(json!(5));
    });
    let actions = m.hotkeys()[0]["actions"].clone();
    assert_eq!(actions[1]["values"], json!([0, 5]));
    assert_eq!(actions[2]["values"], json!([0]));
    let sent = m.flush(t0 + SEND_THROTTLE);
    assert_eq!(sent[0].data["newSettings"]["hotkeys"], json!(m.hotkeys()));
}

#[test]
fn the_old_hotkey_object_is_left_alone() {
    let mut m = model("downgrade to v1.15");
    assert!(m.hotkeys().is_empty());
    assert!(m.add_hotkey(Instant::now()).is_empty());
    assert!(m.delete_hotkey(0, Instant::now()).is_empty());
}

#[test]
fn odd_profiles_survive_an_edit() {
    // `profiles: ["x", { uuid: "kept" }]`
    let mut m = model("odd shapes before v1.16");
    let sent = m.set_profile_value(1, "name", json!("Work"), Instant::now());
    assert_eq!(
        sent[0].data["newSettings"]["profiles"],
        json!(["x", { "uuid": "kept", "name": "Work", "monitors": {} }])
    );
}

#[test]
fn v1_17_profiles_get_levels() {
    let mut m = model("v1.17 era");
    let t0 = Instant::now();
    m.set_profile_value(0, "setBrightness", json!(true), t0);
    m.set_profile_level(0, "\\\\?\\DISPLAY#A", 35.0, t0);
    m.set_profile_value(0, "path", json!("game.exe"), t0);
    let sent = m.flush(t0 + SEND_THROTTLE);
    let profiles = &sent[0].data["newSettings"]["profiles"];
    assert_eq!(profiles[0]["monitors"], json!({ "\\\\?\\DISPLAY#A": 35 }));
    assert_eq!(profiles[0]["path"], "game.exe");
    assert_eq!(
        profiles[1],
        json!({ "name": "Movie", "uuid": "uuid-3", "monitors": {} })
    );
    // "+ New Profile" (SH27)
    let sent = m.add_profile(t0 + SEND_THROTTLE * 4);
    assert_eq!(
        sent[0].data["newSettings"]["profiles"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}
