//! The slider (`Slider.jsx`'s range input), drawn as the panel draws it
//! (`crate::fluent`): Windows 11's 4 px track and ringed thumb, or Windows
//! 10's 2 px track and upright thumb.
//!
//! A press or drag sets the value; Left, Right, Up, Down, Page Up, Page
//! Down, Home and End move it, as a range input's keys did; the
//! accessibility tree can step or set it. The settings sliders take no
//! wheel (`scrolling={false}` in React).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use accesskit::ActionData;
use gpui::prelude::*;
use gpui::{
    AccessibleAction, AnyElement, App, Bounds, CursorStyle, DispatchPhase, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role, SharedString, Window,
    canvas, div, px,
};

use super::NumberHandler;
use crate::fluent::{self, SliderColors};
use crate::model::Message;
use crate::settings::model::SettingsModel;
use crate::settings::window::{SettingsWindow, Ui};

/// One slider's state between frames.
pub(crate) struct SliderControl {
    /// The value shown, which leads the model's during a drag.
    value: f32,
    /// The model's value when last drawn, to follow changes from outside.
    synced: f32,
    /// The value last sent.
    sent: f32,
    range: (f32, f32),
    on_change: NumberHandler,
    /// Send only when a drag ends (keys and the accessibility tree end
    /// their change at once).
    release_only: bool,
    /// The bar, measured at layout.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl SettingsWindow {
    /// Shows `value` (rounded, within range), and sends it unless the
    /// slider waits for the end of a drag.
    fn slider_set(&mut self, id: &str, value: f32, released: bool, cx: &mut Context<Self>) {
        let Some(control) = self.controls.sliders.get_mut(id) else {
            return;
        };
        let (min, max) = control.range;
        let value = value.round().clamp(min.min(max), max.max(min));
        control.value = value;
        cx.notify();
        if (control.release_only && !released) || control.sent == value {
            return;
        }
        control.sent = value;
        let on_change = control.on_change.clone();
        let messages = on_change(&mut self.model, f64::from(value), Instant::now());
        self.dispatch(messages, cx);
    }

    /// A press or drag at `x`, as a value.
    fn slider_drag_to(&mut self, id: &str, x: Pixels, windows11: bool, cx: &mut Context<Self>) {
        let Some(control) = self.controls.sliders.get(id) else {
            return;
        };
        let Some(bar) = control.bounds.get() else {
            return;
        };
        let inset = if windows11 {
            fluent::WIN11_INSET
        } else {
            fluent::WIN10_INSET
        };
        let length = f32::from(bar.size.width) - 2.0 * inset;
        let fraction = ((f32::from(x - bar.left()) - inset) / length).clamp(0.0, 1.0);
        if !fraction.is_finite() {
            return;
        }
        let (min, max) = control.range;
        self.slider_set(id, min + fraction * (max - min), false, cx);
    }

    fn slider_released(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.controls.slider_drag.as_deref() != Some(id) {
            return;
        }
        self.controls.slider_drag = None;
        if let Some(value) = self.controls.sliders.get(id).map(|c| c.value) {
            self.slider_set(id, value, true, cx);
        }
        cx.notify();
    }

    /// A range input's keys; true if it took the key.
    fn slider_key(&mut self, id: &str, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(control) = self.controls.sliders.get(id) else {
            return false;
        };
        let (min, max) = control.range;
        let value = control.value;
        let to = match key {
            "left" | "down" => value - 1.0,
            "right" | "up" => value + 1.0,
            "pagedown" => value - 10.0,
            "pageup" => value + 10.0,
            "home" => min,
            "end" => max,
            _ => return false,
        };
        self.slider_set(id, to, true, cx);
        true
    }
}

impl Ui<'_, '_> {
    /// A slider from `min` to `max` in steps of 1, sending while dragged.
    pub fn slider(
        &mut self,
        id: &str,
        value: f64,
        min: f64,
        max: f64,
        label: impl Into<SharedString>,
        on_change: impl Fn(&mut SettingsModel, f64, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        self.slider_sending(
            id,
            value,
            (min, max),
            label.into(),
            false,
            Rc::new(on_change),
        )
    }

    /// A slider like [`Self::slider`] that sends only once a drag ends.
    pub fn slider_on_release(
        &mut self,
        id: &str,
        value: f64,
        min: f64,
        max: f64,
        label: impl Into<SharedString>,
        on_change: impl Fn(&mut SettingsModel, f64, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        self.slider_sending(
            id,
            value,
            (min, max),
            label.into(),
            true,
            Rc::new(on_change),
        )
    }

    fn slider_sending(
        &mut self,
        id: &str,
        value: f64,
        (min, max): (f64, f64),
        label: SharedString,
        release_only: bool,
        on_change: NumberHandler,
    ) -> AnyElement {
        let look = self.look;
        let (value, range) = (value as f32, (min as f32, max as f32));
        let dragging = self.win.controls.slider_drag.as_deref() == Some(id);
        let hot = dragging || self.win.controls.slider_hover.as_deref() == Some(id);
        let control = self
            .win
            .controls
            .sliders
            .entry(id.to_owned())
            .or_insert_with(|| SliderControl {
                value,
                synced: value,
                sent: value,
                range,
                on_change: on_change.clone(),
                release_only,
                bounds: Rc::new(Cell::new(None)),
            });
        control.on_change = on_change;
        control.release_only = release_only;
        control.range = range;
        if control.synced != value && !dragging {
            control.synced = value;
            control.value = value;
            control.sent = value;
        }
        let shown = control.value;
        let span = range.1 - range.0;
        let level = if span > 0.0 {
            ((shown - range.0) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let bounds = control.bounds.clone();

        let key = format!("slider-{id}");
        let focus = self.win.focus_handle(&key, self.cx);
        let entity = self.cx.entity();
        let windows11 = look.windows11;
        // Measures the bar, and follows the pointer outside it during a drag
        let measure = canvas(move |b, _, _| bounds.set(Some(b)), {
            let id = id.to_owned();
            move |_, _, window: &mut Window, _| {
                let moved = entity.clone();
                let up = entity;
                let id_up = id.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    moved.update(cx, |this, cx| {
                        if this.controls.slider_drag.as_deref() == Some(&id) {
                            this.slider_drag_to(&id, e.position.x, windows11, cx);
                        }
                    });
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        up.update(cx, |this, cx| this.slider_released(&id_up, cx));
                    }
                });
            }
        })
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let step = |amount: f32| {
            let this = self.cx.entity().downgrade();
            let id = id.to_owned();
            move |_: Option<&ActionData>, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    if let Some(value) = this.controls.sliders.get(&id).map(|c| c.value) {
                        this.slider_set(&id, value + amount, true, cx);
                    }
                })
                .ok();
            }
        };
        let set_value = {
            let this = self.cx.entity().downgrade();
            let id = id.to_owned();
            move |data: Option<&ActionData>, _: &mut Window, cx: &mut App| {
                if let Some(ActionData::NumericValue(v)) = data {
                    let v = *v as f32;
                    this.update(cx, |this, cx| this.slider_set(&id, v, true, cx))
                        .ok();
                }
            }
        };
        let press = {
            let id = id.to_owned();
            self.cx
                .listener(move |this, e: &MouseDownEvent, window, cx| {
                    let focus = this.focus_handle(&format!("slider-{id}"), cx);
                    window.focus(&focus, cx);
                    this.controls.slider_drag = Some(id.clone());
                    this.slider_drag_to(&id, e.position.x, windows11, cx);
                    cx.stop_propagation();
                })
        };
        let keys = {
            let id = id.to_owned();
            self.cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                if this.slider_key(&id, e.keystroke.key.as_str(), cx) {
                    cx.stop_propagation();
                }
            })
        };
        let hover = {
            let id = id.to_owned();
            self.cx.listener(move |this, on: &bool, _, cx| {
                let hovered = this.controls.slider_hover.as_deref() == Some(&id);
                if *on != hovered {
                    this.controls.slider_hover = on.then(|| id.clone());
                    cx.notify();
                }
            })
        };

        let colors = if !windows11 && hot {
            SliderColors {
                thumb: look.text,
                ..look.slider
            }
        } else {
            look.slider
        };
        let parts = if windows11 {
            fluent::win11_bar(level, hot, format!("{key}-{hot}"), colors, true)
        } else {
            fluent::win10_bar(level, colors)
        };
        let focus_colour = look.focus;
        div()
            .id(SharedString::from(key))
            .relative()
            .w_full()
            .h(px(if windows11 {
                fluent::WIN11_BAR_HEIGHT
            } else {
                fluent::WIN10_BAR_HEIGHT
            }))
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::Slider)
            .aria_label(label)
            .aria_numeric_value(f64::from(shown))
            .aria_min_numeric_value(f64::from(range.0))
            .aria_max_numeric_value(f64::from(range.1))
            .aria_numeric_value_step(1.0)
            .on_a11y_action(AccessibleAction::Increment, step(1.0))
            .on_a11y_action(AccessibleAction::Decrement, step(-1.0))
            .on_a11y_action(AccessibleAction::SetValue, set_value)
            .cursor(CursorStyle::PointingHand)
            .on_mouse_down(MouseButton::Left, press)
            .on_key_down(keys)
            .on_hover(hover)
            .rounded(px(2.0))
            .focus_visible(move |s| s.border_1().border_color(focus_colour))
            .child(measure)
            .children(parts)
            .into_any_element()
    }
}
