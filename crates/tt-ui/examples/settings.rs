//! The settings window with made-up settings and displays.
//!
//! ```text
//! cargo run -p tt-ui --example settings                       every style and page, captured
//! cargo run -p tt-ui --example settings -- --out <folder>     the same, into <folder>
//! cargo run -p tt-ui --example settings -- <style> [<page>]   one style (and page), left open
//! cargo run -p tt-ui --example settings -- --mica <style> [<page>]   the same, focused, over Mica
//! cargo run -p tt-ui --example settings -- --open <focus key> <style> <page>
//!                                                    also opens a select and captures it
//! cargo run -p tt-ui --example settings -- --keys <focus key>:<key>,<key>,… <style> <page>
//!                                                    also sends keys to a control and captures it
//! cargo run -p tt-ui --example settings -- --frames <ms>,<ms>,… <style> <page>
//!                                                    captures the page's animations held at
//!                                                    those times after it opens
//!                                                    (`--scroll <px>` scrolls the page first)
//! ```
//!
//! Styles: `win11-dark`, `win11-light`, `win10-dark`, `win10-light`. Pages:
//! the ids of `Page` (`general`, `monitors`, …). Captures go to
//! `target/tt-ui-shots/settings` as BMPs named `<style>-<page>.bmp`. The
//! window doesn't take focus. Nothing is sent anywhere: the messages the
//! window sends are printed.
//!
//! Mica isn't captured (`PrintWindow` doesn't draw the backdrop), so the
//! example runs as if Windows were older than 22H2 and draws the solid
//! Windows 11 background, unless `--mica` asks for it: then the window takes
//! focus (Windows draws Mica only behind the active window) and tells
//! Windows its theme, as the app does.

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
        "lightSensor": { "enabled": true, "active": "windows", "sensors": {}, "monitorSettings": {} }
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

/// What the app's `tt_shell::flyout::dark_frame` does.
fn dark_frame(window: &mut gpui::Window, dark: bool) {
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    if let Ok(RawWindowHandle::Win32(raw)) =
        HasWindowHandle::window_handle(window).map(|h| h.as_raw())
    {
        let dark = i32::from(dark);
        // SAFETY: the value lives for the call and its size is passed.
        let _ = unsafe {
            DwmSetWindowAttribute(
                HWND(raw.hwnd.get() as _),
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                size_of::<i32>() as u32,
            )
        };
    }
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
            "downloadURL": "https://example.invalid/setup.exe", "show": true, "error": false,
            "downloading": false,
            "changelog": "## What's new\n\n- The settings window is drawn with GPUI.\n- Hotkeys can be recorded with the keyboard alone. [Details](https://twinkletray.com)",
        }),
        cx,
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tt-ui-shots/settings"
    ));
    let mut picked = Vec::new();
    let mut mica = false;
    let mut open: Option<String> = None;
    let mut frames: Vec<u64> = Vec::new();
    let mut scroll = 0.0f32;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--out" => out = rest.next().map(PathBuf::from).unwrap_or(out),
            "--mica" => mica = true,
            "--open" => open = rest.next().map(|key| format!("{key}:f4")),
            "--keys" => open = rest.next().cloned(),
            "--scroll" => scroll = rest.next().and_then(|y| y.parse().ok()).unwrap_or(0.0),
            "--frames" => {
                frames = rest
                    .next()
                    .map(|list| list.split(',').filter_map(|ms| ms.parse().ok()).collect())
                    .unwrap_or_default();
            }
            other => picked.push(other.to_owned()),
        }
    }
    let styles: Vec<Style> = match picked.first() {
        Some(name) => STYLES.into_iter().filter(|s| s.name == name).collect(),
        None => STYLES.to_vec(),
    };
    let pages: Vec<Page> = match picked.get(1) {
        Some(id) => Page::from_id(id).into_iter().collect(),
        None => Page::ALL.to_vec(),
    };
    if styles.is_empty() || pages.is_empty() {
        eprintln!("No such style or page.");
        return;
    }
    let keep_open = !picked.is_empty() && frames.is_empty();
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
            focus: mica,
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
                                        native_mica: mica,
                                        twelve_hour: true,
                                        settings_path: "C:\\Users\\me\\AppData\\Roaming\\twinkle-tray\\settings.json".into(),
                                        ..AppInfo::default()
                                    },
                                    settings: settings(first),
                                    theme: theme(first),
                                    dark_frame: mica.then(|| -> settings::DarkFrame {
                                        Rc::new(|window: &mut gpui::Window, dark: bool| {
                                            dark_frame(window, dark)
                                        })
                                    }),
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
                    let (style, page) = (*style, *page);
                    view.update(cx, |view, cx| {
                        feed(view, style, cx);
                        view.set_page(page, cx);
                        // Open the cards that have children, to show them
                        for id in ["monitors.rename", "monitors.reorder", "debug.displays"] {
                            if !view.is_expanded(id) {
                                view.toggle_expanded(id, cx);
                            }
                        }
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(700))
                        .await;
                    let mut name = format!("{}-{}", style.name, page.id());
                    let capture_to = |name: &str, cx: &mut gpui::AsyncApp| {
                        let path = out.join(format!("{name}.bmp"));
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
                    };
                    if !frames.is_empty() {
                        view.update(cx, |view, cx| view.scroll_page_to(scroll, cx));
                        for ms in &frames {
                            view.update(cx, |view, cx| {
                                view.hold_motion_at(Some(Duration::from_millis(*ms)), cx);
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(150))
                                .await;
                            capture_to(&format!("{name}-t{ms:03}"), cx);
                        }
                        view.update(cx, |view, cx| view.hold_motion_at(None, cx));
                        continue;
                    }
                    if let Some(key) = &open {
                        // Keys sent inside the window, to the control's focus
                        let (focus_key, keys) = key.split_once(':').unwrap_or((key, ""));
                        let focus_key = focus_key.to_owned();
                        let view = view.clone();
                        // Through the plain window handle: the typed one
                        // holds the root view, which the keys must reach
                        let any: gpui::AnyWindowHandle = handle.into();
                        any.update(cx, |_, window, cx| {
                            let focus = view.update(cx, |v, cx| v.focus_handle(&focus_key, cx));
                            window.focus(&focus, cx);
                        })
                        .ok();
                        for key in keys.split(',').filter(|k| !k.is_empty()) {
                            let key: &'static str = Box::leak(key.to_owned().into_boxed_str());
                            any.update(cx, |_, window, cx| {
                                // Simulated keys skip the key bindings, so
                                // Tab is Root's move to the next stop
                                if key == "tab" {
                                    window.focus_next(cx);
                                } else if let Ok(stroke) = gpui::Keystroke::parse(key) {
                                    window.dispatch_keystroke(stroke.clone(), cx);
                                    // and its release: Enter and Space click on it
                                    window.dispatch_event(
                                        gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                                            keystroke: stroke,
                                        }),
                                        cx,
                                    );
                                }
                            })
                            .ok();
                            cx.background_executor()
                                .timer(Duration::from_millis(120))
                                .await;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(500))
                            .await;
                        name.push_str("-open");
                    } else if keep_open {
                        continue;
                    }
                    capture_to(&name, cx);
                }
            }
            if !keep_open {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
