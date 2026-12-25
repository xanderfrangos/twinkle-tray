//! The General, Light Sensor, Updates and Debug pages, scrolled a screenful
//! at a time, with the cards that fold opened, a DDC/CI safety status, sensor statuses
//! and a failed update, so a capture shows every row.
//!
//! ```text
//! cargo run -p tt-ui --example settings_pages_general                     every style, captured
//! cargo run -p tt-ui --example settings_pages_general -- <style> [<page>] one style (and page), left open
//! ```
//!
//! Styles: `win11-dark`, `win11-light`, `win10-dark`, `win10-light`. Pages:
//! the ids of `Page` (`general`, `monitors`, …). Captures go to
//! `target/tt-ui-shots/settings-general` as BMPs named
//! `<style>-<page>[-<variant>]-<n>.bmp`, one per screenful. Scrolling is
//! a wheel event handed to the window itself, not system input. The
//! window doesn't take focus. Nothing is sent anywhere: the messages the
//! window sends are printed.
//!
//! Mica isn't captured (`PrintWindow` doesn't draw the backdrop), so the
//! example runs as if Windows were older than 22H2 and draws the solid
//! Windows 11 background.

// The panel example uses `crop`; this one captures the whole window
#[allow(dead_code)]
#[path = "support/capture.rs"]
mod capture;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Bounds, PlatformInput, ScrollDelta, ScrollEvent, WindowBounds, WindowOptions, point, px,
};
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
            "name": "DELL U2723QE", "features": { "0x10": [41, 100], "0x12": [70, 100], "0x62": [20, 100], "0xD6": [1, 5] },
            "hdr": "unsupported", "ddcciSupported": true, "brightnessMax": 100, "brightnessRaw": 41,
            "connector": "displayport_external", "path": "\\\\.\\DISPLAY2\\Monitor0", "sdrLevel": 30,
            "highLevelSupported": { "brightness": false }
        },
        "5&7a9822e&1&UID4355": {
            "id": "\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355", "key": "5&7a9822e&1&UID4355",
            "num": 2, "brightness": 24, "type": "ddcci", "brightnessType": 16, "min": 0, "max": 100,
            "hwid": ["\\\\?\\DISPLAY", "GSM7707", "5&7a9822e&1&UID4355"],
            "name": "LG HDR 4K", "features": { "0x10": [24, 100] }, "hdr": "active"
        }
    })
}

fn settings(style: Style) -> Value {
    json!({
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
        "hotkeys": [
            { "id": "hk-1", "accelerator": "Control+Alt+Up", "active": true, "actions": [] },
            { "id": "hk-2", "accelerator": "", "actions": [] }
        ],
        "adjustmentTimes": [
            { "time": "07:30", "brightness": 70, "monitors": {} },
            { "time": "21:00", "brightness": 30, "monitors": {} }
        ],
        "lightSensor": {
            "enabled": true, "active": "windows", "sensorPollingInterval": 10,
            "sensors": { "yocto": { "hubUrl": "user:password@localhost" }, "fake": { "overriddenLux": 50 }, "windows": {} },
            "monitorSettings": { "5&7a9822e&1&UID4353": { "minLux": 10, "maxLux": 300, "enabled": true } }
        },
        "userSkipReapply": ["GSM7707"],
        "hdrDisplays": { "5&7a9822e&1&UID4355": true },
        "icon": "mdl2",
        "windowsStyle": "system",
        "defaultOverlayType": "safe",
        "preferredDDCCIMethod": "accurate",
        "lastDetectedDDCCIMethod": "accurate",
        "udpPortStart": 14715, "udpPortActive": 14715, "udpKey": "3f1c-example",
        "branch": "master",
        "logging": true, "useWin32Event": true, "checkVCPWaitMS": 20, "scrollFlyoutAmount": 2,
        "idleRestoreSeconds": 0, "wakeRestoreSeconds": 0, "hardwareRestoreSeconds": 0
    })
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

fn feed(view: &mut SettingsWindow, style: Style, cx: &mut gpui::Context<SettingsWindow>) {
    view.host_event("localization-updated", &localization(), cx);
    view.host_event("settings-updated", &settings(style), cx);
    view.host_event("theme-settings", &theme(style), cx);
    view.host_event("update-colors", &colors(), cx);
    view.host_event("monitors-updated", &monitors(), cx);
    view.host_event(
        "latest-version",
        &json!({
            "version": "v1.17.1", "releaseURL": "https://github.com/xanderfrangos/twinkle-tray/releases",
            "downloadURL": "https://example.invalid/setup.exe", "show": true,
            "downloading": false, "error": true,
            "changelog": "## What's new\n\n- The settings window is drawn with GPUI.\n- Hotkeys can be recorded with the keyboard alone. [Details](https://twinkletray.com)",
        }),
        cx,
    );
    view.host_event(
        "ddc-safety-status",
        &json!({ "stage": "capabilities", "monitor": "DELL U2723QE" }),
        cx,
    );
    view.host_event(
        "light-sensor--windows",
        &json!({ "sensorsAvailable": [{ "name": "Ambient Light Sensor" }, { "deviceId": "ACPI\\ACPI0008" }], "sensorCount": 2, "currentLux": 182.36 }),
        cx,
    );
    view.host_event(
        "light-sensor--yocto",
        &json!({ "hubConnected": true, "sensorConnected": false, "lux": null }),
        cx,
    );
}

/// The light sensor's card for one sensor.
fn with_sensor(style: Style, active: &str) -> Value {
    let mut s = settings(style);
    s["lightSensor"]["active"] = json!(active);
    s
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tt-ui-shots/settings-general"
    ));
    let mut picked = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--out" => out = rest.next().map(PathBuf::from).unwrap_or(out),
            other => picked.push(other.to_owned()),
        }
    }
    let styles: Vec<Style> = match picked.first() {
        Some(name) => STYLES.into_iter().filter(|s| s.name == name).collect(),
        None => STYLES.to_vec(),
    };
    let pages: Vec<Page> = match picked.get(1) {
        Some(id) => Page::from_id(id).into_iter().collect(),
        None => vec![Page::General, Page::LightSensor, Page::Updates, Page::Debug],
    };
    if styles.is_empty() || pages.is_empty() {
        eprintln!("No such style or page.");
        return;
    }
    let keep_open = !picked.is_empty();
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
                size: settings::default_size(gpui::size(px(1920.0), px(1040.0))),
            })),
            window_min_size: Some(settings::MIN_SIZE),
            titlebar: None,
            focus: false,
            show: true,
            ..Default::default()
        };
        cx.spawn(async move |cx| {
            let first = styles[0];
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
                                        settings_path: "C:\\Users\\me\\AppData\\Roaming\\twinkle-tray\\settings.json".into(),
                                        ..AppInfo::default()
                                    },
                                    settings: settings(first),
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
            for style in &styles {
                for page in &pages {
                    let variants: &[&str] = if *page == Page::LightSensor {
                        &["windows", "yocto", "fake"]
                    } else {
                        &[""]
                    };
                    for variant in variants {
                        let (style, page, variant) = (*style, *page, *variant);
                        view.update(cx, |view, cx| {
                            feed(view, style, cx);
                            if !variant.is_empty() {
                                view.host_event("settings-updated", &with_sensor(style, variant), cx);
                            }
                            view.set_page(page, cx);
                            for id in [
                                "general.detection",
                                "general.overlay",
                                "general.skipReapply",
                                "debug.displays",
                                "debug.udp",
                                "debug.hdrDisplays",
                            ] {
                                if !view.is_expanded(id) {
                                    view.toggle_expanded(id, cx);
                                }
                            }
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(700))
                            .await;
                        if keep_open {
                            continue;
                        }
                        let base = if variant.is_empty() {
                            format!("{}-{}", style.name, page.id())
                        } else {
                            format!("{}-{}-{variant}", style.name, page.id())
                        };
                        let mut last: Option<Vec<u8>> = None;
                        for n in 0..8 {
                            let path = out.join(format!("{base}-{n}.bmp"));
                            let same = handle
                                .update(cx, |_, window, _| {
                                    let raw =
                                        HasWindowHandle::window_handle(window).map(|h| h.as_raw());
                                    let Ok(RawWindowHandle::Win32(raw)) = raw else {
                                        return true;
                                    };
                                    let image = capture::capture(HWND(raw.hwnd.get() as _));
                                    if last.as_ref() == Some(&image.pixels) {
                                        return true;
                                    }
                                    image.write_bmp(&path);
                                    println!("wrote {}", path.display());
                                    last = Some(image.pixels);
                                    false
                                })
                                .unwrap_or(true);
                            if same {
                                break;
                            }
                            handle
                                .update(cx, |_, window, cx| {
                                    let height = f32::from(window.viewport_size().height);
                                    window.dispatch_event(
                                        PlatformInput::Scroll(ScrollEvent {
                                            position: point(px(700.0), px(height / 2.0)),
                                            delta: ScrollDelta::Pixels(point(
                                                px(0.0),
                                                px(-(height - 120.0)),
                                            )),
                                            ..Default::default()
                                        }),
                                        cx,
                                    );
                                })
                                .ok();
                            cx.background_executor()
                                .timer(Duration::from_millis(300))
                                .await;
                        }
                    }
                }
            }
            if !keep_open {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
