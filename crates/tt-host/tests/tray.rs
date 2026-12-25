//! The tray icon's menu, clicks, mouse-over and scrolling, and the global
//! mouse hook (`createTray`, `setTrayMenu`, `enableMouseEvents`,
//! `pauseMouseEvents`, `willPauseMouseEvents`), on the fake platform with
//! paused time.

mod common;

use common::*;
use serde_json::{Value, json};
use tt_host::events::PanelState;
use tt_host::shell::TrayMenuItem;
use tt_host::tray::ids;
use tt_jsval::Js;

/// The menu labels, in a language file the host reads at start-up.
fn write_labels(h: &Harness) {
    let labels = json!({
        "GENERIC_PAUSE_TOD": "Pause time adjustments",
        "GENERIC_PAUSE_IDLE": "Pause idle detection",
        "SETTINGS_PROFILES_TITLE": "Profiles",
        "GENERIC_REFRESH_DISPLAYS": "Refresh",
        "GENERIC_SETTINGS": "Settings",
        "GENERIC_QUIT": "Quit",
    });
    std::fs::write(h.dir.join("en.json"), labels.to_string()).unwrap();
}

/// A started host with the menu labels and a tray icon.
async fn with_tray(settings: Value) -> Harness {
    let h = harness(Script::default(), settings);
    write_labels(&h);
    h.platform.shell.has_tray.set(true);
    started(&h).await;
    h
}

/// The menu as short text: `[x] label` for a checkbox (`[ ]` unchecked),
/// `label` for an item, `---` for a separator, `label > (...)` for a submenu.
fn shape(items: &[TrayMenuItem]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            TrayMenuItem::Item { label, .. } => label.clone(),
            TrayMenuItem::Check { label, checked, .. } => {
                format!("[{}] {label}", if *checked { "x" } else { " " })
            }
            TrayMenuItem::Separator => "---".into(),
            TrayMenuItem::Submenu { label, items } => {
                format!("{label} > ({})", shape(items).join(", "))
            }
        })
        .collect()
}

fn set(h: &Harness, settings: Value) {
    h.app.write_settings(&Js::from_json(&settings), true, true);
}

fn adjustment_times() -> Value {
    json!([{ "time": "21:00", "brightness": 20, "monitors": {}, "useSunCalc": false }])
}

fn profile(name: &str, show_in_menu: bool, set_brightness: bool) -> Value {
    json!({
        "uuid": name, "name": name, "showInMenu": show_in_menu, "setBrightness": set_brightness,
        "monitors": { id("UID1"): 30 }, "overlayType": "normal", "path": "", "type": "exe",
    })
}

const DEBUG: &str = "DEBUG > (RESTART PANEL, RECREATE TRAY, MINIMIZE PANEL, HIDE PANEL, OPACITY 0, OPACITY 1, DO CURRENT TOD, REMOVE ACRYLIC, PAUSE MOUSE, LAST ACTIVE WIN)";

#[test]
fn the_menu_follows_the_settings() {
    run(|| async {
        let h = with_tray(json!({})).await;
        let menu = || shape(&h.app.tray_menu());
        assert_eq!(menu(), ["Refresh", "Settings", "---", "Quit"]);

        set(&h, json!({ "adjustmentTimes": adjustment_times() }));
        assert_eq!(
            menu(),
            [
                "[ ] Pause time adjustments",
                "---",
                "Refresh",
                "Settings",
                "---",
                "Quit"
            ]
        );

        set(&h, json!({ "detectIdleTimeEnabled": true }));
        assert_eq!(
            menu(),
            [
                "[ ] Pause time adjustments",
                "[ ] Pause idle detection",
                "---",
                "Refresh",
                "Settings",
                "---",
                "Quit"
            ]
        );

        set(&h, json!({ "adjustmentTimes": [] }));
        assert_eq!(
            menu(),
            [
                "[ ] Pause idle detection",
                "---",
                "Refresh",
                "Settings",
                "---",
                "Quit"
            ]
        );

        // Only profiles shown in the menu that set brightness
        set(
            &h,
            json!({ "detectIdleTimeEnabled": false, "profiles": [
                profile("Hidden", false, true),
                profile("Work", true, true),
                profile("No brightness", true, false),
                profile("Games", true, true),
            ] }),
        );
        assert_eq!(
            menu(),
            [
                "Profiles > (Work, Games)",
                "Refresh",
                "Settings",
                "---",
                "Quit"
            ]
        );
        set(&h, json!({ "profiles": [profile("Hidden", false, true)] }));
        assert_eq!(menu(), ["Refresh", "Settings", "---", "Quit"]);

        set(&h, json!({ "isDev": true }));
        assert_eq!(menu(), ["Refresh", "Settings", "---", DEBUG, "Quit"]);
    });
}

#[test]
fn every_combination_keeps_the_order_and_the_separator_rule() {
    run(|| async {
        let h = with_tray(json!({})).await;
        for bits in 0..16 {
            let times = bits & 1 != 0;
            let idle = bits & 2 != 0;
            let profiles = bits & 4 != 0;
            let dev = bits & 8 != 0;
            set(
                &h,
                json!({
                    "adjustmentTimes": if times { adjustment_times() } else { json!([]) },
                    "detectIdleTimeEnabled": idle,
                    "profiles": if profiles { json!([profile("Work", true, true)]) } else { json!([]) },
                    "isDev": dev,
                }),
            );
            let mut expected = Vec::new();
            if times {
                expected.push("[ ] Pause time adjustments".to_owned());
            }
            if idle {
                expected.push("[ ] Pause idle detection".to_owned());
            }
            if profiles {
                expected.push("Profiles > (Work)".to_owned());
            }
            if times || idle {
                expected.push("---".to_owned());
            }
            expected.extend(["Refresh", "Settings", "---"].map(String::from));
            if dev {
                expected.push(DEBUG.to_owned());
            }
            expected.push("Quit".to_owned());
            assert_eq!(shape(&h.app.tray_menu()), expected, "case {bits}");
        }
    });
}

#[test]
fn the_pause_toggles_flip_temp_settings_and_show_their_check() {
    run(|| async {
        let h = with_tray(json!({
            "adjustmentTimes": adjustment_times(),
            "detectIdleTimeEnabled": true,
        }))
        .await;
        h.platform.shell.menus.borrow_mut().clear();

        assert!(h.app.tray_menu_command(ids::PAUSE_TIME_ADJUSTMENTS));
        assert!(h.app.temp_settings().pause_time_adjustments);
        assert!(!h.app.temp_settings().pause_idle_detection);
        let menus = h.platform.shell.menus.borrow().clone();
        assert_eq!(menus.len(), 1, "the menu is rebuilt");
        assert_eq!(shape(&menus[0])[0], "[x] Pause time adjustments");

        assert!(h.app.tray_menu_command(ids::PAUSE_IDLE_DETECTION));
        assert!(h.app.temp_settings().pause_idle_detection);
        // A menu rebuilt for a settings change keeps the checks
        set(&h, json!({ "language": "en" }));
        let last = h.platform.shell.menus.borrow().last().cloned().unwrap();
        assert_eq!(
            shape(&last)[..2],
            ["[x] Pause time adjustments", "[x] Pause idle detection"]
        );

        assert!(h.app.tray_menu_command(ids::PAUSE_TIME_ADJUSTMENTS));
        assert!(!h.app.temp_settings().pause_time_adjustments);
        // Paused time adjustments stop the schedule
        assert!(h.app.tray_menu_command(ids::PAUSE_TIME_ADJUSTMENTS));
        assert!(h.app.apply_current_adjustment_event(true, true).is_none());
    });
}

#[test]
fn menu_commands_run_their_actions() {
    run(|| async {
        let h = harness(
            Script::default(),
            json!({
                "checkTimeAtStartup": false,
                "adjustmentTimeSpeed": "instant",
                "adjustmentTimes": [
                    { "time": "21:00", "brightness": 20, "monitors": {}, "useSunCalc": false },
                    { "time": "6:00", "brightness": 80, "monitors": {}, "useSunCalc": false }
                ],
                "profiles": [profile("Work", true, true)],
            }),
        );
        write_labels(&h);
        h.platform.shell.has_tray.set(true);
        started(&h).await;
        h.app.set_tray_menu();
        h.platform.clear();

        // Refresh displays: a full refresh, past the rate limit
        assert!(h.app.tray_menu_command(ids::REFRESH_DISPLAYS));
        advance(1000).await;
        assert_eq!(h.platform.sent("refreshMonitors").len(), 1);

        assert!(h.app.tray_menu_command(ids::SETTINGS));
        assert_eq!(h.platform.events.settings_windows.get(), 1);

        // The profile item sets the profile's brightness
        assert!(h.app.tray_menu_command(ids::PROFILE_FIRST));
        advance(1000).await;
        assert_eq!(
            h.app.monitors().get("UID1").get("brightness").to_number(),
            30.0
        );
        assert!(
            !h.app.tray_menu_command(ids::PROFILE_FIRST + 1),
            "no such profile"
        );

        // The debug items the core runs
        assert!(h.app.tray_menu_command(ids::DEBUG_RESTART_PANEL));
        assert_eq!(*h.platform.events.restarted_panels.borrow(), [false]);
        assert!(h.app.tray_menu_command(ids::DEBUG_RECREATE_TRAY));
        assert_eq!(h.platform.events.recreated_trays.get(), 1);
        assert!(h.app.tray_menu_command(ids::DEBUG_CURRENT_TIME_OF_DAY));
        advance(1000).await;
        assert_eq!(
            h.app.monitors().get("UID1").get("brightness").to_number(),
            20.0,
            "the current time-of-day event, forced"
        );
        assert!(h.app.tray_menu_command(ids::DEBUG_PAUSE_MOUSE));

        // The window items are the shell's
        for id in [
            ids::DEBUG_MINIMIZE_PANEL,
            ids::DEBUG_HIDE_PANEL,
            ids::DEBUG_OPACITY_0,
            ids::DEBUG_OPACITY_1,
            ids::DEBUG_REMOVE_ACRYLIC,
            ids::DEBUG_LAST_ACTIVE_WINDOW,
            999,
        ] {
            assert!(!h.app.tray_menu_command(id), "{id}");
        }

        assert_eq!(h.platform.shell.quits.get(), 0);
        assert!(h.app.tray_menu_command(ids::QUIT));
        assert_eq!(h.platform.shell.quits.get(), 1);
    });
}

#[test]
fn a_click_toggles_the_flyout_and_a_new_icon_gets_its_menu() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        write_labels(&h);
        started(&h).await;
        // Without a tray icon there is nothing to give a menu to
        h.app.set_tray_menu();
        assert!(h.platform.shell.menus.borrow().is_empty());

        h.app.tray_clicked();
        assert_eq!(*h.platform.events.tray_toggles.borrow(), [(true, false)]);

        h.platform.shell.has_tray.set(true);
        h.app.tray_created();
        assert_eq!(*h.platform.shell.tooltips.borrow(), ["Twinkle Tray"]);
        assert_eq!(
            *h.platform.shell.tray_icons.borrow(),
            [(false, "icon".to_owned())]
        );
        let menus = h.platform.shell.menus.borrow().clone();
        assert_eq!(shape(&menus[0]), ["Refresh", "Settings", "---", "Quit"]);
    });
}

#[test]
fn mouse_moves_over_the_tray_are_throttled_to_500_ms() {
    run(|| async {
        let h = with_tray(json!({})).await;
        h.app.tray_created();
        let unsleeps = || h.platform.window_messages("panel-unsleep").len();

        // The throttle starts when the icon is created
        h.app.tray_mouse_move();
        assert_eq!(unsleeps(), 0);
        advance(500).await;
        h.app.tray_mouse_move();
        assert_eq!(unsleeps(), 1);
        advance(499).await;
        h.app.tray_mouse_move();
        assert_eq!(unsleeps(), 1);
        advance(1).await;
        h.app.tray_mouse_move();
        assert_eq!(unsleeps(), 2);
    });
}

#[test]
fn mouse_over_the_tray_watches_the_wheel_for_10_s() {
    run(|| async {
        let h = with_tray(json!({})).await;
        h.platform.shell.mouse_hook_works.set(true);
        let paused = || h.platform.automation.mouse_paused.borrow().clone();
        // 5 s after start-up, the hook starts paused
        advance(5000).await;
        assert_eq!(h.platform.shell.mouse_hook_starts.get(), 1);
        assert_eq!(paused(), [true]);

        h.app.tray_mouse_move();
        assert_eq!(paused(), [true, false]);
        advance(9990).await;
        assert_eq!(paused(), [true, false]);
        // Moving again before then starts the 10 s again
        advance(5).await;
        h.app.tray_mouse_move();
        assert_eq!(paused(), [true, false], "already running");
        advance(9990).await;
        assert_eq!(paused(), [true, false]);
        advance(20).await;
        assert_eq!(paused(), [true, false, true]);

        // Without the scroll shortcut there's nothing to watch
        h.app.write_settings(
            &Js::from_json(&json!({ "scrollShortcut": false })),
            true,
            true,
        );
        advance(1000).await;
        h.app.tray_mouse_move();
        advance(11000).await;
        assert_eq!(paused(), [true, false, true]);
        assert!(h.platform.window_messages("panel-unsleep").len() >= 3);
    });
}

#[test]
fn the_wheel_over_the_tray_changes_brightness() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        h.platform.shell.mouse_hook_works.set(true);
        h.platform.automation.has_panel_window.set(true);
        started(&h).await;
        advance(5000).await;
        let a = &h.platform.automation;
        let level = || h.app.monitors().get("UID1").get("brightness").to_number();

        // Two notches up at the default 2 per notch
        h.app.tray_scroll(2.0);
        assert_eq!(level(), 54.0);
        assert!(h.app.st().paused_monitor_updates.is_some());
        assert!(h.app.st().has_recently_interacted.is_some());
        // The panel isn't open, so the overlay shows
        assert_eq!(a.overlay_shows.borrow().len(), 1);
        // A fraction of a notch rounds as Math.round does
        h.app.tray_scroll(-0.5);
        assert_eq!(level(), 54.0);
        h.app.tray_scroll(-1.5);
        assert_eq!(level(), 52.0);

        set(
            &h,
            json!({ "invertScroll": true, "scrollShortcutAmount": 5 }),
        );
        h.app.tray_scroll(1.0);
        assert_eq!(level(), 47.0);

        // The overlay hides 3 s after the last turn, pausing the hook
        h.platform.events.panel_state.set(PanelState::Visible);
        advance(4000).await;
        assert_eq!(a.mouse_paused.borrow().last(), Some(&true));

        // With the panel open, no overlay; the hook pauses 10 s after the
        // last turn
        let shows = a.overlay_shows.borrow().len();
        a.mouse_paused.borrow_mut().clear();
        h.app.tray_mouse_move();
        assert_eq!(*a.mouse_paused.borrow(), [false]);
        advance(5000).await;
        // (The mouse-over's eager update read the displays again)
        let before = level();
        h.app.tray_scroll(-1.0);
        assert_eq!(level(), before + 5.0, "inverted");
        assert_eq!(a.overlay_shows.borrow().len(), shows);
        advance(9000).await;
        assert_eq!(*a.mouse_paused.borrow(), [false]);
        advance(1500).await;
        assert_eq!(*a.mouse_paused.borrow(), [false, true]);

        set(&h, json!({ "scrollShortcut": false }));
        let before = level();
        h.app.tray_scroll(1.0);
        assert_eq!(level(), before, "the scroll shortcut is off");
    });
}

#[test]
fn the_mouse_hook_starts_once_unless_disabled() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        let shell = &h.platform.shell;
        let paused = || h.platform.automation.mouse_paused.borrow().clone();

        // A hook that won't start: pausing has nothing to pause
        advance(5000).await;
        assert_eq!(shell.mouse_hook_starts.get(), 1);
        h.app.pause_mouse_events(false);
        assert!(paused().is_empty());
        assert!(!h.app.enable_mouse_events(), "only once");
        assert_eq!(shell.mouse_hook_starts.get(), 1);

        // disableMouseEvents keeps it off
        let h = harness(Script::default(), json!({ "disableMouseEvents": true }));
        h.platform.shell.mouse_hook_works.set(true);
        started(&h).await;
        advance(5000).await;
        assert_eq!(h.platform.shell.mouse_hook_starts.get(), 0);
        assert!(!h.app.enable_mouse_events());

        // A running hook is told only about changes
        let h = harness(Script::default(), json!({}));
        h.platform.shell.mouse_hook_works.set(true);
        assert!(h.app.enable_mouse_events());
        let paused = || h.platform.automation.mouse_paused.borrow().clone();
        h.app.pause_mouse_events(false);
        assert!(paused().is_empty(), "it starts running");
        h.app.pause_mouse_events(true);
        h.app.pause_mouse_events(true);
        assert_eq!(paused(), [true]);
        // A pause that was waiting is called off by a resume
        h.app.pause_mouse_events(false);
        h.app.will_pause_mouse_events(10000.0);
        h.app.pause_mouse_events(false);
        advance(11000).await;
        assert_eq!(paused(), [true, false]);
        // The debug item pauses it
        assert!(h.app.tray_menu_command(ids::DEBUG_PAUSE_MOUSE));
        assert_eq!(paused(), [true, false, true]);
    });
}

#[test]
fn the_tray_percentage_counts_a_studio_display() {
    run(|| async {
        let h = with_tray(json!({})).await;
        let studio = json!({ "id": "studio", "type": "studio-display", "brightness": 90 });
        h.app.monitors().put("studio", Js::from_json(&studio));
        h.platform.shell.tooltips.borrow_mut().clear();
        h.app.set_tray_percent();
        // Fix (plan section 11): (50 + 90) / 2; it was 50
        assert_eq!(*h.platform.shell.tooltips.borrow(), ["Twinkle Tray (70%)"]);
    });
}
