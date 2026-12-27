//! The WMI probe (`twinkle-tray --probe-wmi`) as `doWMIBridgeTest` uses it.

#![cfg(windows)]

mod common;

use common::*;
use std::time::Duration;
use tt_app::worker_process::{StdioChild, spawn_wmi_probe};
use tt_host::platform::{ChildProcess, ProcessEvent};

#[test]
fn probe_reports_ready_then_a_result_and_waits_to_be_killed() {
    let logs = TempDir::new("probe-logs");
    tt_app::logger::install(false);
    tt_app::logger::init_session(&logs.0, false, true);

    run_local(async {
        let (sink, events) = recorder();
        let child = spawn_wmi_probe(exe(), sink).unwrap();
        let ready = wait_for(
            &events,
            "ready",
            Duration::from_secs(10),
            message_of("ready"),
        )
        .await;
        // doWMIBridgeTest gives it 2 s; allow more on a busy test machine
        let result = wait_for(&events, "ok or failed", Duration::from_secs(10), |e| {
            message_of("ok")(e) || message_of("failed")(e)
        })
        .await;
        assert!(ready < result);
        if let ProcessEvent::Message(m) = &events.borrow()[result] {
            eprintln!("probe result: {}", m.get("type").to_js_string());
        }

        // It stays until killed, like the forked script
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(child.connected());
        assert!(child.kill());
        wait_for(&events, "exit", Duration::from_secs(10), |e| {
            matches!(
                e,
                ProcessEvent::Exit {
                    code: None,
                    killed: true
                }
            )
        })
        .await;
    });

    tt_app::logger::close();
    let log = logs.session_log();
    assert!(
        log.contains("] [WMI-TEST] Running wmi-bridge test...\r\n"),
        "{log}"
    );
}

#[test]
fn children_join_the_kill_on_close_job() {
    run_local(async {
        let (sink, _events) = recorder();
        let child =
            StdioChild::spawn(exe(), &["--probe-wmi".to_owned()], "WMI-TEST", sink).unwrap();
        assert!(child.in_kill_on_close_job());
        assert!(child.kill());
    });
}
