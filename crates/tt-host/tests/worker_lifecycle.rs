//! Plan section 10, "Worker lifecycle", and the start-up sequence.

mod common;

use common::*;
use serde_json::json;
use tt_jsval::Js;

#[test]
fn startup_configures_the_worker_and_runs_a_full_refresh() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let p = &h.platform;
        assert_eq!(p.rec.probes.get(), 1, "the WMI probe runs first");
        assert_eq!(p.rec.spawns.borrow().len(), 1);
        // The ready handler configures the worker before anything else
        let kinds: Vec<String> = p
            .rec
            .to_worker
            .borrow()
            .iter()
            .map(|s| s.message["type"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            &kinds[..3],
            ["settings", "ddcBrightnessVCPs", "wmi-bridge-ok"]
        );
        let refresh = p.sent("refreshMonitors");
        assert_eq!(refresh.len(), 1);
        assert_eq!(refresh[0].message["fullRefresh"], true);
        assert_eq!(
            h.app.monitors().get("UID1").get("brightness").to_number(),
            50.0
        );
        assert!(!h.app.st().is_refreshing);
        assert_eq!(
            p.window_messages("sliders-locked").last(),
            Some(&json!(false))
        );
    });
}

#[test]
fn a_crash_restarts_the_worker_after_a_second_and_shows_the_message_once() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let p = &h.platform;
        let crashed_at = p.now();
        p.worker().crash(1);
        advance(5000).await;
        let spawns = p.rec.spawns.borrow().clone();
        assert_eq!(spawns.len(), 2);
        assert!(spawns[1] >= crashed_at + 1000, "restarts are paced by 1 s");
        assert_eq!(p.rec.dialogs.borrow().len(), 1);

        // The replacement gets a full inventory refresh
        let refreshes: Vec<_> = p
            .sent("refreshMonitors")
            .into_iter()
            .filter(|s| s.worker == 1)
            .collect();
        assert_eq!(refreshes.len(), 1);
        assert_eq!(refreshes[0].message["fullRefresh"], true);

        // Another crash within 30 s doesn't show the message again
        p.worker().crash(1);
        advance(5000).await;
        assert_eq!(p.rec.spawns.borrow().len(), 3);
        assert_eq!(p.rec.dialogs.borrow().len(), 1);

        // Once a worker has stayed up 30 s, a crash shows it again
        advance(31000).await;
        p.worker().crash(1);
        advance(5000).await;
        assert_eq!(p.rec.dialogs.borrow().len(), 2);
    });
}

#[test]
fn a_deliberate_stop_never_triggers_crash_recovery() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        h.app.stop_monitor_thread().wait().await.unwrap();
        advance(5000).await;
        assert_eq!(h.platform.rec.spawns.borrow().len(), 1);
        assert!(h.platform.rec.dialogs.borrow().is_empty());
        assert!(h.app.st().monitors_thread_real.is_none());
    });
}

#[test]
fn startup_while_windows_reports_the_user_away_defers_the_worker() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        h.app.st().is_windows_user_idle = true;
        h.app.on_ready().await;
        advance(1000).await;
        assert!(h.platform.rec.spawns.borrow().is_empty());
        assert!(h.app.st().monitor_thread_start_deferred);
        // Fix (plan section 11): a send while the start is refused gives up
        // instead of waiting forever
        let sent = h
            .app
            .send_now(&Js::from_json(&json!({ "type": "flushvcp" })))
            .await;
        assert!(!sent);
    });
}

#[test]
fn writes_during_a_refresh_are_held_and_only_the_newest_is_sent() {
    run(|| async {
        let script = Script {
            refresh_after: 500,
            ..Script::default()
        };
        let h = harness(script, json!({ "updateInterval": 100 }));
        started(&h).await;
        h.platform.clear();
        let refresh = h
            .app
            .refresh_monitors(false, true, false, false, false, None);
        let task = tokio::task::spawn_local(refresh);
        advance(10).await;
        for level in [60.0, 70.0, 80.0] {
            h.app.update_brightness(
                &Js::from(id("UID1")),
                &Js::Num(level),
                true,
                &Js::from("brightness"),
                true,
                false,
            );
            advance(1).await;
        }
        assert!(
            h.platform.sent("brightness").is_empty(),
            "held while refreshing"
        );
        task.await.unwrap();
        advance(10).await;
        let sent = h.platform.sent("brightness");
        assert_eq!(sent.len(), 1, "only the newest held value: {sent:?}");
        assert_eq!(sent[0].message["brightness"], 80.0);
        // The reading started before the writes, so it doesn't replace them
        assert_eq!(
            h.app.monitors().get("UID1").get("brightness").to_number(),
            80.0
        );
    });
}

#[test]
fn a_reading_that_began_before_a_write_never_overwrites_it() {
    run(|| async {
        let script = Script {
            refresh_after: 300,
            ..Script::default()
        };
        let h = harness(script, json!({}));
        started(&h).await;
        // A known-brightness read is not exclusive work, so the write goes
        // out at once while the read is in flight
        let read = h.app.refresh_known_brightness();
        advance(5).await;
        h.app.update_brightness(
            &Js::from(id("UID1")),
            &Js::Num(90.0),
            true,
            &Js::from("brightness"),
            true,
            false,
        );
        read.wait().await;
        assert_eq!(
            h.app.monitors().get("UID1").get("brightness").to_number(),
            90.0
        );
    });
}

#[test]
fn a_replacement_that_dies_before_it_is_ready_does_not_block_later_starts() {
    // Fix (plan section 11): the "starting" flag stayed set, so no worker
    // started again and every send waited for one forever
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let p = &h.platform;
        p.script.borrow_mut().ready_after = None;
        p.worker().crash(1);
        advance(1500).await;
        assert_eq!(
            p.rec.spawns.borrow().len(),
            2,
            "recovery started a replacement"
        );
        p.worker().crash(1);
        advance(100).await;
        assert!(!h.app.st().monitors_thread_starting);

        // The next send starts a worker and gets through
        p.script.borrow_mut().ready_after = Some(10);
        let sent = h
            .app
            .send_now(&Js::from_json(&json!({ "type": "flushvcp" })))
            .await;
        assert!(sent);
        assert_eq!(p.rec.spawns.borrow().len(), 3);
        assert_eq!(p.sent("flushvcp").last().unwrap().worker, 2);
    });
}

#[test]
fn nothing_starts_a_worker_once_the_app_is_quitting() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        h.app.before_quit();
        h.app.on_quit();
        advance(100).await;
        let spawns = h.platform.rec.spawns.borrow().len();
        assert!(h.app.start_monitor_thread(true).is_none());
        let sent = h
            .app
            .send_now(&Js::from_json(&json!({ "type": "flushvcp" })))
            .await;
        assert!(!sent);
        advance(2000).await;
        assert_eq!(h.platform.rec.spawns.borrow().len(), spawns);
    });
}
