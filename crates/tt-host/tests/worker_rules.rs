//! Plan section 10, "Worker lifecycle": the rules `worker.rs` enforces that
//! `worker_lifecycle.rs` doesn't already cover.

mod common;

use common::*;
use serde_json::json;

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

#[test]
fn a_worker_ended_by_a_signal_counts_as_exited() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        // Ended from outside; its exit event hasn't arrived yet
        h.platform.worker().exit_by_signal("SIGKILL", false);
        let stop = h.app.stop_monitor_thread();
        assert!(
            matches!(stop.peek(), Some(Ok(()))),
            "a process with a signal code has exited, so the stop is done at once"
        );
        assert!(
            h.platform.rec.kills.borrow().is_empty(),
            "nothing left to kill"
        );
        assert!(h.app.st().monitors_thread_real.is_none());
    });
}

#[test]
fn a_worker_killed_by_a_signal_is_recovered_like_a_crash() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        let p = &h.platform;
        let ended_at = p.now();
        p.worker().exit_by_signal("SIGKILL", true);
        advance(3000).await;
        let spawns = p.rec.spawns.borrow().clone();
        assert_eq!(spawns.len(), 2, "a replacement was started");
        assert!(spawns[1] >= ended_at + 1000);
        // Recovery's stop saw the signal and didn't try to kill a dead process
        assert!(p.rec.kills.borrow().is_empty());
        let dialogs = p.rec.dialogs.borrow().clone();
        assert_eq!(dialogs.len(), 1);
        assert_eq!(
            dialogs[0].1,
            "Monitor thread exited (code: null, signal: SIGKILL)."
        );
        assert!(h.app.st().monitors_thread_ready);
    });
}

#[test]
fn a_new_workers_ready_message_clears_a_stale_busy_flag() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        h.app.stop_monitor_thread().wait().await.unwrap();
        // Left on by work the old worker never finished
        h.app.st().is_refreshing = true;
        let thread = h.app.start_monitor_thread(true);
        h.app.wait_for_monitor_thread_ready(thread).await.unwrap();
        assert!(!h.app.st().is_refreshing);
        // ...so a refresh isn't turned away as "already refreshing"
        h.platform.clear();
        h.app
            .refresh_monitors(true, true, false, false, false, None)
            .await;
        assert_eq!(h.platform.sent("refreshMonitors").len(), 1);
    });
}

#[test]
fn a_worker_that_dies_during_a_scan_is_replaced_and_gets_a_full_refresh() {
    run(|| async {
        let script = Script {
            can_enrich: true,
            enrich_after: None, // the scan never answers
            ..Script::default()
        };
        let h = harness(script, json!({}));
        boot(&h).await;
        let p = &h.platform;
        assert!(h.app.st().active_capabilities_enrichment_promise.is_some());
        p.worker().crash(1);
        advance(3000).await;
        assert_eq!(p.rec.spawns.borrow().len(), 2);
        let refreshes: Vec<_> = p
            .sent("refreshMonitors")
            .into_iter()
            .filter(|s| s.worker == 1)
            .collect();
        assert_eq!(
            refreshes.len(),
            1,
            "one inventory refresh for the new worker: {refreshes:?}"
        );
        assert_eq!(refreshes[0].message["fullRefresh"], true);
        assert_eq!(
            h.app.monitors().get("UID1").get("brightness").to_number(),
            50.0
        );
    });
}

#[test]
fn the_wmi_probe_is_killed_after_two_seconds() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        let p = &h.platform;
        p.probe_hangs.set(true);
        let started = p.now();
        let ok = h.app.do_wmi_bridge_test().await;
        assert!(!ok, "no answer counts as not working");
        assert_eq!(p.now(), started + 2000);
        assert_eq!(*p.rec.probe_kills.borrow(), [started + 2000]);
        assert!(!h.app.st().wmi_bridge_ok);
    });
}

#[test]
fn a_probe_that_answers_ends_the_test_at_once() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        let p = &h.platform;
        p.wmi_ok.set(true);
        let started = p.now();
        assert!(h.app.do_wmi_bridge_test().await);
        assert!(p.now() < started + 2000);
        assert!(h.app.st().wmi_bridge_ok);
        // The worker is told once it's ready
        boot(&h).await;
        let sent = p.sent("wmi-bridge-ok");
        assert_eq!(sent.last().unwrap().message["value"], true);
    });
}
