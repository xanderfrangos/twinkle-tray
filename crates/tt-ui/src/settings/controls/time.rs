//! The time field (`<input type="time">`), drawn as a Windows 11 text box
//! with the hour, the minute and, on a 12-hour clock, AM or PM, in the
//! user's time format as Chromium showed it ([`AppInfo::twelve_hour`]).
//!
//! Keys, as Chromium's time input took them: Left and Right move between
//! the parts, Up and Down change the one with focus, digits type it (moving
//! on once it is full), and A or P set AM or PM. The value goes out as
//! `HH:MM`, 24-hour, once the hour and minute are both set.
//!
//! [`AppInfo::twelve_hour`]: crate::settings::AppInfo::twelve_hour

use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, CursorStyle, KeyDownEvent, MouseButton, Role, SharedString, div, px, rgb};

use super::{TextHandler, bottom_line, parse_time};
use crate::model::Message;
use crate::settings::model::SettingsModel;
use crate::settings::window::{SettingsWindow, Ui};

/// One time field's state between frames.
pub(crate) struct TimeControl {
    /// The hour (0 to 23) and minute shown; `None` until set.
    hour: Option<u8>,
    minute: Option<u8>,
    /// The model's value when last drawn, to follow changes from outside.
    synced: String,
    /// The value last sent.
    sent: String,
    on_change: TextHandler,
    /// The part with focus: hour, minute, AM/PM.
    part: usize,
    /// The first digit typed into the part, waiting for a second.
    typed: Option<u8>,
    twelve_hour: bool,
}

impl TimeControl {
    fn parts(&self) -> usize {
        if self.twelve_hour { 3 } else { 2 }
    }

    fn set_from(&mut self, value: &str) {
        let time = parse_time(value);
        self.hour = time.map(|t| t.hour() as u8);
        self.minute = time.map(|t| t.minute() as u8);
    }

    fn value(&self) -> Option<String> {
        Some(format!("{:02}:{:02}", self.hour?, self.minute?))
    }

    /// The afternoon half of a 12-hour clock.
    fn pm(&self) -> bool {
        self.hour.is_some_and(|h| h >= 12)
    }

    /// Sets the hour from a 12-hour clock's 1 to 12, keeping AM or PM.
    fn set_hour12(&mut self, hour12: u8) {
        let half = if self.pm() { 12 } else { 0 };
        self.hour = Some(half + hour12 % 12);
    }

    fn step(&mut self, up: bool) {
        match self.part {
            0 if self.twelve_hour => {
                let index = self.hour.map(|h| h % 12);
                let next = match (index, up) {
                    (None, true) => 1,
                    (None, false) => 12,
                    (Some(i), true) => (i + 1) % 12,
                    (Some(i), false) => (i + 11) % 12,
                };
                self.set_hour12(next);
            }
            0 => {
                self.hour = Some(match (self.hour, up) {
                    (None, true) => 0,
                    (None, false) => 23,
                    (Some(h), true) => (h + 1) % 24,
                    (Some(h), false) => (h + 23) % 24,
                });
            }
            1 => {
                self.minute = Some(match (self.minute, up) {
                    (None, true) => 0,
                    (None, false) => 59,
                    (Some(m), true) => (m + 1) % 60,
                    (Some(m), false) => (m + 59) % 60,
                });
            }
            _ => self.hour = Some(self.hour.map_or(0, |h| (h + 12) % 24)),
        }
    }

    /// A digit typed into the hour or minute.
    fn digit(&mut self, digit: u8) {
        let next_part = |this: &mut Self| {
            this.typed = None;
            this.part = (this.part + 1).min(this.parts() - 1);
        };
        match (self.part, self.typed.take()) {
            (0, Some(first)) => {
                let hour = first * 10 + digit;
                if self.twelve_hour && (1..=12).contains(&hour) {
                    self.set_hour12(hour);
                } else if !self.twelve_hour && hour <= 23 {
                    self.hour = Some(hour);
                }
                next_part(self);
            }
            (0, None) => {
                let most_first = if self.twelve_hour { 1 } else { 2 };
                if self.twelve_hour && digit != 0 {
                    self.set_hour12(digit);
                } else if !self.twelve_hour {
                    self.hour = Some(digit);
                }
                if digit > most_first {
                    next_part(self);
                } else {
                    self.typed = Some(digit);
                }
            }
            (1, Some(first)) => {
                self.minute = Some(first * 10 + digit);
                next_part(self);
            }
            (1, None) => {
                self.minute = Some(digit);
                if digit > 5 {
                    next_part(self);
                } else {
                    self.typed = Some(digit);
                }
            }
            _ => {}
        }
    }
}

impl SettingsWindow {
    /// Sends the time if it is whole and new.
    fn time_send(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(control) = self.controls.times.get_mut(id) else {
            return;
        };
        cx.notify();
        let Some(value) = control.value() else {
            return;
        };
        if control.sent == value {
            return;
        }
        control.sent = value.clone();
        let on_change = control.on_change.clone();
        let messages = on_change(&mut self.model, &value, Instant::now());
        self.dispatch(messages, cx);
    }

    /// A key on a focused time field; true if it took it.
    fn time_key(&mut self, id: &str, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let am_letter = self.model.app().am.chars().next().unwrap_or('A');
        let pm_letter = self.model.app().pm.chars().next().unwrap_or('P');
        let Some(control) = self.controls.times.get_mut(id) else {
            return false;
        };
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let typed = keystroke.key_char.as_deref().unwrap_or(key);
        match key {
            "left" => {
                control.typed = None;
                control.part = control.part.saturating_sub(1);
                cx.notify();
                return true;
            }
            "right" => {
                control.typed = None;
                control.part = (control.part + 1).min(control.parts() - 1);
                cx.notify();
                return true;
            }
            "up" | "down" => {
                control.typed = None;
                control.step(key == "up");
            }
            "backspace" | "delete" => {
                control.typed = None;
                cx.notify();
                return true;
            }
            _ if keystroke.modifiers.control || keystroke.modifiers.alt => return false,
            _ => {
                let mut chars = typed.chars();
                let (Some(c), None) = (chars.next(), chars.next()) else {
                    return false;
                };
                if let Some(digit) = c.to_digit(10) {
                    control.digit(digit as u8);
                } else if control.twelve_hour && control.part == 2 {
                    let c = c.to_ascii_uppercase();
                    let want_pm = if c == pm_letter.to_ascii_uppercase() {
                        true
                    } else if c == am_letter.to_ascii_uppercase() {
                        false
                    } else {
                        return false;
                    };
                    if control.pm() != want_pm {
                        control.hour = Some(control.hour.map_or(0, |h| (h + 12) % 24));
                    }
                } else {
                    return false;
                }
            }
        }
        self.time_send(id, cx);
        true
    }
}

impl Ui<'_, '_> {
    /// A time field (`<input type="time">`), `HH:MM` in and out, 24-hour.
    pub fn time_field(
        &mut self,
        id: &str,
        value: &str,
        label: impl Into<SharedString>,
        on_change: impl Fn(&mut SettingsModel, &str, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let look = self.look;
        let app = self.win.model.app();
        let (twelve_hour, am, pm) = (
            app.twelve_hour,
            if app.am.is_empty() {
                "AM".to_owned()
            } else {
                app.am.clone()
            },
            if app.pm.is_empty() {
                "PM".to_owned()
            } else {
                app.pm.clone()
            },
        );
        let on_change: TextHandler = std::rc::Rc::new(on_change);
        let control = self
            .win
            .controls
            .times
            .entry(id.to_owned())
            .or_insert_with(|| {
                let mut control = TimeControl {
                    hour: None,
                    minute: None,
                    synced: value.to_owned(),
                    sent: value.to_owned(),
                    on_change: on_change.clone(),
                    part: 0,
                    typed: None,
                    twelve_hour,
                };
                control.set_from(value);
                control
            });
        control.on_change = on_change;
        control.twelve_hour = twelve_hour;
        if control.synced != value {
            control.synced = value.to_owned();
            control.sent = value.to_owned();
            control.set_from(value);
        }
        let hour = control.hour.map_or("--".to_owned(), |h| {
            if twelve_hour {
                format!("{:02}", if h % 12 == 0 { 12 } else { h % 12 })
            } else {
                format!("{h:02}")
            }
        });
        let minute = control
            .minute
            .map_or("--".to_owned(), |m| format!("{m:02}"));
        let half = match control.hour {
            Some(h) if h >= 12 => pm,
            Some(_) => am,
            None => "--".to_owned(),
        };
        let part = control.part;

        let key = format!("time-{id}");
        let focus = self.win.focus_handle(&key, self.cx);
        let focused = focus.is_focused(self.window);
        let spoken = if twelve_hour {
            format!("{hour}:{minute} {half}")
        } else {
            format!("{hour}:{minute}")
        };
        let segment = |index: usize, text: String, ui: &mut Self| {
            let pick = {
                let id = id.to_owned();
                ui.cx
                    .listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                        if let Some(control) = this.controls.times.get_mut(&id) {
                            control.part = index;
                            control.typed = None;
                        }
                        let focus = this.focus_handle(&format!("time-{id}"), cx);
                        window.focus(&focus, cx);
                        cx.notify();
                    })
            };
            let active = focused && part == index;
            let mut piece = div()
                .px(px(1.0))
                .rounded(px(2.0))
                .on_mouse_down(MouseButton::Left, pick)
                .child(text);
            if active {
                piece = piece.bg(look.accent).text_color(rgb(0xffffff));
            }
            piece.into_any_element()
        };
        let mut pieces = vec![
            segment(0, hour, self),
            div().child(":").into_any_element(),
            segment(1, minute, self),
        ];
        if twelve_hour {
            pieces.push(div().w(px(4.0)).into_any_element());
            pieces.push(segment(2, half, self));
        }

        let keys = {
            let id = id.to_owned();
            self.cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                if this.time_key(&id, e, cx) {
                    cx.stop_propagation();
                }
            })
        };
        let mut field = div()
            .id(SharedString::from(key))
            .relative()
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::TimeInput)
            .aria_label(label)
            .aria_value(spoken)
            .flex_none()
            .flex()
            .items_center()
            .h(px(if look.windows11 { 32.0 } else { 34.0 }))
            .pl(px(10.0))
            .pr(px(11.0))
            .bg(look.control_bg)
            .text_size(px(14.0))
            .text_color(look.text)
            .cursor(CursorStyle::IBeam)
            .on_key_down(keys)
            .children(pieces)
            .child(
                div()
                    .ml(px(14.0))
                    .font_family(look.icon_font)
                    .text_size(px(14.0))
                    .text_color(look.text_mid)
                    .child("\u{E823}"),
            );
        field = if look.windows11 {
            field
                .rounded(px(look.radius))
                .border_1()
                .border_color(look.control_border)
                .hover(move |s| s.bg(look.control_hover))
                .child(bottom_line(&look, focused))
        } else {
            field
                .border_2()
                .border_color(if focused {
                    look.focus
                } else {
                    look.input_border
                })
                .hover(move |s| s.border_color(look.input_border_hover))
        };
        field.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(value: &str, twelve_hour: bool) -> TimeControl {
        let mut c = TimeControl {
            hour: None,
            minute: None,
            synced: String::new(),
            sent: String::new(),
            on_change: std::rc::Rc::new(|_, _, _| Vec::new()),
            part: 0,
            typed: None,
            twelve_hour,
        };
        c.set_from(value);
        c
    }

    #[test]
    fn typing_fills_the_parts_and_moves_on() {
        let mut c = control("", false);
        for d in [2, 1, 4, 5] {
            c.digit(d);
        }
        assert_eq!(c.value().as_deref(), Some("21:45"));
        // A first digit that can't start a two-digit hour moves on at once
        let mut c = control("07:30", false);
        c.digit(9);
        assert_eq!((c.hour, c.part), (Some(9), 1));
        c.digit(7);
        assert_eq!(c.value().as_deref(), Some("09:07"));
    }

    #[test]
    fn a_twelve_hour_clock_keeps_am_and_pm() {
        let mut c = control("19:30", true);
        c.digit(1);
        c.digit(1);
        assert_eq!(c.value().as_deref(), Some("23:30"));
        c.part = 0;
        c.step(true);
        assert_eq!(c.value().as_deref(), Some("12:30"), "11 PM then 12 PM");
        c.part = 2;
        c.step(true);
        assert_eq!(c.value().as_deref(), Some("00:30"), "PM to AM");
    }

    #[test]
    fn steps_wrap() {
        let mut c = control("23:59", false);
        c.step(true);
        c.part = 1;
        c.step(true);
        assert_eq!(c.value().as_deref(), Some("00:00"));
    }
}
