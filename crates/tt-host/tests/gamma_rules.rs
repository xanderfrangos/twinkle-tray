//! Plan section 10, "Gamma", and gamma write coalescing: the gamma ramp
//! rules in `brightness.rs` and `refresh.rs`.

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

/// A monitor as the worker reports it, with its gamma ramp level, HDR state
/// and display path.
fn gamma_monitor(uid: &str, brightness: f64, gamma: f64, hdr: &str) -> Value {
    let mut m = monitor(uid, brightness);
    m["brightnessRaw"] = json!(brightness);
    m["gammaBrightness"] = json!(gamma);
    m["hdr"] = json!(hdr);
    m["path"] = json!(path(uid));
    m
}

fn path(uid: &str) -> String {
    format!("\\\\.\\DISPLAY-{uid}")
}

fn key(uid: &str) -> String {
    uid.to_owned()
}

fn script(list: &[Value]) -> Script {
    let mut map = serde_json::Map::new();
    for m in list {
        map.insert(m["hwid"][2].as_str().unwrap().to_owned(), m.clone());
    }
    Script {
        monitors: Value::Object(map),
        ..Script::default()
    }
}

fn set_monitors(h: &Harness, list: &[Value]) {
    h.platform.script.borrow_mut().monitors = script(list).monitors;
}

/// The gamma writes sent, as (monitor id, level).
fn gamma_writes(h: &Harness) -> Vec<(String, f64)> {
    h.platform
        .sent("gamma")
        .into_iter()
        .map(|s| {
            (
                s.message["id"].as_str().unwrap_or_default().to_owned(),
                s.message["brightness"].as_f64().unwrap(),
            )
        })
        .collect()
}

fn set_level(h: &Harness, uid: &str, level: f64) {
    h.app.update_brightness(
        &Js::from(id(uid)),
        &Js::Num(level),
        true,
        &Js::from("brightness"),
        true,
        false,
    );
}

async fn full_refresh(h: &Harness) {
    h.app
        .refresh_monitors(true, true, false, false, false, None)
        .await;
    advance(10).await;
}

fn gamma(h: &Harness, uid: &str) -> f64 {
    h.app.monitors().get(uid).get("gammaBrightness").to_number()
}

fn level(h: &Harness, uid: &str) -> f64 {
    h.app.monitors().get(uid).get("brightness").to_number()
}

#[test]
fn gamma_writes_are_coalesced() {
    run(|| async {
        let h = harness(Script::default(), json!({ "updateInterval": 100 }));
        boot(&h).await;
        h.platform.clear();
        let (a, b) = (id("UID1"), id("UID2"));
        assert!(h.app.set_gamma_brightness_throttle(&a, 50.0));
        assert!(!h.app.set_gamma_brightness_throttle(&a, 40.0));
        assert!(!h.app.set_gamma_brightness_throttle(&a, 30.0));
        assert!(!h.app.set_gamma_brightness_throttle(&b, 70.0));
        assert_eq!(gamma_writes(&h), [(a.clone(), 50.0)]);
        advance(150).await;
        assert_eq!(gamma_writes(&h), [(a.clone(), 50.0), (a, 30.0), (b, 70.0)]);
    });
}

#[test]
fn no_ramps_while_hdr_is_active() {
    run(|| async {
        let h = harness(
            script(&[
                gamma_monitor("UID1", 50.0, 100.0, "active"),
                gamma_monitor("UID2", 50.0, 100.0, "active"),
            ]),
            json!({
                "updateInterval": 100,
                "gammaAsMainSliderDisplays": { key("UID1"): true },
                "extendMinimumDisplays": { key("UID2"): true },
            }),
        );
        boot(&h).await;
        h.platform.clear();
        set_level(&h, "UID1", 10.0);
        set_level(&h, "UID2", 10.0);
        advance(200).await;
        assert!(gamma_writes(&h).is_empty(), "{:?}", gamma_writes(&h));
        // The hardware control stays in charge
        let hardware: Vec<_> = h
            .platform
            .sent("brightness")
            .into_iter()
            .map(|s| s.message["brightness"].clone())
            .collect();
        assert_eq!(hardware, [json!(10), json!(10)]);
        h.app.before_quit();
        h.app.on_quit();
        assert!(h.platform.rec.gamma_restores.borrow().is_empty());
    });
}

#[test]
fn the_ramp_never_goes_below_20() {
    run(|| async {
        let h = harness(
            script(&[
                gamma_monitor("UID1", 50.0, 100.0, "unsupported"),
                gamma_monitor("UID2", 50.0, 100.0, "unsupported"),
            ]),
            json!({
                "updateInterval": 100,
                "gammaAsMainSliderDisplays": { key("UID1"): true },
                "extendMinimumDisplays": { key("UID2"): true },
            }),
        );
        boot(&h).await;
        h.platform.clear();
        set_level(&h, "UID1", 0.0);
        set_level(&h, "UID2", 0.0);
        advance(200).await;
        assert_eq!(gamma_writes(&h), [(id("UID1"), 20.0), (id("UID2"), 20.0)]);
        assert_eq!(gamma(&h, "UID1"), 20.0);
        assert_eq!(gamma(&h, "UID2"), 20.0);
    });
}

#[test]
fn a_ramp_windows_reset_is_restored_but_only_an_exact_return_to_100_counts() {
    run(|| async {
        let h = harness(
            script(&[gamma_monitor("UID1", 50.0, 40.0, "unsupported")]),
            json!({ "updateInterval": 100, "gammaAsMainSliderDisplays": { key("UID1"): true } }),
        );
        boot(&h).await;
        assert_eq!(gamma(&h, "UID1"), 40.0);
        h.platform.clear();

        // A display event reset the ramp
        set_monitors(&h, &[gamma_monitor("UID1", 50.0, 100.0, "unsupported")]);
        full_refresh(&h).await;
        assert_eq!(gamma_writes(&h), [(id("UID1"), 40.0)]);
        assert_eq!(gamma(&h, "UID1"), 40.0);

        // Another app took the ramp over: leave it alone
        advance(200).await;
        h.platform.clear();
        set_monitors(&h, &[gamma_monitor("UID1", 50.0, 70.0, "unsupported")]);
        full_refresh(&h).await;
        advance(200).await;
        assert!(gamma_writes(&h).is_empty());
        assert_eq!(gamma(&h, "UID1"), 70.0);
    });
}

#[test]
fn known_brightness_re_applies_the_ramps() {
    run(|| async {
        let h = harness(
            script(&[gamma_monitor("UID1", 50.0, 40.0, "unsupported")]),
            json!({ "gammaAsMainSliderDisplays": { key("UID1"): true } }),
        );
        boot(&h).await;
        h.platform.clear();
        h.app.set_known_brightness(false, false, 1.0);
        // Written even though the tracked level hasn't changed
        assert_eq!(gamma_writes(&h), [(id("UID1"), 40.0)]);
    });
}

#[test]
fn quit_stops_the_worker_then_restores_only_the_ramps_the_app_set() {
    run(|| async {
        let h = harness(
            script(&[
                gamma_monitor("UID1", 50.0, 40.0, "unsupported"),
                // Dimmed by something else (f.lux, calibration): not ours
                gamma_monitor("UID2", 50.0, 60.0, "unsupported"),
            ]),
            json!({ "gammaAsMainSliderDisplays": { key("UID1"): true } }),
        );
        boot(&h).await;
        h.app.before_quit();
        h.app.on_quit();
        assert_eq!(
            *h.platform.rec.log.borrow(),
            ["kill:0".to_owned(), format!("gamma:{}", path("UID1"))]
        );
        advance(3000).await;
        assert_eq!(
            h.platform.rec.spawns.borrow().len(),
            1,
            "no crash recovery while quitting"
        );
        assert!(h.platform.rec.dialogs.borrow().is_empty());
    });
}

#[test]
fn losing_the_opt_in_undoes_only_the_apps_own_ramp() {
    run(|| async {
        let h = harness(
            script(&[
                gamma_monitor("UID1", 50.0, 40.0, "unsupported"),
                gamma_monitor("UID2", 50.0, 60.0, "unsupported"),
            ]),
            json!({ "updateInterval": 100, "gammaAsMainSliderDisplays": { key("UID1"): true } }),
        );
        boot(&h).await;
        // Settings were processed once already, as at start-up
        h.app.process_settings(&Js::obj(), false);
        h.platform.clear();
        h.app.write_settings(
            &obj([("gammaAsMainSliderDisplays", Js::obj())]),
            true,
            false,
        );
        advance(200).await;
        let writes = gamma_writes(&h);
        assert_eq!(writes, [(id("UID1"), 100.0)]);
    });
}

#[test]
fn the_extended_minimum_floor_allows_4_percent_while_pinned_or_dimmed() {
    run(|| async {
        let settings =
            json!({ "updateInterval": 100, "extendMinimumDisplays": { key("UID1"): true } });
        let h = harness(
            script(&[gamma_monitor("UID1", 50.0, 100.0, "unsupported")]),
            settings.clone(),
        );
        boot(&h).await;
        h.platform.clear();

        // Below the breakpoint (20): hardware pinned at 0, the ramp dims
        set_level(&h, "UID1", 10.0);
        assert_eq!(gamma_writes(&h), [(id("UID1"), 60.0)]);
        let hardware: Vec<_> = h
            .platform
            .sent("brightness")
            .into_iter()
            .map(|s| s.message["brightness"].clone())
            .collect();
        assert_eq!(hardware, [json!(0)]);
        assert!(h.app.st().extended_minimum_pinned.has(&id("UID1")));
        advance(200).await;

        // The panel reads back 3 at its floor: still the floor
        h.platform.clear();
        set_monitors(&h, &[gamma_monitor("UID1", 3.0, 60.0, "unsupported")]);
        full_refresh(&h).await;
        advance(200).await;
        assert!(gamma_writes(&h).is_empty(), "the ramp is kept");
        assert_eq!(level(&h, "UID1"), 10.0);

        // 6 is above the tolerance: hardware left the floor, so the ramp goes
        set_monitors(&h, &[gamma_monitor("UID1", 6.0, 60.0, "unsupported")]);
        full_refresh(&h).await;
        advance(200).await;
        assert_eq!(gamma_writes(&h), [(id("UID1"), 100.0)]);
        assert!(!h.app.st().extended_minimum_pinned.has(&id("UID1")));
        assert_eq!(level(&h, "UID1"), 25.0); // 20 + 6 * 80 / 100, rounded

        // Without our pin or a dimmed ramp, 3 is just a hardware level
        let h = harness(
            script(&[gamma_monitor("UID1", 3.0, 100.0, "unsupported")]),
            settings,
        );
        boot(&h).await;
        assert_eq!(level(&h, "UID1"), 22.0); // 20 + 3 * 80 / 100, rounded
    });
}
