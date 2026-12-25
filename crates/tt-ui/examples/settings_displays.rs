//! The Monitor Settings and DDC/CI Features pages with recorded displays
//! (`fixtures/worker/real-startup-accurate.json`) and every card open.
//!
//! ```text
//! cargo run -p tt-ui --example settings_displays     captured into target/tt-ui-shots/settings-displays
//! ```
//!
//! Each page is captured from the top, then scrolled by GPUI scroll events
//! (inside the process; nothing goes through Windows' input) and captured
//! again until the end: `<scene>-<n>.bmp`. The window doesn't take focus;
//! the messages it sends are printed.

#[allow(dead_code)]
#[path = "support/capture.rs"]
mod capture;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Bounds, PlatformInput, ScrollDelta, ScrollEvent, WindowBounds, WindowOptions, point, px, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use tt_ui::settings::{self, AppInfo, Page, SettingsOptions, SettingsWindow};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// The displays the recorded worker sent last, plus a laptop panel.
fn monitors() -> Value {
    let text =
        std::fs::read_to_string(format!("{ROOT}/fixtures/worker/real-startup-accurate.json"))
            .expect("the fixture");
    let recording: Value = serde_json::from_str(&text).expect("JSON");
    let mut last = json!({});
    for event in recording["events"].as_array().into_iter().flatten() {
        if let Some(m) = event.get("out").and_then(|o| o.get("monitors")) {
            last = m.clone();
        }
    }
    last["4&2b1&0&UID8388688"] = json!({
        "id": "\\\\?\\DISPLAY#BOE0900#4&2b1&0&UID8388688", "key": "4&2b1&0&UID8388688",
        "num": 4, "brightness": 64, "type": "wmi", "min": 0, "max": 100,
        "hwid": ["\\\\?\\DISPLAY", "BOE0900", "4&2b1&0&UID8388688"], "name": "Built-in Display",
        "features": {}, "hdr": "active"
    });
    last
}

fn settings(win11: bool) -> Value {
    json!({
        "isWin11": win11, "enableSunValley": win11, "theme": "default", "language": "system",
        "updateInterval": 250, "ddcPowerOffValue": 6, "getDDCBrightnessUpdates": true,
        "hideClosedLid": true, "useAcrylic": true,
        "names": { "\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355": "Middle" },
        "hideDisplays": { "5&7a9822e&1&UID4352": true },
        "gammaAsMainSliderDisplays": { "4&2b1&0&UID8388688": true },
        "extendMinimumDisplays": { "5&7a9822e&1&UID4353": true },
        "extendMinimumBreakpoints": { "5&7a9822e&1&UID4353": 35 },
        "sdrAsMainSliderDisplays": {},
        "disableDDCDisplays": { "DELA0B8": true },
        "remaps": {
            "\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355": {
                "min": 15, "max": 90, "calibration": [{ "input": 30, "output": 55 }]
            },
            "AORUS FO27Q2": { "min": 5, "max": 80 }
        },
        "monitorFeatures": {
            "GSM7707": { "0x12": true, "0x62": true, "0xD6": false, "0xE0": true, "0x87": false }
        },
        "monitorFeaturesSettings": {
            "GSM7707": {
                "0x12": { "min": 10, "linked": true, "maxVisual": 60 },
                "0x62": { "maxRawValue": 50 },
                "0xE0": { "iconType": "text", "iconText": "Sharpness" },
                "0x87": { "iconType": "windows", "icon": "e793" }
            }
        },
        "userDDCBrightnessVCPs": { "GSM7707": "0x6B" },
    })
}

fn theme(dark: bool) -> Value {
    let light = u32::from(!dark);
    json!({
        "AppsUseLightTheme": light, "EnableTransparency": 1, "SystemUsesLightTheme": light,
        "ColorPrevalence": 0, "UseAcrylic": true,
    })
}

fn localization() -> Value {
    let english: Value = std::fs::read_to_string(format!("{ROOT}/src/localization/en.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(json!({}));
    json!({ "desired": english, "default": english, "languages": [] })
}

struct Scene {
    name: &'static str,
    win11: bool,
    dark: bool,
    page: Page,
    dialog: bool,
}

const SCENES: [Scene; 5] = [
    Scene {
        name: "win11-dark-monitors",
        win11: true,
        dark: true,
        page: Page::Monitors,
        dialog: false,
    },
    Scene {
        name: "win10-light-monitors",
        win11: false,
        dark: false,
        page: Page::Monitors,
        dialog: false,
    },
    Scene {
        name: "win11-dark-features",
        win11: true,
        dark: true,
        page: Page::Features,
        dialog: false,
    },
    Scene {
        name: "win10-dark-features",
        win11: false,
        dark: true,
        page: Page::Features,
        dialog: false,
    },
    Scene {
        name: "win11-light-features-dialog",
        win11: true,
        dark: false,
        page: Page::Features,
        dialog: true,
    },
];

const OPEN: [&str; 15] = [
    "monitors.hide",
    "monitors.rename",
    "monitors.reorder",
    "monitors.gamma",
    "monitors.extendMinimum",
    "monitors.sdr",
    "features.5&7a9822e&1&UID4355.brightness",
    "features.5&7a9822e&1&UID4355.0x12",
    "features.5&7a9822e&1&UID4355.0x62",
    "features.5&7a9822e&1&UID4355.0x60",
    "features.5&7a9822e&1&UID4355.0xD6",
    "features.5&7a9822e&1&UID4355.0xE0",
    "features.5&7a9822e&1&UID4355.0x87",
    "features.5&7a9822e&1&UID4355.vcpCodes",
    "features.ddcBlock",
];

fn main() {
    let out = PathBuf::from(format!("{ROOT}/target/tt-ui-shots/settings-displays"));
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
                    origin: point(px(40.0), px(0.0)),
                    size: size(px(1024.0), px(720.0)),
                })),
                titlebar: None,
                focus: false,
                show: true,
                ..Default::default()
            };
            cx.spawn(async move |cx| {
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
                                        settings: settings(true),
                                        theme: theme(true),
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
                for scene in &SCENES {
                    view.update(cx, |view, cx| {
                        view.host_event("localization-updated", &localization(), cx);
                        view.host_event("settings-updated", &settings(scene.win11), cx);
                        view.host_event("theme-settings", &theme(scene.dark), cx);
                        view.host_event("monitors-updated", &monitors(), cx);
                        view.set_page(scene.page, cx);
                        for id in OPEN {
                            if !view.is_expanded(id) {
                                view.toggle_expanded(id, cx);
                            }
                        }
                        if scene.dialog {
                            view.apply(
                                |m, now| {
                                    m.open_add_feature("GSM7707");
                                    m.set_add_feature_text("0x12");
                                    m.confirm_add_feature(now)
                                },
                                cx,
                            );
                        }
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let mut last: Option<Vec<u8>> = None;
                    for n in 0..12 {
                        let path = out.join(format!("{}-{n}.bmp", scene.name));
                        let same = handle
                            .update(cx, |_, window, _| {
                                let raw =
                                    HasWindowHandle::window_handle(window).map(|h| h.as_raw());
                                let Ok(RawWindowHandle::Win32(raw)) = raw else {
                                    return true;
                                };
                                let image = capture::capture(HWND(raw.hwnd.get() as _));
                                let bytes = image.pixels.clone();
                                if last.as_ref() == Some(&bytes) {
                                    return true;
                                }
                                image.write_bmp(&path);
                                println!("wrote {}", path.display());
                                last = Some(bytes);
                                false
                            })
                            .unwrap_or(true);
                        if same || scene.dialog {
                            break;
                        }
                        handle
                            .update(cx, |_, window, cx| {
                                window.dispatch_event(
                                    PlatformInput::Scroll(ScrollEvent {
                                        position: point(px(700.0), px(400.0)),
                                        delta: ScrollDelta::Pixels(point(px(0.0), px(-560.0))),
                                        ..Default::default()
                                    }),
                                    cx,
                                );
                            })
                            .ok();
                        cx.background_executor()
                            .timer(Duration::from_millis(400))
                            .await;
                    }
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}
