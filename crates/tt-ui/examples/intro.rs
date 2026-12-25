//! The intro window, captured on each step of the video.
//!
//! ```text
//! cargo run -p tt-ui --example intro              capture to target/tt-ui-shots/intro
//! cargo run -p tt-ui --example intro -- win10     the Windows 10 look
//! ```
//!
//! The window doesn't take focus. Messages are printed, not sent. The
//! window's transparent edges come out black in the capture.

#[allow(dead_code)]
#[path = "support/capture.rs"]
mod capture;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use tt_ui::intro::{Intro, IntroOptions};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let windows11 = !args.iter().any(|a| a == "win10");
    let dark = args.iter().any(|a| a == "dark");
    let style = format!(
        "{}{}",
        if windows11 { "win11" } else { "win10" },
        if dark { "-dark" } else { "" }
    );
    let out = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tt-ui-shots/intro"
    ));
    std::fs::create_dir_all(&out).expect("make the output folder");
    // SAFETY: no preconditions; called before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let en: Value =
        serde_json::from_str(include_str!("../../../src/localization/en.json")).expect("en.json");
    gpui_platform::application().run(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(tt_ui::intro::bounds(cx))),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::Normal,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        cx.spawn(async move |cx| {
            let handle = cx
                .update(|cx| {
                    cx.open_window(options, move |window, cx| {
                        cx.new(|cx| {
                            let mut intro = Intro::new(
                                IntroOptions {
                                    send: Rc::new(|channel: &str, data: Value| {
                                        println!("send {channel} {data}")
                                    }),
                                    settings: json!({ "isWin11": windows11 }),
                                    theme: json!({ "SystemUsesLightTheme": if dark { 0 } else { 1 } }),
                                },
                                window,
                                cx,
                            );
                            intro.host_event(
                                "localization-updated",
                                &json!({ "desired": en, "default": en }),
                                cx,
                            );
                            intro
                        })
                    })
                })
                .await
                .expect("open the window");
            // The card fades in after 0.8 s; then one capture per step
            cx.background_executor()
                .timer(Duration::from_millis(1300))
                .await;
            for _ in 0..4 {
                let step = handle.update(cx, |intro, _, _| intro.step()).unwrap_or(0);
                let path = out.join(format!("{style}-step{}.bmp", step + 1));
                handle
                    .update(cx, |_, window, _| {
                        let raw = HasWindowHandle::window_handle(window).map(|h| h.as_raw());
                        if let Ok(RawWindowHandle::Win32(raw)) = raw {
                            capture::capture(HWND(raw.hwnd.get() as _)).write_bmp(&path);
                            println!("wrote {}", path.display());
                        }
                    })
                    .ok();
                cx.background_executor()
                    .timer(Duration::from_millis(2300))
                    .await;
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
