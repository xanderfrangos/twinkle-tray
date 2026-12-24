//! The Twinkle Tray panel in GPUI, following BrightnessPanel.jsx, Slider.jsx and the
//! Windows 11 rules in panel.scss and slider.scss. Sizes are CSS pixels from those files.
//! The displays are made up; nothing here talks to a monitor.
use std::time::Duration;

use accesskit::ActionData;
use gpui::prelude::*;
use gpui::{
    AccessibleAction, Animation, AnimationExt as _, Bounds, BoxShadow, Context, CursorStyle, FocusHandle, FontWeight,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role,
    ScrollDelta, ScrollEvent, SharedString, Window, canvas, div, ease_in_out, point, px, relative,
    rgb, rgba,
};

pub const MARGIN: f32 = 12.0;
pub const CARD_WIDTH: f32 = 356.0;
const ITEM_HEIGHT: f32 = 73.0;

pub struct Theme {
    pub dark: bool,
    /// Accent colour for the slider, 0xRRGGBB
    pub accent: u32,
}

struct Monitor {
    name: &'static str,
    icon: &'static str,
    level: f32,
}

pub struct Panel {
    theme: Theme,
    monitors: Vec<Monitor>,
    linked: bool,
    tracks: Vec<Bounds<Pixels>>,
    dragging: Option<usize>,
    hovered: Option<usize>,
    wheel: f32,
    focus: Vec<FocusHandle>,
    pub renders: usize,
}

impl Panel {
    pub fn new(theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Clicking another window dismisses the flyout
        cx.observe_window_activation(window, |_, window, _| {
            if !window.is_window_active() { crate::post(crate::WM_HIDE) }
        }).detach();
        let monitors = vec![
            Monitor { name: "Test Display One", icon: "\u{E770}", level: 50.0 },
            Monitor { name: "Test Display Two", icon: "\u{E7F4}", level: 70.0 },
        ];
        Panel {
            theme,
            tracks: vec![Bounds::default(); monitors.len()],
            focus: monitors.iter().map(|_| cx.focus_handle()).collect(),
            monitors,
            linked: false,
            dragging: None,
            hovered: None,
            wheel: 0.0,
            renders: 0,
        }
    }

    pub fn track(&self, index: usize) -> Bounds<Pixels> { self.tracks[index] }

    pub fn toggle_link(&mut self, cx: &mut Context<Self>) {
        self.linked = !self.linked;
        if self.linked { self.set_level(0, self.monitors[0].level, cx); }
        cx.notify();
    }

    pub fn levels(&self) -> Vec<f32> { self.monitors.iter().map(|m| m.level).collect() }

    fn set_level(&mut self, index: usize, level: f32, cx: &mut Context<Self>) {
        let level = level.round().clamp(0.0, 100.0);
        for (i, monitor) in self.monitors.iter_mut().enumerate() {
            if i == index || self.linked { monitor.level = level; }
        }
        cx.notify();
    }

    /// A range input's thumb centre runs from 5 px inside one end to 5 px inside the other.
    fn drag_to(&mut self, index: usize, x: Pixels, cx: &mut Context<Self>) {
        let track = self.tracks[index];
        let width = f32::from(track.size.width) - 10.0;
        if width > 0.0 {
            self.set_level(index, (f32::from(x - track.left()) - 5.0) / width * 100.0, cx);
        }
    }

    fn text(&self) -> gpui::Rgba { if self.theme.dark { rgb(0xffffff) } else { rgb(0x000000) } }

    fn slider(&self, index: usize, name: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let level = self.monitors[index].level;
        let accent = rgb(self.theme.accent);
        let (track, ring) = if self.theme.dark { (rgb(0x9b9b9b), rgb(0x414141)) } else { (rgb(0x868686), rgb(0xffffff)) };
        let hot = self.hovered == Some(index) || self.dragging == Some(index);
        let (from, to) = if hot { (10.0, 13.0) } else { (13.0, 10.0) };
        let step = |amount: f32| {
            let this = cx.entity().downgrade();
            move |_: Option<&ActionData>, _: &mut Window, cx: &mut gpui::App| {
                this.update(cx, |this, cx| this.set_level(index, this.monitors[index].level + amount, cx)).ok();
            }
        };
        let this = cx.entity();
        let set = this.downgrade();
        div()
            .id(("slider", index))
            .relative()
            .top(px(2.0))
            .flex_1()
            .h(px(18.0))
            .track_focus(&self.focus[index])
            .tab_index(0)
            .role(Role::Slider)
            .aria_label(name)
            .aria_numeric_value(level as f64)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .aria_numeric_value_step(1.0)
            .on_a11y_action(AccessibleAction::Increment, step(1.0))
            .on_a11y_action(AccessibleAction::Decrement, step(-1.0))
            .on_a11y_action(AccessibleAction::SetValue, move |data, _, cx| {
                if let Some(ActionData::NumericValue(v)) = data {
                    set.update(cx, |this, cx| this.set_level(index, *v as f32, cx)).ok();
                }
            })
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                window.focus(&this.focus[index], cx);
                this.dragging = Some(index);
                this.drag_to(index, e.position.x, cx);
            }))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                let level = this.monitors[index].level;
                let to = match e.keystroke.key.as_str() {
                    "left" | "down" => level - 1.0,
                    "right" | "up" => level + 1.0,
                    "pagedown" => level - 10.0,
                    "pageup" => level + 10.0,
                    "home" => 0.0,
                    "end" => 100.0,
                    _ => return,
                };
                this.set_level(index, to, cx);
            }))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                this.hovered = if *on { Some(index) } else { None };
                cx.notify();
            }))
            // Measures the track, and follows the pointer outside it during a drag
            .child(canvas(
                {
                    let this = this.clone();
                    move |bounds, _, cx| this.update(cx, |this, _| this.tracks[index] = bounds)
                },
                move |_, _, window, _| {
                    let up = this.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, _, _, cx| {
                        this.update(cx, |this, cx| if this.dragging == Some(index) { this.drag_to(index, e.position.x, cx) });
                    });
                    window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                        up.update(cx, |this, cx| if this.dragging == Some(index) { this.dragging = None; cx.notify() });
                    });
                },
            ).absolute().size_full())
            .child(div().absolute().top(px(7.0)).left_0().w_full().h(px(4.0)).rounded_full().bg(track))
            .child(div().absolute().top(px(7.0)).left_0().w(relative(level / 100.0)).h(px(4.0)).rounded_full().bg(accent))
            .child(
                div().absolute().top_0().left_0().right(px(10.0)).h_full().child(
                    div()
                        .absolute()
                        .left(relative(level / 100.0))
                        .ml(px(-4.0))
                        .size(px(18.0))
                        .rounded_full()
                        .bg(ring)
                        .shadow(vec![BoxShadow {
                            color: gpui::black().opacity(0.6), offset: point(px(0.0), px(0.5)),
                            blur_radius: px(3.0), spread_radius: px(0.0), inset: false,
                        }])
                        .flex().items_center().justify_center()
                        .child(div().rounded_full().bg(accent).with_animation(
                            ("thumb", index * 2 + hot as usize),
                            Animation::new(Duration::from_millis(150)).with_easing(ease_in_out),
                            move |dot, t| dot.size(px(from + (to - from) * t)),
                        )),
                ),
            )
    }

    fn row(&self, index: usize, name: SharedString, icon: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(("row", index))
            .h(px(ITEM_HEIGHT))
            .flex().flex_col()
            .on_scroll_wheel(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                // One notch is one step, whatever the system's lines-per-notch setting
                match e.delta {
                    ScrollDelta::Lines(d) => this.wheel = d.y.signum(),
                    ScrollDelta::Pixels(d) => this.wheel += f32::from(d.y) / 40.0,
                }
                let steps = this.wheel.trunc();
                this.wheel -= steps;
                if steps != 0.0 { this.set_level(index, this.monitors[index].level + steps, cx); }
            }))
            .child(
                div().flex().items_center().h(px(20.0)).mb(px(2.0))
                    .child(div().font_family("Segoe Fluent Icons").text_size(px(22.0)).line_height(px(22.0)).mr(px(10.0)).child(icon))
                    .child(div().font_family("Segoe UI Variable Small").font_weight(FontWeight::LIGHT).text_size(px(14.5)).child(name.clone())),
            )
            .child(
                div().flex().items_center().h(px(32.0))
                    .child(self.slider(index, name, cx))
                    .child(
                        div().w(px(52.0)).ml(px(5.0)).mr(px(-10.0)).flex().justify_center()
                            .text_size(px(22.0)).line_height(px(32.0))
                            .child(format!("{}", self.monitors[index].level)),
                    ),
            )
    }

    fn icon(&self, id: &'static str, label: &'static str, glyph: &'static str) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .tab_index(0)
            .cursor(CursorStyle::PointingHand)
            .text_size(px(18.0))
            .line_height(px(18.0))
            .opacity(0.7)
            .hover(|s| s.opacity(1.0))
            .child(glyph)
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let scale = window.scale_factor();
        let dark = self.theme.dark;
        let border = if dark { rgba(0xc5c5c528) } else { rgba(0x41414144) };
        let bar = if dark { rgba(0x0000002e) } else { rgba(0x0000000a) };
        let mut link = self.icon("link", "Link levels", "\u{E71B}")
            .on_click(cx.listener(|this, _, _, cx| this.toggle_link(cx)));
        if self.linked { link = link.text_color(rgb(self.theme.accent)).opacity(1.0); }

        let rows: Vec<_> = if self.linked {
            vec![self.row(0, "All Displays".into(), "\u{E7F4}", cx).into_any_element()]
        } else {
            (0..self.monitors.len()).map(|i| {
                let m = &self.monitors[i];
                self.row(i, m.name.into(), m.icon, cx).into_any_element()
            }).collect()
        };

        div()
            .size_full()
            .relative()
            .font_family("Segoe UI Variable Text")
            .text_color(self.text())
            .on_key_down(|e: &KeyDownEvent, window, cx| match e.keystroke.key.as_str() {
                "escape" => crate::post(crate::WM_HIDE),
                "tab" if e.keystroke.modifiers.shift => window.focus_prev(cx),
                "tab" => window.focus_next(cx),
                _ => {}
            })
            // The margin around the card is part of the window; clicking it dismisses
            .on_mouse_down(MouseButton::Left, |_, _, _| crate::post(crate::WM_HIDE))
            .child(
                div()
                    .id("card")
                    .absolute()
                    .left(px(MARGIN))
                    .bottom(px(MARGIN))
                    .w(px(CARD_WIDTH))
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .flex().flex_col()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Tells the composition card where to draw the acrylic
                    .child(canvas(
                        move |b, _, _| crate::card::set_rect(
                            (f32::from(b.left()) * scale).round(), (f32::from(b.top()) * scale).round(),
                            (f32::from(b.size.width) * scale).round(), (f32::from(b.size.height) * scale).round()),
                        |_, _, _, _| {},
                    ).absolute().size_full())
                    .child(div().p(px(20.0)).pb_0().children(rows))
                    .child(
                        div()
                            .mt(px(5.0)).p(px(20.0))
                            .flex().items_center().justify_between()
                            .bg(bar).rounded_b(px(8.0)).border_t_1().border_color(rgba(0x00000024))
                            .child(div().font_family("Segoe UI Variable Small").font_weight(FontWeight::LIGHT).text_size(px(13.5)).line_height(px(18.0)).child("Adjust Brightness"))
                            .child(
                                div().flex().gap(px(20.0)).font_family("Segoe Fluent Icons")
                                    .child(link)
                                    .child(self.icon("off", "Turn off displays", "\u{F71D}"))
                                    .child(self.icon("settings", "Settings", "\u{E713}")),
                            ),
                    )
                    .child(div().absolute().size_full().rounded(px(8.0)).border_1().border_color(border)),
            )
    }
}
