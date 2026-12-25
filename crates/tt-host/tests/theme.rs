//! The theme and accent colours (`getThemeRegistry`, `getTrayIconPath`,
//! `getAccentColors`, `handleAccentChange`, the theme listeners), on the
//! fake platform with paused time, and the accent maths against
//! fixtures/accent-colors.json (fixtures/gen/accent-colors.cjs).

mod common;

use common::*;
use serde_json::{Value, json};
use tt_core::taskbar::Edge;
use tt_host::shell::ThemeRegistry;
use tt_host::theme::accent_colors;
use tt_jsval::Js;

fn fixture(name: &str) -> Vec<Value> {
    let path = format!("{}/../../fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut value: Value = serde_json::from_str(&text).unwrap();
    match value["cases"].take() {
        Value::Array(cases) => cases,
        _ => panic!("{path}: no cases"),
    }
}

#[test]
fn accent_colours_match_the_color_library() {
    let cases = fixture("accent-colors");
    let palettes: Vec<Vec<(String, [u8; 3])>> = cases
        .iter()
        .filter(|c| c["kind"] == "palette")
        .map(|c| {
            c["palette"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| {
                    let rgb = |i: usize| entry[i].as_u64().unwrap() as u8;
                    (
                        entry[0].as_str().unwrap().to_owned(),
                        [rgb(1), rgb(2), rgb(3)],
                    )
                })
                .collect()
        })
        .collect();
    let mut checked = 0;
    for case in cases.iter().filter(|c| c["kind"] == "colors") {
        let accent = case["accent"].as_str();
        let palette = &palettes[case["palette"].as_u64().unwrap() as usize];
        let actual = accent_colors(accent, palette).to_json().unwrap();
        // Compared as text, so the keys' order counts too
        assert_eq!(
            actual.to_string(),
            case["colors"].to_string(),
            "accent {accent:?}, palette {}",
            case["palette"]
        );
        checked += 1;
    }
    assert!(checked > 500);
}

#[test]
fn an_accent_that_isnt_hex_falls_back_to_the_default() {
    assert_eq!(
        accent_colors(Some("zz78d7ff"), &[]).stringify(),
        accent_colors(None, &[]).stringify()
    );
}

fn registry(light: f64, transparency: f64, prevalence: Option<f64>) -> ThemeRegistry {
    ThemeRegistry {
        apps_use_light_theme: Some(light),
        enable_transparency: Some(transparency),
        system_uses_light_theme: Some(light),
        color_prevalence: prevalence,
    }
}

#[test]
fn the_theme_is_read_sent_and_kept() {
    run(|| async {
        let h = harness(Script::default(), json!({ "useAcrylic": true }));
        let shell = &h.platform.shell;
        *shell.theme.borrow_mut() = Some(registry(1.0, 1.0, None));
        shell.has_tray.set(true);
        started(&h).await;
        let themes = || h.platform.window_messages("theme-settings");

        // At start-up, before anything was kept
        assert_eq!(
            themes(),
            [json!({
                "AppsUseLightTheme": 1, "EnableTransparency": 1, "SystemUsesLightTheme": 1,
                "ColorPrevalence": null, "UseAcrylic": true
            })]
        );
        assert_eq!(h.app.last_theme().to_json().unwrap(), themes()[0]);
        assert_eq!(
            *shell.tray_icons.borrow(),
            [(true, "icon".to_owned())],
            "light icons for a light taskbar"
        );

        // The last theme goes first, then the new one
        h.platform.clear();
        *shell.theme.borrow_mut() = Some(registry(0.0, 0.0, Some(0.0)));
        h.app.get_theme_registry();
        let sent = themes();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0]["SystemUsesLightTheme"], 1);
        assert_eq!(sent[1]["SystemUsesLightTheme"], 0);
        assert_eq!(sent[1]["ColorPrevalence"], 0);
        assert!(!shell.tray_icons.borrow().last().unwrap().0);

        // The icon set follows the setting; anything else is the default
        for (icon, expected) in [("mdl2", "mdl2"), ("fluent", "fluent"), ("other", "icon")] {
            h.app.settings().put("icon", icon);
            h.app.get_theme_registry();
            assert_eq!(shell.tray_icons.borrow().last().unwrap().1, expected);
        }

        // An unreadable key sends what's left
        h.platform.clear();
        *shell.theme.borrow_mut() = None;
        h.app.get_theme_registry();
        assert_eq!(themes()[1], json!({ "UseAcrylic": true }));

        // Without a tray icon there is no icon to set
        shell.has_tray.set(false);
        let icons = shell.tray_icons.borrow().len();
        h.app.get_theme_registry();
        assert_eq!(shell.tray_icons.borrow().len(), icons);
    });
}

#[test]
fn color_prevalence_is_off_when_the_user_picked_a_theme() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        *h.platform.shell.theme.borrow_mut() = Some(registry(0.0, 1.0, Some(1.0)));
        started(&h).await;
        let prevalence = |theme: &str| {
            h.app.settings().put("theme", theme);
            h.app.get_theme_registry();
            h.app.last_theme().get("ColorPrevalence").to_json().unwrap()
        };
        assert_eq!(prevalence("default"), json!(1));
        assert_eq!(prevalence("dark"), json!(false));
        assert_eq!(prevalence("light"), json!(false));
        // `==`, so the case matters
        assert_eq!(prevalence("Dark"), json!(1));
        // Off in the registry stays a number
        *h.platform.shell.theme.borrow_mut() = Some(registry(0.0, 1.0, Some(0.0)));
        assert_eq!(prevalence("dark"), json!(0));
    });
}

#[test]
fn the_taskbar_position_is_kept_for_the_flyout() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        started(&h).await;
        assert_eq!(h.app.detected_taskbar().position, None);

        let mut bytes = vec![0u8; 48];
        bytes[8] = 3;
        bytes[12] = 1;
        bytes[20] = 48;
        *h.platform.shell.taskbar.borrow_mut() = Some(bytes.clone());
        h.app.get_theme_registry();
        let taskbar = h.app.detected_taskbar();
        assert_eq!(taskbar.position, Some(Edge::Top));
        assert_eq!(taskbar.height, Some(48.0));
        assert!(taskbar.auto_hide);

        // An edge outside 0-3 leaves the last one
        bytes[12] = 9;
        bytes[8] = 2;
        *h.platform.shell.taskbar.borrow_mut() = Some(bytes);
        h.app.get_theme_registry();
        let taskbar = h.app.detected_taskbar();
        assert_eq!(taskbar.position, Some(Edge::Top));
        assert!(!taskbar.auto_hide);
    });
}

#[test]
fn the_native_theme_follows_the_setting_or_windows() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        *h.platform.shell.theme.borrow_mut() = Some(registry(1.0, 1.0, None));
        started(&h).await;
        let shell = &h.platform.shell;
        assert_eq!(h.app.native_theme_source(), "system");

        h.app.get_settings();
        assert_eq!(*shell.native_themes.borrow(), ["light"]);
        h.app
            .write_settings(&Js::from_json(&json!({ "theme": "Dark" })), true, true);
        assert_eq!(h.app.native_theme_source(), "dark");
        h.app
            .write_settings(&Js::from_json(&json!({ "theme": "" })), true, true);
        assert_eq!(shell.native_themes.borrow().len(), 2, "no theme, no change");
    });
}

#[test]
fn accent_changes_wait_for_the_listeners_and_settle_for_2_s() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        *h.platform.shell.accent.borrow_mut() = Some("c30052ff".into());
        h.platform.shell.has_tray.set(true);
        started(&h).await;
        let colors = || h.platform.window_messages("update-colors");
        let a = &h.platform.automation;

        // Before addEventListeners has run, nothing listens
        h.app.theme_changed();
        advance(2500).await;
        assert!(colors().is_empty());

        advance(3000).await;
        assert!(h.app.st().events.listeners_attached);
        h.platform.clear();
        let icons = h.platform.shell.tray_icons.borrow().len();
        let mica = a.mica_sends.get();
        h.app.theme_changed();
        advance(1500).await;
        h.app.theme_changed();
        advance(1990).await;
        assert!(colors().is_empty(), "2 s after the last one");
        advance(20).await;
        assert_eq!(colors().len(), 1);
        assert_eq!(colors()[0]["accent"], "#CC0056", "lightened to 40%");
        assert_eq!(h.platform.window_messages("theme-settings").len(), 2);
        // The icon is set by the registry read and again after it
        assert_eq!(h.platform.shell.tray_icons.borrow().len(), icons + 2);
        assert_eq!(a.mica_sends.get(), mica);
        advance(100).await;
        assert_eq!(a.mica_sends.get(), mica + 1, "the wallpaper 100 ms later");

        // disableThemeChanges turns the listeners off
        h.app.settings().put("disableThemeChanges", true);
        h.app.theme_changed();
        advance(3000).await;
        assert_eq!(colors().len(), 1);
    });
}

#[test]
fn the_windows_ask_for_colours_and_settings() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        *h.platform.shell.accent.borrow_mut() = Some("107c10ff".into());
        *h.platform.shell.palette.borrow_mut() = vec![("accent".into(), [16, 124, 16])];
        started(&h).await;
        h.platform.clear();
        h.app.handle_ui_message("request-colors", &Js::Undefined);
        let colors = h.platform.window_messages("update-colors");
        assert_eq!(
            colors[0]["accent"],
            json!({ "r": 16, "g": 124, "b": 16, "hex": "#107c10" })
        );
        assert_eq!(colors[0]["lighter"], "#BBF6BB");

        h.platform.clear();
        h.app.handle_ui_message("request-settings", &Js::Undefined);
        assert_eq!(h.platform.window_messages("settings-updated").len(), 2);
        // processSettings sends the kept theme, then the registry read sends
        // it again and the new one
        assert_eq!(h.platform.window_messages("theme-settings").len(), 3);

        // Showing the flyout refreshes all of it
        h.platform.clear();
        h.app.toggle_tray_refresh();
        assert_eq!(h.platform.window_messages("update-colors").len(), 1);
        // Fix (plan section 11): the settings are sent, not processed again
        // (which sent them twice)
        assert_eq!(h.platform.window_messages("settings-updated").len(), 1);
        assert_eq!(h.platform.window_messages("latest-version").len(), 0);
        h.app.st().shell.latest_version = Js::from_json(&json!({ "version": "v9.0.0" }));
        h.app.toggle_tray_refresh();
        assert_eq!(h.platform.window_messages("latest-version").len(), 1);
    });
}
