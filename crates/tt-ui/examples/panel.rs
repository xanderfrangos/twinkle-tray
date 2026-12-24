//! The flyout panel with made-up displays, in a plain window.
//!
//! ```text
//! cargo run -p tt-ui --example panel                     every scene in turn, captured
//! cargo run -p tt-ui --example panel -- --out <folder>   the same, into <folder>
//! cargo run -p tt-ui --example panel -- <scene>          one scene, left open
//! ```
//!
//! Captures go to `target/tt-ui-shots` as BMPs, one per scene, cropped to
//! the card and a 12 px margin. Nothing here touches a monitor: the messages
//! the panel sends are printed.
//!
//! The window stands in for the shell: it draws a desktop colour, and a
//! plain tint where the shell's material would be, under the card the panel
//! reports through `on_card`.

#[path = "support/capture.rs"]
mod capture;

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Anchor, Bounds, Context, Entity, Window, WindowBounds, WindowOptions, div, point, px, rgb,
    rgba, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};
use tt_ui::{CardLayout, DisplayMode, Panel, PanelOptions, Placement};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

const MARGIN: f32 = 12.0;

/// One look of the panel.
#[derive(Clone)]
struct Scene {
    name: &'static str,
    win11: bool,
    dark: bool,
    transparency: bool,
    overlay: bool,
    features: bool,
    linked: bool,
    locked_empty: bool,
    update: Option<&'static str>,
    language: Option<&'static str>,
    colored: bool,
}

impl Scene {
    const fn new(name: &'static str, win11: bool, dark: bool) -> Self {
        Self {
            name,
            win11,
            dark,
            transparency: true,
            overlay: false,
            features: false,
            linked: false,
            locked_empty: false,
            update: None,
            language: None,
            colored: false,
        }
    }
}

fn scenes() -> Vec<Scene> {
    vec![
        Scene::new("win11-dark", true, true),
        Scene::new("win11-light", true, false),
        Scene::new("win10-dark", false, true),
        Scene::new("win10-light", false, false),
        Scene {
            features: true,
            update: Some("available"),
            ..Scene::new("win11-dark-features", true, true)
        },
        Scene {
            features: true,
            update: Some("available"),
            ..Scene::new("win11-light-features", true, false)
        },
        Scene {
            features: true,
            update: Some("downloading"),
            ..Scene::new("win10-dark-features", false, true)
        },
        Scene {
            transparency: false,
            update: Some("downloading"),
            ..Scene::new("win11-light-opaque", true, false)
        },
        Scene {
            transparency: false,
            ..Scene::new("win11-dark-opaque", true, true)
        },
        Scene {
            colored: true,
            ..Scene::new("win11-colored-taskbar", true, true)
        },
        Scene {
            linked: true,
            ..Scene::new("win11-dark-linked", true, true)
        },
        Scene {
            locked_empty: true,
            ..Scene::new("win11-dark-detecting", true, true)
        },
        Scene {
            language: Some("de"),
            features: true,
            ..Scene::new("win11-dark-german", true, true)
        },
        Scene {
            overlay: true,
            ..Scene::new("win11-dark-overlay", true, true)
        },
        Scene {
            overlay: true,
            ..Scene::new("win11-light-overlay", true, false)
        },
        Scene {
            overlay: true,
            ..Scene::new("win10-overlay", false, true)
        },
    ]
}

fn monitors(scene: &Scene) -> Value {
    if scene.locked_empty {
        return json!({});
    }
    let mut m = json!({
        "4&2b1&0&UID8388688": {
            "id": "\\\\?\\DISPLAY#BOE0900#4&2b1&0&UID8388688", "key": "4&2b1&0&UID8388688",
            "num": 0, "brightness": 64, "type": "wmi", "min": 0, "max": 100,
            "hwid": ["\\\\?\\DISPLAY", "BOE0900", "4&2b1&0&UID8388688"], "name": "Built-in Display",
            "features": {}, "hdr": "unsupported", "sdrLevel": 0
        },
        "5&7a9822e&1&UID4353": {
            "id": "\\\\?\\DISPLAY#DELA0FF#5&7a9822e&1&UID4353", "key": "5&7a9822e&1&UID4353",
            "num": 1, "brightness": 41.6, "type": "ddcci", "brightnessType": 16, "min": 0, "max": 100,
            "hwid": ["\\\\?\\DISPLAY", "DELA0FF", "5&7a9822e&1&UID4353"], "name": "DELL U2723QE",
            "features": {
                "0x10": [41, 100, 0], "0x13": false, "0x12": [70, 100], "0xD6": [1, 5],
                "0x60": [15, [15, 17, 27]], "0x62": [30, 100]
            },
            "hdr": "unsupported", "sdrLevel": 0
        },
        "5&7a9822e&1&UID4355": {
            "id": "\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355", "key": "5&7a9822e&1&UID4355",
            "num": 2, "brightness": 24, "type": "ddcci", "brightnessType": 16, "min": 0, "max": 100,
            "hwid": ["\\\\?\\DISPLAY", "GSM7707", "5&7a9822e&1&UID4355"],
            "name": "LG HDR 4K with a rather long name for the row",
            "features": { "0x10": [24, 100, 0], "0x12": [50, 100] },
            "hdr": "unsupported", "sdrLevel": 40
        }
    });
    if scene.features {
        m["5&7a9822e&1&UID4355"]["hdr"] = json!("active");
    }
    m
}

fn settings(scene: &Scene) -> Value {
    let mut s = json!({
        "isWin11": scene.win11,
        "enableSunValley": scene.win11,
        "theme": "default",
        "updateInterval": 500,
        "scrollFlyoutAmount": 2,
        "sleepAction": "ps",
        "ddcPowerOffValue": 5,
        "linkedLevelsActive": scene.linked,
        "useAcrylic": true,
        "names": { "\\\\?\\DISPLAY#BOE0900#4&2b1&0&UID8388688": "" },
        "monitorFeatures": {},
        "monitorFeaturesSettings": {},
    });
    if scene.features {
        s["monitorFeatures"] =
            json!({ "DELA0FF": { "0x12": true, "0x62": true, "0x60": true, "0xD6": true } });
    }
    s
}

fn theme(scene: &Scene) -> Value {
    let light = u32::from(!scene.dark);
    json!({
        "AppsUseLightTheme": light,
        "EnableTransparency": u32::from(scene.transparency),
        "SystemUsesLightTheme": light,
        "ColorPrevalence": u32::from(scene.colored),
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

fn localization(language: Option<&str>) -> Value {
    let read = |name: &str| -> Value {
        let path = format!(
            "{}/../../src/localization/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(json!({}))
    };
    json!({ "desired": language.map_or(json!({}), read), "default": read("en") })
}

/// The window: a desktop, the stand-in material, and the panel.
struct Stage {
    panel: Entity<Panel>,
    card: Rc<Cell<Option<CardLayout>>>,
    dark: bool,
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.panel.read(cx).theme();
        let overlay = self.panel.read(cx).model().mode() == DisplayMode::Overlay;
        let palette = theme.palette(overlay);
        let mut stage =
            div()
                .size_full()
                .relative()
                .bg(rgb(if self.dark { 0x3a4a5c } else { 0x9fb8d0 }));
        if let Some(card) = self.card.get() {
            let material = if theme.dark || theme.colored_taskbar {
                rgba(0x2c2c2cff)
            } else {
                rgba(0xf3f3f3ff)
            };
            let mut m = div()
                .absolute()
                .left(card.bounds.left())
                .top(card.bounds.top())
                .w(card.bounds.size.width)
                .h(card.bounds.size.height)
                .rounded(px(card.corner_radius))
                .bg(material);
            if let Some(border) = palette.border {
                m = m.border_1().border_color(border);
            }
            stage = stage.child(m);
        }
        stage.child(div().absolute().size_full().child(self.panel.clone()))
    }
}

fn apply(stage: &mut Stage, scene: &Scene, window: &mut Window, cx: &mut Context<Stage>) {
    stage.dark = scene.dark;
    stage.panel.update(cx, |panel, cx| {
        panel.host_event("localization-updated", &localization(scene.language), cx);
        panel.host_event("settings-updated", &settings(scene), cx);
        panel.host_event("theme-settings", &theme(scene), cx);
        panel.host_event("update-colors", &colors(), cx);
        panel.host_event("sliders-locked", &json!(scene.locked_empty), cx);
        panel.host_event("monitors-updated", &monitors(scene), cx);
        let update = match scene.update {
            Some("available") => {
                json!({ "version": "v1.17.0", "show": true, "downloading": false })
            }
            Some(_) => json!({ "version": "v1.17.0", "show": false, "downloading": true }),
            None => json!(false),
        };
        panel.host_event("latest-version", &update, cx);
        panel.host_event("updateProgress", &json!(42), cx);
        let mode = if scene.overlay {
            DisplayMode::Overlay
        } else {
            DisplayMode::Normal
        };
        panel.set_display_mode(mode, cx);
        panel.set_placement(
            Placement {
                anchor: Anchor::TopLeft,
                inset: MARGIN,
            },
            cx,
        );
        panel.set_visible(true, window, cx);
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/tt-ui-shots"
    ));
    let mut single = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--out" => out = rest.next().map(PathBuf::from).unwrap_or(out),
            name => single = Some(name.to_owned()),
        }
    }
    let all = scenes();
    let chosen: Vec<Scene> = match &single {
        Some(name) => all
            .into_iter()
            .filter(|s| s.name == name.as_str())
            .collect(),
        None => all,
    };
    if chosen.is_empty() {
        eprintln!(
            "No such scene. Scenes: {}",
            scenes()
                .iter()
                .map(|s| s.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
        return;
    }
    let keep_open = single.is_some();
    std::fs::create_dir_all(&out).expect("make the output folder");

    // SAFETY: no preconditions; called before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    gpui_platform::application().run(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(80.0), px(80.0)),
                size: size(px(400.0), px(720.0)),
            })),
            titlebar: None,
            focus: false,
            show: true,
            inactive_frame_interval: None,
            ..Default::default()
        };
        cx.spawn(async move |cx| {
            let card: Rc<Cell<Option<CardLayout>>> = Rc::new(Cell::new(None));
            let handle = cx
                .update(|cx| {
                    let card = card.clone();
                    cx.open_window(options, move |window, cx| {
                        cx.new(|cx| {
                            let on_card = Rc::new({
                                let card = card.clone();
                                move |layout: CardLayout| {
                                    card.set(Some(layout));
                                    println!(
                                        "card: {:?}, radius {}",
                                        layout.bounds, layout.corner_radius
                                    );
                                }
                            });
                            let panel = cx.new(|cx| {
                                Panel::new(
                                    PanelOptions {
                                        send: Rc::new(|channel: &str, data: Value| {
                                            println!("send {channel} {data}")
                                        }),
                                        on_card,
                                    },
                                    window,
                                    cx,
                                )
                            });
                            cx.observe(&panel, |_, _, cx| cx.notify()).detach();
                            Stage {
                                panel,
                                card,
                                dark: true,
                            }
                        })
                    })
                })
                .await
                .expect("open the window");
            for scene in &chosen {
                handle
                    .update(cx, |stage, window, cx| apply(stage, scene, window, cx))
                    .ok();
                cx.background_executor()
                    .timer(Duration::from_millis(900))
                    .await;
                // The stage redraws once the card is known
                handle.update(cx, |_, _, cx| cx.notify()).ok();
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if keep_open {
                    break;
                }
                let path = out.join(format!("{}.bmp", scene.name));
                handle
                    .update(cx, |_, window, _| {
                        let scale = window.scale_factor();
                        let raw = HasWindowHandle::window_handle(window).map(|h| h.as_raw());
                        if let (Ok(RawWindowHandle::Win32(raw)), Some(layout)) = (raw, card.get()) {
                            let image = capture::capture(HWND(raw.hwnd.get() as _));
                            let b = layout.bounds;
                            let px = |v: f32| (v * scale).round() as i32;
                            let image = image.crop(
                                px(f32::from(b.left()) - MARGIN),
                                px(f32::from(b.top()) - MARGIN),
                                px(f32::from(b.size.width) + 2.0 * MARGIN),
                                px(f32::from(b.size.height) + 2.0 * MARGIN),
                            );
                            image.write_bmp(&path);
                            println!("wrote {}", path.display());
                        }
                    })
                    .ok();
            }
            if !keep_open {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
