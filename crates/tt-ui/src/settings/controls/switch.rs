//! The switch (`input[type="checkbox"]`, which `page.scss` draws as a
//! switch): Windows 11's 44 × 21 pill with a 1.5 px edge, hollow when off
//! and filled with the accent when on, or Windows 10's 50 × 22 one. The
//! knob slides and grows under the pointer over 166 ms, as the CSS
//! transition did.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, BoxShadow, CursorStyle, Role, SharedString, Toggled,
    div, ease_in_out, point, px,
};

use crate::model::Message;
use crate::settings::look::Look;
use crate::settings::model::SettingsModel;
use crate::settings::window::Ui;

/// How a switch was drawn last, to animate from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SwitchDrawn {
    checked: bool,
    hot: bool,
    /// The state before the last change, which the knob moves from.
    was_checked: bool,
    was_hot: bool,
    /// Counts changes, naming each one's animation.
    changes: u32,
}

/// A switch's size and its knob's place, from `page.scss`.
struct Shape {
    width: f32,
    height: f32,
    edge: f32,
}

impl Shape {
    fn of(look: &Look) -> Self {
        if look.windows11 {
            Self {
                width: 44.0,
                height: 21.0,
                edge: 1.5,
            }
        } else {
            Self {
                width: 50.0,
                height: 22.0,
                edge: 2.0,
            }
        }
    }

    /// The knob's size and its left edge inside the border.
    fn knob(&self, look: &Look, checked: bool, hot: bool) -> (f32, f32) {
        let base = 12.0;
        // The knob sits after 3 px of padding; on Windows 11 it grows 1.2
        // times under the pointer and an on knob moves 2 px back
        let (size, travel) = if look.windows11 {
            let size = if hot { base * 1.2 } else { base };
            let travel = match (checked, hot) {
                (true, true) => 22.0,
                (true, false) => 24.0,
                _ => 0.0,
            };
            (size, travel)
        } else {
            (base, if checked { 28.0 } else { 0.0 })
        };
        // Growing keeps the knob's centre
        let left = 3.0 + travel - (size - base) / 2.0;
        (size, left)
    }
}

impl Ui<'_, '_> {
    /// A switch with any value. `on_off` shows "On"/"Off" beside it
    /// (before it on Windows 11, after it on Windows 10, as React did).
    pub fn switch(
        &mut self,
        id: &str,
        checked: bool,
        label: impl Into<SharedString>,
        on_off: bool,
        on_change: impl Fn(&mut SettingsModel, bool, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let text = on_off.then(|| self.t(if checked { "GENERIC_ON" } else { "GENERIC_OFF" }));
        self.switch_with_text(
            id,
            checked,
            label.into(),
            text,
            !self.look.windows11,
            on_change,
        )
    }

    /// A switch with its label written after it (`inputToggle-generic`,
    /// the checkboxes the React pages drew as switches).
    pub fn labelled_switch(
        &mut self,
        id: &str,
        checked: bool,
        label: impl Into<SharedString>,
        on_change: impl Fn(&mut SettingsModel, bool, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let label: SharedString = label.into();
        self.switch_with_text(
            id,
            checked,
            label.clone(),
            Some(label.to_string()),
            true,
            on_change,
        )
    }

    fn switch_with_text(
        &mut self,
        id: &str,
        checked: bool,
        label: SharedString,
        text: Option<String>,
        text_after: bool,
        on_change: impl Fn(&mut SettingsModel, bool, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let look = self.look;
        let key = format!("switch-{id}");
        let focus = self.win.focus_handle(&key, self.cx);
        let hot = self.win.controls.switch_hover.as_deref() == Some(id);
        let drawn = self
            .win
            .controls
            .switches
            .entry(id.to_owned())
            .or_insert(SwitchDrawn {
                checked,
                hot,
                was_checked: checked,
                was_hot: hot,
                changes: 0,
            });
        if drawn.checked != checked || drawn.hot != hot {
            drawn.was_checked = drawn.checked;
            drawn.was_hot = drawn.hot;
            drawn.checked = checked;
            drawn.hot = hot;
            drawn.changes = drawn.changes.wrapping_add(1);
        }
        let (was_checked, was_hot, changes) = (drawn.was_checked, drawn.was_hot, drawn.changes);

        let shape = Shape::of(&look);
        let (from_size, from_left) = shape.knob(&look, was_checked, was_hot);
        let (to_size, to_left) = shape.knob(&look, checked, hot);
        let inner = shape.height - 2.0 * shape.edge;
        let (track_bg, track_edge, knob_bg) = match (checked, look.windows11) {
            (true, _) => (look.switch_on, look.switch_on, look.switch_on_knob),
            (false, true) => (
                if hot {
                    look.control_hover
                } else {
                    look.control_bg
                },
                look.input_border,
                look.input_border,
            ),
            (false, false) => (
                gpui::transparent_black().into(),
                if hot {
                    look.input_border_hover
                } else {
                    look.input_border
                },
                look.input_border_hover,
            ),
        };
        let knob = div().absolute().rounded_full().bg(knob_bg).with_animation(
            SharedString::from(format!("{key}-{changes}")),
            Animation::new(Duration::from_millis(166)).with_easing(ease_in_out),
            move |knob, t| {
                let size = from_size + (to_size - from_size) * t;
                let left = from_left + (to_left - from_left) * t;
                knob.size(px(size))
                    .left(px(left))
                    .top(px((inner - size) / 2.0))
            },
        );
        let track = div()
            .relative()
            .flex_none()
            .w(px(shape.width))
            .h(px(shape.height))
            .rounded_full()
            .bg(track_bg)
            .border(px(shape.edge))
            .border_color(track_edge)
            .child(knob);

        let toggle =
            self.on(move |model, _: &gpui::ClickEvent, now| on_change(model, !checked, now));
        let hover = {
            let id = id.to_owned();
            self.cx.listener(move |this, on: &bool, _, cx| {
                let hovered = this.controls.switch_hover.as_deref() == Some(&id);
                if *on != hovered {
                    this.controls.switch_hover = on.then(|| id.clone());
                    cx.notify();
                }
            })
        };
        let focus_colour = look.focus;
        let mut group = div()
            .id(SharedString::from(key))
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::Switch)
            .aria_label(label)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(4.0))
            .cursor(CursorStyle::PointingHand)
            .on_click(toggle)
            .on_hover(hover)
            .focus_visible(move |s| {
                s.shadow(vec![BoxShadow {
                    color: focus_colour.into(),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(2.0),
                    inset: false,
                }])
            });
        let text = text.map(|t| div().text_size(px(14.0)).text_color(look.text).child(t));
        group = match (text, text_after) {
            (Some(text), true) => group.child(track).child(text),
            (Some(text), false) => group.child(text).child(track),
            (None, _) => group.child(track),
        };
        group.into_any_element()
    }
}
