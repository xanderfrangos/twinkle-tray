//! The command line of a second launch, the pipe and UDP commands, the UDP
//! server setting, and the windows' messages.

mod common;

use common::*;
use serde_json::{Value, json};
use std::net::SocketAddr;
use tt_host::events::PanelState;
use tt_jsval::{Js, obj};

fn argv(args: &[&str]) -> Vec<String> {
    std::iter::once("Twinkle Tray.exe")
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect()
}

fn two_monitors() -> Script {
    Script {
        monitors: monitors(&[("UID1", 50.0), ("UID2", 60.0)]),
        ..Script::default()
    }
}

fn udp() -> Option<SocketAddr> {
    Some("127.0.0.1:50000".parse().unwrap())
}

async fn pipe(h: &Harness, message: Value) -> Option<String> {
    h.app
        .handle_client_message(&message.to_string(), None)
        .await
}

fn writes(h: &Harness, kind: &str) -> Vec<Value> {
    h.platform
        .sent(kind)
        .into_iter()
        .map(|s| s.message)
        .collect()
}

// --- Command line ---

#[test]
fn command_line_sets_brightness_by_number_or_id() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        assert_eq!(
            h.app
                .handle_command_line(&argv(&["--MonitorNum=2", "--Set=40"])),
            "OK"
        );
        advance(1000).await;
        assert_eq!(writes(&h, "brightness").last().unwrap()["id"], id("UID2"));
        assert_eq!(writes(&h, "brightness").last().unwrap()["brightness"], 40.0);

        assert_eq!(
            h.app
                .handle_command_line(&argv(&["--MonitorID=uid1", "--Offset=-20"])),
            "OK"
        );
        advance(1000).await;
        let last = writes(&h, "brightness").pop().unwrap();
        assert_eq!(
            (last["id"].clone(), last["brightness"].as_f64()),
            (json!(id("UID1")), Some(30.0))
        );

        // Clamped to 0-100
        h.app
            .handle_command_line(&argv(&["--MonitorNum=1", "--Offset=200"]));
        advance(1000).await;
        assert_eq!(
            writes(&h, "brightness").last().unwrap()["brightness"],
            100.0
        );
    });
}

#[test]
fn command_line_sends_vcp_codes_to_all_displays() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        assert_eq!(
            h.app.handle_command_line(&argv(&["--All", "--VCP=0xD6:5"])),
            "OK"
        );
        let vcp = writes(&h, "vcp");
        assert_eq!(vcp.len(), 2);
        assert!(vcp.iter().all(|m| m["code"] == 0xD6 && m["value"] == 5));
        assert_eq!(vcp[0]["monitor"], "\\\\?\\DISPLAY#GBT2729#UID1");
        assert!(writes(&h, "brightness").is_empty());
    });
}

#[test]
fn command_line_all_sets_every_display() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        h.app.handle_command_line(&argv(&["--all", "--set=25"]));
        advance(1000).await;
        let ids: Vec<Value> = writes(&h, "brightness")
            .iter()
            .map(|m| m["id"].clone())
            .collect();
        assert_eq!(ids, [json!(id("UID1")), json!(id("UID2"))]);
        assert!(
            writes(&h, "brightness")
                .iter()
                .all(|m| m["brightness"] == 25.0)
        );
    });
}

#[test]
fn command_line_lists_displays_and_explains_missing_arguments() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        let list = h.app.handle_command_line(&argv(&["--List"]));
        assert!(
            list.starts_with("\n\x1b[36mMonitorNum:\x1b[0m 0\n\x1b[36mMonitorID:\x1b[0m UID1\n")
        );
        assert!(list.contains(
            "\x1b[36mName:\x1b[0m G27Q\n\x1b[36mBrightness:\x1b[0m 60\n\x1b[36mType:\x1b[0m ddcci"
        ));
        assert!(!list.contains("OK"));

        let help = h.app.handle_command_line(&argv(&[]));
        assert!(help.starts_with("\x1b[41mMissing monitor argument.\x1b[0m\n\x1b[41mMissing brightness argument.\x1b[0m\n"));
        assert!(help.contains("Supported args:"));
        let help = h.app.handle_command_line(&argv(&["--MonitorNum=1"]));
        assert!(help.starts_with("\x1b[41mMissing brightness argument."));
        assert_eq!(h.app.handle_command_line(&argv(&["--UseTime"])), "OK");
    });
}

#[test]
fn command_line_shows_the_panel_or_overlay() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        assert_eq!(
            h.app.handle_command_line(&argv(&["--Panel"])),
            "Showing panel\nOK"
        );
        assert_eq!(*h.platform.events.tray_toggles.borrow(), [(true, false)]);
        h.app.handle_command_line(&argv(&["--Overlay"]));
        assert_eq!(h.platform.automation.overlay_shows.borrow().len(), 1);

        // Not while the flyout is open
        h.platform.events.panel_state.set(PanelState::Visible);
        h.app.handle_command_line(&argv(&["--Overlay", "--Panel"]));
        assert_eq!(h.platform.automation.overlay_shows.borrow().len(), 1);
        assert_eq!(h.platform.events.tray_toggles.borrow().len(), 1);
    });
}

// --- Pipe and UDP commands ---

#[test]
fn list_and_get() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        let list = pipe(&h, json!({ "type": "list" })).await.unwrap();
        let list: Value = serde_json::from_str(&list).unwrap();
        assert_eq!(list["UID2"]["brightness"], 60);

        let get = |monitor: &str, property: &str| json!({ "type": "get", "monitor": monitor, "property": property });
        assert_eq!(
            pipe(&h, get("uid2", "brightness")).await.as_deref(),
            Some("60")
        );
        assert_eq!(
            pipe(&h, get("UID1", "hwid")).await.as_deref(),
            Some("\\\\?\\DISPLAY#GBT2729#UID1")
        );
        // Fix: these always gave -1
        assert_eq!(
            pipe(&h, get("UID1", "contrast")).await.as_deref(),
            Some("50")
        );
        assert_eq!(
            pipe(&h, get("UID1", "maxcontrast")).await.as_deref(),
            Some("100")
        );
        // ...and still do for a display without the feature
        assert_eq!(pipe(&h, get("UID1", "volume")).await.as_deref(), Some("-1"));
        assert_eq!(
            pipe(&h, get("UID1", "powerstate")).await.as_deref(),
            Some("-1")
        );
        // A missing property is `undefined`
        assert_eq!(pipe(&h, get("UID1", "connector")).await, None);
        assert_eq!(pipe(&h, get("UID1", "nonsense")).await, None);
        assert_eq!(pipe(&h, get("UID9", "brightness")).await, None);
        // A single VCP read
        let vcp = json!({ "type": "get", "monitor": "UID1", "property": "vcp", "code": "0x12" });
        assert_eq!(pipe(&h, vcp).await.as_deref(), Some("40"));
    });
}

#[test]
fn arguments_under_data_are_accepted() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        // As `Utils.pipeSendCommand(type, data)` sends them
        let message = json!({ "type": "get", "data": { "monitor": "UID2", "property": "brightness" }, "key": "x" });
        assert_eq!(pipe(&h, message).await.as_deref(), Some("60"));
        let message = json!({ "type": "list", "data": false });
        assert!(pipe(&h, message).await.unwrap().starts_with('{'));
    });
}

#[test]
fn udp_needs_the_key_and_the_pipe_does_not() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        let message = |key: &str| json!({ "type": "get", "monitor": "UID1", "property": "brightness", "key": key });
        // The harness's settings get "test-uuid" for every UUID
        let key = h.app.settings().get("udpKey").to_js_string();
        let reply = h
            .app
            .handle_client_message(&message("wrong").to_string(), udp())
            .await;
        assert_eq!(reply, None);
        let reply = h
            .app
            .handle_client_message(&message(&key).to_string(), udp())
            .await;
        assert_eq!(reply.as_deref(), Some("50"));
        assert_eq!(pipe(&h, message("wrong")).await.as_deref(), Some("50"));
    });
}

#[test]
fn bad_messages_get_undefined() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        assert_eq!(h.app.handle_client_message("not json", None).await, None);
        assert_eq!(h.app.handle_client_message("[1]", None).await, None);
        assert_eq!(h.app.handle_client_message("null", None).await, None);
        assert_eq!(pipe(&h, json!({ "monitor": "UID1" })).await, None);
        assert_eq!(
            pipe(&h, json!({ "type": "set", "monitor": "UID1" })).await,
            None
        );
        assert_eq!(pipe(&h, json!({ "type": "unknown" })).await, None);
    });
}

#[test]
fn set_brightness_and_vcp() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        let set = json!({ "type": "set", "monitor": "UID1", "vcp": "brightness", "value": "70" });
        assert_eq!(pipe(&h, set).await, None);
        advance(1000).await;
        assert_eq!(writes(&h, "brightness").last().unwrap()["brightness"], 70.0);
        let offset = json!({ "type": "set", "monitor": "UID1", "vcp": "brightness", "value": -15, "mode": "offset" });
        pipe(&h, offset).await;
        advance(1000).await;
        let last = writes(&h, "brightness").last().unwrap()["brightness"]
            .as_f64()
            .unwrap();
        assert!((last - 55.0).abs() < 1e-9, "{last}");

        let contrast =
            json!({ "type": "setvcp", "monitor": "UID2", "vcp": "contrast", "value": 30 });
        pipe(&h, contrast).await;
        let vcp = writes(&h, "vcp");
        assert_eq!(vcp.len(), 1);
        assert_eq!(vcp[0]["code"], 0x12);
        assert_eq!(vcp[0]["value"], 30);
        assert_eq!(vcp[0]["monitor"], "\\\\?\\DISPLAY#GBT2729#UID2");
        let numeric = json!({ "type": "set", "monitor": "UID2", "vcp": "0x60", "value": 15 });
        pipe(&h, numeric).await;
        assert_eq!(writes(&h, "vcp")[1]["code"], 0x60);
    });
}

#[test]
fn set_all_follows_vcp() {
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        let all = json!({ "type": "set", "monitor": "all", "vcp": "brightness", "value": 35 });
        assert_eq!(pipe(&h, all).await.as_deref(), Some("true"));
        advance(1000).await;
        assert_eq!(writes(&h, "brightness").len(), 2);
        assert!(writes(&h, "vcp").is_empty());

        // Fix: this set brightness to 20
        h.platform.clear();
        let all = json!({ "type": "set", "monitor": "all", "vcp": "contrast", "value": 20 });
        assert_eq!(pipe(&h, all).await.as_deref(), Some("true"));
        advance(1000).await;
        assert!(writes(&h, "brightness").is_empty());
        let vcp = writes(&h, "vcp");
        assert_eq!(vcp.len(), 2);
        assert!(vcp.iter().all(|m| m["code"] == 0x12 && m["value"] == 20));
    });
}

#[test]
fn refresh_command() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        assert_eq!(pipe(&h, json!({ "type": "refresh" })).await, None);
        advance(100).await;
        assert_eq!(h.platform.sent("refreshMonitors").len(), 2);
        assert_eq!(pipe(&h, json!({ "type": "checktime" })).await, None);
    });
}

// --- The UDP server setting ---

#[test]
fn udp_starts_on_udp_port_start_and_stops() {
    run(|| async {
        let h = harness(Script::default(), json!({ "udpPortStart": 20000 }));
        started(&h).await;
        h.app
            .write_settings(&obj([("udpEnabled", true.into())]), true, true);
        // Fix: `udpPortStart` was ignored for the unset `udpPort`
        assert_eq!(*h.platform.events.udp_starts.borrow(), [(20000.0, false)]);
        assert_eq!(h.app.settings().get("udpPortActive").to_number(), 20000.0);
        // Processing settings again doesn't start a second server
        h.app
            .write_settings(&obj([("logging", true.into())]), true, true);
        assert_eq!(h.platform.events.udp_starts.borrow().len(), 1);
        // Fix (checklist SD11): a remote change starts it again with it; it
        // waited for a restart
        h.app
            .write_settings(&obj([("udpRemote", true.into())]), true, true);
        assert_eq!(h.platform.events.udp_stops.get(), 1);
        assert_eq!(h.platform.events.udp_starts.borrow()[1], (20000.0, true));

        // The server's handler answers with the key
        let handler = h.platform.events.udp_handler.borrow().clone().unwrap();
        let key = h.app.settings().get("udpKey").to_js_string();
        let message =
            json!({ "type": "get", "monitor": "UID1", "property": "brightness", "key": key });
        assert_eq!(
            handler(message.to_string(), udp()).await.as_deref(),
            Some("50")
        );

        h.app
            .write_settings(&obj([("udpEnabled", false.into())]), true, true);
        assert_eq!(h.platform.events.udp_stops.get(), 2);
        h.app
            .write_settings(&obj([("udpEnabled", true.into())]), true, true);
        assert_eq!(h.platform.events.udp_starts.borrow()[2], (20000.0, true));
    });
}

#[test]
fn a_udp_server_that_fails_to_start_can_be_tried_again() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        h.platform.events.udp_fails.set(true);
        h.app
            .write_settings(&obj([("udpEnabled", true.into())]), true, true);
        assert!(!h.app.st().events.udp_server);
        h.platform.events.udp_fails.set(false);
        h.app.get_settings();
        assert!(h.app.st().events.udp_server);
        assert_eq!(h.platform.events.udp_starts.borrow().len(), 2);
    });
}

// --- The windows' messages ---

#[test]
fn raw_volume_and_vcp_values_are_checked() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let send =
            |channel: &str, data: Value| h.app.handle_ui_message(channel, &Js::from_json(&data));
        send(
            "set-volume",
            json!({ "monitor": id("UID1"), "value": 70000 }),
        );
        send("set-volume", json!({ "monitor": id("UID1"), "value": 2.5 }));
        send(
            "set-vcp",
            json!({ "monitor": id("UID1"), "code": 0x12, "value": -1, "raw": true }),
        );
        advance(1000).await;
        assert!(writes(&h, "vcp").is_empty());
        assert!(h.app.st().has_recently_interacted.is_none());

        send("set-volume", json!({ "monitor": id("UID1"), "value": 30 }));
        assert!(h.app.st().has_recently_interacted.is_some(), "user input");
        advance(1000).await;
        let vcp = writes(&h, "vcp");
        assert_eq!(vcp.len(), 1);
        assert_eq!(vcp[0]["code"], 0x62);
    });
}

#[test]
fn window_requests_get_answers() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        for (channel, reply) in [
            ("get-sliders-locked", "sliders-locked"),
            ("request-monitors", "monitors-updated"),
            ("request-localization", "localization-updated"),
            ("request-settings", "settings-updated"),
        ] {
            h.platform.clear();
            assert!(
                h.app.handle_ui_message(channel, &Js::Undefined),
                "{channel}"
            );
            // request-settings sends it twice, as getSettings did
            assert!(!h.platform.window_messages(reply).is_empty(), "{channel}");
        }
        h.platform.clear();
        h.app
            .handle_ui_message("get-sliders-locked", &Js::Undefined);
        assert_eq!(h.platform.window_messages("sliders-locked"), [json!(false)]);
        assert!(!h.app.handle_ui_message("windowMinimize", &Js::Undefined));

        h.app.handle_ui_message("flush-vcp-cache", &Js::Undefined);
        assert_eq!(h.platform.sent("flushvcp").len(), 1);
        h.platform.clear();
        h.app.handle_ui_message("full-refresh", &Js::Bool(true));
        advance(1000).await;
        assert_eq!(h.platform.sent("refreshMonitors").len(), 1);
        let updates = h.platform.window_messages("monitors-updated").len();
        h.platform.clear();
        h.app.handle_ui_message("full-refresh", &Js::Bool(false));
        advance(1000).await;
        assert_eq!(
            h.platform.window_messages("monitors-updated").len(),
            updates - 1,
            "forceUpdate sends once more"
        );
        h.platform.clear();
        h.app.handle_ui_message("request-colors", &Js::Undefined);
        assert_eq!(h.platform.window_messages("update-colors").len(), 1);
        assert_eq!(h.platform.window_messages("theme-settings").len(), 2);
    });
}

#[test]
fn settings_from_the_windows() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        h.platform.clear();
        let data = json!({ "newSettings": { "sleepAction": "none" } });
        h.app
            .handle_ui_message("send-settings", &Js::from_json(&data));
        assert_eq!(h.app.settings().get("sleepAction").to_js_string(), "none");
        assert_eq!(
            h.platform.window_messages("settings-updated").len(),
            1,
            "sendUpdate defaults on"
        );
        let data = json!({ "newSettings": { "sleepAction": "ps" }, "sendUpdate": false });
        h.app
            .handle_ui_message("send-settings", &Js::from_json(&data));
        assert_eq!(h.platform.window_messages("settings-updated").len(), 1);

        h.app
            .handle_ui_message("ignore-update", &Js::from("v1.19.0"));
        assert_eq!(
            h.app.settings().get("dismissedUpdate").to_js_string(),
            "v1.19.0"
        );
        assert_eq!(
            h.platform.window_messages("latest-version"),
            [json!(false)],
            "no update was found"
        );
    });
}

#[test]
fn reset_settings_restores_the_defaults_and_forgets_known_displays() {
    run(|| async {
        let h = harness(
            Script::default(),
            json!({ "sleepAction": "none", "udpEnabled": false }),
        );
        started(&h).await;
        std::fs::write(
            h.dir.join("known-displays.json"),
            monitors(&[("UID1", 80.0)]).to_string(),
        )
        .unwrap();
        h.app.handle_ui_message("reset-settings", &Js::Undefined);
        let settings = h.app.settings();
        assert_eq!(settings.get("sleepAction").to_js_string(), "ps");
        assert!(settings.get("userClosedIntro").strict_eq(&Js::Bool(true)));
        assert_eq!(settings.get("udpKey").to_js_string(), "uuid-1");
        assert_eq!(settings.get("uuid").to_js_string(), "uuid-2");
        let known = std::fs::read_to_string(h.dir.join("known-displays.json")).unwrap();
        assert_eq!(known, "{}");
    });
}

#[test]
fn a_reset_applies_at_once() {
    run(|| async {
        let hotkeys = json!([{
            "id": "h1", "accelerator": "Control+F1",
            "actions": [{ "type": "offset", "target": "brightness", "value": 5,
                          "allMonitors": true, "monitors": {} }]
        }]);
        let h = harness(Script::default(), json!({ "hotkeys": hotkeys }));
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        assert_eq!(h.platform.automation.hotkeys.borrow().len(), 1);
        // Fix (checklist SG23): the hotkeys stayed registered until a restart
        h.app.handle_ui_message("reset-settings", &Js::Undefined);
        assert!(h.platform.automation.hotkeys.borrow().is_empty());
    });
}

#[test]
fn levels_that_are_not_numbers_change_nothing() {
    // Fix (plan section 11): they stored NaN as every display's brightness
    run(|| async {
        let h = harness(two_monitors(), json!({}));
        started(&h).await;
        h.app.handle_command_line(&argv(&["--all", "--set=abc"]));
        h.app
            .handle_command_line(&argv(&["--MonitorNum=1", "--offset=abc"]));
        pipe(
            &h,
            json!({ "type": "set", "monitor": "all", "vcp": "brightness", "value": "abc" }),
        )
        .await;
        pipe(
            &h,
            json!({ "type": "set", "monitor": "UID1", "vcp": "brightness", "value": "abc" }),
        )
        .await;
        advance(1000).await;
        assert!(writes(&h, "brightness").is_empty());
        for (uid, level) in [("UID1", 50.0), ("UID2", 60.0)] {
            assert_eq!(
                h.app.monitors().get(uid).get("brightness").to_number(),
                level,
                "{uid}"
            );
        }
    });
}
