//! The real worker (`twinkle-tray --monitor-worker`) through the
//! `ChildProcess` tt-host uses. Reads only: `getReport` and
//! `refreshMonitors`, never a write to a monitor.

#![cfg(windows)]

mod common;

use common::*;
use std::time::Duration;
use tt_app::worker_process::spawn_worker;
use tt_host::platform::ProcessEvent;
use tt_jsval::{Js, obj};

#[test]
fn worker_starts_answers_and_is_killed() {
    let data = TempDir::new("worker-data");
    let logs = TempDir::new("worker-logs");
    tt_app::logger::install(false);
    tt_app::logger::init_session(&logs.0, false, true);

    run_local(async {
        let (sink, events) = recorder();
        let args = vec![
            "--isdev=true".to_owned(),
            "--apppath=.".to_owned(),
            "--skiptest=true".to_owned(),
            format!("--datapath={}", data.0.display()),
        ];
        let child = spawn_worker(exe(), &args, sink).unwrap();
        // Nothing is delivered from inside the spawn call
        assert!(events.borrow().is_empty());
        assert!(child.connected());
        assert_eq!(child.exit_code(), None);

        wait_for(
            &events,
            "ready",
            Duration::from_secs(30),
            message_of("ready"),
        )
        .await;

        // Serialized at call time: a later change doesn't travel
        let request = obj([("type", "getReport".into())]);
        assert!(child.send(&request));
        request.put("type", "somethingElse");
        let i = wait_for(
            &events,
            "getReport",
            Duration::from_secs(30),
            message_of("getReport"),
        )
        .await;
        {
            let events = events.borrow();
            let ProcessEvent::Message(report) = &events[i] else {
                unreachable!()
            };
            // DDC/CI loads on the first refresh
            assert_eq!(
                report.get("report").get("ddcciBackend").as_str(),
                Some("not loaded")
            );
        }

        let refresh = obj([
            ("type", "refreshMonitors".into()),
            ("fullRefresh", true.into()),
            ("generation", 7.into()),
        ]);
        assert!(child.send(&refresh));
        let i = wait_for(
            &events,
            "refreshMonitors",
            Duration::from_secs(60),
            message_of("refreshMonitors"),
        )
        .await;
        {
            let events = events.borrow();
            let ProcessEvent::Message(reply) = &events[i] else {
                unreachable!()
            };
            assert_eq!(reply.get("generation").to_number(), 7.0);
            let monitors = reply.get("monitors");
            assert!(matches!(monitors, Js::Obj(_)));
            eprintln!("worker found {} displays", monitors.keys().len());
        }

        // undefined has no JSON form: nothing is sent, and that's fine
        assert!(child.send(&Js::Undefined));

        assert!(child.kill());
        let exit = wait_for(&events, "exit", Duration::from_secs(10), |e| {
            matches!(e, ProcessEvent::Exit { .. })
        })
        .await;
        match &events.borrow()[exit] {
            ProcessEvent::Exit { code, signal } => {
                assert_eq!(*code, None);
                assert_eq!(signal.as_deref(), Some("SIGTERM"));
            }
            _ => unreachable!(),
        }
        // The exit is the last event
        assert_eq!(exit, events.borrow().len() - 1);
        assert!(!child.connected());
        assert_eq!(child.exit_code(), None);
        assert_eq!(child.signal_code().as_deref(), Some("SIGTERM"));
        assert!(!child.kill());

        // Sending now fails, and reports it a moment later
        let before = events.borrow().len();
        assert!(!child.send(&obj([("type", "getReport".into())])));
        assert_eq!(events.borrow().len(), before);
        wait_for(
            &events,
            "channel closed",
            Duration::from_secs(5),
            |e| matches!(e, ProcessEvent::Error(m) if m == "Channel closed"),
        )
        .await;
    });

    tt_app::logger::close();
    let log = logs.session_log();
    // The worker's stderr is in the session log, tagged MON
    assert!(log.contains("] [MON] "), "{log}");
    assert!(
        log.contains("[MON] Child exited (code=null, signal=SIGTERM)\r\n"),
        "{log}"
    );
}

#[test]
fn a_missing_executable_is_an_error() {
    run_local(async {
        let (sink, events) = recorder();
        let result = spawn_worker(std::path::Path::new("Z:\\nope\\nope.exe"), &[], sink);
        assert!(result.is_err());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(events.borrow().is_empty());
    });
}
