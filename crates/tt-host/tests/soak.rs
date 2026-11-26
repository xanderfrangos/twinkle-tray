//! Phase 4's "done when": the host survives a scripted soak of sleep, wake,
//! hot-plug and lock cycles. The events arrive as the platform would deliver
//! them; the worker is the fake one, with capabilities scans, an occasional
//! crash and user input mixed in. After each cycle settles, nothing may be
//! left stuck: no busy flag, held write, queued refresh, block or second
//! worker.

mod common;

use common::*;
use serde_json::json;
use tt_host::events::SystemEvent;
use tt_jsval::Js;

fn presence(h: &Harness, data: f64) {
    h.app.handle_system_event(SystemEvent::PowerSettingChange {
        name: "GUID_SESSION_USER_PRESENCE".into(),
        guid: String::new(),
        data,
    });
}

fn assert_settled(h: &Harness, cycle: usize) {
    let s = h.app.st();
    let live = h
        .platform
        .workers
        .borrow()
        .iter()
        .filter(|w| w.is_connected())
        .count();
    assert_eq!(live, 1, "cycle {cycle}: one worker running");
    assert!(s.monitors_thread_ready, "cycle {cycle}: worker ready");
    assert!(!s.is_refreshing, "cycle {cycle}: busy flag cleared");
    assert!(!s.sliders_locked, "cycle {cycle}: sliders unlocked");
    assert!(
        s.queued_refresh_promise.is_none(),
        "cycle {cycle}: no queued refresh"
    );
    assert!(
        s.active_capabilities_enrichment_promise.is_none(),
        "cycle {cycle}: no scan running"
    );
    assert!(
        s.queued_monitor_commands.is_empty(),
        "cycle {cycle}: no held writes"
    );
    assert!(!s.flushing_monitor_commands, "cycle {cycle}: not flushing");
    assert!(
        s.monitor_thread_recovery_promise.is_none(),
        "cycle {cycle}: no recovery"
    );
    assert!(
        s.displays_may_be_idle_blocks.is_empty(),
        "cycle {cycle}: no blocks left"
    );
    assert!(
        s.known_brightness_read_promise.is_none(),
        "cycle {cycle}: no read left"
    );
}

#[test]
fn sleep_wake_hot_plug_and_lock_cycles_leave_nothing_stuck() {
    run(|| async {
        let script = Script {
            can_enrich: true,
            monitors: monitors(&[("UID1", 50.0), ("UID2", 60.0)]),
            ..Script::default()
        };
        let h = harness(script, json!({ "updateInterval": 100 }));
        h.platform.mark_features_pending.set(true);
        started(&h).await;
        advance(10_000).await; // listeners attach, grace period runs

        for cycle in 0..60 {
            // The displays sleep, then the machine
            presence(&h, 2.0);
            advance(500).await;
            h.app.handle_system_event(SystemEvent::Suspend);
            advance(60_000).await;

            // Wake: a display may have been unplugged meanwhile
            let plugged = if cycle % 3 == 0 {
                monitors(&[("UID1", 50.0)])
            } else {
                monitors(&[("UID1", 50.0), ("UID2", 60.0)])
            };
            h.platform.script.borrow_mut().monitors = plugged;
            h.app.handle_system_event(SystemEvent::Resume);
            advance(2_000).await;
            presence(&h, 0.0);
            advance(3_000).await;

            // The user moves a slider while recovery runs
            h.app.update_brightness(
                &Js::from(id("UID1")),
                &Js::Num(f64::from(20 + (cycle % 7) as u32 * 10)),
                true,
                &Js::from("brightness"),
                true,
                false,
            );
            advance(20_000).await;

            // Lock and unlock, with a hot-plug burst in between
            h.app.handle_system_event(SystemEvent::LockScreen);
            advance(1_000).await;
            h.app.handle_system_event(SystemEvent::DisplayConfigChanged);
            h.app.handle_system_event(SystemEvent::DisplayAdded);
            h.app
                .handle_system_event(SystemEvent::DisplayMetricsChanged);
            h.app.handle_system_event(SystemEvent::WmDisplayChange);
            advance(2_000).await;
            h.app.handle_system_event(SystemEvent::UnlockScreen);

            // Now and then the worker dies on its own
            if cycle % 10 == 5 {
                advance(1_500).await;
                h.platform.worker().crash(3);
            }

            advance(120_000).await;
            assert_settled(&h, cycle);
        }

        let workers = h.platform.workers.borrow().len();
        assert!(workers > 60, "every resume restarts the worker ({workers})");
        assert!(
            h.platform.rec.dialogs.borrow().len() <= 6,
            "the crash message isn't repeated for wake restarts"
        );
    });
}
