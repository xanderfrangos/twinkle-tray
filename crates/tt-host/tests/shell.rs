//! Start with Windows (`updateStartupOption`), the usage ping
//! (`pingAnalytics`), the diagnostics report (`save-report`) and the shell
//! half of `processSettings`, on the fake platform with paused time.

mod common;

use common::*;
use serde_json::{Value, json};
use std::path::PathBuf;
use tt_host::shell::{ANALYTICS_URL, RUN_VALUE_NAME};
use tt_jsval::Js;

fn set(h: &Harness, settings: Value) {
    h.app.write_settings(&Js::from_json(&settings), true, true);
}

#[test]
fn the_start_up_entry_follows_open_at_login() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let shell = &h.platform.shell;
        h.app.get_settings();
        assert_eq!(
            *shell.run_at_login.borrow(),
            [(RUN_VALUE_NAME.to_owned(), true)]
        );
        set(&h, json!({ "openAtLogin": false }));
        assert_eq!(
            shell.run_at_login.borrow().last(),
            Some(&(RUN_VALUE_NAME.to_owned(), false))
        );
        assert!(shell.startup_tasks.borrow().is_empty());

        // Not in development
        let h = harness_with(Script::default(), json!({}), |opts| opts.is_dev = true);
        started(&h).await;
        h.app.get_settings();
        assert!(h.platform.shell.run_at_login.borrow().is_empty());

        // The Store build uses its startup task
        let h = harness(Script::default(), json!({}));
        h.platform.automation.appx.set(true);
        started(&h).await;
        h.app.get_settings();
        set(&h, json!({ "openAtLogin": false }));
        assert!(h.platform.shell.run_at_login.borrow().is_empty());
        assert_eq!(*h.platform.shell.startup_tasks.borrow(), [true, false]);
    });
}

#[test]
fn the_usage_ping_is_what_ga4_mp_sends() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let posts = || h.platform.shell.posts.borrow().clone();
        h.app.get_settings();
        let sent = posts();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, ANALYTICS_URL);
        // ga4-mp 1.0.3's `send`, run with axios stubbed
        assert_eq!(
            sent[0].1.to_string(),
            r#"{"client_id":"test-uuid","events":[{"name":"page_view","params":{"page_location":"twinkle-tray/v1.18.0/","page_title":"twinkle-tray/v1.18.0","page_referrer":"twinkle-tray","os_version":"10.0.26300","app_type":"twinkle-tray","app_version":"1.18.0","engagement_time_msec":1}}]}"#
        );

        // Not again within 28 minutes, however often settings change
        advance(27 * 60_000).await;
        h.app.get_settings();
        assert_eq!(posts().len(), 1);
        // Every 29 minutes from the last settings change
        advance(28 * 60_000).await;
        assert_eq!(posts().len(), 1);
        advance(2 * 60_000).await;
        assert_eq!(posts().len(), 2);
        advance(29 * 60_000).await;
        assert_eq!(posts().len(), 3);

        // Turned off, the interval goes
        set(&h, json!({ "analytics": false }));
        advance(120 * 60_000).await;
        assert_eq!(posts().len(), 3);

        // The Store and portable builds name themselves
        h.platform.automation.appx.set(true);
        assert_eq!(
            h.app.analytics_body()["events"][0]["params"]["app_type"],
            "twinkle-tray-appx"
        );
        h.platform.automation.appx.set(false);
        h.platform.shell.portable.set(true);
        assert_eq!(
            h.app.analytics_body()["events"][0]["params"]["page_title"],
            "twinkle-tray-portable/v1.18.0"
        );
    });
}

#[test]
fn the_report_is_saved_where_the_user_picks() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let shell = &h.platform.shell;
        let desktop = h.dir.join("Desktop");
        *shell.desktop.borrow_mut() = Some(desktop.clone());
        let target = h.dir.join("report.txt");
        *shell.save_to.borrow_mut() = Some(target.clone());

        let now = h.app.wall_now();
        assert!(h.app.handle_ui_message("save-report", &Js::Undefined));
        assert_eq!(h.platform.sent("getReport").len(), 1);
        advance(100).await;
        // Named for when the worker's report arrived
        let dialogs = shell.save_dialogs.borrow().clone();
        assert_eq!(dialogs.len(), 1);
        assert_eq!(dialogs[0].0, "Save report");
        assert_eq!(dialogs[0].1.parent(), Some(desktop.as_path()));
        let name = dialogs[0]
            .1
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let stamp: f64 = name
            .strip_prefix("tt-report-")
            .and_then(|n| n.strip_suffix(".txt"))
            .unwrap()
            .parse()
            .unwrap();
        assert!(stamp > now && stamp < now + 100.0, "{name}");
        let text = std::fs::read_to_string(&target).unwrap();
        let expected = json!({
            "type": "getReport",
            "report": { "monitors": monitors(&[("UID1", 50.0)]), "note": "fake" },
        });
        // (Through Js, so 50.0 is written as JavaScript writes it: 50)
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            Js::from_json(&expected).to_json().unwrap()
        );
        assert!(text.starts_with("{\n\t\"type\": \"getReport\",\n\t\"report\": {\n\t\t"));

        // Cancelled: nothing is written
        std::fs::remove_file(&target).unwrap();
        *shell.save_to.borrow_mut() = None;
        h.app.handle_ui_message("save-report", &Js::Undefined);
        advance(100).await;
        assert_eq!(shell.save_dialogs.borrow().len(), 2);
        assert!(!target.exists());

        // Without a desktop, the dialog starts from the file name alone
        *shell.desktop.borrow_mut() = None;
        h.app.handle_ui_message("save-report", &Js::Undefined);
        advance(100).await;
        let last = shell.save_dialogs.borrow().last().cloned().unwrap();
        assert!(last.1.to_string_lossy().starts_with("tt-report-"));
        assert_eq!(last.1.parent(), Some(PathBuf::new().as_path()));
    });
}

#[test]
fn settings_changes_rebuild_the_tray_menu_when_it_shows_them() {
    run(|| async {
        // `profiles` truthy rebuilds on every change, so start without it
        let h = harness(Script::default(), json!({ "profiles": null }));
        h.platform.shell.has_tray.set(true);
        started(&h).await;
        let menus = || h.platform.shell.menus.borrow().len();

        set(&h, json!({ "sleepAction": "none" }));
        assert_eq!(menus(), 0);
        set(
            &h,
            json!({ "adjustmentTimes": [{ "time": "21:00", "brightness": 20, "monitors": {} }] }),
        );
        assert_eq!(menus(), 1);
        set(&h, json!({ "language": "en" }));
        assert_eq!(menus(), 2);
        // Only a boolean counts for these two
        set(&h, json!({ "detectIdleTimeEnabled": "yes" }));
        assert_eq!(menus(), 2);
        set(&h, json!({ "detectIdleTimeEnabled": false }));
        assert_eq!(menus(), 3);
        set(&h, json!({ "isDev": 1 }));
        assert_eq!(menus(), 3);
        set(&h, json!({ "isDev": false }));
        assert_eq!(menus(), 4);
        set(&h, json!({ "profiles": [] }));
        assert_eq!(menus(), 5);
        set(&h, json!({ "sleepAction": "ps" }));
        assert_eq!(menus(), 6);
    });
}

#[test]
fn settings_changes_update_the_tray_icon_and_the_theme() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        h.platform.shell.has_tray.set(true);
        started(&h).await;
        let shell = &h.platform.shell;
        let icons = shell.tray_icons.borrow().len();
        set(&h, json!({ "icon": "fluent" }));
        assert_eq!(shell.tray_icons.borrow().len(), icons + 1);
        assert_eq!(shell.tray_icons.borrow().last().unwrap().1, "fluent");

        // windowsStyle sends the theme, and so does the useAcrylic it implies
        h.platform.clear();
        set(&h, json!({ "windowsStyle": "win10" }));
        assert_eq!(h.platform.window_messages("theme-settings").len(), 3);
        assert_eq!(
            h.app.settings().get("isWin11").to_json(),
            Some(json!(false))
        );
        h.platform.clear();
        set(&h, json!({ "useAcrylic": true }));
        let themes = h.platform.window_messages("theme-settings");
        assert_eq!(themes.len(), 2);
        assert_eq!(themes[1]["UseAcrylic"], true);
        assert_eq!(
            h.app.last_theme().get("UseAcrylic").to_json(),
            Some(json!(true))
        );

        // Every change has the accent settle and be sent 2 s later
        h.platform.clear();
        set(&h, json!({ "sleepAction": "none" }));
        set(&h, json!({ "sleepAction": "ps" }));
        advance(2100).await;
        assert_eq!(h.platform.window_messages("update-colors").len(), 1);
    });
}

#[test]
fn the_settings_window_gets_its_window_history_and_sorted_times() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        assert!(
            h.app
                .handle_ui_message("get-window-history", &Js::Undefined)
        );
        assert_eq!(h.platform.window_messages("window-history").len(), 1);

        set(
            &h,
            json!({ "adjustmentTimes": [
                { "time": "21:30", "brightness": 20 },
                { "time": "bad", "brightness": 1 },
                { "time": "7:05", "brightness": 80 },
                { "time": "12:00", "brightness": 100 }
            ] }),
        );
        h.app.settings_window_opened();
        let times: Vec<Value> = h
            .app
            .settings()
            .get("adjustmentTimes")
            .items()
            .iter()
            .map(|t| t.get("time").to_json().unwrap_or_default())
            .collect();
        // A time that doesn't parse goes last
        assert_eq!(
            times,
            [json!("7:05"), json!("12:00"), json!("21:30"), json!("bad")]
        );
        assert!(
            h.app
                .handle_ui_message("set-native-hotkey-recording", &Js::from(true))
        );
        h.app.settings_window_closed();
    });
}
