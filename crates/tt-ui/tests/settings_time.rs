//! The Time Adjustments page's behaviour without a window (checklist ST1 to
//! ST18), with settings from `fixtures/settings-load.json` and displays from
//! the worker recordings in `fixtures/worker`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tt_ui::model::Message;
use tt_ui::settings::model::SEND_DEBOUNCE;
use tt_ui::settings::pages::time::{adjustment_level, sun_time_label};
use tt_ui::settings::{AppInfo, SettingsModel};

/// The settings a `settings-load.json` case loads to.
fn loaded(case: &str) -> Value {
    let path = format!(
        "{}/../../fixtures/settings-load.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let found = file["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == case)
        .expect("the case");
    serde_json::from_str(found["output"].as_str().unwrap()).unwrap()
}

/// Three DDC/CI monitors and a TV without a brightness control.
fn displays() -> Value {
    let path = format!(
        "{}/../../fixtures/worker/real-startup-accurate.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    file["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e.get("out"))
        .filter(|out| out["type"] == "monitorsEnriched")
        .map(|out| out["monitors"].clone())
        .next_back()
        .unwrap()
}

const AORUS: &str = "\\\\?\\DISPLAY#GBT2729#5&7a9822e&1&UID4353";
const LG: &str = "\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355";
const DELL: &str = "\\\\?\\DISPLAY#DELA0B8#5&7a9822e&1&UID4641";
const TV: &str = "\\\\?\\DISPLAY#GSM81CD#5&7a9822e&1&UID4352";

fn model(settings: Value) -> SettingsModel {
    let mut m = SettingsModel::new(AppInfo::default(), settings, Value::Null);
    m.host_event("monitors-updated", &displays(), Instant::now());
    m
}

/// The `adjustmentTimes` a batch of messages saves.
fn saved_times(messages: &[Message]) -> &Value {
    assert_eq!(messages.len(), 1, "one message");
    assert_eq!(messages[0].channel, "send-settings");
    &messages[0].data["newSettings"]["adjustmentTimes"]
}

#[test]
fn the_fixture_displays_are_as_expected() {
    let m = model(json!({}));
    let ids: Vec<&str> = m
        .adjustable_monitors()
        .into_iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [AORUS, LG, DELL]);
    assert!(!ids.contains(&TV));
}

#[test]
fn adding_and_removing_wait_for_quiet() {
    // ST9, ST10
    let mut m = model(loaded("v1.17 era"));
    assert!(m.adjustment_times().is_empty());
    let t0 = Instant::now();
    assert!(m.add_adjustment_time(t0).is_empty());
    assert!(
        m.add_adjustment_time(t0 + Duration::from_secs(1))
            .is_empty()
    );
    assert_eq!(m.adjustment_times().len(), 2);
    assert_eq!(
        m.adjustment_times()[0],
        json!({ "brightness": 50, "time": "12:30", "monitors": {}, "useSunCalc": false, "sunCalc": "sunrise", "offset": 0 })
    );
    assert!(m.remove_adjustment_time(5, t0).is_empty());
    assert!(
        m.remove_adjustment_time(0, t0 + Duration::from_secs(2))
            .is_empty()
    );
    // 2 s after the last edit
    assert!(m.flush(t0 + Duration::from_millis(3999)).is_empty());
    let sent = m.flush(t0 + Duration::from_secs(2) + SEND_DEBOUNCE);
    assert_eq!(saved_times(&sent).as_array().unwrap().len(), 1);
    assert_eq!(sent[0].data["sendUpdate"], json!(true));
}

#[test]
fn only_real_times_are_taken() {
    // ST3
    let mut m = model(loaded("v1.14 era"));
    let t0 = Instant::now();
    m.set_adjustment_time(0, "x7:00", t0);
    assert_eq!(m.adjustment_times()[0]["time"], "07:05");
    m.set_adjustment_time(0, "23:59", t0);
    assert_eq!(m.adjustment_times()[0]["time"], "23:59");
    m.set_adjustment_time(0, "7:30", t0);
    assert_eq!(m.adjustment_times()[0]["time"], "7:30");
    // Fix (checklist ST3): an empty time was saved
    let before = m.adjustment_times()[1]["time"].clone();
    for bad in ["", "24:00", "12:60", "12:5", "12", "ab:cd"] {
        m.set_adjustment_time(1, bad, t0);
        assert_eq!(m.adjustment_times()[1]["time"], before, "{bad}");
    }
}

#[test]
fn sun_options_save_at_once_and_replace_a_waiting_list() {
    // ST5, ST6, ST10
    let mut m = model(json!({
        "adjustmentTimeLatitude": "40.7",
        "adjustmentTimeLongitude": "-74",
        "adjustmentTimes": [{ "time": "08:00", "brightness": 70, "monitors": {} }],
    }));
    assert!(m.can_use_sun_position());
    let t0 = Instant::now();
    // A slider waits in the debounce...
    assert!(m.set_adjustment_brightness(0, 20.0, t0).is_empty());
    // ...then the sun checkbox saves the whole list at once, slider included
    let sent = m.set_adjustment_use_sun(0, true, t0 + Duration::from_millis(100));
    let times = saved_times(&sent);
    assert_eq!(times[0]["useSunCalc"], json!(true));
    assert_eq!(times[0]["brightness"], json!(20));
    // The older list waiting in the debounce isn't sent after it
    assert!(m.flush(t0 + Duration::from_secs(5)).is_empty());
    assert!(
        m.close_messages(t0 + Duration::from_secs(5))
            .iter()
            .all(|msg| msg.channel != "send-settings")
    );

    // The event and the offset (as the box's text) also go at once, through
    // the 500 ms throttle
    let t1 = t0 + Duration::from_secs(10);
    let sent = m.set_adjustment_sun_event(0, "sunset", t1);
    assert_eq!(saved_times(&sent)[0]["sunCalc"], "sunset");
    assert!(
        m.set_adjustment_offset(0, "-30", t1 + Duration::from_millis(100))
            .is_empty()
    );
    let sent = m.flush(t1 + Duration::from_millis(500));
    assert_eq!(saved_times(&sent)[0]["offset"], "-30");
    let sent = m.set_adjustment_offset(0, "-", t1 + Duration::from_secs(2));
    assert_eq!(saved_times(&sent)[0]["offset"], "");
}

#[test]
fn sun_position_needs_both_coordinates() {
    // ST5
    let cases = [
        (json!(0), json!(0), false),
        (json!("40.7"), json!(0), false),
        (json!("40.7"), json!("-74"), true),
        (json!(""), json!("-74"), false),
        (json!("-"), json!("-74"), false),
        (json!(51.5), json!(-0.12), true),
    ];
    for (lat, long, shown) in cases {
        let m = model(json!({ "adjustmentTimeLatitude": lat, "adjustmentTimeLongitude": long }));
        assert_eq!(m.can_use_sun_position(), shown, "{lat} {long}");
    }
    // Missing in the v1.14 settings' load: 0
    assert!(!model(loaded("v1.14 era")).can_use_sun_position());
}

#[test]
fn sun_choices_list_the_eight_events_with_times() {
    // ST6: New York on 2024-06-21 in UTC-4
    let m =
        model(json!({ "adjustmentTimeLatitude": "40.7128", "adjustmentTimeLongitude": "-74.006" }));
    let noon_utc = 1_718_971_200_000.0; // 2024-06-21 12:00 UTC
    let edt = |_: f64| -240;
    let choices = m.sun_event_choices(None, noon_utc, &edt);
    let names: Vec<&str> = choices.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "dawn",
            "sunrise",
            "solarNoon",
            "goldenHour",
            "sunsetStart",
            "sunset",
            "dusk",
            "night"
        ]
    );
    // Sunrise 05:25 and sunset 20:31 that day
    assert_eq!(choices[1].1, "Sunrise (05:26)");
    assert_eq!(choices[5].1, "Sunset (20:31)");
    assert!(choices[2].1.starts_with("Solar Noon (12:5"));
    // Moved by the offset
    let later = m.sun_event_choices(Some(&json!("30")), noon_utc, &edt);
    assert_eq!(later[1].1, "Sunrise (05:56)");
}

#[test]
fn polar_night_has_no_times() {
    // ST6: Tromsø in December has no sunrise
    let m = model(json!({ "adjustmentTimeLatitude": 69.65, "adjustmentTimeLongitude": 18.96 }));
    let choices = m.sun_event_choices(None, 1_734_782_400_000.0, &|_| 60);
    assert_eq!(choices[1].1, "Sunrise (Invalid Date)");
    assert_eq!(sun_time_label(None, 0, &|_| 0), "Invalid Date".to_owned());
}

#[test]
fn per_display_levels_fall_back_to_the_shared_level() {
    // ST7, ST8
    let entry =
        json!({ "brightness": 60, "monitors": { "GSM7707": 40, "A": -1, "B": null, "C": "30" } });
    assert_eq!(adjustment_level(&entry, None), 60.0);
    assert_eq!(adjustment_level(&entry, Some("GSM7707")), 40.0);
    assert_eq!(adjustment_level(&entry, Some("A")), 60.0);
    // `null >= 0` is true, and null is 0
    assert_eq!(adjustment_level(&entry, Some("B")), 0.0);
    assert_eq!(adjustment_level(&entry, Some("C")), 30.0);
    assert_eq!(adjustment_level(&entry, Some("missing")), 60.0);
    // Older entries: monitors as a number, or none, and no brightness
    assert_eq!(
        adjustment_level(&json!({ "brightness": 20, "monitors": 50 }), Some("X")),
        20.0
    );
    assert_eq!(adjustment_level(&json!({ "hour": "8" }), Some("X")), 50.0);
    assert_eq!(adjustment_level(&json!({ "brightness": 150 }), None), 100.0);
}

#[test]
fn drawing_in_per_display_mode_saves_nothing() {
    // Fix (checklist ST8): reading every level of an old entry with no
    // `monitors` object neither throws nor queues a save
    let mut settings = loaded("v1.14 era, adjustment time without am/pm");
    settings["adjustmentTimeIndividualDisplays"] = json!(true);
    let mut m = model(settings);
    let times = m.adjustment_times();
    for entry in &times {
        for d in m.adjustable_monitors() {
            adjustment_level(entry, d["id"].as_str());
        }
    }
    assert_eq!(m.next_flush(Instant::now()), None);
    assert!(
        m.close_messages(Instant::now())
            .iter()
            .all(|msg| msg.channel != "send-settings")
    );
}

#[test]
fn a_display_edit_makes_the_monitors_object_and_keeps_what_was_shown() {
    // ST7, Fix (checklist ST8)
    let mut settings = loaded("v1.14 era");
    settings["adjustmentTimeIndividualDisplays"] = json!(true);
    let mut m = model(settings);
    let lg = LG.to_owned();
    let aorus = AORUS.to_owned();
    let dell = DELL.to_owned();
    let tv = TV.to_owned();
    let t0 = Instant::now();
    // Entry 3 has `monitors: 50`
    assert!(
        m.set_adjustment_display_brightness(3, &lg, 75.0, t0)
            .is_empty()
    );
    let entry = &m.adjustment_times()[3];
    assert_eq!(entry["monitors"][&lg], json!(75));
    // The others showed the shared level, 20, and keep it
    assert_eq!(entry["monitors"][&aorus], json!(20));
    assert_eq!(entry["monitors"][&dell], json!(20));
    assert!(entry["monitors"].get(&tv).is_none());
    assert_eq!(entry["brightness"], json!(20));

    // An entry with no `monitors` and no brightness gets just the one level
    let mut m = model(loaded("v1.14 era, adjustment time without am/pm"));
    m.set_adjustment_display_brightness(1, &lg, 10.0, t0);
    assert_eq!(
        m.adjustment_times()[1]["monitors"],
        json!({ lg.clone(): 10 })
    );

    // Saved through the debounce
    let sent = m.flush(t0 + SEND_DEBOUNCE);
    assert_eq!(saved_times(&sent)[1]["monitors"][&lg], json!(10));
}

#[test]
fn the_shared_slider_waits_for_quiet() {
    // ST7, ST10
    let mut m = model(loaded("v1.14 era"));
    let t0 = Instant::now();
    for (i, level) in [55.0, 56.0, 57.0].into_iter().enumerate() {
        let at = t0 + Duration::from_millis(300 * i as u64);
        assert!(m.set_adjustment_brightness(1, level, at).is_empty());
    }
    assert_eq!(m.adjustment_times()[1]["brightness"], json!(57));
    let sent = m.flush(t0 + Duration::from_millis(600) + SEND_DEBOUNCE);
    assert_eq!(saved_times(&sent)[1]["brightness"], json!(57));
}

#[test]
fn edits_out_of_range_or_on_odd_entries_do_nothing() {
    let mut m = model(json!({ "adjustmentTimes": [null, 5] }));
    let t0 = Instant::now();
    assert!(m.set_adjustment_use_sun(0, true, t0).is_empty());
    assert!(m.set_adjustment_brightness(1, 5.0, t0).is_empty());
    assert!(m.set_adjustment_time(9, "07:00", t0).is_empty());
    assert_eq!(m.next_flush(t0), None);
    assert_eq!(m.adjustment_times(), vec![Value::Null, json!(5)]);
}

#[test]
fn coordinates_and_idle_boxes_save_text() {
    // ST12, ST17: the pages' setSetting with the box's text
    let mut m = model(loaded("v1.17 era"));
    let t0 = Instant::now();
    let sent = m.set_setting("adjustmentTimeLatitude", json!("40.7"), t0);
    assert_eq!(
        sent[0].data["newSettings"]["adjustmentTimeLatitude"],
        "40.7"
    );
    // ST13
    let sent = m.send("get-coordinates", Value::Null);
    assert_eq!(sent[0].channel, "get-coordinates");
    assert_eq!(sent[0].data, Value::Null);
}
