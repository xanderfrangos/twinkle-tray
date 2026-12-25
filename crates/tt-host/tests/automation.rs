//! Automation: hotkeys, brightness keys, idle detection, time of day, app
//! profiles and the light sensor. Plan section 10 rules and the section 11
//! fixes in this area, on the fake platform with paused time.

mod common;

use common::*;
use serde_json::{Value, json};
use tt_host::automation::GeoResponse;
use tt_jsval::Js;

/// A DDC/CI monitor whose `key` is its key in the monitors object, as the
/// real worker reports it.
fn keyed(uid: &str, brightness: f64) -> Value {
    let mut m = monitor(uid, brightness);
    m["key"] = json!(uid);
    m
}

fn script_with(list: Vec<Value>) -> Script {
    let mut map = serde_json::Map::new();
    for m in list {
        map.insert(m["key"].as_str().unwrap().to_owned(), m);
    }
    Script {
        monitors: Value::Object(map),
        ..Script::default()
    }
}

fn brightness(h: &Harness, uid: &str) -> f64 {
    h.app.monitors().get(uid).get("brightness").to_number()
}

/// Brightness writes to one display, in order.
fn brightness_writes(h: &Harness, uid: &str) -> Vec<(u64, f64)> {
    h.platform
        .sent("brightness")
        .into_iter()
        .filter(|s| s.message["id"] == id(uid))
        .map(|s| (s.at, s.message["brightness"].as_f64().unwrap()))
        .collect()
}

/// Save these hotkeys through the settings, as the settings window does.
fn set_hotkeys(h: &Harness, hotkeys: Value) {
    h.app
        .write_settings(&Js::from_json(&json!({ "hotkeys": hotkeys })), true, true);
}

/// The registration token of the hotkey the platform holds at `index`.
fn token(h: &Harness, index: usize) -> usize {
    h.platform.automation.hotkeys.borrow()[index].1
}

fn offset_hotkey(id: &str, accelerator: &str, target: &str, value: i32) -> Value {
    json!({
        "id": id,
        "accelerator": accelerator,
        "actions": [{ "type": "offset", "target": target, "value": value.to_string(), "allMonitors": true }]
    })
}

// --- Hotkeys ---

#[test]
fn hotkeys_throttle_at_100_ms() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        started(&h).await;
        set_hotkeys(
            &h,
            json!([offset_hotkey("h1", "Control+F1", "brightness", 10)]),
        );
        assert_eq!(h.platform.automation.hotkeys.borrow().len(), 1);
        assert!(
            h.app
                .settings()
                .get("hotkeys")
                .at(0)
                .get("active")
                .strict_eq(&Js::Bool(true))
        );

        h.app.hotkey_pressed(token(&h, 0));
        assert_eq!(brightness(&h, "UID1"), 60.0);
        advance(50).await;
        h.app.hotkey_pressed(token(&h, 0));
        assert_eq!(
            brightness(&h, "UID1"),
            60.0,
            "a press within 100 ms is dropped"
        );
        advance(60).await;
        h.app.hotkey_pressed(token(&h, 0));
        assert_eq!(brightness(&h, "UID1"), 70.0, "a press after 100 ms runs");
    });
}

#[test]
fn an_empty_cycle_list_does_not_leave_a_hotkey_busy() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        started(&h).await;
        set_hotkeys(
            &h,
            json!([
                { "id": "empty", "accelerator": "Control+F1", "actions": [
                    { "type": "cycle", "target": "brightness", "values": [], "allMonitors": true }
                ] },
                { "id": "cycle", "accelerator": "Control+F2", "actions": [
                    { "type": "cycle", "target": "brightness", "values": ["20", "80"], "allMonitors": true }
                ] }
            ]),
        );
        h.app.hotkey_pressed(token(&h, 0));
        advance(10).await;
        assert!(!h.app.st().automation.hotkeys.doing_hotkey);
        assert_eq!(brightness(&h, "UID1"), 50.0);

        // Other hotkeys still run, and cycle values saved as text land as numbers
        h.app.hotkey_pressed(token(&h, 1));
        advance(10).await;
        assert!(
            h.app
                .monitors()
                .get("UID1")
                .get("brightness")
                .strict_eq(&Js::Num(80.0))
        );
        advance(200).await;
        h.app.hotkey_pressed(token(&h, 1));
        advance(10).await;
        assert!(
            h.app
                .monitors()
                .get("UID1")
                .get("brightness")
                .strict_eq(&Js::Num(20.0))
        );
    });
}

#[test]
fn power_state_hotkeys_write_the_code_they_read() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        started(&h).await;
        set_hotkeys(
            &h,
            json!([offset_hotkey("p", "Control+F3", "powerState", 1)]),
        );
        h.platform.clear();
        h.app.hotkey_pressed(token(&h, 0));
        advance(500).await;
        let reads = h.platform.sent("getVCP");
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].message["code"], 0xD6);
        let writes = h.platform.sent("vcp");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].message["code"], 0xD6, "fix: not 0xD2");
        assert_eq!(writes[0].message["value"], 41); // the fake reads 40
    });
}

#[test]
fn hotkey_volume_is_a_whole_number_within_the_displays_range() {
    run(|| async {
        let mut m = keyed("UID1", 50.0);
        // Reports a maximum of 65535 but holds a value of 100 or less
        m["features"]["0x62"] = json!([30, 65535]);
        let h = harness(script_with(vec![m]), json!({}));
        started(&h).await;
        set_hotkeys(
            &h,
            json!([
                { "id": "loud", "accelerator": "Control+F4", "actions": [
                    { "type": "set", "target": "volume", "value": "500", "allMonitors": true }
                ] },
                offset_hotkey("quiet", "Control+F5", "volume", -50)
            ]),
        );
        h.platform.clear();
        h.app.hotkey_pressed(token(&h, 0));
        advance(1000).await;
        h.app.hotkey_pressed(token(&h, 1));
        advance(2000).await;
        let values: Vec<Value> = h
            .platform
            .sent("vcp")
            .iter()
            .filter(|s| s.message["code"] == 0x62)
            .map(|s| s.message["value"].clone())
            .collect();
        // 500 is capped at the real maximum of 100; 40 - 50 stops at 0
        // instead of wrapping to full volume
        assert_eq!(values, [json!(100), json!(0)]);
    });
}

#[test]
fn the_hotkey_overlay_shows_for_3_s() {
    run(|| async {
        let h = harness(
            script_with(vec![keyed("UID1", 50.0), keyed("UID2", 50.0)]),
            json!({}),
        );
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        set_hotkeys(
            &h,
            json!([offset_hotkey("h1", "Control+F1", "brightness", 5)]),
        );
        h.app.hotkey_pressed(token(&h, 0));
        assert_eq!(
            *h.platform.automation.overlay_shows.borrow(),
            [(2, "safe".to_owned())]
        );
        assert!(h.app.hotkey_overlay_active());
        assert!(!h.app.st().automation.hotkeys.can_reposition);
        advance(2900).await;
        assert_eq!(h.platform.automation.overlay_hides.get(), 0);
        advance(200).await;
        assert_eq!(h.platform.automation.overlay_hides.get(), 1);
        assert!(!h.app.hotkey_overlay_active());
        assert!(h.app.st().automation.hotkeys.can_reposition);
    });
}

#[test]
fn the_overlay_counts_rows_as_the_panel_does() {
    run(|| async {
        // Fix (checklist O12): a DDC/CI display with no brightness control
        // has no slider, and one with only HDR has one
        let mut no_control = keyed("UID2", 50.0);
        no_control["brightnessType"] = json!(0);
        let mut hdr_only = keyed("UID3", 50.0);
        hdr_only["type"] = json!("none");
        hdr_only["hdr"] = json!("active");
        let h = harness(
            script_with(vec![keyed("UID1", 50.0), no_control, hdr_only]),
            json!({}),
        );
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        assert!(h.app.hotkey_overlay_show());
        assert_eq!(
            *h.platform.automation.overlay_shows.borrow(),
            [(2, "safe".to_owned())]
        );
    });
}

// --- Brightness keys ---

#[test]
fn brightness_keys_need_only_the_raw_input_window() {
    // Port: Electron registered raw input on the panel window; the Rust
    // shell uses its helper window, so the keys work before any panel exists
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 0.0)]), json!({}));
        started(&h).await;
        let a = &h.platform.automation;
        set_hotkeys(
            &h,
            json!([offset_hotkey("up", "BrightnessUp", "brightness", 1)]),
        );
        assert!(!a.brightness_keys.get(), "no window to register on");
        a.has_raw_input_window.set(true);
        assert!(h.app.sync_native_brightness_keys(true));
        assert!(a.brightness_keys.get());
        assert!(!a.has_panel_window.get());
    });
}

#[test]
fn brightness_keys_repeat_every_120_ms_after_400_ms_and_stop_after_10_s() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 0.0)]), json!({}));
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        set_hotkeys(
            &h,
            json!([offset_hotkey("up", "BrightnessUp", "brightness", 1)]),
        );
        // Keep the hold free of the stale-read refresh, which would reset
        // the fake's brightness
        h.app.st().last_refresh_monitors = f64::INFINITY;

        h.app.handle_native_brightness_key("up");
        assert_eq!(brightness(&h, "UID1"), 1.0, "the press applies at once");
        h.app.handle_native_brightness_key("up"); // a repeat report while held
        advance(510).await;
        assert_eq!(brightness(&h, "UID1"), 1.0, "nothing until 400 + 120 ms");
        advance(20).await;
        assert_eq!(brightness(&h, "UID1"), 2.0);
        advance(120).await;
        assert_eq!(brightness(&h, "UID1"), 3.0);

        // No release report: the repeat ends on its own after 10 s
        advance(12000).await;
        assert_eq!(
            brightness(&h, "UID1"),
            81.0,
            "one press and 80 repeats in 10 s"
        );
        assert!(
            h.app
                .st()
                .automation
                .hotkeys
                .native_brightness_key
                .is_none()
        );
    });
}

#[test]
fn releasing_a_brightness_key_stops_the_repeat() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 0.0)]), json!({}));
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        set_hotkeys(
            &h,
            json!([offset_hotkey("down", "BrightnessDown", "brightness", 1)]),
        );
        h.app.st().last_refresh_monitors = f64::INFINITY;
        h.app.handle_native_brightness_key("down");
        advance(700).await; // repeats at 520 and 640
        h.app.handle_native_brightness_key("release");
        let level = brightness(&h, "UID1");
        assert_eq!(level, 3.0);
        advance(2000).await;
        assert_eq!(brightness(&h, "UID1"), level);
    });
}

#[test]
fn brightness_keys_skip_the_internal_panel() {
    run(|| async {
        let mut panel = keyed("UID2", 50.0);
        panel["type"] = json!("wmi");
        let h = harness(script_with(vec![keyed("UID1", 50.0), panel]), json!({}));
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        set_hotkeys(
            &h,
            json!([
                offset_hotkey("up", "BrightnessUp", "brightness", 10),
                offset_hotkey("ctrl", "Control+F1", "brightness", 10)
            ]),
        );
        h.app.handle_native_brightness_key("up");
        h.app.handle_native_brightness_key("release");
        // Windows already moved the built-in panel for this key
        assert_eq!(brightness(&h, "UID1"), 60.0);
        assert_eq!(brightness(&h, "UID2"), 50.0);

        // An ordinary hotkey moves both
        advance(200).await;
        h.app.hotkey_pressed(token(&h, 0));
        assert_eq!(brightness(&h, "UID1"), 70.0);
        assert_eq!(brightness(&h, "UID2"), 60.0);
    });
}

#[test]
fn raw_input_is_registered_only_while_a_brightness_key_hotkey_exists_or_recording() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        let a = &h.platform.automation;
        assert!(!a.brightness_keys.get());

        set_hotkeys(
            &h,
            json!([offset_hotkey("h1", "Control+F1", "brightness", 10)]),
        );
        assert!(
            !a.brightness_keys.get(),
            "ordinary hotkeys don't need raw input"
        );

        set_hotkeys(
            &h,
            json!([
                offset_hotkey("h1", "Control+F1", "brightness", 10),
                offset_hotkey("down", "BrightnessDown", "brightness", -10),
                offset_hotkey("down2", "BrightnessDown", "brightness", -20)
            ]),
        );
        assert!(a.brightness_keys.get());
        let hotkeys = h.app.settings().get("hotkeys");
        assert!(hotkeys.at(1).get("active").strict_eq(&Js::Bool(true)));
        assert!(
            hotkeys.at(2).get("active").strict_eq(&Js::Bool(false)),
            "a key is claimed once"
        );
        // A refresh re-applies hotkeys without registering raw input again
        let registrations = a.brightness_key_registrations.get();
        h.app
            .refresh_monitors(true, true, false, false, false, None)
            .await;
        assert_eq!(a.brightness_key_registrations.get(), registrations);

        set_hotkeys(
            &h,
            json!([offset_hotkey("h1", "Control+F1", "brightness", 10)]),
        );
        assert!(!a.brightness_keys.get());

        // While a hotkey field records, keys go to the settings window
        h.app.set_native_hotkey_recording(true);
        assert!(a.brightness_keys.get());
        a.settings_focused.set(true);
        h.app.handle_native_brightness_key("up");
        assert_eq!(a.settings_messages.borrow().len(), 1);
        assert!(
            a.settings_messages.borrow()[0]
                .1
                .strict_eq(&Js::from("BrightnessUp"))
        );
        assert_eq!(brightness(&h, "UID1"), 50.0);
        h.app.set_native_hotkey_recording(false);
        assert!(!a.brightness_keys.get());

        // No panel window, no raw input
        a.has_panel_window.set(false);
        h.app.set_native_hotkey_recording(true);
        assert!(!a.brightness_keys.get());
    });
}

#[test]
fn hotkeys_are_let_go_while_one_is_recorded() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        let a = &h.platform.automation;
        set_hotkeys(
            &h,
            json!([offset_hotkey("h1", "Control+F1", "brightness", 10)]),
        );
        assert_eq!(a.hotkeys.borrow().len(), 1);

        // Fix (checklist SH6, SH7): none while a recorder has focus, so the
        // keys reach it, and half-typed ones are never system-wide hotkeys
        h.app.set_native_hotkey_recording(true);
        assert!(a.hotkeys.borrow().is_empty());
        set_hotkeys(
            &h,
            json!([
                offset_hotkey("h1", "Control+F1", "brightness", 10),
                offset_hotkey("h2", "A", "brightness", 10)
            ]),
        );
        assert!(a.hotkeys.borrow().is_empty());
        let hotkeys = h.app.settings().get("hotkeys");
        assert!(hotkeys.at(1).get("active").is_undefined(), "not marked yet");

        // Back, as finally typed, when it ends
        h.app.set_native_hotkey_recording(false);
        assert_eq!(a.hotkeys.borrow().len(), 2);
        let hotkeys = h.app.settings().get("hotkeys");
        assert!(hotkeys.at(1).get("active").strict_eq(&Js::Bool(true)));
    });
}

// --- Idle ---

fn idle_settings() -> Value {
    json!({
        "detectIdleTimeEnabled": true,
        "detectIdleTimeMinutes": 0,
        "detectIdleTimeSeconds": 60,
    })
}

fn known_display_brightness(h: &Harness, uid: &str) -> Value {
    let text = std::fs::read_to_string(h.dir.join("known-displays.json")).unwrap();
    let known: Value = serde_json::from_str(&text).unwrap();
    known[uid]["brightness"].clone()
}

#[test]
fn idle_dims_without_saving_known_displays_and_reapplies_twice_on_return() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), idle_settings());
        started(&h).await;
        h.app.start_idle_monitor();
        let a = &h.platform.automation;

        a.idle_seconds.set(30.0);
        advance(5000).await;
        assert!(!h.app.st().is_user_idle);

        a.idle_seconds.set(61.0);
        advance(5000).await; // the long check starts the short one
        assert!(h.app.st().is_user_idle);
        advance(1000).await; // the short check dims
        assert!(h.app.st().automation.idle.user_idle_dimmed);
        assert_eq!(brightness_writes(&h, "UID1").last().unwrap().1, 0.0);

        // Do not save known displays while idle
        advance(5000).await;
        assert_eq!(known_display_brightness(&h, "UID1"), json!(50));

        // Back: restore at once, and again once the displays had a moment
        let before = brightness_writes(&h, "UID1").len();
        a.idle_seconds.set(0.0);
        advance(1000).await;
        advance(5000).await;
        let restores: Vec<(u64, f64)> = brightness_writes(&h, "UID1")[before..].to_vec();
        assert_eq!(restores.len(), 2, "{restores:?}");
        assert!(restores.iter().all(|(_, level)| *level == 50.0));
        assert_eq!(
            restores[1].0 - restores[0].0,
            4000,
            "idleRestoreSeconds defaults to 4"
        );
        assert!(!h.app.st().is_user_idle);
        assert!(!h.app.st().automation.idle.user_idle_dimmed);
    });
}

#[test]
fn fullscreen_apps_and_media_hold_off_idle_dimming() {
    run(|| async {
        let mut settings = idle_settings();
        settings["detectIdleCheckFullscreen"] = json!(true);
        settings["detectIdleMedia"] = json!(true);
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), settings);
        started(&h).await;
        h.app.start_idle_monitor();
        let a = &h.platform.automation;
        a.fullscreen.set(true);
        a.idle_seconds.set(61.0);
        advance(8000).await;
        assert!(h.app.st().is_user_idle);
        assert!(!h.app.st().automation.idle.user_idle_dimmed);
        a.fullscreen.set(false);
        a.media_playing.set(true);
        advance(2000).await;
        assert!(!h.app.st().automation.idle.user_idle_dimmed);
        a.media_playing.set(false);
        advance(1000).await;
        assert!(h.app.st().automation.idle.user_idle_dimmed);
    });
}

#[test]
fn pausing_idle_detection_stops_the_idle_check() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), idle_settings());
        started(&h).await;
        h.app.start_idle_monitor();
        h.app.set_pause_idle_detection(true);
        h.platform.automation.idle_seconds.set(600.0);
        advance(11000).await;
        assert!(!h.app.st().is_user_idle);
        h.app.set_pause_idle_detection(false);
        advance(5000).await;
        assert!(h.app.st().is_user_idle);
    });
}

// --- Time of day ---

/// The fake clock starts at 2023-11-14 22:13:20 UTC.
fn schedule_settings(speed: &str) -> Value {
    json!({
        // Not the start-up check: these tests apply the schedule themselves
        "checkTimeAtStartup": false,
        "adjustmentTimeSpeed": speed,
        "adjustmentTimes": [
            { "time": "21:00", "brightness": 20, "monitors": {}, "useSunCalc": false },
            { "time": "6:00", "brightness": 80, "monitors": {}, "useSunCalc": false }
        ]
    })
}

#[test]
fn time_of_day_waits_for_a_new_event_unless_forced() {
    run(|| async {
        let h = harness(
            script_with(vec![keyed("UID1", 50.0)]),
            schedule_settings("instant"),
        );
        started(&h).await;
        assert_eq!(h.app.local_minutes_and_date().0, 22.0 * 60.0 + 13.0);
        assert!(h.app.get_current_adjustment_event().is_some());

        // The event that began before start-up isn't applied by the minute tick
        h.app.handle_background_update(false);
        advance(1000).await;
        assert_eq!(brightness(&h, "UID1"), 50.0);

        // ...but is when forced (`checkTimeAtStartup`, idle, display changes)
        h.app.handle_background_update(true);
        advance(1000).await;
        assert_eq!(brightness(&h, "UID1"), 20.0);

        // Once applied, the same event isn't applied again
        h.app.monitors().get("UID1").put("brightness", 60);
        h.app.handle_background_update(false);
        advance(1000).await;
        assert_eq!(brightness(&h, "UID1"), 60.0);

        // Pausing time adjustments stops even a forced one
        h.app.set_pause_time_adjustments(true);
        assert!(h.app.apply_current_adjustment_event(true, true).is_none());
    });
}

#[test]
fn time_of_day_transitions_stop_when_recently_woke() {
    run(|| async {
        let h = harness(
            script_with(vec![keyed("UID1", 50.0)]),
            schedule_settings("normal"),
        );
        started(&h).await;
        assert!(h.app.apply_current_adjustment_event(true, false).is_some());
        advance(2100).await;
        let stepped = brightness(&h, "UID1");
        assert!(
            stepped < 50.0 && stepped > 20.0,
            "stepping toward 20: {stepped}"
        );

        h.app.st().recently_woke_up = true;
        // The tick that sees the flag still takes its step, then the
        // transition is gone
        advance(500).await;
        let writes = brightness_writes(&h, "UID1").len();
        advance(5000).await;
        assert_eq!(brightness_writes(&h, "UID1").len(), writes);
        assert!(brightness(&h, "UID1") > 20.0);
    });
}

#[test]
fn time_of_day_transitions_stop_when_away() {
    run(|| async {
        let h = harness(
            script_with(vec![keyed("UID1", 50.0)]),
            schedule_settings("normal"),
        );
        started(&h).await;
        h.app.apply_current_adjustment_event(true, false);
        advance(2100).await;
        h.app.st().is_windows_user_idle = true;
        let writes = brightness_writes(&h, "UID1").len();
        advance(5000).await;
        assert_eq!(brightness_writes(&h, "UID1").len(), writes);
    });
}

#[test]
fn coordinates_are_saved_for_sun_times() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        *h.platform.automation.geo.borrow_mut() = Some(GeoResponse {
            status: 200,
            lat: Some("51.5".into()),
            long: Some("-0.12".into()),
        });
        h.app.get_and_apply_user_coordinates().await;
        let settings = h.app.settings();
        assert!(
            settings
                .get("adjustmentTimeLatitude")
                .strict_eq(&Js::from("51.5"))
        );
        assert!(
            settings
                .get("adjustmentTimeLongitude")
                .strict_eq(&Js::from("-0.12"))
        );
        // London, mid-November: sunset before 17:00 UTC
        let sunset = h.app.get_sun_calc_time(&json!("sunset"), &json!(0));
        let hour: u32 = sunset.split(':').next().unwrap().parse().unwrap();
        assert!((15..17).contains(&hour), "{sunset}");
        assert_eq!(
            h.app.get_sun_calc_time(&json!("nope"), &json!(0)),
            "NaN:NaN"
        );
    });
}

// --- App profiles ---

#[test]
fn switching_brightness_profiles_keeps_the_levels_from_before_the_first() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        started(&h).await;
        h.app.write_settings(
            &Js::from_json(&json!({ "profiles": [
                { "name": "A", "path": "a.exe", "setBrightness": true, "monitors": { id("UID1"): 20 } },
                { "name": "B", "path": "b.exe", "setBrightness": true, "monitors": { id("UID1"): 80 } }
            ] })),
            true,
            true,
        );
        assert!(h.app.focus_tracking_active());
        let focus = |path: &str| {
            h.app.active_window_changed(Js::from_json(
                &json!({ "application": path, "path": format!("C:\\Apps\\{path}") }),
            ));
        };
        focus("a.exe");
        advance(100).await;
        assert_eq!(brightness(&h, "UID1"), 20.0);
        focus("b.exe");
        advance(100).await;
        assert_eq!(brightness(&h, "UID1"), 80.0);
        focus("explorer.exe");
        advance(100).await;
        assert_eq!(
            brightness(&h, "UID1"),
            50.0,
            "fix: the levels from before profile A"
        );

        // The history leaves out explorer.exe, newest first
        let history = h.app.window_history().to_json().unwrap();
        assert_eq!(history[0]["app"], "b.exe");
        assert_eq!(history[1]["app"], "a.exe");
        assert_eq!(history.as_array().unwrap().len(), 2);
    });
}

#[test]
fn an_empty_piece_in_a_profiles_app_list_matches_nothing() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        started(&h).await;
        h.app.write_settings(
            &Js::from_json(&json!({ "profiles": [
                { "name": "A", "path": "game.exe,", "setBrightness": true, "monitors": { id("UID1"): 20 } }
            ] })),
            true,
            true,
        );
        let focus = |path: &str| {
            h.app.active_window_changed(Js::from_json(
                &json!({ "application": path, "path": format!("C:\\Apps\\{path}") }),
            ));
        };
        // Fix (checklist SH28): the empty piece after the comma matched
        // every window
        focus("notepad.exe");
        advance(100).await;
        assert_eq!(brightness(&h, "UID1"), 50.0);
        focus("game.exe");
        advance(100).await;
        assert_eq!(brightness(&h, "UID1"), 20.0);
    });
}

// --- Light sensor ---

#[test]
fn the_light_sensor_follows_each_displays_own_lux_range() {
    run(|| async {
        let h = harness(
            script_with(vec![keyed("UID1", 50.0)]),
            json!({ "lightSensor": {
                "enabled": true,
                "active": "windows",
                "sensorPollingInterval": 1,
                "sensors": { "fake": { "overriddenLux": 50 }, "yocto": { "hubUrl": "x" }, "windows": {} },
                "monitorSettings": { "UID1": { "enabled": true, "minLux": 5, "maxLux": 1000 } }
            } }),
        );
        started(&h).await;
        let a = &h.platform.automation;
        *a.ambient_sensors.borrow_mut() = Js::from_json(&json!([{ "id": "als", "name": "ALS" }]));
        // All above the default 250 lux ceiling
        *a.lux_readings.borrow_mut() = vec![300.0, 400.0, 400.0];
        h.app.light_sensor_start();
        assert_eq!(brightness(&h, "UID1"), 30.0);
        advance(1100).await;
        assert_eq!(
            brightness(&h, "UID1"),
            40.0,
            "fix: a change within the display's own range applies"
        );
        let writes = brightness_writes(&h, "UID1").len();
        advance(3000).await;
        assert_eq!(
            brightness_writes(&h, "UID1").len(),
            writes,
            "an unchanged level isn't sent again"
        );
        let status = h.platform.window_messages("light-sensor--windows");
        assert_eq!(status.last().unwrap()["currentLux"], 400.0);
        assert_eq!(status.last().unwrap()["sensorCount"], 1);

        // Disabling disconnects the sensor
        let mut off = h.app.settings().get("lightSensor").to_json().unwrap();
        off["enabled"] = json!(false);
        h.app
            .write_settings(&Js::from_json(&json!({ "lightSensor": off })), true, true);
        advance(10).await;
        assert!(h.app.st().automation.light_sensor.active.is_none());
        let polls = h.platform.window_messages("light-sensor--windows").len();
        advance(3000).await;
        assert_eq!(
            h.platform.window_messages("light-sensor--windows").len(),
            polls
        );
    });
}

#[test]
fn the_fake_light_sensor_applies_its_lux_when_settings_change() {
    run(|| async {
        let settings = json!({
            "enabled": true,
            "active": "fake",
            "sensors": { "fake": { "overriddenLux": 127.5 }, "yocto": { "hubUrl": "x" }, "windows": {} },
            "monitorSettings": { "UID1": { "enabled": true } }
        });
        let h = harness(
            script_with(vec![keyed("UID1", 50.0), keyed("UID2", 50.0)]),
            json!({ "lightSensor": settings.clone() }),
        );
        started(&h).await;
        h.app.light_sensor_start();
        advance(10).await;
        assert_eq!(brightness(&h, "UID1"), 50.0, "connecting applies nothing");

        let mut changed = settings;
        changed["sensors"]["fake"]["overriddenLux"] = json!(250);
        h.app.write_settings(
            &Js::from_json(&json!({ "lightSensor": changed })),
            true,
            true,
        );
        advance(10).await;
        assert_eq!(brightness(&h, "UID1"), 100.0);
        assert_eq!(
            brightness(&h, "UID2"),
            50.0,
            "displays not enabled for the sensor are left alone"
        );
    });
}

#[test]
fn light_sensor_settings_missing_parts_are_filled_in_and_saved() {
    run(|| async {
        let h = harness(
            script_with(vec![keyed("UID1", 50.0)]),
            json!({ "lightSensor": { "enabled": false, "active": "fake" } }),
        );
        started(&h).await;
        h.app.light_sensor_start();
        advance(1000).await;
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(h.dir.join("settings.json")).unwrap())
                .unwrap();
        let healed = &saved["lightSensor"];
        assert_eq!(healed["sensors"]["fake"]["overriddenLux"], 50);
        assert_eq!(
            healed["sensors"]["yocto"]["hubUrl"],
            "user:password@localhost"
        );
        assert_eq!(healed["monitorSettings"], json!({}));
        assert_eq!(healed["enabled"], false);
    });
}

#[test]
fn without_a_panel_window_the_overlay_does_not_keep_rescheduling() {
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        started(&h).await;
        let a = &h.platform.automation;
        assert!(!h.app.hotkey_overlay_start(3000.0, true));
        assert!(!h.app.hotkey_overlay_active());

        // A window that goes away while the overlay shows ends it
        a.has_panel_window.set(true);
        assert!(h.app.hotkey_overlay_start(3000.0, true));
        a.has_panel_window.set(false);
        advance(3100).await;
        assert!(!h.app.hotkey_overlay_active());
        let calls = a.mouse_paused.borrow().len();
        advance(5000).await;
        assert_eq!(a.mouse_paused.borrow().len(), calls, "nothing runs again");
    });
}

#[test]
fn with_idle_dimming_off_brightness_is_not_reapplied_while_still_idle() {
    // Fix (plan section 11): between 3 minutes (when the check starts) and
    // the 5-minute setting, it re-applied brightness every few seconds
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        started(&h).await;
        h.app.start_idle_monitor();
        let a = &h.platform.automation;
        a.idle_seconds.set(181.0);
        advance(5500).await;
        assert!(h.app.st().is_user_idle);
        let before = brightness_writes(&h, "UID1").len();
        advance(30000).await;
        assert!(h.app.st().is_user_idle, "still idle");
        assert_eq!(brightness_writes(&h, "UID1").len(), before);

        // Back: brightness is applied again, and idle ends after the restore
        a.idle_seconds.set(0.0);
        advance(6000).await;
        assert!(!h.app.st().is_user_idle);
        assert!(brightness_writes(&h, "UID1").len() > before);
    });
}
#[test]
fn the_background_tick_asks_for_an_ordinary_update_check() {
    // The forced check is only for the settings window's button; the tick's
    // check follows the checkForUpdates setting and runs at most daily
    run(|| async {
        let h = harness(script_with(vec![keyed("UID1", 50.0)]), json!({}));
        started(&h).await;
        let gets = || h.platform.shell.gets.borrow().len();
        let before = gets();
        h.app.handle_background_update(false);
        assert_eq!(gets(), before + 1);
        // At most once a day
        h.app.handle_background_update(false);
        assert_eq!(gets(), before + 1);
        h.app.st().shell.last_check = None;
        h.app.handle_background_update(true);
        assert_eq!(gets(), before + 1, "not when forced");
        h.app.handle_background_update(false);
        assert_eq!(gets(), before + 2);
    });
}
