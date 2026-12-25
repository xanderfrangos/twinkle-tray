//! Check G3's wrapped paragraphs (plan section 4.5): [`tt_ui::Paragraph`]
//! against GPUI's own wrapping and against Chromium.
//!
//! ```text
//! cargo run -p tt-ui --example paragraph_check -- <folder>                  tt-ui's Paragraph
//! cargo run -p tt-ui --example paragraph_check -- <folder> --gpui           GPUI's own wrapping
//! cargo run -p tt-ui --example paragraph_check -- <folder> --key <KEY>      another string
//! cargo run -p tt-ui --example paragraph_check -- <folder> --font <family>  another font
//!                                                          --tag <suffix>   added to file names
//!                                                          --kern           turn kerning on
//!                                                          --text <a|b|…>   these strings instead
//! ```
//!
//! Draws one string from `src/localization` in ten languages, each in a
//! narrow column, captures the window to `<folder>/paragraph-<key><tag>.bmp`
//! (or `gpui-…`) and quits. It also writes `<folder>/<key><tag>.html`, the
//! same strings and sizes in HTML with no `dir` attribute, as the React UI
//! has them, and prints the window's scale factor. Render that page with
//! Edge to compare line by line:
//!
//! ```text
//! msedge --headless=new --force-device-scale-factor=<scale> --hide-scrollbars
//!        --window-size=1088,720 --screenshot=<folder>\edge-<key>.png <folder>\<key>.html
//! ```

// `crop` is for the panel example
#[allow(dead_code)]
#[path = "support/capture.rs"]
mod capture;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, Context, FontFeatures, SharedString, Window, WindowBounds, WindowOptions,
    div, point, px, rgb, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tt_ui::paragraph;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

const LANGUAGES: &[&str] = &["he", "ar", "fa", "ckb", "en", "th", "bn", "hi", "ta", "ja"];
const COLUMNS: usize = 5;
const COLUMN_WIDTH: f32 = 200.0;
const GAP: f32 = 16.0;
const PADDING: f32 = 12.0;
const FONT_SIZE: f32 = 15.0;
const LINE_HEIGHT: f32 = 22.0;
const WINDOW: (f32, f32) = (
    PADDING * 2.0 + COLUMNS as f32 * COLUMN_WIDTH + (COLUMNS - 1) as f32 * GAP,
    720.0,
);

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

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The same grid in HTML, with no `dir` attribute.
fn html(cells: &[(&str, SharedString)], font: &str) -> String {
    let mut page = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>\
         html,body{{margin:0;background:#fff}}\
         body{{padding:{PADDING}px;display:grid;grid-template-columns:repeat({COLUMNS},{COLUMN_WIDTH}px);\
         gap:{GAP}px;align-items:start;font-family:'{font}';font-size:{FONT_SIZE}px;\
         line-height:{LINE_HEIGHT}px;color:#000}}\
         .label{{color:#888;font-size:12px;line-height:16px}}\
         .text{{width:{COLUMN_WIDTH}px;overflow-wrap:anywhere}}\
         </style></head><body>"
    );
    for (language, text) in cells {
        page.push_str(&format!(
            "<div><div class=\"label\">{language}</div><div class=\"text\">{}</div></div>",
            escape(text)
        ));
    }
    page.push_str("</body></html>");
    page
}

struct Sheet {
    cells: Vec<(&'static str, SharedString)>,
    gpui_wrapping: bool,
    font: SharedString,
    kerning: bool,
}

impl Render for Sheet {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let cell = |(language, text): &(&'static str, SharedString)| {
            let body: AnyElement = if self.gpui_wrapping {
                text.clone().into_any_element()
            } else {
                paragraph(text.clone()).into_any_element()
            };
            div()
                .w(px(COLUMN_WIDTH))
                .child(
                    div()
                        .text_color(rgb(0x888888))
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .child(*language),
                )
                .child(div().w(px(COLUMN_WIDTH)).child(body))
        };
        let features = if self.kerning {
            FontFeatures(Arc::new(vec![("kern".into(), 1)]))
        } else {
            FontFeatures::default()
        };
        div()
            .size_full()
            .font_features(features)
            .bg(rgb(0xffffff))
            .text_color(rgb(0x000000))
            .font_family(self.font.clone())
            .text_size(px(FONT_SIZE))
            .line_height(px(LINE_HEIGHT))
            .p(px(PADDING))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .children(self.cells.chunks(COLUMNS).map(|row| {
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(GAP))
                    .children(row.iter().map(cell))
            }))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let gpui_wrapping = args.iter().any(|a| a == "--gpui");
    let kerning = args.iter().any(|a| a == "--kern");
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let font = value("--font").unwrap_or_else(|| "Segoe UI".into());
    let tag = value("--tag").unwrap_or_default();
    let key = value("--key").unwrap_or_else(|| "SETTINGS_MONITORS_RENAME_DESC".into());
    let folder = PathBuf::from(
        args.iter()
            .enumerate()
            .find(|(i, a)| !a.starts_with("--") && (*i == 0 || !args[i - 1].starts_with("--")))
            .map(|(_, a)| a)
            .cloned()
            .unwrap_or_else(|| "target/tt-ui-shots".into()),
    );
    std::fs::create_dir_all(&folder).expect("make the output folder");
    // `--text a|b|…`: these strings instead of the translations
    let cells: Vec<(&'static str, SharedString)> = match value("--text") {
        Some(texts) => texts
            .split('|')
            .map(|text| ("text", text.to_owned().into()))
            .collect(),
        None => LANGUAGES
            .iter()
            .map(|language| (*language, translation(language, &key).into()))
            .collect(),
    };
    std::fs::write(folder.join(format!("{key}{tag}.html")), html(&cells, &font))
        .expect("write the page");
    let out = folder.join(format!(
        "{}-{key}{tag}.bmp",
        if gpui_wrapping { "gpui" } else { "paragraph" }
    ));
    // SAFETY: no preconditions; called before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    gpui_platform::application().run(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(40.0), px(40.0)),
                size: size(px(WINDOW.0), px(WINDOW.1)),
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
                    cx.open_window(options, move |_, cx| {
                        cx.new(move |_| Sheet {
                            cells,
                            gpui_wrapping,
                            font: font.into(),
                            kerning,
                        })
                    })
                })
                .await
                .expect("open the window");
            cx.background_executor().timer(Duration::from_secs(2)).await;
            handle
                .update(cx, |_, window, _| {
                    println!("scale {}", window.scale_factor());
                    let raw = HasWindowHandle::window_handle(window).map(|h| h.as_raw());
                    if let Ok(RawWindowHandle::Win32(raw)) = raw {
                        capture::capture(HWND(raw.hwnd.get() as _)).write_bmp(&out);
                        println!("wrote {}", out.display());
                    }
                })
                .ok();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
