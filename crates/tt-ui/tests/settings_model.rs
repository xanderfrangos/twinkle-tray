//! The settings window's behaviour without a window: start-up, host events,
//! navigation and sending. Row ids are rows of `FEATURE_CHECKLIST.md`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tt_ui::settings::model::{SEND_THROTTLE, change};
use tt_ui::settings::{AppInfo, Page, SettingsModel};

fn model() -> SettingsModel {
    SettingsModel::new(
        AppInfo {
            version: "1.17.0".into(),
            ..AppInfo::default()
        },
        json!({ "theme": "default", "isWin11": true, "hotkeys": [] }),
        Value::Null,
    )
}

fn channels(messages: &[tt_ui::model::Message]) -> Vec<&str> {
    messages.iter().map(|m| m.channel.as_str()).collect()
}

#[test]
fn startup_asks_for_everything_once() {
    // SW21, MS1 to MS4, MS12, MS14, MS16; MS24 dropped
    assert_eq!(
        channels(&model().startup_messages()),
        [
            "request-settings",
            "request-monitors",
            "request-colors",
            "check-for-updates",
            "get-window-history",
            "request-localization",
            "request-ddc-safety-status",
        ]
    );
}

#[test]
fn pages_ask_for_the_displays() {
    // SW39
    let mut m = model();
    assert_eq!(m.page(), Page::General);
    assert_eq!(channels(&m.set_page(Page::Hotkeys)), ["request-monitors"]);
    assert_eq!(m.page(), Page::Hotkeys);
    assert_eq!(Page::from_id("light-sensor"), Some(Page::LightSensor));
    assert_eq!(Page::Debug.label_key(), None);
}

#[test]
fn host_events_fill_the_model() {
    let mut m = model();
    let now = Instant::now();
    m.host_event(
        "localization-updated",
        &json!({
            "desired": { "SETTINGS_TITLE": "Twinkle Tray-Einstellungen" },
            "default": {},
            "languages": [{ "id": "de", "name": "Deutsch" }, { "id": "en", "name": "English" }],
        }),
        now,
    );
    assert_eq!(m.t("SETTINGS_TITLE"), "Twinkle Tray-Einstellungen");
    assert_eq!(m.languages()[0], ("de".to_owned(), "Deutsch".to_owned()));

    // ME9
    assert!(m.ddc_safety().is_none());
    m.host_event("ddc-safety-status", &json!({ "stage": "validation" }), now);
    assert_eq!(m.ddc_safety().unwrap()["stage"], "validation");
    m.host_event("ddc-safety-status", &json!(false), now);
    assert!(m.ddc_safety().is_none());

    // ME10, ME13
    m.host_event(
        "window-history",
        &json!([{ "app": "a.exe", "path": "C:\\a.exe" }]),
        now,
    );
    assert_eq!(m.window_history()[0]["app"], "a.exe");
    m.host_event("light-sensor--windows", &json!({ "sensorCount": 1 }), now);
    assert_eq!(m.light_sensor_windows()["sensorCount"], 1);

    // ME11, ME12: dropped
    assert!(
        m.host_event("settingsWindowMove", &json!([1, 2]), now)
            .is_empty()
    );
}

#[test]
fn theme_follows_the_setting_then_the_taskbar() {
    // SW25
    let mut m = model();
    let now = Instant::now();
    m.host_event(
        "theme-settings",
        &json!({ "SystemUsesLightTheme": 1, "EnableTransparency": 1, "UseAcrylic": true }),
        now,
    );
    assert!(!m.look().dark);
    m.set_setting("theme", json!("dark"), now);
    assert!(m.look().dark);
    assert!(m.look().windows11);
}

#[test]
fn monitor_names_and_order() {
    let mut m = model();
    m.host_event(
        "settings-updated",
        &json!({ "names": { "\\\\?\\B": "Desk" }, "gammaAsMainSliderDisplays": { "c": true } }),
        Instant::now(),
    );
    m.host_event(
        "monitors-updated",
        &json!({
            "a": { "id": "\\\\?\\A", "key": "a", "name": "Laptop", "type": "wmi" },
            "b": { "id": "\\\\?\\B", "key": "b", "name": "Dell", "type": "ddcci", "order": 0 },
            "c": { "id": "\\\\?\\C", "key": "c", "name": "Old", "type": "none", "gammaBrightness": 100 },
            "d": { "id": "\\\\?\\D", "key": "d", "name": "Off", "type": "none" },
        }),
        Instant::now(),
    );
    let names: Vec<String> = m
        .sorted_adjustable_monitors()
        .into_iter()
        .map(|mon| m.monitor_name(mon))
        .collect();
    // `isAdjustableDisplay`: the gamma slider makes "none" adjustable
    assert_eq!(names, ["Desk (Dell)", "Laptop", "Old"]);
    assert_eq!(m.monitor_list().len(), 4);
}

#[test]
fn one_send_per_change() {
    // Fix (checklist SW23): no empty second send-settings
    let mut m = model();
    let t0 = Instant::now();
    assert_eq!(m.set_setting("openAtLogin", json!(false), t0).len(), 1);
    assert!(m.flush(t0 + SEND_THROTTLE).is_empty());
    // MS6, SW24
    let sent = m.send_settings_immediate(change("profiles", json!([])));
    assert_eq!(sent[0].data["sendUpdate"], json!(false));
    // A change inside the 500 ms goes when they end
    let t1 = t0 + Duration::from_secs(5);
    m.set_setting("a", json!(1), t1);
    m.set_setting("b", json!(2), t1 + Duration::from_millis(10));
    let later = m.flush(t1 + SEND_THROTTLE);
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].data["newSettings"], json!({ "b": 2 }));
}

#[test]
fn closing_sends_what_waits_and_stops_recording() {
    fn hook(m: &mut SettingsModel, now: Instant) -> Vec<tt_ui::model::Message> {
        m.set_setting("fromHook", json!(true), now)
    }
    let mut m = model();
    let t0 = Instant::now();
    m.set_setting("x", json!(1), t0);
    m.set_setting("y", json!(2), t0);
    m.add_close_hook(hook);
    m.add_close_hook(hook);
    let out = m.close_messages(t0 + Duration::from_millis(100));
    assert_eq!(
        channels(&out),
        ["send-settings", "set-native-hotkey-recording"]
    );
    assert_eq!(
        out[0].data["newSettings"],
        json!({ "y": 2, "fromHook": true })
    );
}

#[test]
fn version_text() {
    let app = AppInfo {
        version: "1.17.0".into(),
        version_tag: "beta".into(),
        build: "abc123".into(),
        ..AppInfo::default()
    };
    assert_eq!(app.version_with_build(), "v1.17.0 (abc123)");
    assert_eq!(AppInfo::default().version_with_build(), "not available");
}

#[test]
fn links_go_to_the_shell() {
    let m = model();
    let sent = m.open_url("privacy-policy");
    assert_eq!(sent[0].channel, "open-url");
    assert_eq!(sent[0].data, json!("privacy-policy"));
}
