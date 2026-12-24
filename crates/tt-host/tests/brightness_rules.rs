//! Plan section 10, "Rate limits" and "Input checks": the throttles in
//! `brightness.rs`, the settings and known-displays saves, and level checks.

mod common;

use common::*;
use serde_json::{Value, json};
use tt_jsval::{Js, obj};

/// Start a worker and run the first full refresh, without the rest of
/// start-up (automation, event listeners), so nothing else runs meanwhile.
async fn boot(h: &Harness) {
    let thread = h.app.start_monitor_thread(false);
    h.app.wait_for_monitor_thread_ready(thread).await.unwrap();
    h.app
        .refresh_monitors(true, true, false, false, false, None)
        .await;
    advance(10).await;
}

fn values(h: &Harness, kind: &str, field: &str) -> Vec<Value> {
    h.platform
        .sent(kind)
        .into_iter()
        .map(|s| s.message[field].clone())
        .collect()
}

fn read_json(path: &std::path::Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

#[test]
fn each_monitor_control_has_its_own_throttle_and_timer() {
    run(|| async {
        let h = harness(Script::default(), json!({ "updateInterval": 100 }));
        boot(&h).await;
        h.platform.clear();
        let (uid1, brightness, contrast) = (
            Js::from(id("UID1")),
            Js::from("brightness"),
            Js::from("0x12"),
        );
        let throttle = |level: f64, vcp: &Js| {
            h.app
                .update_brightness_throttle(&uid1, &Js::Num(level), true, false, vcp, false)
        };
        assert!(throttle(10.0, &brightness), "first write goes out at once");
        assert!(
            throttle(20.0, &contrast),
            "another control isn't held by the first"
        );
        advance(10).await;
        assert!(!throttle(30.0, &brightness));
        assert!(
            !throttle(40.0, &contrast),
            "a pending contrast write doesn't replace brightness"
        );
        advance(10).await;
        assert!(
            !throttle(35.0, &brightness),
            "only the newest pending value is kept"
        );
        assert_eq!(values(&h, "brightness", "brightness"), [json!(10)]);
        assert_eq!(values(&h, "vcp", "value"), [json!(20)]);

        advance(100).await;
        assert_eq!(
            values(&h, "brightness", "brightness"),
            [json!(10), json!(35)]
        );
        assert_eq!(values(&h, "vcp", "value"), [json!(20), json!(40)]);
        // Never sooner than updateInterval after the control's own last write
        let at: Vec<u64> = h.platform.sent("brightness").iter().map(|s| s.at).collect();
        assert!(at[1] >= at[0] + 100);
        let at: Vec<u64> = h.platform.sent("vcp").iter().map(|s| s.at).collect();
        assert!(at[1] >= at[0] + 100);
    });
}

#[test]
fn non_finite_levels_are_rejected() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        h.platform.clear();
        let uid1 = Js::from(id("UID1"));
        for level in [
            Js::Num(f64::NAN),
            Js::Num(f64::INFINITY),
            Js::Num(f64::NEG_INFINITY),
            Js::from("abc"),
            Js::Undefined,
            Js::Null,
        ] {
            for vcp in ["brightness", "0x12"] {
                let applied =
                    h.app
                        .update_brightness(&uid1, &level, true, &Js::from(vcp), true, false);
                assert!(!applied, "{level:?} for {vcp}");
            }
        }
        advance(1000).await;
        assert!(h.platform.sent("brightness").is_empty());
        assert!(h.platform.sent("vcp").is_empty());
        assert_eq!(
            h.app.monitors().get("UID1").get("brightness").to_number(),
            50.0
        );

        // Numeric text is a level, as parseFloat reads it
        h.app.update_brightness(
            &uid1,
            &Js::from("55"),
            true,
            &Js::from("brightness"),
            true,
            false,
        );
        let sent = values(&h, "brightness", "brightness");
        assert_eq!(sent.len(), 1);
        assert!((sent[0].as_f64().unwrap() - 55.0).abs() < 1e-9, "{sent:?}");
    });
}

#[test]
fn settings_saves_wait_333_ms_and_a_pending_save_is_written_at_quit() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        let path = h.dir.join("settings.json");
        let saved = |key: &str| read_json(&path).map(|v| v[key].clone());
        h.app
            .write_settings(&obj([("testValue", 1.into())]), false, false);
        advance(200).await;
        h.app
            .write_settings(&obj([("testValue", 2.into())]), false, false);
        advance(120).await;
        assert!(
            saved("testValue").is_none_or(|v| v.is_null()),
            "nothing saved before 333 ms"
        );
        advance(20).await;
        assert_eq!(
            saved("testValue"),
            Some(json!(2)),
            "saved 333 ms after the first change, with the latest"
        );

        // A change still waiting for its save is written at quit
        h.app
            .write_settings(&obj([("testValue", 3.into())]), false, false);
        h.app.before_quit();
        h.app.on_quit();
        assert_eq!(saved("testValue"), Some(json!(3)));
        assert!(h.app.st().write_settings_timeout.is_none());
    });
}

#[test]
fn known_displays_are_saved_three_seconds_after_the_last_change() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        let path = h.dir.join("known-displays.json");
        h.app.update_known_displays(false, false);
        advance(2000).await;
        h.app.update_known_displays(false, false);
        advance(2900).await;
        assert!(read_json(&path).is_none(), "each change restarts the wait");
        advance(200).await;
        let known = read_json(&path).expect("saved");
        assert_eq!(known["UID1"]["brightness"], 50);

        // Not while the user is idle
        std::fs::remove_file(&path).unwrap();
        h.app.st().is_user_idle = true;
        assert!(!h.app.update_known_displays(false, false));
        advance(4000).await;
        assert!(read_json(&path).is_none());
    });
}

#[test]
fn a_fast_transition_steps_three_times_as_far() {
    // Fix (plan section 11): the settings window saves "faster" for Fast
    run(|| async {
        for (speed, expected) in [("normal", 51.0), ("faster", 53.0), ("fastest", 56.0)] {
            let h = harness(
                Script::default(),
                json!({ "updateInterval": 100, "adjustmentTimeSpeed": speed }),
            );
            boot(&h).await;
            h.app.transition_brightness(80.0, Js::obj(), 1.0);
            advance(150).await; // one step
            let level = h.app.monitors().get("UID1").get("brightness").to_number();
            assert_eq!(level, expected, "{speed}");
            if let Some(t) = h.app.st().current_transition.take() {
                t.clear();
            }
        }
    });
}

#[test]
fn a_transition_keeps_going_on_a_display_with_a_linked_feature() {
    // Fix (plan section 11): writing the linked feature cancelled the
    // transition after its first step
    run(|| async {
        let h = harness(
            Script::default(),
            json!({
                "updateInterval": 100,
                "monitorFeatures": { "GBT2729": { "0x12": true } },
                "monitorFeaturesSettings": { "GBT2729": { "0x12": { "linked": true } } },
            }),
        );
        boot(&h).await;
        h.app.transition_brightness(80.0, Js::obj(), 1.0);
        advance(1000).await;
        let level = h.app.monitors().get("UID1").get("brightness").to_number();
        assert!(level > 55.0, "still moving: {level}");
        let contrast = h
            .platform
            .sent("vcp")
            .into_iter()
            .filter(|s| s.message["code"] == 0x12)
            .count();
        assert!(contrast > 1, "the linked feature follows each step");
        if let Some(t) = h.app.st().current_transition.take() {
            t.clear();
        }
    });
}
