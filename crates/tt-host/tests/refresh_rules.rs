//! Plan section 10, "Refresh and write ordering" and "Rate limits": the
//! rules `refresh.rs` and the held-write queue in `worker.rs` enforce.

mod common;

use common::*;
use serde_json::json;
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

/// Positions of messages of `kind` in everything sent to the workers.
fn positions(h: &Harness, kind: &str) -> Vec<usize> {
    h.platform
        .rec
        .to_worker
        .borrow()
        .iter()
        .enumerate()
        .filter(|(_, s)| s.message["type"] == kind)
        .map(|(i, _)| i)
        .collect()
}

fn brightness(h: &Harness, uid: &str) -> f64 {
    h.app.monitors().get(uid).get("brightness").to_number()
}

#[test]
fn held_writes_for_monitors_that_are_gone_are_dropped() {
    run(|| async {
        let script = Script {
            monitors: monitors(&[("UID1", 50.0), ("UID2", 50.0)]),
            ..Script::default()
        };
        let h = harness(script, json!({}));
        boot(&h).await;
        h.platform.script.borrow_mut().refresh_after = 500;
        h.platform.clear();

        let quick = tokio::task::spawn_local(
            h.app
                .refresh_monitors(false, true, false, false, false, None),
        );
        advance(10).await;
        let write = |uid: &str, level: f64| {
            h.app.monitors_thread_send(obj([
                ("type", "brightness".into()),
                ("brightness", level.into()),
                ("id", id(uid).into()),
            ]))
        };
        let gone = write("UID2", 30.0);
        let kept = write("UID1", 40.0);
        // A full refresh while refreshing waits for its turn with a new generation
        let full = tokio::task::spawn_local(
            h.app
                .refresh_monitors(true, true, false, false, false, None),
        );
        // UID2 is unplugged before the queued refresh reads the displays
        h.platform.script.borrow_mut().monitors = monitors(&[("UID1", 50.0)]);
        quick.await.unwrap();
        full.await.unwrap();
        advance(10).await;

        assert!(!h.app.monitors().has("UID2"));
        assert_eq!(
            gone.wait().await,
            Ok(None),
            "dropped, and its caller isn't left waiting"
        );
        assert_eq!(kept.wait().await, Ok(Some(true)));
        let sent: Vec<_> = h
            .platform
            .sent("brightness")
            .into_iter()
            .map(|s| s.message)
            .collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["id"], id("UID1"));
    });
}

#[test]
fn a_queued_refresh_is_preceded_by_settings_and_flushes_but_not_writes() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        h.platform.script.borrow_mut().refresh_after = 500;
        h.platform.clear();

        let quick = tokio::task::spawn_local(
            h.app
                .refresh_monitors(false, true, false, false, false, None),
        );
        advance(10).await;
        h.app.update_brightness(
            &Js::from(id("UID1")),
            &Js::Num(70.0),
            true,
            &Js::from("brightness"),
            true,
            false,
        );
        h.app
            .monitors_thread_send(obj([("type", "flushvcp".into())]));
        h.app.monitors_thread_send(obj([
            ("type", "settings".into()),
            ("settings", h.app.settings()),
        ]));
        assert_eq!(
            h.platform.rec.to_worker.borrow().len(),
            1,
            "all three are held"
        );
        let full = tokio::task::spawn_local(
            h.app
                .refresh_monitors(true, true, false, false, false, None),
        );
        quick.await.unwrap();
        full.await.unwrap();
        advance(10).await;

        let refreshes = positions(&h, "refreshMonitors");
        assert_eq!(refreshes.len(), 2);
        let (flush, settings, write) = (
            positions(&h, "flushvcp"),
            positions(&h, "settings"),
            positions(&h, "brightness"),
        );
        assert_eq!((flush.len(), settings.len(), write.len()), (1, 1, 1));
        assert!(
            refreshes[0] < flush[0] && flush[0] < refreshes[1],
            "the flush goes ahead of the queued refresh"
        );
        assert!(refreshes[0] < settings[0] && settings[0] < refreshes[1]);
        assert!(
            write[0] > refreshes[1],
            "the write waits until the queued refresh is done"
        );
        assert_eq!(h.platform.sent("brightness")[0].message["brightness"], 70.0);
    });
}

#[test]
fn a_superseded_refresh_result_is_discarded() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        {
            let mut script = h.platform.script.borrow_mut();
            script.refresh_after = 500;
            script.monitors = monitors(&[("UID1", 30.0)]);
        }
        let started = h.platform.now();
        let quick = tokio::task::spawn_local(
            h.app
                .refresh_monitors(false, true, false, false, false, None),
        );
        advance(10).await;
        // A newer request bumps the generation
        let full = tokio::task::spawn_local(
            h.app
                .refresh_monitors(true, true, false, false, false, None),
        );
        h.platform.script.borrow_mut().monitors = monitors(&[("UID1", 70.0)]);
        quick.await.unwrap();
        assert!(
            h.platform.now() >= started + 500,
            "the old reply has arrived"
        );
        assert_eq!(brightness(&h, "UID1"), 50.0, "...and wasn't used");
        full.await.unwrap();
        assert_eq!(brightness(&h, "UID1"), 70.0);
    });
}

#[test]
fn only_the_refresh_that_set_the_busy_flag_clears_it_and_it_always_does() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        let p = &h.platform;
        let started = p.now();
        p.worker().hung.set(true);
        let first = tokio::task::spawn_local(
            h.app
                .refresh_monitors(false, true, false, false, false, None),
        );
        advance(10).await;
        assert!(h.app.st().is_refreshing);

        // The worker is replaced; the first refresh is still waiting for its reply
        h.app.stop_monitor_thread().wait().await.unwrap();
        let thread = h.app.start_monitor_thread(true);
        h.app.wait_for_monitor_thread_ready(thread).await.unwrap();
        p.worker().hung.set(true);
        let second = tokio::task::spawn_local(
            h.app
                .refresh_monitors(false, true, false, false, false, None),
        );
        advance(10).await;
        assert!(h.app.st().is_refreshing);

        // The first times out after 60 s. It doesn't own the flag any more.
        advance(started + 60_005 - p.now()).await;
        assert!(first.is_finished());
        assert!(!second.is_finished());
        assert!(
            h.app.st().is_refreshing,
            "the running refresh still holds it"
        );

        // The second fails too, and clears it
        second.await.unwrap();
        assert!(!h.app.st().is_refreshing);
        assert_eq!(
            p.window_messages("sliders-locked").last(),
            Some(&json!(false))
        );
    });
}

#[test]
fn a_scan_timeout_restarts_the_worker_and_keeps_the_fast_results() {
    run(|| async {
        let script = Script {
            can_enrich: true,
            enrich_after: None, // the scan hangs
            monitors: monitors(&[("UID1", 42.0)]),
            ..Script::default()
        };
        let h = harness(script, json!({}));
        boot(&h).await;
        let p = &h.platform;
        assert_eq!(brightness(&h, "UID1"), 42.0, "the fast results");
        let scan = h
            .app
            .st()
            .active_capabilities_enrichment_promise
            .clone()
            .unwrap();
        assert!(h.app.st().is_refreshing, "the scan holds the busy flag");

        advance(60_000).await;
        assert_eq!(
            p.rec.kills.borrow().iter().map(|k| k.1).collect::<Vec<_>>(),
            [0]
        );
        assert!(h.app.monitors().has("UID1"), "the fast results are kept");
        assert_eq!(brightness(&h, "UID1"), 42.0);

        advance(200).await;
        assert_eq!(p.rec.spawns.borrow().len(), 2);
        let refreshes: Vec<_> = p
            .sent("refreshMonitors")
            .into_iter()
            .filter(|s| s.worker == 1)
            .collect();
        assert_eq!(refreshes.len(), 1);
        assert_eq!(refreshes[0].message["fullRefresh"], true);
        // The new refresh started its own scan, which now owns the busy flag;
        // the old scan ending didn't clear it
        let current = h
            .app
            .st()
            .active_capabilities_enrichment_promise
            .clone()
            .unwrap();
        assert!(!current.same(&scan));
        assert!(scan.peek().is_some(), "the old scan has ended");
        assert!(h.app.st().is_refreshing);
    });
}

#[test]
fn a_scan_that_cannot_start_restarts_the_worker_and_scans_again() {
    // The worker is gone between the refresh reply and the scan request, so
    // the scan fails at once. The timeout recovery must still find the slot
    // taken, clear it, and let the replacement's refresh start a new scan.
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        let p = &h.platform;
        h.app.stop_monitor_thread().wait().await.unwrap();
        {
            let mut script = p.script.borrow_mut();
            script.can_enrich = true;
            script.enrich_after = None; // keep the new scan running
        }
        p.clear();
        let generation = h.app.st().monitor_refresh_generation;
        let failed = h.app.queue_capabilities_enrichment(generation);
        advance(500).await;
        assert!(failed.peek().is_some());
        assert_eq!(p.rec.spawns.borrow().len(), 2);
        assert_eq!(p.sent("refreshMonitors").len(), 1);
        let scans = p.sent("enrichMonitorCapabilities");
        assert_eq!(
            scans.len(),
            1,
            "the replacement's refresh started its own scan"
        );
        assert_eq!(scans[0].worker, 1);
        let current = h.app.st().active_capabilities_enrichment_promise.clone();
        assert!(current.is_some_and(|c| !c.same(&failed)));
    });
}

#[test]
fn feature_writes_during_a_scan_are_deferred_replayed_and_survive_a_superseding_refresh() {
    run(|| async {
        let script = Script {
            can_enrich: true,
            enrich_after: Some(500),
            ..Script::default()
        };
        let h = harness(script, json!({}));
        h.platform.mark_features_pending.set(true);
        boot(&h).await;
        let p = &h.platform;
        assert!(h.app.monitors().get("UID1").get("featuresPending").truthy());
        p.clear();

        let deferred = h.app.update_brightness(
            &Js::from(id("UID1")),
            &Js::Num(70.0),
            true,
            &Js::from("0x12"),
            true,
            false,
        );
        assert!(deferred);
        // A full refresh supersedes the running scan
        let full = tokio::task::spawn_local(
            h.app
                .refresh_monitors(true, true, false, false, false, None),
        );
        advance(600).await;
        assert!(
            p.sent("vcp").is_empty(),
            "the superseded scan doesn't replay it"
        );
        assert_eq!(
            p.sent("enrichMonitorCapabilities").len(),
            1,
            "the queued refresh's own scan has started"
        );
        full.await.unwrap();
        assert!(
            p.sent("vcp").is_empty(),
            "still waiting: the new fast results are pending features too"
        );

        advance(1000).await;
        let vcp = p.sent("vcp");
        assert_eq!(vcp.len(), 1, "replayed once, after the scan: {vcp:?}");
        assert_eq!(vcp[0].message["code"], 0x12);
        assert_eq!(vcp[0].message["value"], 70);
        assert_eq!(vcp[0].message["monitor"], id("UID1"), "hwid joined by #");
        assert!(h.app.st().deferred_feature_updates.is_empty());
    });
}

#[test]
fn a_single_vcp_read_waits_for_the_worker_to_be_idle() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        let p = &h.platform;
        p.script.borrow_mut().refresh_after = 5000;
        let refresh = tokio::task::spawn_local(
            h.app
                .refresh_monitors(false, true, false, false, false, None),
        );
        advance(10).await;
        let app = h.app.clone();
        let monitor = h.app.monitors().get("UID1");
        let read =
            tokio::task::spawn_local(async move { app.get_vcp(&monitor, &Js::Num(18.0)).await });
        advance(4000).await;
        assert!(
            !read.is_finished(),
            "longer than its 3 s timeout, but it hasn't started"
        );
        assert!(p.sent("getVCP").is_empty());
        refresh.await.unwrap();
        let value = read.await.unwrap();
        assert_eq!(
            value.to_number(),
            40.0,
            "a real value, not the timeout's -1"
        );
        assert_eq!(
            h.app
                .monitors()
                .get("UID1")
                .get("features")
                .get("0x12")
                .at(0)
                .to_number(),
            40.0
        );
    });
}

#[test]
fn a_single_vcp_read_gives_minus_one_after_three_seconds() {
    run(|| async {
        let script = Script {
            vcp_after: None,
            ..Script::default()
        };
        let h = harness(script, json!({}));
        boot(&h).await;
        let started = h.platform.now();
        let value = h
            .app
            .get_vcp(&Js::from(id("UID1")), &Js::from("0x12"))
            .await;
        assert_eq!(value.to_number(), -1.0);
        assert_eq!(h.platform.now(), started + 3000);
        assert_eq!(h.platform.sent("getVCP")[0].message["code"], 18);
    });
}

#[test]
fn a_light_read_falls_back_to_a_quick_refresh_if_a_monitor_is_unreadable() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        let p = &h.platform;
        p.script.borrow_mut().unreadable = vec![id("UID1")];
        p.clear();
        h.app.refresh_known_brightness().wait().await;
        assert_eq!(p.sent("readKnownBrightness").len(), 1);
        let refreshes = p.sent("refreshMonitors");
        assert_eq!(refreshes.len(), 1);
        assert_eq!(
            refreshes[0].message["fullRefresh"], false,
            "a quick refresh, not a full one"
        );
        assert!(h.app.st().known_brightness_read_promise.is_none());

        // All readable: no fallback
        p.script.borrow_mut().unreadable.clear();
        p.clear();
        h.app.refresh_known_brightness().wait().await;
        assert_eq!(p.sent("readKnownBrightness").len(), 1);
        assert!(p.sent("refreshMonitors").is_empty());
    });
}

#[test]
fn a_quick_refresh_runs_at_most_every_five_seconds() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        let p = &h.platform;
        p.clear();
        h.app
            .refresh_monitors(false, false, false, false, false, None)
            .await;
        assert!(
            p.sent("refreshMonitors").is_empty(),
            "too soon after the last refresh"
        );
        advance(5000).await;
        h.app
            .refresh_monitors(false, false, false, false, false, None)
            .await;
        assert_eq!(p.sent("refreshMonitors").len(), 1);

        // tryEagerUpdate shares the same 5 s limit
        p.clear();
        advance(5100).await;
        h.app.try_eager_update(false);
        h.app.try_eager_update(false);
        advance(100).await;
        h.app.try_eager_update(false);
        advance(100).await;
        assert_eq!(p.sent("readKnownBrightness").len(), 1);
    });
}

#[test]
fn refreshes_pause_for_twice_the_update_interval_after_user_input() {
    run(|| async {
        let h = harness(Script::default(), json!({ "updateInterval": 500 }));
        boot(&h).await;
        let p = &h.platform;
        p.clear();
        h.app.pause_monitor_updates();
        h.app
            .refresh_monitors(true, true, false, false, false, None)
            .await;
        advance(900).await;
        h.app
            .refresh_monitors(true, true, false, false, false, None)
            .await;
        assert!(p.sent("refreshMonitors").is_empty(), "paused for 1000 ms");
        // Input again restarts the pause
        h.app.pause_monitor_updates();
        advance(900).await;
        h.app
            .refresh_monitors(true, true, false, false, false, None)
            .await;
        assert!(p.sent("refreshMonitors").is_empty());
        advance(150).await;
        h.app
            .refresh_monitors(true, true, false, false, false, None)
            .await;
        assert_eq!(p.sent("refreshMonitors").len(), 1);
    });
}

#[test]
fn a_stale_sliders_lock_is_cleared_when_the_flyout_reads_brightness() {
    run(|| async {
        // Before any refresh finished: a full refresh, which keeps
        // "Detecting displays..." up until it ends
        let h = harness(Script::default(), json!({}));
        let thread = h.app.start_monitor_thread(false);
        h.app.wait_for_monitor_thread_ready(thread).await.unwrap();
        assert!(h.app.st().sliders_locked, "locked from start-up");
        h.app.refresh_known_brightness().wait().await;
        let p = &h.platform;
        assert!(p.sent("readKnownBrightness").is_empty());
        let refreshes = p.sent("refreshMonitors");
        assert_eq!(refreshes.len(), 1);
        assert_eq!(refreshes[0].message["fullRefresh"], true);
        assert!(!h.app.st().sliders_locked);

        // Left locked with nothing running: unlock and read
        h.app.st().sliders_locked = true;
        p.clear();
        h.app.refresh_known_brightness().wait().await;
        assert!(!h.app.st().sliders_locked);
        assert_eq!(
            p.window_messages("sliders-locked").first(),
            Some(&json!(false))
        );
        assert_eq!(p.sent("readKnownBrightness").len(), 1);
        assert!(p.sent("refreshMonitors").is_empty());
    });
}

#[test]
fn a_full_refresh_asked_for_while_the_queued_one_runs_still_happens() {
    // Fix (plan section 11): it was merged into the running slot, which
    // then threw its own result away and never ran the merged request
    run(|| async {
        let h = harness(Script::default(), json!({}));
        boot(&h).await;
        {
            let mut script = h.platform.script.borrow_mut();
            script.refresh_after = 500;
            script.monitors = monitors(&[("UID1", 30.0)]);
        }
        let quick = tokio::task::spawn_local(
            h.app
                .refresh_monitors(false, true, false, false, false, None),
        );
        advance(10).await;
        let first = tokio::task::spawn_local(
            h.app
                .refresh_monitors(true, true, false, false, false, None),
        );
        // The quick refresh ends and the queued one is now with the worker
        advance(600).await;
        assert!(h.app.st().queued_refresh_promise.is_some());
        h.platform.script.borrow_mut().monitors = monitors(&[("UID1", 70.0)]);
        let second = tokio::task::spawn_local(
            h.app
                .refresh_monitors(true, true, false, false, false, None),
        );
        quick.await.unwrap();
        first.await.unwrap();
        second.await.unwrap();
        assert_eq!(brightness(&h, "UID1"), 70.0);
        assert!(h.app.st().queued_refresh_promise.is_none());
    });
}
