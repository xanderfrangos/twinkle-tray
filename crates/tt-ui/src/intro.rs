//! The intro window (plan phase 5d), ported from `IntroWindow.jsx`,
//! `intro-preload.js` and `intro.scss`. Rows IW1 to IW14 of
//! `FEATURE_CHECKLIST.md` section 5 are named where they drive the code.
//!
//! # What the window needs from the app
//!
//! - **When** (IW1): at start, before the panel, if `userClosedIntro` is
//!   false. One window: bring the open one forward instead of making another.
//! - **Window** (IW2, IW3): [`SIZE`], frameless (`titlebar: None`),
//!   transparent background, not resizable, minimisable or maximisable,
//!   title "Twinkle Tray", a taskbar button, centred on the primary display.
//!   It has no drag area, as today.
//! - **Messages**: `request-localization` as it opens (to the core), and
//!   `close-intro` from the button: the shell closes the window and the core
//!   saves `userClosedIntro: true` (IW11). Closing it any other way saves
//!   nothing (IW12, kept: a decision for later).
//! - **Events**: `localization-updated`, through [`Intro::host_event`].

use crate::Send;
use crate::i18n::Translations;
use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, App, Context, FontWeight, Image, ImageFormat, Size, Task, Window,
    div, img, px, rgb, rgba,
};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// The window's size in DIPs (IW2).
pub const SIZE: Size<gpui::Pixels> = Size {
    width: px(500.0),
    height: px(650.0),
};

/// How long each step of the video shows.
const STEP: Duration = Duration::from_millis(2300);

/// The video's steps (plan check G7: a still first). The 9 s video shows a
/// cursor opening the hidden icons, dragging Twinkle Tray's icon onto the
/// taskbar, then clicking it to open the panel. A single still lost the
/// drag, so the four frames that tell it show in turn.
const STEPS: [&[u8]; 4] = [
    include_bytes!("../assets/intro-1.jpg"),
    include_bytes!("../assets/intro-2.jpg"),
    include_bytes!("../assets/intro-3.jpg"),
    include_bytes!("../assets/intro-4.jpg"),
];

const LOGO: &[u8] = include_bytes!("../assets/logo.png");

/// What the intro opens with.
pub struct IntroOptions {
    /// Where its messages go: `request-localization` and `close-intro`.
    pub send: Send,
    /// The Windows 11 look (IW8). Today it follows whether Segoe Fluent
    /// Icons is installed, which is the same as running Windows 11.
    pub windows11: bool,
}

/// The intro window's view.
pub struct Intro {
    send: Send,
    windows11: bool,
    strings: Translations,
    steps: Vec<Arc<Image>>,
    logo: Arc<Image>,
    step: usize,
    _timer: Task<()>,
}

impl Intro {
    pub fn new(options: IntroOptions, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        // IW10: the strings come from the core, as the page asked for them
        (options.send)("request-localization", Value::Null);
        let timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STEP).await;
                let advanced = this.update(cx, |this, cx| {
                    this.step = (this.step + 1) % STEPS.len();
                    cx.notify();
                });
                if advanced.is_err() {
                    break;
                }
            }
        });
        Self {
            send: options.send,
            windows11: options.windows11,
            strings: Translations::default(),
            steps: STEPS
                .iter()
                .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes.to_vec())))
                .collect(),
            logo: Arc::new(Image::from_bytes(ImageFormat::Png, LOGO.to_vec())),
            step: 0,
            _timer: timer,
        }
    }

    /// A host-to-page event: only `localization-updated` matters here.
    pub fn host_event(&mut self, channel: &str, data: &Value, cx: &mut Context<Self>) {
        if channel == "localization-updated" {
            self.strings.set(data);
            cx.notify();
        }
    }

    /// The step of the video showing, for tests.
    pub fn step(&self) -> usize {
        self.step
    }
}

impl Render for Intro {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // IW9: the page never followed the theme, so it is always light
        let (background, border, button, button_border) = if self.windows11 {
            (
                rgb(0xf1f3f9),
                rgb(0xaaaaaa),
                rgba(0xffffffc4),
                rgba(0x5c5c5c2b),
            )
        } else {
            (
                rgb(0xffffff),
                rgb(0xdddddd),
                rgba(0xddddddff),
                rgba(0xddddddff),
            )
        };
        let radius = if self.windows11 { px(8.0) } else { px(0.0) };
        let send = self.send.clone();
        let close = div()
            .id("intro-close")
            .mt(px(34.0))
            .w(px(200.0))
            .py(px(16.0))
            .text_size(px(16.0))
            .line_height(px(16.0))
            .bg(button)
            .border_2()
            .border_color(button_border)
            .rounded(if self.windows11 { px(6.0) } else { px(0.0) })
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(0x555555)))
            .child(self.strings.t("GENERIC_CLOSE"))
            // IW11
            .on_click(move |_, _, _| send("close-intro", Value::Null));
        let card = div()
            .absolute()
            .left(px(10.0))
            .right(px(10.0))
            .bottom(px(10.0))
            .top(px(48.0))
            .p(px(20.0))
            .flex()
            .flex_col()
            .items_center()
            .bg(background)
            .text_color(rgb(0x000000))
            .border_1()
            .border_color(border)
            .rounded(radius)
            .shadow_md()
            .text_center()
            .child(img(self.logo.clone()).size(px(84.0)).mt(px(-62.0)))
            .child(
                div()
                    .mt(px(22.0))
                    .text_size(px(18.0))
                    .font_weight(FontWeight::BOLD)
                    .child(self.strings.t("INTRO_TITLE")),
            )
            .child(
                div()
                    .mt(px(22.0))
                    .max_w(px(320.0))
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .child(crate::text::paragraph(self.strings.t("INTRO_INSTRUCTIONS"))),
            )
            .child(
                div()
                    .mt(px(22.0))
                    .w(px(402.0))
                    .h(px(302.0))
                    .border_1()
                    .border_color(rgba(0x7a7a7a40))
                    .child(img(self.steps[self.step].clone()).w(px(400.0)).h(px(300.0))),
            )
            .child(close)
            // IW6: invisible for 0.8 s, then fades in. Port: GPUI can't scale
            // a div, so the card no longer grows from 96% as it fades
            .with_animation(
                "intro-in",
                Animation::new(Duration::from_secs(1)),
                |card, t| {
                    let t = ((t - 0.8) / 0.2).clamp(0.0, 1.0);
                    card.opacity(t)
                },
            );
        div()
            .size_full()
            .font_family(if self.windows11 {
                "Segoe UI Variable Text"
            } else {
                "Segoe UI"
            })
            .font_features(crate::text::kerning())
            .child(card)
    }
}

/// The window's bounds: [`SIZE`], centred on the primary display (IW2).
pub fn bounds(cx: &App) -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::centered(None, SIZE, cx)
}
