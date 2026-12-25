//! The flyout panel and hotkey overlay as a GPUI view, drawn from
//! [`PanelModel`]. Sizes are CSS pixels from `panel.scss` and `slider.scss`,
//! which are DIPs here. Row ids in comments (C19, O16, …) are rows of
//! `FEATURE_CHECKLIST.md`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use accesskit::ActionData;
use gpui::prelude::*;
use gpui::{
    AccessibleAction, Anchor, Animation, AnimationExt as _, AnyElement, App, Bounds, BoxShadow,
    CursorStyle, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Role, ScrollDelta, ScrollEvent, SharedString, Stateful,
    Task, Toggled, Window, canvas, div, ease_in_out, point, px, relative, rgb, rgba,
};
use serde_json::Value;

use crate::model::{
    Block, DisplayMode, FeatureRow, Icon, Message, NameRow, PanelModel, SliderId, SliderView,
    UpdateBar, glyph,
};
use crate::theme::{Fonts, Palette, Theme};

/// Messages from the panel, exactly as the React panel sends them over ipc:
/// channel plus JSON payload (`update-brightness`, `set-vcp`, `set-volume`,
/// `set-sdr-brightness`, `sleep-display`, `sleep-displays`, `open-settings`,
/// `send-settings`, `get-update`, `ignore-update`, `clear-update`,
/// `request-monitors`, `request-settings`, `request-colors`,
/// `request-localization`, `get-sliders-locked`, `pause-updates`,
/// `blur-panel`). `null` stands for no payload.
///
/// It is called from GPUI event handlers and timers on the UI thread. A
/// message that hides the panel (`blur-panel`) should be posted to the shell
/// rather than acted on inside the call, so the hide runs after GPUI has
/// finished with the event (plan section 7.3).
pub type Send = Rc<dyn Fn(&str, Value)>;

/// What the panel needs from the app.
pub struct PanelOptions {
    /// Where the panel's messages go.
    pub send: Send,
    /// Called after layout whenever the card's rectangle (window DIPs) or
    /// corner radius changes, so the shell can size the composition card,
    /// material and shadow, and the window.
    ///
    /// It runs deferred, after the frame that laid the card out, still on the
    /// UI thread. Resizing the window inside the call is allowed by GPUI, but
    /// posting the resize is safer.
    pub on_card: Rc<dyn Fn(CardLayout)>,
}

/// Where the card is in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CardLayout {
    /// The card's rectangle, in window DIPs.
    pub bounds: Bounds<Pixels>,
    /// Its corner radius in DIPs: 8 on Windows 11, 0 on Windows 10 (W19, W20).
    pub corner_radius: f32,
}

/// Which window corner the card rests in, and its inset from the window
/// edges (DIPs). The window may be larger than the card; the card keeps its
/// natural height.
///
/// `gpui::Anchor` stands in for a corner: GPUI 0.3.0 has no `Corner` type.
/// The centre anchors work too, which suits the Windows 11 overlay (O13).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// The corner (or edge centre) the card is held against.
    pub anchor: Anchor,
    /// The gap between the card and the window edges it is held against.
    pub inset: f32,
}

impl Default for Placement {
    /// The top-left corner with no inset.
    fn default() -> Self {
        Self {
            anchor: Anchor::TopLeft,
            inset: 0.0,
        }
    }
}

/// The width of the normal panel's card (W3).
pub const CARD_WIDTH: f32 = 356.0;
/// The width of the Windows 11 overlay's card (O13: 216 less the margin).
pub const OVERLAY_WIDTH: f32 = 192.0;

/// The Windows 11 corner radius (W19).
const RADIUS: f32 = 8.0;

/// Slider shapes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SliderStyle {
    /// T7: a 4 px track and a round thumb with a ring.
    Win11,
    /// O16: the Windows 11 track with the thumb hidden.
    Win11Overlay,
    /// T6: a 2 px track and an 8 × 24 thumb.
    Win10,
    /// O19: an upright 11 px bar with a square white thumb.
    Win10Overlay,
}

impl SliderStyle {
    /// Half the thumb's length along the track: the thumb's centre runs from
    /// this far inside one end to this far inside the other, as a range
    /// input's does.
    fn inset(self) -> f32 {
        match self {
            SliderStyle::Win11 | SliderStyle::Win11Overlay => 5.0,
            SliderStyle::Win10 => 4.0,
            SliderStyle::Win10Overlay => 5.5,
        }
    }

    fn vertical(self) -> bool {
        self == SliderStyle::Win10Overlay
    }
}

/// The flyout panel and hotkey overlay.
pub struct Panel {
    model: PanelModel,
    send: Send,
    on_card: Rc<dyn Fn(CardLayout)>,
    placement: Placement,
    last_card: Rc<Cell<Option<CardLayout>>>,
    /// Each slider's track, measured at layout.
    tracks: Rc<RefCell<HashMap<SliderId, Bounds<Pixels>>>>,
    focus: HashMap<String, FocusHandle>,
    dragging: Option<SliderId>,
    hovered: Option<SliderId>,
    /// Pixel scrolling not yet turned into a step.
    wheel: f32,
    /// The number box being typed into, and its text.
    editing: Option<(SliderId, String)>,
    flush_task: Option<Task<()>>,
}

impl Panel {
    /// A panel with no displays yet. Sends the start-up requests (settings,
    /// colours, the sliders lock, displays, translations) through
    /// `options.send` straight away.
    pub fn new(options: PanelOptions, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut model = PanelModel::new();
        model.set_fonts(Fonts::from_names(&cx.text_system().all_font_names()));
        let panel = Self {
            send: options.send,
            on_card: options.on_card,
            placement: Placement::default(),
            last_card: Rc::new(Cell::new(None)),
            tracks: Rc::default(),
            focus: HashMap::new(),
            dragging: None,
            hovered: None,
            wheel: 0.0,
            editing: None,
            flush_task: None,
            model,
        };
        for message in panel.model.startup_messages() {
            (panel.send)(&message.channel, message.data);
        }
        panel
    }

    /// A host-to-page event, by channel, with its JSON payload (the ipc `on`
    /// handlers of panel-preload.js): `monitors-updated`, `settings-updated`,
    /// `localization-updated`, `theme-settings`, `update-colors`,
    /// `latest-version`, `updateProgress`, `sliders-locked`, `display-mode`,
    /// `tray-clicked` and `panelBlur`. Others are ignored (the dropped ones,
    /// such as `request-height` or `mica-wallpaper`).
    ///
    /// `tray-clicked` and `panelBlur` mark the panel shown or hidden, as
    /// [`Self::set_visible`] does, but cannot move focus.
    pub fn host_event(&mut self, channel: &str, data: &Value, cx: &mut Context<Self>) {
        self.model.host_event(channel, data, Instant::now());
        self.schedule_flush(cx);
        cx.notify();
    }

    /// The normal panel or the hotkey overlay (also set by `display-mode`).
    pub fn set_display_mode(&mut self, mode: DisplayMode, cx: &mut Context<Self>) {
        self.model.set_mode(mode);
        cx.notify();
    }

    /// Where the card rests in the window.
    pub fn set_placement(&mut self, placement: Placement, cx: &mut Context<Self>) {
        self.placement = placement;
        cx.notify();
    }

    /// The panel became visible or hidden (showPanel / panelBlur in the
    /// preload). Brightness, feature and input changes are only sent while it
    /// is visible (C22, C38). Either way nothing keeps focus (K12), and a
    /// drag or a half-typed number is dropped.
    pub fn set_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.model.set_visible(visible);
        self.dragging = None;
        self.editing = None;
        window.blur(cx);
        self.schedule_flush(cx);
        cx.notify();
    }

    /// The state behind the view.
    pub fn model(&self) -> &PanelModel {
        &self.model
    }

    /// The look the panel draws with, so the shell can pick the material
    /// (none when [`Theme::transparency`] is off) and the card's border
    /// ([`Theme::palette`]`.border`).
    pub fn theme(&self) -> Theme {
        self.model.theme()
    }

    /// The card's rectangle as last reported to `on_card`.
    pub fn card(&self) -> Option<CardLayout> {
        self.last_card.get()
    }

    /// Sends messages, each after its delay, then sees to the brightness
    /// batch.
    fn dispatch(&mut self, messages: Vec<Message>, cx: &mut Context<Self>) {
        for message in messages {
            if message.delay.is_zero() {
                (self.send)(&message.channel, message.data);
            } else {
                let send = self.send.clone();
                cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(message.delay).await;
                    send(&message.channel, message.data);
                })
                .detach();
            }
        }
        self.schedule_flush(cx);
        cx.notify();
    }

    /// Wakes when the brightness batch is due (C19, C20), for as long as
    /// there is one.
    fn schedule_flush(&mut self, cx: &mut Context<Self>) {
        if self.flush_task.is_some() {
            return;
        }
        let Some(wait) = self.model.next_flush(Instant::now()) else {
            return;
        };
        self.flush_task = Some(cx.spawn(async move |this, cx| {
            let mut wait = wait;
            loop {
                cx.background_executor()
                    .timer(wait.max(Duration::from_millis(1)))
                    .await;
                let next = this.update(cx, |this, cx| {
                    let now = Instant::now();
                    for message in this.model.flush(now) {
                        (this.send)(&message.channel, message.data);
                    }
                    let next = this.model.next_flush(now);
                    if next.is_none() {
                        this.flush_task = None;
                    }
                    cx.notify();
                    next
                });
                match next {
                    Ok(Some(next)) => wait = next,
                    _ => break,
                }
            }
        }));
    }

    fn set_level(&mut self, id: &SliderId, level: f64, cx: &mut Context<Self>) {
        let messages = self.model.set_slider(id, level, Instant::now());
        self.dispatch(messages, cx);
    }

    fn focus_handle(&mut self, key: String, cx: &mut Context<Self>) -> FocusHandle {
        self.focus
            .entry(key)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// K5: a press or drag on the bar, as a level.
    fn drag_to(
        &mut self,
        id: &SliderId,
        position: gpui::Point<Pixels>,
        style: SliderStyle,
        cx: &mut Context<Self>,
    ) {
        let Some(track) = self.tracks.borrow().get(id).copied() else {
            return;
        };
        let inset = style.inset();
        let fraction = if style.vertical() {
            let length = f32::from(track.size.height) - 2.0 * inset;
            (f32::from(track.bottom() - position.y) - inset) / length
        } else {
            let length = f32::from(track.size.width) - 2.0 * inset;
            (f32::from(position.x - track.left()) - inset) / length
        };
        if fraction.is_finite() {
            let level = (f64::from(fraction) * 100.0).round();
            self.set_level(id, level, cx);
        }
    }

    /// K1, K2: one step of `scrollFlyoutAmount` per wheel message, or per
    /// 40 px of touchpad scrolling. Wheel up raises.
    fn wheel(&mut self, id: &SliderId, event: &ScrollEvent, cx: &mut Context<Self>) {
        let steps = match event.delta {
            ScrollDelta::Lines(d) => d.y.signum(),
            ScrollDelta::Pixels(d) => {
                self.wheel += f32::from(d.y) / 40.0;
                let steps = self.wheel.trunc();
                self.wheel -= steps;
                steps
            }
        };
        if steps == 0.0 {
            return;
        }
        if let Some(level) = self.model.slider_level(id) {
            let to = level + f64::from(steps) * self.model.scroll_amount();
            self.set_level(id, to, cx);
        }
    }

    /// K6: the keys a range input takes.
    fn slider_key(&mut self, id: &SliderId, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(level) = self.model.slider_level(id) else {
            return false;
        };
        let level = level.round();
        let to = match key {
            "left" | "down" => level - 1.0,
            "right" | "up" => level + 1.0,
            "pagedown" => level - 10.0,
            "pageup" => level + 10.0,
            "home" => 0.0,
            "end" => 100.0,
            _ => return false,
        };
        self.set_level(id, to, cx);
        true
    }

    /// K7, K8: typing into the number box. Typing after the box got focus
    /// replaces its text, as Tab selects it all in the browser.
    fn number_key(&mut self, id: &SliderId, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        let shown = self
            .model
            .slider_level(id)
            .map(|l| format!("{}", l.round()))
            .unwrap_or_default();
        let current = match &self.editing {
            Some((editing, text)) if editing == id => Some(text.clone()),
            _ => None,
        };
        let text = match key {
            "up" | "down" => {
                self.editing = None;
                return self.slider_key(id, key, cx);
            }
            "backspace" => {
                let mut text = current.unwrap_or(shown);
                text.pop();
                text
            }
            _ => {
                let typed = event.keystroke.key_char.as_deref().unwrap_or(key);
                if typed.len() != 1 || !typed.chars().all(|c| c.is_ascii_digit()) {
                    return false;
                }
                let mut text = current.unwrap_or_default();
                if text.len() < 3 {
                    text.push_str(typed);
                }
                text
            }
        };
        let messages = self.model.type_level(id, &text, Instant::now());
        // A number above 100 shows the 100 it became
        let typed = text.parse::<f64>().ok();
        let text = match (typed, self.model.slider_level(id)) {
            (Some(t), Some(level)) if t != level => format!("{}", level.round()),
            _ => text,
        };
        self.editing = Some((id.clone(), text));
        self.dispatch(messages, cx);
        true
    }

    fn icon_button(
        &mut self,
        id: &'static str,
        label: String,
        glyph: &'static str,
        size: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focus = self.focus_handle(format!("button-{id}"), cx);
        div()
            .id(id)
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::Button)
            .aria_label(label)
            .cursor(CursorStyle::PointingHand)
            .text_size(px(size))
            .line_height(px(size))
            // C3
            .opacity(0.7)
            .hover(|s| s.opacity(1.0))
            .child(glyph)
    }

    /// A slider bar.
    fn slider(
        &mut self,
        view: &SliderView,
        style: SliderStyle,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = view.id.clone();
        let level = view.level as f32 / 100.0;
        let focus = self.focus_handle(format!("slider-{id:?}"), cx);
        let locked = self.model.sliders_locked();
        let hot = self.hovered.as_ref() == Some(&id) || self.dragging.as_ref() == Some(&id);
        let entity = cx.entity();
        let tracks = self.tracks.clone();

        let step = |amount: f64| {
            let this = entity.downgrade();
            let id = id.clone();
            move |_: Option<&ActionData>, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    if let Some(level) = this.model.slider_level(&id) {
                        this.set_level(&id, level.round() + amount, cx);
                    }
                })
                .ok();
            }
        };
        let set_value = {
            let this = entity.downgrade();
            let id = id.clone();
            // Fix (plan section 11, checklist K16): setting the value through
            // the accessibility tree sends it, like any other change
            move |data: Option<&ActionData>, _: &mut Window, cx: &mut App| {
                if let Some(ActionData::NumericValue(v)) = data {
                    let v = *v;
                    this.update(cx, |this, cx| this.set_level(&id, v, cx)).ok();
                }
            }
        };

        let mut bar = div()
            .id(SharedString::from(format!("slider-{id:?}")))
            .relative()
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::Slider)
            .aria_label(view.label.clone())
            .aria_numeric_value(view.level.round())
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .aria_numeric_value_step(1.0)
            .on_a11y_action(AccessibleAction::Increment, step(1.0))
            .on_a11y_action(AccessibleAction::Decrement, step(-1.0))
            .on_a11y_action(AccessibleAction::SetValue, set_value)
            .on_key_down(cx.listener({
                let id = id.clone();
                move |this, e: &KeyDownEvent, _, cx| {
                    if this.slider_key(&id, e.keystroke.key.as_str(), cx) {
                        cx.stop_propagation();
                    }
                }
            }))
            .on_hover(cx.listener({
                let id = id.clone();
                move |this, on: &bool, _, cx| {
                    this.hovered = if *on { Some(id.clone()) } else { None };
                    cx.notify();
                }
            }));
        if !locked {
            // C54: the lock stops presses on the bar (and the model ignores
            // every other way of moving it, C55)
            bar = bar.on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let id = id.clone();
                    move |this, e: &MouseDownEvent, window, cx| {
                        let focus = this.focus_handle(format!("slider-{id:?}"), cx);
                        window.focus(&focus, cx);
                        this.editing = None;
                        this.dragging = Some(id.clone());
                        this.drag_to(&id, e.position, style, cx);
                        cx.stop_propagation();
                    }
                }),
            );
        }
        // Measures the track, and follows the pointer outside it during a drag
        let measure = canvas(
            {
                let id = id.clone();
                move |bounds, _, _| {
                    tracks.borrow_mut().insert(id, bounds);
                }
            },
            {
                let id = id.clone();
                move |_, _, window, _| {
                    let moved = entity.clone();
                    let up = entity;
                    let id_up = id.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, _, _, cx| {
                        moved.update(cx, |this, cx| {
                            if this.dragging.as_ref() == Some(&id) {
                                this.drag_to(&id, e.position, style, cx);
                            }
                        });
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                        up.update(cx, |this, cx| {
                            if this.dragging.as_ref() == Some(&id_up) {
                                this.dragging = None;
                                cx.notify();
                            }
                        });
                    });
                }
            },
        )
        .absolute()
        .size_full();
        bar = bar.child(measure);

        let fill = palette.fill;
        let track = palette.track;
        let bar = match style {
            SliderStyle::Win11 | SliderStyle::Win11Overlay => {
                let bar = bar
                    .h(px(18.0))
                    .flex_1()
                    .child(
                        div()
                            .absolute()
                            .top(px(7.0))
                            .left_0()
                            .w_full()
                            .h(px(4.0))
                            .rounded_full()
                            .bg(track),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(7.0))
                            .left_0()
                            .w(relative(level))
                            .h(px(4.0))
                            .rounded_full()
                            .bg(fill),
                    );
                if style == SliderStyle::Win11Overlay {
                    bar
                } else {
                    // K14: the dot grows from 10 to 13 px and the ring thins
                    let (from, to) = if hot { (10.0, 13.0) } else { (13.0, 10.0) };
                    let ring = palette.thumb_ring;
                    let thumb = palette.thumb;
                    bar.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right(px(10.0))
                            .h_full()
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(level))
                                    .ml(px(-4.0))
                                    .size(px(18.0))
                                    .rounded_full()
                                    .bg(ring)
                                    .shadow(vec![BoxShadow {
                                        color: gpui::black().opacity(0.6),
                                        offset: point(px(0.0), px(0.5)),
                                        blur_radius: px(3.0),
                                        spread_radius: px(0.0),
                                        inset: false,
                                    }])
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div().rounded_full().bg(thumb).with_animation(
                                            SharedString::from(format!("thumb-{id:?}-{hot}")),
                                            Animation::new(Duration::from_millis(150))
                                                .with_easing(ease_in_out),
                                            move |dot, t| dot.size(px(from + (to - from) * t)),
                                        ),
                                    ),
                            ),
                    )
                }
            }
            SliderStyle::Win10 => {
                let thumb = match (hot, palette.thumb_hover) {
                    (true, Some(hover)) => hover,
                    _ => palette.thumb,
                };
                bar.h(px(24.0))
                    .flex_1()
                    .child(
                        div()
                            .absolute()
                            .top(px(11.0))
                            .left_0()
                            .w_full()
                            .h(px(2.0))
                            .bg(track),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(11.0))
                            .left_0()
                            .w(relative(level))
                            .h(px(2.0))
                            .bg(fill),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right(px(8.0))
                            .h_full()
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(level))
                                    .top_0()
                                    .w(px(8.0))
                                    .h(px(24.0))
                                    .rounded(px(20.0))
                                    .bg(thumb),
                            ),
                    )
            }
            SliderStyle::Win10Overlay => bar
                .w(px(11.0))
                .h(px(80.0))
                .bg(track)
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .h(relative(level))
                        .bg(fill),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(11.0))
                        .left_0()
                        .bottom_0()
                        .w_full()
                        .child(
                            div()
                                .absolute()
                                .bottom(relative(level))
                                .left_0()
                                .size(px(11.0))
                                .bg(palette.thumb),
                        ),
                ),
        };
        bar.into_any_element()
    }

    /// The number next to a bar (C17), which can be typed into (K7).
    fn number(
        &mut self,
        view: &SliderView,
        size: f32,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = view.id.clone();
        let focus = self.focus_handle(format!("number-{id:?}"), cx);
        let focused = focus.is_focused(window);
        let text = match &self.editing {
            Some((editing, text)) if *editing == id && focused => text.clone(),
            _ => view.shown(),
        };
        let mut number = div()
            .id(SharedString::from(format!("number-{id:?}")))
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::SpinButton)
            .aria_label(view.label.clone())
            .aria_numeric_value(view.level.round())
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .w(px(width))
            .flex_none()
            .flex()
            .justify_center()
            .items_center()
            .text_size(px(size))
            .whitespace_nowrap()
            .on_key_down(cx.listener({
                let id = id.clone();
                move |this, e: &KeyDownEvent, _, cx| {
                    if this.number_key(&id, e, cx) {
                        cx.stop_propagation();
                    }
                }
            }))
            .child(text);
        if focused {
            number = number.child(
                div()
                    .w(px(1.0))
                    .h(px(size))
                    .ml(px(1.0))
                    .bg(gpui::Hsla::from(rgb(0x808080))),
            );
        }
        if !self.model.sliders_locked() {
            number = number.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.focus(&focus, cx);
                    this.editing = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        }
        number
    }

    /// The bar and the number, dimmed while locked (C54).
    fn range_row(
        &mut self,
        view: &SliderView,
        style: SliderStyle,
        value_size: f32,
        palette: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let bar = self.slider(view, style, palette, cx);
        let number = self
            .number(view, value_size, 52.0, window, cx)
            .ml(px(5.0))
            .mr(px(-10.0));
        div()
            .flex()
            .items_center()
            .flex_1()
            .when(self.model.sliders_locked(), |row| row.opacity(0.35))
            .child(bar)
            .child(number)
    }

    fn name_row(&mut self, name: &NameRow, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let (title_size, weight, font, height) = if theme.variable_font {
            (14.5, FontWeight::LIGHT, theme.small_font(), 20.0)
        } else {
            (16.0, FontWeight::NORMAL, theme.text_font(), 22.0)
        };
        let mut row = div()
            .flex()
            .items_center()
            .h(px(height))
            .when(theme.fluent_icons, |r| r.mb(px(2.0)))
            .child(
                div()
                    .flex_none()
                    .font_family(theme.icon_font())
                    .text_size(px(22.0))
                    .line_height(px(22.0))
                    .mr(px(10.0))
                    .child(name.icon),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(font)
                    .font_weight(weight)
                    .text_size(px(title_size))
                    .truncate()
                    .child(name.name.clone()),
            );
        let locked = self.model.sliders_locked();
        if let Some(power) = &name.power {
            let key = power.monitor.clone();
            let focus = self.focus_handle(format!("power-{key}"), cx);
            // C44
            row = row.child(
                div()
                    .id(SharedString::from(format!("power-{key}")))
                    .track_focus(&focus)
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(power.label.clone())
                    .flex_none()
                    .flex()
                    .items_center()
                    .ml_auto()
                    .p(px(6.0))
                    .my(px(-6.0))
                    .cursor(CursorStyle::PointingHand)
                    // Fix (checklist C55): dimmed while locked, as the
                    // sliders are
                    .opacity(if locked { 0.35 } else { 0.7 })
                    .when(!locked, |b| b.hover(|s| s.opacity(1.0)))
                    .text_size(px(14.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let messages = this.model.toggle_power(&key);
                        this.dispatch(messages, cx);
                    }))
                    .child(
                        div()
                            .font_family("Segoe MDL2 Assets")
                            .text_size(px(16.0))
                            .mr(px(6.0))
                            .child(glyph::POWER),
                    )
                    .child(power.label.clone()),
            );
        }
        row
    }

    fn wheel_listener(
        &self,
        id: &SliderId,
        cx: &mut Context<Self>,
    ) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
        let id = id.clone();
        cx.listener(move |this, e: &ScrollEvent, _, cx| this.wheel(&id, e, cx))
    }

    fn icon(icon: &Icon, theme: &Theme) -> Div {
        match icon {
            Icon::Glyph(g) => div()
                .font_family(theme.icon_font())
                .text_size(px(22.0))
                .child(g.clone()),
            // C36, C40
            Icon::Text(t) => div()
                .min_w(px(22.0))
                .flex()
                .justify_center()
                .text_size(px(if t == "SDR" { 12.5 } else { 13.0 }))
                .child(t.clone()),
        }
    }

    /// A block in the normal panel.
    fn block(
        &mut self,
        index: usize,
        block: &Block,
        theme: &Theme,
        palette: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = if theme.windows11 {
            SliderStyle::Win11
        } else {
            SliderStyle::Win10
        };
        match block {
            Block::Message { text, centered } => div()
                .my(px(13.0))
                .when(*centered, |d| d.text_center().pb(px(15.0)))
                .child(text.clone())
                .into_any_element(),
            // C10, K1, K3: the whole block takes the wheel
            Block::Simple { name, slider } => {
                let name_row = self.name_row(name, theme, cx);
                let range = self.range_row(slider, style, 22.0, palette, window, cx);
                div()
                    .id(("block", index))
                    .h(px(73.0))
                    .flex()
                    .flex_col()
                    .on_scroll(self.wheel_listener(&slider.id, cx))
                    .child(name_row)
                    .child(div().flex().items_center().h(px(32.0)).child(range))
                    .into_any_element()
            }
            // C11
            Block::Extended { name, rows } => {
                let name_row = self.name_row(name, theme, cx);
                let mut out = div()
                    .flex()
                    .flex_col()
                    .child(div().pb(px(8.0)).child(name_row));
                for (i, row) in rows.iter().enumerate() {
                    out = out
                        .child(self.feature_row(index, i, row, style, theme, palette, window, cx));
                }
                out.into_any_element()
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn feature_row(
        &mut self,
        block: usize,
        index: usize,
        row: &FeatureRow,
        style: SliderStyle,
        theme: &Theme,
        palette: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match row {
            FeatureRow::Slider { icon, slider, .. } => {
                let range = self.range_row(slider, style, 16.0, palette, window, cx);
                div()
                    .id(SharedString::from(format!("row-{block}-{index}")))
                    .h(px(34.0))
                    .flex()
                    .items_center()
                    .on_scroll(self.wheel_listener(&slider.id, cx))
                    .child(Self::icon(icon, theme).flex_none().pr(px(18.0)))
                    .child(range)
                    .into_any_element()
            }
            // C34
            FeatureRow::Inputs {
                monitor,
                icon,
                label,
                options,
            } => {
                let mut buttons = div()
                    .id(SharedString::from(format!("inputs-{block}-{index}")))
                    .flex()
                    .flex_wrap()
                    .gap(px(3.0))
                    .role(Role::Group)
                    .aria_label(label.clone())
                    // Fix (checklist C55)
                    .when(self.model.sliders_locked(), |b| b.opacity(0.35));
                for (i, option) in options.iter().enumerate() {
                    let key = monitor.clone();
                    let code = option.code.clone();
                    let focus = self.focus_handle(format!("input-{key}-{i}"), cx);
                    let press = {
                        let key = key.clone();
                        let code = code.clone();
                        move |this: &mut Self, cx: &mut Context<Self>| {
                            let messages = this.model.select_input(&key, &code, Instant::now());
                            this.dispatch(messages, cx);
                        }
                    };
                    let mut button = div()
                        .id(SharedString::from(format!("input-{key}-{i}")))
                        .role(Role::Button)
                        .aria_label(option.label.clone())
                        .h(px(if theme.windows11 { 30.0 } else { 34.0 }))
                        .px(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(14.0))
                        .font_weight(if theme.windows11 {
                            FontWeight::NORMAL
                        } else {
                            FontWeight::MEDIUM
                        })
                        .bg(palette.button)
                        .when(theme.windows11, |b| {
                            b.rounded(px(6.0))
                                .border_1()
                                .border_color(palette.button_border)
                        })
                        .when(!theme.windows11, |b| {
                            b.border_2().border_color(palette.button_border)
                        })
                        .child(option.label.clone());
                    if option.current {
                        button = button.opacity(0.5);
                    } else {
                        let hover_bg = palette.button_hover;
                        let hover_border = palette.button_border_hover;
                        button = button
                            .track_focus(&focus)
                            .tab_index(0)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg).border_color(hover_border))
                            .on_click(cx.listener(move |this, _, _, cx| press(this, cx)));
                    }
                    buttons = buttons.child(button);
                }
                div()
                    .id(SharedString::from(format!("row-{block}-{index}")))
                    .min_h(px(60.0))
                    .flex()
                    .items_center()
                    .child(Self::icon(icon, theme).flex_none().pr(px(18.0)))
                    .child(buttons.flex_1())
                    .into_any_element()
            }
        }
    }

    /// The title and buttons: a header on Windows 10, a footer on Windows 11
    /// (C1, C2).
    fn titlebar(&mut self, theme: &Theme, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let bar = self.model.titlebar();
        let size = if theme.windows11 { 18.0 } else { 22.0 };
        let mut icons = div().flex().gap(px(20.0)).font_family(theme.icon_font());
        if let Some(active) = bar.link {
            let mut link = self
                .icon_button("link", bar.link_label.clone(), glyph::LINK, size, cx)
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    let messages = this.model.toggle_link();
                    this.dispatch(messages, cx);
                }));
            if active {
                // C27
                link = link.text_color(palette.link_active).opacity(1.0);
            }
            icons = icons.child(link);
        }
        if let Some(label) = bar.turn_off.clone() {
            icons = icons.child(
                self.icon_button("off", label, glyph::TURN_OFF, size, cx)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let messages = this.model.turn_off_displays();
                        this.dispatch(messages, cx);
                    })),
            );
        }
        icons = icons.child(
            self.icon_button("settings", bar.settings.clone(), glyph::SETTINGS, size, cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    let messages = this.model.open_settings();
                    this.dispatch(messages, cx);
                })),
        );
        let title = if theme.variable_font {
            div()
                .font_family(theme.small_font())
                .font_weight(FontWeight::LIGHT)
                .text_size(px(13.5))
        } else {
            div().text_size(px(14.5))
        }
        .flex_1()
        .min_w_0()
        .truncate()
        .line_height(px(18.0))
        .child(bar.title);

        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.0))
            .child(title)
            .child(icons);
        if theme.windows11 {
            row.mt(px(5.0))
                .p(px(20.0))
                .bg(palette.bar)
                .rounded_b(px(RADIUS))
                .border_t_1()
                .border_color(palette.bar_line)
        } else {
            row.mb(px(20.0))
        }
    }

    /// The update banner (C58, C61).
    fn update_bar(
        &mut self,
        theme: &Theme,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let bar = self.model.update_bar()?;
        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .p(px(15.0))
            .bg(palette.update_bar)
            .text_color(rgb(0xffffff))
            .text_size(px(13.0))
            .line_height(px(13.0));
        Some(match bar {
            UpdateBar::Available {
                text,
                install,
                dismiss,
            } => {
                let install_focus = self.focus_handle("update-install".into(), cx);
                let dismiss_focus = self.focus_handle("update-dismiss".into(), cx);
                row.child(div().flex_1().min_w_0().truncate().opacity(0.8).child(text))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_none()
                            .child(
                                div()
                                    .id("update-install")
                                    .track_focus(&install_focus)
                                    .tab_index(0)
                                    .role(Role::Link)
                                    .aria_label(install.clone())
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .hover(|s| s.opacity(0.8))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let messages = this.model.install_update();
                                        this.dispatch(messages, cx);
                                    }))
                                    .child(install),
                            )
                            .child(
                                div()
                                    .id("update-dismiss")
                                    .track_focus(&dismiss_focus)
                                    .tab_index(0)
                                    .role(Role::Button)
                                    .aria_label(dismiss)
                                    .cursor(CursorStyle::PointingHand)
                                    .ml(px(6.0))
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .font_family(theme.icon_font())
                                    .hover(|s| s.opacity(0.8))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let messages = this.model.dismiss_update();
                                        this.dispatch(messages, cx);
                                    }))
                                    .child(glyph::DISMISS),
                            ),
                    )
            }
            UpdateBar::Downloading { progress } => row
                .child(
                    div().flex_1().pr(px(15.0)).child(
                        div()
                            .id("update-progress")
                            .relative()
                            .w_full()
                            .max_w(px(320.0))
                            .h(px(5.0))
                            .bg(rgba(0xffffff33))
                            .role(Role::ProgressIndicator)
                            .aria_numeric_value(progress)
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .h_full()
                                    .w(relative((progress / 100.0).clamp(0.0, 1.0) as f32))
                                    .bg(rgb(0xffffff)),
                            ),
                    ),
                )
                .child(div().flex_none().child(format!("{progress}%"))),
        })
    }

    /// The normal panel's contents.
    fn normal(
        &mut self,
        theme: &Theme,
        palette: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let blocks = self.model.blocks();
        let mut list = div().flex().flex_col();
        for (i, block) in blocks.iter().enumerate() {
            // C15: space between two extended blocks
            if i > 0
                && matches!(block, Block::Extended { .. })
                && matches!(blocks[i - 1], Block::Extended { .. })
            {
                list = list.child(div().h(px(11.0)));
            }
            list = list.child(self.block(i, block, theme, palette, window, cx));
        }
        let update = self.update_bar(theme, palette, cx);
        let titlebar = self.titlebar(theme, palette, cx);
        let mut out = Vec::new();
        if theme.windows11 {
            out.push(div().p(px(20.0)).pb_0().child(list).into_any_element());
            out.extend(update.map(IntoElement::into_any_element));
            out.push(titlebar.into_any_element());
        } else {
            out.push(
                div()
                    .p(px(15.0))
                    .pb_0()
                    .child(titlebar)
                    .child(list)
                    .into_any_element(),
            );
            out.extend(update.map(IntoElement::into_any_element));
        }
        out
    }

    /// The hotkey overlay's contents (O16, O17, O19, O21).
    fn overlay(
        &mut self,
        theme: &Theme,
        palette: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let blocks = self.model.blocks();
        if theme.windows11 {
            let mut list = div().flex().flex_col().py(px(12.0)).px(px(15.0));
            for (i, block) in blocks.iter().enumerate() {
                let row = div()
                    .id(("overlay-row", i))
                    .h(px(28.0))
                    .flex()
                    .items_center();
                let (icon, size) = match block {
                    Block::Simple { name, .. } => (name.icon, 15.0),
                    _ => (glyph::BRIGHTNESS, 16.0),
                };
                // O17: a display with only an SDR row is an empty row
                let row = match block.brightness() {
                    Some(slider) => {
                        let bar = self.slider(slider, SliderStyle::Win11Overlay, palette, cx);
                        let number = self.number(slider, 13.0, 32.0, window, cx).pr(px(4.0));
                        row.on_scroll(self.wheel_listener(&slider.id, cx))
                            .child(
                                div()
                                    .w(px(26.0))
                                    .flex_none()
                                    .font_family(theme.icon_font())
                                    .text_size(px(size))
                                    .child(icon),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .items_center()
                                    .when(self.model.sliders_locked(), |r| r.opacity(0.35))
                                    .child(bar)
                                    .child(number),
                            )
                    }
                    None if matches!(block, Block::Message { .. }) => continue,
                    None => row,
                };
                list = list.child(row);
            }
            vec![list.into_any_element()]
        } else {
            let mut list = div().flex().flex_row().py(px(2.0)).px(px(13.0));
            for (i, block) in blocks.iter().enumerate() {
                let Some(slider) = block.first_slider() else {
                    continue;
                };
                let bar = self.slider(slider, SliderStyle::Win10Overlay, palette, cx);
                let number = self.number(slider, 13.0, 40.0, window, cx);
                list = list.child(
                    div()
                        .id(("overlay-column", i))
                        .w(px(40.0))
                        .h(px(134.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .on_scroll(self.wheel_listener(&slider.id, cx))
                        .when(self.model.sliders_locked(), |c| c.opacity(0.35))
                        .child(div().mt(px(14.0)).child(bar))
                        .child(number.mt(px(8.0))),
                );
            }
            vec![list.into_any_element()]
        }
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.model.theme();
        let overlay = self.model.mode() == DisplayMode::Overlay;
        let palette = theme.palette(overlay);
        // A half-typed number ends when its box loses focus
        if let Some((id, _)) = &self.editing {
            let key = format!("number-{id:?}");
            if !self.focus.get(&key).is_some_and(|f| f.is_focused(window)) {
                self.editing = None;
            }
        }
        let radius = if theme.windows11 { RADIUS } else { 0.0 };
        let width = match (overlay, theme.windows11) {
            (false, _) => Some(CARD_WIDTH),
            (true, true) => Some(OVERLAY_WIDTH),
            // O19: as wide as its columns
            (true, false) => None,
        };
        let contents = if overlay {
            self.overlay(&theme, &palette, window, cx)
        } else {
            self.normal(&theme, &palette, window, cx)
        };

        let on_card = self.on_card.clone();
        let last = self.last_card.clone();
        let report = canvas(
            move |bounds, _, cx| {
                let layout = CardLayout {
                    bounds,
                    corner_radius: radius,
                };
                if last.get() != Some(layout) {
                    last.set(Some(layout));
                    cx.defer(move |_| on_card(layout));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let mut card = div()
            .id("card")
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(radius))
            .text_color(palette.text)
            .when_some(width, |c, w| c.w(px(w)))
            .when_some(palette.background, |c, bg| c.bg(bg))
            // The window outside the card is the shell's (a click there
            // dismisses); inside, presses stop here
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(report)
            .children(contents);
        if self.dragging.is_some() {
            card = card.cursor(CursorStyle::Arrow);
        }

        let inset = px(self.placement.inset);
        let root = div()
            .id("panel-root")
            .size_full()
            .flex()
            .flex_col()
            .p(inset)
            .font_family(theme.text_font())
            // GPUI sets its own DirectWrite features and leaves kerning out,
            // so text came out wider than Chromium's and broke lines
            // elsewhere (plan phase 5d)
            .font_features(crate::text::kerning())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    // K13, S16
                    "escape" => {
                        let messages = this.model.escape();
                        this.dispatch(messages, cx);
                    }
                    "tab" if e.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" => window.focus_next(cx),
                    _ => {}
                }
            }));
        let root = match self.placement.anchor {
            Anchor::TopLeft => root.justify_start().items_start(),
            Anchor::TopRight => root.justify_start().items_end(),
            Anchor::BottomLeft => root.justify_end().items_start(),
            Anchor::BottomRight => root.justify_end().items_end(),
            Anchor::TopCenter => root.justify_start().items_center(),
            Anchor::BottomCenter => root.justify_end().items_center(),
            Anchor::LeftCenter => root.justify_center().items_start(),
            Anchor::RightCenter => root.justify_center().items_end(),
        };
        root.child(card)
    }
}
