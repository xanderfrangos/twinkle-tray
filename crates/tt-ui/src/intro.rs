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
//! - **Events**: `localization-updated`, `theme-settings` and
//!   `settings-updated`, through [`Intro::host_event`].

use crate::Send;
use crate::i18n::Translations;
use crate::theme::{Fonts, Theme};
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
    /// The settings, as the host keeps them (`isWin11`, `theme`).
    pub settings: Value,
    /// Windows' personalization values (the last `theme-settings`), or
    /// `null`.
    pub theme: Value,
}

/// The intro window's view.
pub struct Intro {
    send: Send,
    settings: Value,
    registry: Value,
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
            settings: options.settings,
            registry: options.theme,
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

    /// A host-to-page event: the strings, the theme and the settings.
    pub fn host_event(&mut self, channel: &str, data: &Value, cx: &mut Context<Self>) {
        match channel {
            "localization-updated" => self.strings.set(data),
            "theme-settings" => self.registry = data.clone(),
            "settings-updated" if data.is_object() => self.settings = data.clone(),
            _ => return,
        }
        cx.notify();
    }

    /// The look: dark or light, and the Windows 11 style.
    ///
    /// Fix (checklist IW8): the Windows 11 look followed whether Segoe Fluent
    /// Icons was installed, not the Windows UI Style setting; it now follows
    /// the setting (`isWin11`), as the panel and settings window do.
    /// Fix (checklist IW9): the page never followed the theme, so it was
    /// always light; it now follows the theme as the settings window does.
    pub fn theme(&self) -> Theme {
        Theme::from_inputs(
            &self.registry,
            &Value::Null,
            &self.settings,
            Fonts::default(),
        )
    }

    /// The step of the video showing, for tests.
    pub fn step(&self) -> usize {
        self.step
    }
}

impl Render for Intro {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme();
        let windows11 = theme.windows11;
        // `vars.scss`: --page-background, --tray-border (Windows 11) or
        // --window-border, --button-background, --button-border, and the
        // hover colour (--button-highlight, or --input-border's border)
        let look = match (windows11, theme.dark) {
            (true, false) => (0xf1f3f9ff, 0xaaaaaaff, 0xffffffc4, 0x5c5c5c2b, 0xfffffffa),
            (true, true) => (0x202020ff, 0x434343ff, 0x8a8a8a2b, 0x9797972b, 0xb1b1b123),
            (false, false) => (0xffffffff, 0xddddddff, 0xddddddff, 0xddddddff, 0x555555ff),
            (false, true) => (0x030303ff, 0x222222ff, 0x222222ff, 0x222222ff, 0x6f6f6fff),
        };
        let (background, border, button, button_border, hover) = (
            rgba(look.0),
            rgba(look.1),
            rgba(look.2),
            rgba(look.3),
            rgba(look.4),
        );
        let text = if theme.dark {
            rgb(0xffffff)
        } else {
            rgb(0x000000)
        };
        let radius = if windows11 { px(8.0) } else { px(0.0) };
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
            .rounded(if windows11 { px(6.0) } else { px(0.0) })
            .cursor_pointer()
            .hover(move |style| {
                if windows11 {
                    style.bg(hover)
                } else {
                    style.border_color(hover)
                }
            })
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
            .text_color(text)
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
            .font_family(if windows11 {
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
