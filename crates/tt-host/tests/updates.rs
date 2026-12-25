//! App updates (`checkForUpdates`, `getLatestUpdate`, `runUpdate` and the
//! update messages), on the fake platform with paused time. The fake clock
//! starts at 2023-11-14 22:13:20 UTC, in UTC.

mod common;

use common::*;
use serde_json::{Value, json};
use tt_host::shell::HttpResponse;
use tt_host::updates::RELEASES_URL;
use tt_jsval::Js;

fn release(tag: &str, prerelease: bool, size: u64) -> Value {
    json!({
        "tag_name": tag,
        "prerelease": prerelease,
        "html_url": format!("https://example.test/releases/{tag}"),
        "body": format!("Changes in {tag}"),
        "assets": [{ "browser_download_url": format!("https://example.test/{tag}.exe"), "size": size }],
    })
}

/// GitHub's answer, newest first.
fn releases() -> Value {
    json!([
        release("v1.19.0-beta1", true, 2000),
        release("v1.18.2", false, 1000),
        release("v1.18.0", false, 900),
        release("v1.17.0", false, 800),
    ])
}

fn answer(h: &Harness, status: u16, body: &str) {
    *h.platform.shell.get_reply.borrow_mut() = Some(HttpResponse {
        status,
        body: body.to_owned(),
    });
}

fn offered(h: &Harness) -> Vec<Value> {
    h.platform.window_messages("latest-version")
}

fn gets(h: &Harness) -> usize {
    h.platform.shell.gets.borrow().len()
}

#[test]
fn updates_are_checked_once_a_day_unless_forced() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        answer(&h, 200, &releases().to_string());
        started(&h).await;

        // The minute tick checks
        advance(65_000).await;
        assert_eq!(*h.platform.shell.gets.borrow(), [RELEASES_URL]);
        assert_eq!(offered(&h).len(), 1);

        // ...once a day
        assert!(!h.app.check_for_updates(false));
        advance(60 * 60_000).await;
        assert_eq!(gets(&h), 1);
        // The first tick after midnight checks again
        advance(60 * 60_000).await;
        assert_eq!(gets(&h), 2);

        // Forced, any time
        assert!(h.app.check_for_updates(true));
        assert_eq!(gets(&h), 3);

        // With the setting off, only forced checks run
        h.app.write_settings(
            &Js::from_json(&json!({ "checkForUpdates": false })),
            true,
            true,
        );
        assert_eq!(offered(&h).last(), Some(&json!(false)), "the notice goes");
        assert_eq!(h.app.latest_version().to_json(), Some(json!(false)));
        advance(24 * 60 * 60_000).await;
        assert_eq!(gets(&h), 3);
        // Turned back on, the next tick checks even on a day already checked
        h.app.write_settings(
            &Js::from_json(&json!({ "checkForUpdates": true })),
            true,
            true,
        );
        h.app.check_for_updates(true);
        let before = gets(&h);
        advance(61_000).await;
        assert_eq!(gets(&h), before, "forced checks count for the day");
        h.app.write_settings(
            &Js::from_json(&json!({ "checkForUpdates": true })),
            true,
            true,
        );
        advance(61_000).await;
        assert_eq!(gets(&h), before + 1);
    });
}

#[test]
fn the_newest_release_for_the_branch_is_offered() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        answer(&h, 200, &releases().to_string());
        started(&h).await;

        // master skips prereleases
        h.app.check_for_updates(false);
        advance(100).await;
        assert_eq!(
            offered(&h),
            [json!({
                "releaseURL": "https://example.test/releases/v1.18.2",
                "version": "v1.18.2",
                "downloadURL": "https://example.test/v1.18.2.exe",
                "filesize": 1000,
                "changelog": "Changes in v1.18.2",
                "show": true,
                "error": false,
            })]
        );

        // The beta branch takes them
        h.platform.clear();
        h.app.settings().put("branch", "beta");
        h.app.check_for_updates(true);
        advance(100).await;
        assert_eq!(offered(&h)[0]["version"], "v1.19.0-beta1");
        assert_eq!(
            offered(&h)[0]["show"],
            false,
            "forced checks don't raise it"
        );

        // Older versions are skipped, and this version isn't offered
        h.platform.clear();
        let old = json!([release("v1.17.0", false, 1), release("v1.18.0", false, 1)]);
        answer(&h, 200, &json!([release("v1.17.0", false, 1)]).to_string());
        h.app.check_for_updates(true);
        advance(100).await;
        assert!(offered(&h).is_empty());
        answer(&h, 200, &old.to_string());
        h.app.check_for_updates(true);
        advance(100).await;
        assert!(offered(&h).is_empty());
        assert_eq!(
            h.app.latest_version().get("version").to_js_string(),
            "v1.18.0"
        );
    });
}

#[test]
fn a_dismissed_version_is_offered_only_when_forced() {
    run(|| async {
        let h = harness(Script::default(), json!({ "dismissedUpdate": "v1.18.2" }));
        answer(&h, 200, &releases().to_string());
        started(&h).await;
        h.app.check_for_updates(false);
        advance(100).await;
        assert!(offered(&h).is_empty());
        h.app.handle_ui_message("check-for-updates", &Js::Undefined);
        advance(100).await;
        // The button sends the current notice, then the check's
        assert_eq!(offered(&h).len(), 2);
        assert_eq!(offered(&h)[1]["version"], "v1.18.2");

        // A new branch clears the dismissal and checks again
        h.platform.clear();
        h.app
            .write_settings(&Js::from_json(&json!({ "branch": "master" })), true, true);
        assert_eq!(
            h.app.settings().get("dismissedUpdate").to_json(),
            Some(json!(false))
        );
        advance(100).await;
        assert_eq!(offered(&h)[0]["show"], true);

        // Ignoring and clearing hide the notice
        h.platform.clear();
        h.app
            .handle_ui_message("ignore-update", &Js::from("v1.18.2"));
        assert_eq!(
            h.app.settings().get("dismissedUpdate").to_js_string(),
            "v1.18.2"
        );
        assert_eq!(offered(&h)[0]["show"], false);
        h.app.latest_version().put("show", true);
        h.app.handle_ui_message("clear-update", &Js::Undefined);
        assert_eq!(offered(&h)[1]["show"], false);
    });
}

#[test]
fn portable_and_store_builds_never_check() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        answer(&h, 200, &releases().to_string());
        started(&h).await;
        h.platform.shell.portable.set(true);
        assert!(!h.app.check_for_updates(true));
        h.platform.shell.portable.set(false);
        h.platform.automation.appx.set(true);
        assert!(!h.app.check_for_updates(true));
        advance(70_000).await;
        assert_eq!(gets(&h), 0);
    });
}

#[test]
fn network_errors_and_odd_answers_offer_nothing() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let check = || async {
            h.app.check_for_updates(true);
            advance(100).await;
        };
        // Offline
        check().await;
        // Not JSON, GitHub's rate-limit message, a release without a download
        answer(&h, 502, "<html>Bad gateway</html>");
        check().await;
        answer(&h, 403, r#"{"message":"API rate limit exceeded"}"#);
        check().await;
        let mut no_assets = release("v1.19.0", false, 1);
        no_assets["assets"] = json!([]);
        answer(&h, 200, &json!([no_assets]).to_string());
        check().await;
        assert_eq!(gets(&h), 4);
        assert!(offered(&h).is_empty());
        assert_eq!(h.app.latest_version().to_json(), Some(json!(false)));
    });
}

/// A host that has found v1.18.2 (1000 bytes) and shows it.
async fn found_update() -> Harness {
    let h = harness(Script::default(), json!({}));
    answer(&h, 200, &releases().to_string());
    started(&h).await;
    h.app.check_for_updates(false);
    advance(100).await;
    h
}

fn get_update(h: &Harness) {
    let version = offered(h).last().cloned().unwrap();
    h.platform.clear();
    h.app
        .handle_ui_message("get-update", &Js::from_json(&version));
}

#[test]
fn the_download_reports_progress_then_runs_the_installer() {
    run(|| async {
        let h = found_update().await;
        *h.platform.shell.download_chunks.borrow_mut() = vec![5; 200];
        get_update(&h);
        assert_eq!(offered(&h)[0]["downloading"], true);
        assert_eq!(
            *h.platform.shell.downloads.borrow(),
            [(
                "https://example.test/v1.18.2.exe".to_owned(),
                h.dir.join("update.exe")
            )]
        );

        advance(2100).await;
        // Every 1%, the first chunk, and the last
        let progress: Vec<f64> = h
            .platform
            .window_messages("updateProgress")
            .iter()
            .map(|p| p.as_f64().unwrap())
            .collect();
        assert_eq!(progress, (0..=100).map(f64::from).collect::<Vec<_>>());
        assert!(h.platform.shell.installers.borrow().is_empty());

        // 1.25 s after it's saved, the installer starts and the app quits
        advance(1300).await;
        assert_eq!(
            *h.platform.shell.installers.borrow(),
            [h.dir.join("update.exe")]
        );
        assert_eq!(h.platform.shell.quits.get(), 1);
    });
}

#[test]
fn a_failed_download_brings_the_notice_back() {
    run(|| async {
        let h = found_update().await;
        let shell = &h.platform.shell;
        *shell.download_error.borrow_mut() = Some("Update download failed with HTTP 404".into());
        get_update(&h);
        advance(100).await;
        let last = offered(&h).last().cloned().unwrap();
        assert_eq!(last["show"], true);
        assert_eq!(last["downloading"], false);

        // A download that stops short isn't run
        *shell.download_error.borrow_mut() = None;
        *shell.download_chunks.borrow_mut() = vec![100; 9];
        get_update(&h);
        advance(5000).await;
        let last = offered(&h).last().cloned().unwrap();
        assert_eq!(last["show"], true);
        assert_eq!(last["downloading"], false);
        assert!(shell.installers.borrow().is_empty());
        assert_eq!(shell.quits.get(), 0);
    });
}

#[test]
fn running_the_update_checks_the_file_first() {
    run(|| async {
        let h = found_update().await;
        let shell = &h.platform.shell;
        let path = h.dir.join("update.exe");
        let expect_error = |h: &Harness| {
            let last = offered(h).last().cloned().unwrap();
            assert_eq!(last["show"], true);
            assert_eq!(last["error"], true);
        };

        // No file
        assert!(!h.app.run_update(&Js::Num(1000.0)));
        expect_error(&h);

        // The wrong size: deleted
        std::fs::write(&path, vec![0u8; 500]).unwrap();
        h.platform.clear();
        assert!(!h.app.run_update(&Js::Num(1000.0)));
        expect_error(&h);
        assert!(!path.exists());

        // The installer won't start (or isn't signed by the publisher)
        std::fs::write(&path, vec![0u8; 1000]).unwrap();
        *shell.installer_error.borrow_mut() = Some("The signature doesn't match".into());
        h.platform.clear();
        assert!(!h.app.run_update(&Js::Num(1000.0)));
        expect_error(&h);
        assert_eq!(shell.quits.get(), 0, "the app keeps running");

        // No expected size: any file runs
        *shell.installer_error.borrow_mut() = None;
        std::fs::write(&path, vec![0u8; 3]).unwrap();
        assert!(h.app.run_update(&Js::Bool(false)));
        assert_eq!(shell.quits.get(), 1);
        assert_eq!(shell.installers.borrow().len(), 2);
    });
}

#[test]
fn the_update_must_match_githubs_checksum() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        let mut newest = release("v1.18.2", false, 1000);
        // SHA-256 of 1000 zero bytes, as GitHub writes it
        newest["assets"][0]["digest"] =
            json!("sha256:541B3E9DAA09B20BF85FA273E5CBD3E80185AA4EC298E765DB87742B70138A53");
        answer(&h, 200, &json!([newest]).to_string());
        started(&h).await;
        h.app.check_for_updates(false);
        advance(100).await;
        assert_eq!(
            offered(&h).last().unwrap()["sha256"],
            "541b3e9daa09b20bf85fa273e5cbd3e80185aa4ec298e765db87742b70138a53"
        );
        let shell = &h.platform.shell;
        let path = h.dir.join("update.exe");

        // The right size but other bytes: deleted, not run
        std::fs::write(&path, vec![1u8; 1000]).unwrap();
        assert!(!h.app.run_update(&Js::Num(1000.0)));
        assert!(!path.exists());
        assert!(shell.installers.borrow().is_empty());
        assert_eq!(offered(&h).last().unwrap()["error"], true);

        std::fs::write(&path, vec![0u8; 1000]).unwrap();
        assert!(h.app.run_update(&Js::Num(1000.0)));
        assert_eq!(shell.installers.borrow().len(), 1);
    });
}

#[test]
fn a_release_without_a_checksum_offers_none() {
    run(|| async {
        let h = found_update().await;
        let latest = offered(&h).last().cloned().unwrap();
        assert!(latest.get("sha256").is_none(), "{latest}");
    });
}
