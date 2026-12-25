//! The Hotkeys & Shortcuts page with hotkeys and profiles from real
//! settings files, every card open, captured a screen at a time down the page.
//!
//! ```text
//! cargo run -p tt-ui --example settings_hotkeys     every style and scene, captured
//! ```
//!
//! Captures go to `target/tt-ui-shots/settings-hotkeys` as
//! `<style>-<scene>-<n>.bmp`, `n` counting screens down the page. Scenes: `hotkeys` (the hotkeys of the v1.15
//! settings fixture, plus a cycle, a VCP code and a brightness key) and
//! `profiles` (no hotkeys, two profiles).

// The panel example uses `crop`; this one captures the whole window
#[allow(dead_code)]
#[path = "support/capture.rs"]
mod capture;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{Bounds, WindowBounds, WindowOptions, point, px};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use tt_ui::settings::{self, AppInfo, Page, SettingsOptions, SettingsWindow};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

#[derive(Clone, Copy)]
struct Style {
    name: &'static str,
    win11: bool,
    dark: bool,
}

const STYLES: [Style; 4] = [
    Style {
        name: "win11-dark",
        win11: true,
        dark: true,
    },
    Style {
        name: "win11-light",
        win11: true,
        dark: false,
    },
    Style {
        name: "win10-dark",
        win11: false,
        dark: true,
    },
    Style {
        name: "win10-light",
        win11: false,
        dark: false,
    },
];

fn monitors() -> Value {
    json!({
        "4&2b1&0&UID8388688": {
            "id": "\\\\?\\DISPLAY#BOE0900#4&2b1&0&UID8388688", "key": "4&2b1&0&UID8388688",
            "num": 0, "brightness": 64, "type": "wmi", "min": 0, "max": 100, "order": 1,
            "hwid": ["\\\\?\\DISPLAY", "BOE0900", "4&2b1&0&UID8388688"], "name": "Built-in Display",
            "features": {}, "hdr": "unsupported"
        },
        "5&7a9822e&1&UID4353": {
            "id": "\\\\?\\DISPLAY#DELA0FF#5&7a9822e&1&UID4353", "key": "5&7a9822e&1&UID4353",
            "num": 1, "brightness": 41.6, "type": "ddcci", "brightnessType": 16, "min": 0, "max": 100,
            "order": 0, "hwid": ["\\\\?\\DISPLAY", "DELA0FF", "5&7a9822e&1&UID4353"],
            "name": "DELL U2723QE", "features": { "0x10": [41, 100], "0x12": [70, 100] },
            "hdr": "unsupported", "ddcciSupported": true
        },
        "5&7a9822e&1&UID4355": {
            "id": "\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355", "key": "5&7a9822e&1&UID4355",
            "num": 2, "brightness": 24, "type": "ddcci", "brightnessType": 16, "min": 0, "max": 100,
            "hwid": ["\\\\?\\DISPLAY", "GSM7707", "5&7a9822e&1&UID4355"],
            "name": "LG HDR 4K", "features": { "0x10": [24, 100] }, "hdr": "active"
        }
    })
}

fn settings(style: Style, scene: &str) -> Value {
    let mut settings = json!({
        "isWin11": style.win11,
        "enableSunValley": style.win11,
        "theme": "default",
        "language": "system",
        "openAtLogin": true,
        "brightnessAtStartup": true,
        "updateInterval": 500,
        "ddcPowerOffValue": 5,
        "getDDCBrightnessUpdates": false,
        "useAcrylic": true,
        "checkForUpdates": true,
        "adjustmentTimeAnimate": false,
        "hotkeysBreakLinkedLevels": true,
        "isDev": false,
        "names": { "\\\\?\\DISPLAY#DELA0FF#5&7a9822e&1&UID4353": "Desk" },
        "adjustmentTimes": [
            { "time": "07:30", "brightness": 70, "monitors": {} },
            { "time": "21:00", "brightness": 30, "monitors": {} }
        ],
        "lightSensor": { "enabled": true, "active": "windows", "sensors": {}, "monitorSettings": {} },
        "scrollShortcut": true, "scrollShortcutAmount": 2, "invertScroll": false,
        "sleepAction": "ps_ddcci",
    });
    if scene == "hotkeys" {
        settings["hotkeys"] = json!([
            { "accelerator": "Ctrl+Alt+Up", "id": "uuid-3", "active": true, "actions": [
                { "monitors": {}, "target": "brightness", "values": [0], "value": 5, "allMonitors": true, "type": "offset" }
            ] },
            { "accelerator": "Ctrl+Alt+Down", "id": "uuid-4", "actions": [
                { "monitors": { "\\\\?\\DISPLAY#DELA0FF#5&7a9822e&1&UID4353": true }, "target": "brightness", "values": [0], "value": -5, "allMonitors": false, "type": "offset" },
                { "monitors": {}, "target": "0x60", "values": [0], "value": "15", "allMonitors": false, "type": "set" }
            ] },
            { "accelerator": "Ctrl+Alt+O", "id": "uuid-5", "actions": [
                { "monitors": {}, "target": "brightness", "values": [0], "value": 0, "allMonitors": false, "type": "off" }
            ] },
            { "accelerator": "BrightnessUp", "id": "uuid-6", "active": true, "actions": [
                { "monitors": { "\\\\?\\DISPLAY#DELA0FF#5&7a9822e&1&UID4353": true }, "target": "contrast", "values": [0, "50", [0]], "value": 0, "allMonitors": false, "type": "cycle" }
            ] },
        ]);
        settings["profiles"] = json!([]);
    } else {
        settings["hotkeys"] = json!([]);
        settings["profiles"] = json!([
            { "id": "p1", "uuid": "p1", "name": "Game", "path": "C:\\Games\\game.exe", "overlayType": "aggressive",
              "setBrightness": true, "showInMenu": true, "monitors": { "\\\\?\\DISPLAY#DELA0FF#5&7a9822e&1&UID4353": 80 } },
            { "name": "Movie", "uuid": "uuid-3" },
        ]);
    }
    settings
}

fn theme(style: Style) -> Value {
    let light = u32::from(!style.dark);
    json!({
        "AppsUseLightTheme": light,
        "EnableTransparency": 1,
        "SystemUsesLightTheme": light,
        "ColorPrevalence": 0,
        "UseAcrylic": true,
    })
}

fn colors() -> Value {
    let c = |hex: &str| json!({ "hex": hex });
    json!({
        "accent": c("#0078d4"), "lighter": "#B3DDFF", "light": "#0A93FF", "medium": "#0089F5",
        "mediumDark": "#085DA0", "dark": "#074D85", "transparent": "rgb(7, 78, 133)",
        "accentDark1": c("#005a9e"), "accentDark2": c("#004275"), "accentDark3": c("#002642"),
        "accentLight1": c("#0099bc"), "accentLight2": c("#60cdff"), "accentLight3": c("#99ebff"),
    })
}

fn localization() -> Value {
    let path = format!(
        "{}/../../src/localization/en.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let english: Value = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(json!({}));
    json!({
        "desired": english,
        "default": english,
        "languages": [
            { "id": "en", "name": "English" }, { "id": "de", "name": "Deutsch" },
            { "id": "ar", "name": "العربية" }
        ],
    })
}

fn feed(
    view: &mut SettingsWindow,
    style: Style,
    scene: &str,
    cx: &mut gpui::Context<SettingsWindow>,
) {
    view.host_event("localization-updated", &localization(), cx);
    view.host_event("settings-updated", &settings(style, scene), cx);
    view.host_event("theme-settings", &theme(style), cx);
    view.host_event("update-colors", &colors(), cx);
    view.host_event("monitors-updated", &monitors(), cx);
    view.host_event(
        "latest-version",
        &json!({
            "version": "v1.17.1", "releaseURL": "https://github.com/xanderfrangos/twinkle-tray/releases",
            "downloadURL": "https://example.invalid/setup.exe", "show": true, "error": false,
            "downloading": false,
            "changelog": "## What's new\n\n- The settings window is drawn with GPUI.\n- Hotkeys can be recorded with the keyboard alone. [Details](https://twinkletray.com)",
        }),
        cx,
    );
}

const SCENES: [&str; 2] = ["hotkeys", "profiles"];
/// Captures per scene, each 600 px further down.
const PAGES: usize = 4;

/// The cards to open in each scene.
const OPEN: [&str; 6] = [
    "hotkey.uuid-3",
    "hotkey.uuid-4",
    "hotkey.uuid-5",
    "hotkey.uuid-6",
    "profile.0__p1",
    "profile.1__uuid-3",
];

fn main() {
    let out = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tt-ui-shots/settings-hotkeys"
    ));
    std::fs::create_dir_all(&out).expect("make the output folder");

    // SAFETY: no preconditions; called before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    gpui_platform::application()
        .with_assets(tt_ui::Icons)
        .run(move |cx| {
            settings::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(60.0), px(60.0)),
                    size: gpui::size(px(1024.0), px(720.0)),
                })),
                window_min_size: Some(settings::MIN_SIZE),
                titlebar: None,
                focus: false,
                show: true,
                ..Default::default()
            };
            cx.spawn(async move |cx| {
                let first = STYLES[0];
                let handle = cx
                    .update(|cx| {
                        cx.open_window(options, move |window, cx| {
                            let view = cx.new(|cx| {
                                SettingsWindow::new(
                                    SettingsOptions {
                                        send: Rc::new(|channel: &str, data: Value| {
                                            println!("send {channel} {data}")
                                        }),
                                        app: AppInfo {
                                            version: "1.17.0".into(),
                                            ..AppInfo::default()
                                        },
                                        settings: settings(first, SCENES[0]),
                                        theme: theme(first),
                                        dark_frame: None,
                                    },
                                    window,
                                    cx,
                                )
                            });
                            settings::root(view, window, cx)
                        })
                    })
                    .await
                    .expect("open the window");
                let view = handle
                    .update(cx, |root, _, _| {
                        root.view().clone().downcast::<SettingsWindow>().ok()
                    })
                    .ok()
                    .flatten()
                    .expect("the settings view");
                for style in STYLES {
                    for scene in SCENES {
                        view.update(cx, |view, cx| {
                            feed(view, style, scene, cx);
                            view.set_page(Page::Hotkeys, cx);
                            for id in OPEN {
                                if !view.is_expanded(id) {
                                    view.toggle_expanded(id, cx);
                                }
                            }
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(700))
                            .await;
                        // The window can't be taller than the screen, so the
                        // page is scrolled with wheel events given to this
                        // window alone (nothing reaches the system), a capture
                        // at each step
                        for step in 0..PAGES {
                            if step > 0 {
                                handle
                                    .update(cx, |_, window, cx| {
                                        let scroll = gpui::ScrollEvent {
                                            position: point(px(600.0), px(400.0)),
                                            delta: gpui::ScrollDelta::Pixels(point(
                                                px(0.0),
                                                px(-600.0),
                                            )),
                                            ..Default::default()
                                        };
                                        window.dispatch_event(
                                            gpui::PlatformInput::Scroll(scroll),
                                            cx,
                                        );
                                    })
                                    .ok();
                                cx.background_executor()
                                    .timer(Duration::from_millis(300))
                                    .await;
                            }
                            let path = out.join(format!("{}-{scene}-{step}.bmp", style.name));
                            handle
                                .update(cx, |_, window, _| {
                                    let raw =
                                        HasWindowHandle::window_handle(window).map(|h| h.as_raw());
                                    if let Ok(RawWindowHandle::Win32(raw)) = raw {
                                        let image = capture::capture(HWND(raw.hwnd.get() as _));
                                        image.write_bmp(&path);
                                        println!("wrote {}", path.display());
                                    }
                                })
                                .ok();
                        }
                    }
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}
