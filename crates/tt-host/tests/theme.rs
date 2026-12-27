//! The theme and accent colours (`getThemeRegistry`, `getTrayIconPath`,
//! `getAccentColors`, `handleAccentChange`, the theme listeners), on the
//! fake platform with paused time.

mod common;

use common::*;
use serde_json::json;
use tt_host::shell::ThemeRegistry;
use tt_host::theme::accent_colors;
use tt_jsval::Js;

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
fn accent_changes_wait_for_the_listeners_and_settle_for_2_s() {
    run(|| async {
        let h = harness(Script::default(), json!({}));
        *h.platform.shell.accent.borrow_mut() = Some("c30052ff".into());
        h.platform.shell.has_tray.set(true);
        started(&h).await;
        let colors = || h.platform.window_messages("update-colors");

        // Before addEventListeners has run, nothing listens
        h.app.theme_changed();
        advance(2500).await;
        assert!(colors().is_empty());

        advance(3000).await;
        assert!(h.app.st().events.listeners_attached);
        h.platform.clear();
        let icons = h.platform.shell.tray_icons.borrow().len();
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
        assert_eq!(colors[0]["medium"], "#1CD91C");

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
