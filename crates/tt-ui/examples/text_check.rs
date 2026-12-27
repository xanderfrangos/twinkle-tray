//! Check G3 (plan section 4.5): right-to-left and complex scripts in GPUI.
//!
//! ```text
//! cargo run -p tt-ui --example text_check -- out.bmp          one line per language
//! cargo run -p tt-ui --example text_check -- out.bmp --wrap   wrapped paragraphs
//! ```
//!
//! Opens a window with strings from `src/localization`, captures it to a BMP
//! and quits. Compare with the same strings in Chromium: the React UI sets no
//! text direction, so both lay lines out left to right.

#[allow(dead_code)]
#[path = "support/capture.rs"]
mod capture;

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Bounds, Context, SharedString, Window, WindowBounds, WindowOptions, div, point, px, rgb, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

/// One line per language: (file, key). Each mixes in Latin text or numbers
/// where the translation has some.
const LINES: &[(&str, &str)] = &[
    ("en", "SETTINGS_FEATURES_UNSUPPORTED"),
    ("ar", "SETTINGS_FEATURES_UNSUPPORTED"),
    ("he", "SETTINGS_GENERAL_BRIGHTNESS_STARTUP_DESC"),
    ("fa", "SETTINGS_GENERAL_ACRYLIC_DESC"),
    ("ckb", "SETTINGS_FEATURES_UNSUPPORTED"),
    ("bn", "SETTINGS_FEATURES_UNSUPPORTED"),
    ("hi", "SETTINGS_HOTKEYS_TOD_NOTE"),
    ("ta", "GENERIC_SETTINGS"),
    ("th", "SETTINGS_GENERAL_ACRYLIC_DESC"),
];

/// Paragraphs long enough to wrap in a 300 px column.
const WRAPPED: &[(&str, &str)] = &[
    ("he", "SETTINGS_GENERAL_BRIGHTNESS_STARTUP_DESC"),
    ("ar", "SETTINGS_GENERAL_ACRYLIC_DESC"),
    ("fa", "SETTINGS_GENERAL_ACRYLIC_DESC"),
];

fn translation(language: &str, key: &str) -> String {
    let path = format!(
        "{}/../../src/localization/{language}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get(key)?.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("({language} has no {key})"))
}

struct Sheet {
    lines: Vec<(&'static str, SharedString)>,
    wrap: bool,
}

impl Render for Sheet {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sheet = div()
            .size_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x000000))
            .font_family("Segoe UI")
            .text_size(px(18.0))
            .p(px(12.0))
            .flex()
            .gap(px(6.0));
        if self.wrap {
            sheet.flex_row().children(
                self.lines
                    .iter()
                    .map(|(_, text)| div().w(px(230.0)).child(text.clone())),
            )
        } else {
            sheet
                .flex_col()
                .children(self.lines.iter().map(|(language, text)| {
                    div()
                        .flex()
                        .gap(px(12.0))
                        .child(div().w(px(40.0)).text_color(rgb(0x888888)).child(*language))
                        .child(div().flex_1().child(text.clone()))
                }))
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let wrap = args.iter().any(|a| a == "--wrap");
    let out = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "text_check.bmp".into());
    let lines = if wrap { WRAPPED } else { LINES }
        .iter()
        .map(|(language, key)| (*language, translation(language, key).into()))
        .collect();
    // SAFETY: no preconditions; called before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    gpui_platform::application().run(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(80.0), px(80.0)),
                size: size(px(760.0), px(400.0)),
            })),
            titlebar: None,
            focus: false,
            show: true,
            // Draw every frame although the window never becomes active
            inactive_frame_interval: None,
            ..Default::default()
        };
        cx.spawn(async move |cx| {
            let handle = cx
                .update(|cx| {
                    cx.open_window(options, move |_, cx| cx.new(move |_| Sheet { lines, wrap }))
                })
                .await
                .expect("open the window");
            cx.background_executor().timer(Duration::from_secs(3)).await;
            handle
                .update(cx, |_, window, _| {
                    let raw = HasWindowHandle::window_handle(window).map(|h| h.as_raw());
                    if let Ok(RawWindowHandle::Win32(raw)) = raw {
                        capture::capture(HWND(raw.hwnd.get() as _))
                            .write_bmp(std::path::Path::new(&out));
                    }
                })
                .ok();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
