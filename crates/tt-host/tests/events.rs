//! Plan section 10 rules for hardware, power and session events, on the fake
//! worker with paused time.

mod common;

use common::*;
use serde_json::{Value, json};
use tt_host::events::SystemEvent;
use tt_jsval::Js;

/// Saved brightness for the displays (`known-displays.json`).
fn save_known(h: &Harness, monitors: &Value) {
    std::fs::write(h.dir.join("known-displays.json"), monitors.to_string()).unwrap();
}

fn refreshes_by(h: &Harness, worker: usize) -> usize {
    h.platform
        .sent("refreshMonitors")
        .iter()
        .filter(|s| s.worker == worker)
        .count()
}

fn brightness_writes(h: &Harness) -> Vec<(String, f64)> {
    h.platform
        .sent("brightness")
        .iter()
        .map(|s| {
            (
                s.message["id"].as_str().unwrap_or_default().to_owned(),
                s.message["brightness"].as_f64().unwrap_or(f64::NAN),
            )
        })
        .collect()
}

fn blocks(h: &Harness) -> usize {
    h.app.st().displays_may_be_idle_blocks.len()
}

fn presence(h: &Harness, data: f64) {
    h.app.handle_system_event(SystemEvent::PowerSettingChange {
        name: "GUID_SESSION_USER_PRESENCE".into(),
        guid: String::new(),
        data,
    });
}

/// A display on the bad-display list's model.
fn other_monitor(uid: &str, brightness: f64) -> Value {
    let mut m = monitor(uid, brightness);
    m["id"] = json!(format!("\\\\?\\DISPLAY#DEL4321#{uid}"));
    m["key"] = json!(format!("DEL4321-{uid}"));
    m["hwid"] = json!(["\\\\?\\DISPLAY", "DEL4321", uid]);
    m
}

fn internal_panel(brightness: f64) -> Value {
    json!({ "WMI": {
        "id": "\\\\?\\DISPLAY#SHP1515#WMI",
        "key": "SHP1515-WMI",
        "num": 0,
        "name": "Built-in",
        "type": "wmi",
        "min": 0,
        "max": 100,
        "brightness": brightness,
        "brightnessMax": 100,
        "brightnessRaw": brightness,
        "hwid": ["\\\\?\\DISPLAY", "SHP1515", "WMI"],
        "hdr": "unsupported",
        "features": {},
        "order": 0
    }})
}

#[test]
fn event_listeners_are_attached_5_s_after_startup() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        // Too early: nothing listens yet
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        assert_eq!(blocks(&h), 0);
        advance(10000).await;
        assert_eq!(refreshes_by(&h, 0), 1, "only the start-up refresh");
        assert_eq!(h.platform.events.listeners_added.get(), 1);

        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        assert_eq!(blocks(&h), 1);
        advance(6900).await;
        assert_eq!(refreshes_by(&h, 0), 1);
        advance(200).await;
        assert_eq!(refreshes_by(&h, 0), 2);
    });
}

#[test]
fn each_event_setting_gates_its_notifications() {
    run(|| async {
        let h = harness(
            Script::default(),
            json!({ "useWin32Event": false, "useElectronEvents": false, "useWmDisplayChangeEvent": true }),
        );
        started(&h).await;
        advance(5000).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        h.app.handle_system_event(SystemEvent::DisplayAdded);
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        assert_eq!(blocks(&h), 0);
        assert!(
            !h.app.st().events.skip_first_mon_change,
            "no display change reached the handler"
        );

        h.app.settings().put("disablePowerNotifications", true);
        h.app.handle_system_event(SystemEvent::WmDisplayChange);
        presence(&h, 2.0);
        assert_eq!(blocks(&h), 0);
        assert!(!h.app.st().is_windows_user_idle);

        h.app.settings().put("disablePowerNotifications", false);
        h.app.handle_system_event(SystemEvent::WmDisplayChange);
        assert_eq!(blocks(&h), 1);
        h.app.settings().put("useGuidPresenceEvent", false);
        presence(&h, 2.0);
        assert!(!h.app.st().is_windows_user_idle);
    });
}

#[test]
fn the_first_display_change_after_startup_is_ignored() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        advance(5000).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        assert_eq!(blocks(&h), 0);
        advance(6000).await;
        assert_eq!(refreshes_by(&h, 0), 1);

        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        assert_eq!(blocks(&h), 1);
        // hardwareRestoreSeconds is 0 in the defaults, so 5 s
        advance(4900).await;
        assert_eq!(refreshes_by(&h, 0), 1);
        advance(200).await;
        assert_eq!(refreshes_by(&h, 0), 2);
    });
}

#[test]
fn metrics_changes_debounce_7_s_and_hold_their_block_as_long() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        advance(5000).await;
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        assert_eq!(blocks(&h), 1);
        // Fix (plan section 11): released at 7 s, as the debounce, plus the
        // 800 ms every release waits. It was 3 s.
        advance(7700).await;
        assert_eq!(blocks(&h), 1);
        advance(200).await;
        assert_eq!(blocks(&h), 0);
        assert_eq!(refreshes_by(&h, 0), 2);

        // A repeat before the 7 s are up starts them again
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        advance(3000).await;
        assert_eq!(refreshes_by(&h, 0), 2);
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        advance(6800).await;
        assert_eq!(refreshes_by(&h, 0), 2);
        advance(300).await;
        assert_eq!(refreshes_by(&h, 0), 3);
    });
}

#[test]
fn metrics_changes_after_the_displays_slept_still_reapply() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        advance(5000).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged); // ignored, the first
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        advance(2000).await;
        // Fix (plan section 11): sleeping cleared the display-change timer
        // but kept it set, so the metrics change that waking starts found it
        // "pending" and skipped its re-apply
        presence(&h, 2.0);
        assert!(h.app.st().events.handle_change_timeout2.is_none());
        presence(&h, 0.0);
        advance(7100).await;
        assert_eq!(refreshes_by(&h, 0), 2);
    });
}

#[test]
fn during_the_startup_grace_period_current_values_are_reapplied() {
    run(|| async {
        let h = harness(Script::default(), json!({ "brightnessAtStartup": false }));
        save_known(&h, &monitors(&[("UID1", 80.0)]));
        started(&h).await;
        advance(5000).await;
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        advance(8000).await;
        assert!(h.app.st().is_startup_grace_period);
        let writes = brightness_writes(&h);
        assert!(!writes.is_empty());
        assert!(
            writes.iter().all(|(_, b)| *b == 50.0),
            "current value, not the saved 80: {writes:?}"
        );
    });
}

#[test]
fn after_the_startup_grace_period_saved_values_are_reapplied() {
    run(|| async {
        let h = harness(Script::default(), json!({ "brightnessAtStartup": false }));
        save_known(&h, &monitors(&[("UID1", 80.0)]));
        started(&h).await;
        advance(31000).await;
        assert!(!h.app.st().is_startup_grace_period);
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        advance(8000).await;
        assert_eq!(brightness_writes(&h).last(), Some(&(id("UID1"), 80.0)));
    });
}

#[test]
fn no_automatic_reapply_within_5_s_of_user_input() {
    run(|| async {
        let h = harness(Script::default(), json!({ "brightnessAtStartup": false }));
        save_known(&h, &monitors(&[("UID1", 80.0)]));
        started(&h).await;
        advance(31000).await;
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        advance(6000).await;
        let data = Js::from_json(&json!({ "index": id("UID1"), "level": 33 }));
        assert!(h.app.handle_ui_message("update-brightness", &data));
        advance(2000).await;
        assert_eq!(refreshes_by(&h, 0), 2, "the event still refreshed");
        assert_eq!(
            brightness_writes(&h),
            [(id("UID1"), 33.0)],
            "but didn't re-apply"
        );
    });
}

#[test]
fn event_driven_reapply_skips_the_bad_display_list_and_releases_800_ms_late() {
    run(|| async {
        let mut list = serde_json::Map::new();
        list.insert("UID1".into(), monitor("UID1", 50.0));
        list.insert("UID2".into(), other_monitor("UID2", 50.0));
        let script = Script {
            monitors: Value::Object(list.clone()),
            ..Script::default()
        };
        let h = harness(
            script,
            json!({ "brightnessAtStartup": false, "userSkipReapply": ["DEL4321"] }),
        );
        list.get_mut("UID1").unwrap()["brightness"] = json!(80);
        list.get_mut("UID2").unwrap()["brightness"] = json!(80);
        save_known(&h, &Value::Object(list));
        started(&h).await;
        advance(31000).await;

        h.app.handle_system_event(SystemEvent::DisplayConfigChanged); // ignored, the first
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        assert_eq!(blocks(&h), 1);
        advance(5700).await;
        assert_eq!(blocks(&h), 1, "held 800 ms past hardwareRestoreSeconds");
        let writes = brightness_writes(&h);
        assert!(writes.contains(&(id("UID1"), 80.0)), "{writes:?}");
        assert!(
            writes.iter().all(|(w, _)| !w.contains("DEL4321")),
            "{writes:?}"
        );
        advance(200).await;
        assert_eq!(blocks(&h), 0);

        // Outside an event, the list doesn't apply
        h.app.set_known_brightness(false, false, 1.0);
        assert!(
            brightness_writes(&h)
                .iter()
                .any(|(w, _)| w.contains("DEL4321"))
        );
    });
}

#[test]
fn displays_going_to_sleep_cancel_pending_hardware_work() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        advance(5000).await;
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        advance(3000).await;
        presence(&h, 2.0);
        assert!(h.app.st().is_windows_user_idle);
        advance(6000).await;
        assert_eq!(refreshes_by(&h, 0), 1, "the pending refresh was cancelled");

        // Waking starts the same work again
        presence(&h, 0.0);
        assert!(h.app.st().recently_woke_up);
        assert!(!h.app.st().is_windows_user_idle);
        advance(7100).await;
        assert_eq!(refreshes_by(&h, 0), 2);
    });
}

#[test]
fn nothing_starts_or_touches_displays_while_windows_reports_the_user_away() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        presence(&h, 2.0);
        h.app.on_ready().await;
        advance(1000).await;
        assert!(
            h.platform.rec.spawns.borrow().is_empty(),
            "no worker while away"
        );
        assert!(h.app.st().monitor_thread_start_deferred);

        // The presence event starts it, and start-up carries on
        presence(&h, 0.0);
        assert_eq!(h.platform.rec.spawns.borrow().len(), 1);
        advance(1000).await;
        assert_eq!(refreshes_by(&h, 0), 1);
        assert_eq!(
            h.app.monitors().get("UID1").get("brightness").to_number(),
            50.0
        );

        // Away again: brightness changes don't reach the displays
        presence(&h, 2.0);
        let data = Js::from_json(&json!({ "index": id("UID1"), "level": 20 }));
        h.app.handle_ui_message("update-brightness", &data);
        advance(1000).await;
        assert!(brightness_writes(&h).is_empty());
    });
}

#[test]
fn resume_restarts_the_worker_and_waits_wake_restore_seconds() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        advance(5000).await;
        let resumed_at = h.platform.now();
        h.app.handle_system_event(SystemEvent::Resume);
        assert!(h.app.st().events.resume_recovery_in_progress);
        advance(5000).await;
        assert_eq!(h.platform.rec.kills.borrow().len(), 1);
        assert_eq!(h.platform.rec.spawns.borrow().len(), 2);
        assert_eq!(refreshes_by(&h, 1), 0, "waiting for Windows to wake up");
        advance(5000).await;
        let refresh = h.platform.sent("refreshMonitors");
        let refresh = refresh
            .iter()
            .find(|s| s.worker == 1)
            .expect("a refresh on the new worker");
        // wakeRestoreSeconds is 0 in the defaults, so 8 s after the new
        // worker is ready
        assert!(
            refresh.at >= resumed_at + 8000,
            "{} {}",
            refresh.at,
            resumed_at
        );
        assert_eq!(refresh.message["fullRefresh"], true);
        assert!(!h.app.st().events.resume_recovery_in_progress);
        assert!(h.app.st().events.resume_recovery_handled);
        assert!(
            h.platform.rec.dialogs.borrow().is_empty(),
            "a deliberate restart isn't a crash"
        );

        // And after every resume
        h.app.handle_system_event(SystemEvent::Resume);
        advance(10000).await;
        assert_eq!(h.platform.rec.spawns.borrow().len(), 3);
        assert_eq!(refreshes_by(&h, 2), 1);
    });
}

#[test]
fn resume_honours_wake_restore_seconds() {
    run(|| async {
        let h = harness(Script::default(), json!({ "wakeRestoreSeconds": 2 }));
        started(&h).await;
        let resumed_at = h.platform.now();
        h.app.handle_system_event(SystemEvent::Resume);
        advance(3000).await;
        let refresh = h.platform.sent("refreshMonitors");
        let refresh = refresh
            .iter()
            .find(|s| s.worker == 1)
            .expect("a refresh on the new worker");
        assert!(refresh.at >= resumed_at + 2000 && refresh.at < resumed_at + 2500);
    });
}

#[test]
fn the_post_resume_refresh_waits_at_most_30_s_and_unlock_retries_when_it_did_not_run() {
    run(|| async {
        let h = harness(Script::default(), json!({ "updateInterval": 500 }));
        started(&h).await;
        advance(5000).await;
        h.app.handle_system_event(SystemEvent::Resume);
        // The flyout keeps pausing updates for 40 s
        let app = h.app.clone();
        tokio::task::spawn_local(async move {
            for _ in 0..80 {
                app.pause_monitor_updates();
                advance(500).await;
            }
        });
        advance(37000).await;
        assert!(
            h.app.st().events.resume_recovery_in_progress,
            "still waiting at 37 s"
        );
        advance(5000).await;
        assert!(
            !h.app.st().events.resume_recovery_in_progress,
            "gave up waiting after 30 s"
        );
        assert_eq!(
            refreshes_by(&h, 1),
            0,
            "updates were paused, so the refresh didn't run"
        );
        assert!(!h.app.st().events.resume_recovery_handled);

        // Unlocking (while still "recently woke") tries again
        assert!(h.app.st().recently_woke_up);
        h.app.handle_system_event(SystemEvent::UnlockScreen);
        advance(7100).await;
        assert_eq!(refreshes_by(&h, 1), 1);
    });
}

#[test]
fn unlock_does_nothing_more_once_the_resume_refresh_completed() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        h.app.handle_system_event(SystemEvent::Resume);
        // Unlocking during recovery is left to it
        advance(1000).await;
        h.app.handle_system_event(SystemEvent::UnlockScreen);
        assert_eq!(blocks(&h), 1, "only the resume's block");
        advance(9000).await;
        assert!(h.app.st().events.resume_recovery_handled);
        h.app.handle_system_event(SystemEvent::UnlockScreen);
        assert_eq!(blocks(&h), 0);
        advance(10000).await;
        assert_eq!(refreshes_by(&h, 1), 1);
    });
}

#[test]
fn hardware_events_are_dropped_during_resume_recovery() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        advance(5000).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged); // the ignored first one
        h.app.handle_system_event(SystemEvent::Resume);
        advance(1000).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        h.app
            .handle_system_event(SystemEvent::DisplayMetricsChanged);
        h.app.handle_system_event(SystemEvent::WmDisplayChange);
        presence(&h, 2.0);
        presence(&h, 0.0);
        assert_eq!(blocks(&h), 1, "only the resume's block");
        assert!(h.app.st().events.handle_change_timeout1.is_none());
        assert!(h.app.st().events.handle_change_timeout2.is_none());
        advance(20000).await;
        assert_eq!(refreshes_by(&h, 1), 1, "only the recovery's refresh");
    });
}

#[test]
fn restart_on_wake_relaunches_instead_of_recovering() {
    run(|| async {
        let h = harness(Script::default(), json!({ "restartOnWake": true }));
        h.platform.events.can_relaunch.set(true);
        started(&h).await;
        h.app.handle_system_event(SystemEvent::Resume);
        advance(10000).await;
        assert_eq!(h.platform.events.relaunches.get(), 1);
        assert_eq!(h.platform.rec.spawns.borrow().len(), 1);
    });
}

#[test]
fn reload_flyout_applies_after_hardware_changes_and_resume() {
    run(|| async {
        let h = harness(
            Script::default(),
            json!({ "reloadFlyout": true, "recreateTray": true }),
        );
        started(&h).await;
        advance(5000).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        advance(6000).await;
        assert_eq!(*h.platform.events.restarted_panels.borrow(), [false]);
        assert_eq!(h.platform.events.recreated_trays.get(), 1);

        // Fix: resume read `recreateFlyout`, which the settings window
        // never sets
        h.app.handle_system_event(SystemEvent::Resume);
        advance(10000).await;
        assert_eq!(*h.platform.events.restarted_panels.borrow(), [false, false]);
        assert_eq!(h.platform.events.recreated_trays.get(), 2);

        // Not while the flyout is open
        h.platform.events.panel_visible.set(true);
        h.app.handle_system_event(SystemEvent::Resume);
        advance(10000).await;
        assert_eq!(h.platform.events.restarted_panels.borrow().len(), 2);
    });
}

#[test]
fn windows_brightness_events_are_ignored_for_500_ms_after_writing_the_internal_panel() {
    run(|| async {
        let script = Script {
            monitors: internal_panel(50.0),
            ..Script::default()
        };
        let h = harness(script, json!({}));
        started(&h).await;
        let brightness_event = |data: f64| {
            h.app.handle_system_event(SystemEvent::PowerSettingChange {
                name: "GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS".into(),
                guid: String::new(),
                data,
            });
        };
        let panel = || h.app.monitors().get("WMI");

        let data = Js::from_json(&json!({ "index": "\\\\?\\DISPLAY#SHP1515#WMI", "level": 30 }));
        h.app.handle_ui_message("update-brightness", &data);
        assert_eq!(panel().get("brightness").to_number(), 30.0);
        advance(100).await;
        brightness_event(70.0);
        assert_eq!(
            panel().get("brightness").to_number(),
            30.0,
            "our own write's echo"
        );
        advance(450).await;
        h.platform.clear();
        brightness_event(70.0);
        assert_eq!(panel().get("brightness").to_number(), 70.0);
        assert_eq!(panel().get("brightnessRaw").to_number(), 70.0);
        assert_eq!(h.platform.window_messages("monitors-updated").len(), 1);

        h.app.settings().put("useGuidBrightnessEvent", false);
        brightness_event(10.0);
        assert_eq!(panel().get("brightness").to_number(), 70.0);
    });
}

#[test]
fn recently_woke_lasts_15_s() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        presence(&h, 2.0);
        presence(&h, 0.0);
        assert!(h.app.st().recently_woke_up);
        advance(14900).await;
        assert!(h.app.st().recently_woke_up);
        advance(200).await;
        assert!(!h.app.st().recently_woke_up);

        // A suspend keeps it set until something clears it later
        h.app.handle_system_event(SystemEvent::Suspend);
        advance(20000).await;
        assert!(h.app.st().recently_woke_up);
        h.app.handle_system_event(SystemEvent::UnlockScreen);
        advance(15100).await;
        assert!(!h.app.st().recently_woke_up);
    });
}

#[test]
fn lock_screen_counts_as_waking_only_with_disable_on_lock_screen() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        h.app.handle_system_event(SystemEvent::LockScreen);
        assert!(!h.app.st().recently_woke_up);
        h.app.settings().put("disableOnLockScreen", true);
        h.app.handle_system_event(SystemEvent::LockScreen);
        assert!(h.app.st().recently_woke_up);
        // Unlocking refreshes, as after a wake
        h.app.handle_system_event(SystemEvent::UnlockScreen);
        assert_eq!(blocks(&h), 1);
    });
}

#[test]
fn a_stale_sliders_lock_is_cleared_when_the_flyout_opens() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        advance(6000).await;
        h.app.st().sliders_locked = true;
        h.platform.clear();
        // What toggleTray runs when the flyout opens
        h.app.try_eager_update(false);
        assert!(!h.app.st().sliders_locked);
        assert_eq!(
            h.platform.window_messages("sliders-locked").first(),
            Some(&json!(false))
        );
    });
}

#[test]
fn a_display_change_during_the_last_ones_refresh_stays_pending() {
    run(|| async {
        let script = Script {
            refresh_after: 3000,
            ..Script::default()
        };
        let h = harness(script, json!({ "hardwareRestoreSeconds": 1 }));
        started(&h).await;
        advance(31000).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged); // ignored, the first
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        // Its refresh runs from 1 s to 4 s; a newer change comes at 3.5 s
        advance(3500).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        advance(600).await;
        // Fix (plan section 11): the first one's end emptied the newer timer
        assert!(h.app.st().events.handle_change_timeout2.is_some());
    });
}

#[test]
fn the_debug_pages_reload_tray_setting_is_read() {
    run(|| async {
        // Fix (checklist SD20): the toggle saves `reloadTray`, which nothing
        // read
        let h = harness(Script::default(), json!({ "reloadTray": true }));
        started(&h).await;
        advance(5000).await;
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
        advance(6000).await;
        assert_eq!(h.platform.events.recreated_trays.get(), 1);
        h.app.handle_system_event(SystemEvent::Resume);
        advance(10000).await;
        assert_eq!(h.platform.events.recreated_trays.get(), 2);
    });
}
