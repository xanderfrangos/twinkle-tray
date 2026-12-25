//! The select (`<select>`), drawn as Windows' combo box: Windows 11's
//! rounded box with a chevron and a list that opens over it with the chosen
//! item where the box was, then grows out from it; or Windows 10's square
//! box and list. The React window had Chromium's select, whose open list
//! looked like neither.
//!
//! Keys, as Windows' combo box takes them: closed, Up and Down (and Home,
//! End and a letter) choose at once, and Enter, Space, F4 or Alt+Down open
//! the list; open, they move the highlight, Enter, Space, F4, Alt+Up or Tab
//! choose it, and Escape or a press outside closes the list.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, Bounds, BoxShadow, CursorStyle, Hsla, KeyDownEvent,
    Pixels, Role, ScrollHandle, SharedString, anchored, canvas, deferred, div, ease_out_quint,
    point, px, rgb, rgba,
};

use super::{Choice, TextHandler};
use crate::settings::look::Look;
use crate::settings::window::{SettingsWindow, Ui};

/// A Windows 11 item's height, and the gap above and below it.
const ITEM_HEIGHT: f32 = 32.0;
const ITEM_MARGIN_11: f32 = 2.0;
/// The space above the first item and below the last.
const LIST_PADDING_11: f32 = 2.0;
/// How far the list stays from the window's edges.
const WINDOW_MARGIN: f32 = 8.0;
/// The most items the list shows before it scrolls.
const MAX_ITEMS: usize = 12;

/// One select's state between frames.
pub(crate) struct SelectControl {
    choices: Vec<Choice>,
    /// The value shown: the model's, or the one just chosen.
    selected: String,
    /// The model's value when last drawn, to follow changes from outside.
    synced: String,
    on_change: TextHandler,
    /// The item the keys or the pointer are on while the list is open.
    highlighted: usize,
    /// The box, measured at layout, to put the list over it.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    scroll: ScrollHandle,
    /// Counts openings, so each one plays the opening animation and
    /// scrolls the list once.
    opened: u32,
    scrolled_for: u32,
}

impl SelectControl {
    fn index_of(&self, value: &str) -> Option<usize> {
        self.choices.iter().position(|c| c.value == value)
    }

    fn shown_label(&self) -> SharedString {
        self.choices
            .iter()
            .find(|c| c.value == self.selected)
            .map(|c| c.label.clone())
            .unwrap_or_default()
    }
}

/// The geometry of an open list.
struct ListLayout {
    /// The distance from one item's top to the next one's.
    pitch: f32,
    /// The space above the first item.
    padding: f32,
    margin: f32,
    /// The height of the part shown.
    shown: f32,
    /// How far the list is scrolled to show the chosen item.
    scroll: f32,
}

impl ListLayout {
    fn new(look: &Look, count: usize, selected: usize, viewport: f32) -> Self {
        let (padding, margin) = if look.windows11 {
            (LIST_PADDING_11, ITEM_MARGIN_11)
        } else {
            (0.0, 0.0)
        };
        let pitch = ITEM_HEIGHT + 2.0 * margin;
        let full = 2.0 * padding + pitch * count as f32;
        let most = (2.0 * padding + pitch * MAX_ITEMS as f32)
            .min(viewport - 2.0 * WINDOW_MARGIN)
            .max(pitch);
        let shown = full.min(most);
        // The chosen item in the middle of a list that scrolls
        let centre = padding + pitch * selected as f32 + pitch / 2.0;
        let scroll = (centre - shown / 2.0).clamp(0.0, full - shown);
        Self {
            pitch,
            padding,
            margin,
            shown,
            scroll,
        }
    }

    /// The top of item `index` in the shown part.
    fn item_top(&self, index: usize) -> f32 {
        self.padding + self.pitch * index as f32 - self.scroll
    }
}

fn menu_colours(look: &Look) -> (Hsla, Hsla, Hsla, Hsla) {
    // Background, edge, an item under the pointer, the chosen item.
    // Windows 11: `AcrylicInAppFillColorDefault`, `SurfaceStrokeColorFlyout`,
    // `SubtleFillColorSecondary`. Windows 10: the list's accent highlight.
    let bg: Hsla = look.menu_bg().into();
    let c = |v: u32| -> Hsla { rgba(v).into() };
    let accent: Hsla = look.accent.into();
    match (look.windows11, look.dark) {
        (true, true) => (bg, c(0x00000033), c(0xffffff0f), c(0xffffff0f)),
        (true, false) => (bg, c(0x0000000f), c(0x00000009), c(0x00000009)),
        (false, true) => (bg, rgb(0x767676).into(), c(0xffffff1a), accent.opacity(0.6)),
        (false, false) => (bg, rgb(0xcccccc).into(), c(0x0000001a), accent.opacity(0.4)),
    }
}

impl SettingsWindow {
    fn select_open(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(control) = self.controls.selects.get_mut(id) else {
            return;
        };
        control.highlighted = control.index_of(&control.selected).unwrap_or(0);
        control.opened = control.opened.wrapping_add(1);
        self.controls.open_select = Some(id.to_owned());
        cx.notify();
    }

    fn select_close(&mut self, cx: &mut Context<Self>) {
        if self.controls.open_select.take().is_some() {
            cx.notify();
        }
    }

    /// Chooses item `index`: sends it if it is new, and closes the list.
    fn select_choose(&mut self, id: &str, index: usize, cx: &mut Context<Self>) {
        let Some(control) = self.controls.selects.get_mut(id) else {
            return;
        };
        let Some(choice) = control.choices.get(index).cloned() else {
            return;
        };
        control.highlighted = index;
        self.controls.open_select = None;
        if control.selected != choice.value {
            control.selected = choice.value.clone();
            let on_change = control.on_change.clone();
            let messages = on_change(&mut self.model, &choice.value, Instant::now());
            self.dispatch(messages, cx);
        }
        cx.notify();
    }

    /// Moves the highlight while the list is open.
    fn select_highlight(&mut self, id: &str, index: usize, cx: &mut Context<Self>) {
        if let Some(control) = self.controls.selects.get_mut(id) {
            control.highlighted = index;
            control.scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    /// A key on a focused select; true if it took it.
    fn select_key(&mut self, id: &str, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(control) = self.controls.selects.get(id) else {
            return false;
        };
        let count = control.choices.len();
        if count == 0 {
            return false;
        }
        let open = self.controls.open_select.as_deref() == Some(id);
        let current = if open {
            control.highlighted
        } else {
            control.index_of(&control.selected).unwrap_or(0)
        };
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let alt = keystroke.modifiers.alt;
        let target = match key {
            "up" if !alt => Some(current.saturating_sub(1)),
            "down" if !alt => Some((current + 1).min(count - 1)),
            "home" => Some(0),
            "end" => Some(count - 1),
            "pageup" if open => Some(current.saturating_sub(MAX_ITEMS - 1)),
            "pagedown" if open => Some((current + MAX_ITEMS - 1).min(count - 1)),
            _ => None,
        };
        if let Some(target) = target {
            if open {
                self.select_highlight(id, target, cx);
            } else {
                self.select_choose(id, target, cx);
            }
            return true;
        }
        // Enter and Space are GPUI's keyboard click, on their release
        // ([`Ui::select`]'s click handler)
        match key {
            // F4 and Alt+Up or Down open the list, or keep the highlighted
            // item and close it
            "f4" => {
                if open {
                    self.select_choose(id, current, cx);
                } else {
                    self.select_open(id, cx);
                }
                true
            }
            "up" | "down" if alt => {
                if open {
                    self.select_choose(id, current, cx);
                } else {
                    self.select_open(id, cx);
                }
                true
            }
            "escape" if open => {
                self.select_close(cx);
                true
            }
            "tab" => {
                // Tab keeps the highlighted item and moves on (also done on
                // losing focus, for when Root takes the key first)
                if open {
                    self.select_choose(id, current, cx);
                }
                false
            }
            _ => {
                // A letter goes to the next item that starts with it
                let typed = keystroke.key_char.as_deref().unwrap_or(key);
                let mut chars = typed.chars();
                let (Some(letter), None) = (chars.next(), chars.next()) else {
                    return false;
                };
                if !letter.is_alphanumeric() || keystroke.modifiers.control {
                    return false;
                }
                let letter = letter.to_lowercase().to_string();
                let starts = |i: usize| {
                    control.choices[i]
                        .label
                        .to_lowercase()
                        .starts_with(letter.as_str())
                };
                let Some(found) = (1..=count)
                    .map(|n| (current + n) % count)
                    .find(|&i| starts(i))
                else {
                    return true;
                };
                if open {
                    self.select_highlight(id, found, cx);
                } else {
                    self.select_choose(id, found, cx);
                }
                true
            }
        }
    }
}

impl Ui<'_, '_> {
    /// A select (`<select>`) showing `selected` among `choices`.
    pub fn select(
        &mut self,
        id: &str,
        choices: Vec<Choice>,
        selected: &str,
        label: impl Into<SharedString>,
        on_change: impl Fn(
            &mut crate::settings::SettingsModel,
            &str,
            Instant,
        ) -> Vec<crate::model::Message>
        + 'static,
    ) -> AnyElement {
        let on_change: TextHandler = Rc::new(on_change);
        let open = self.win.controls.open_select.as_deref() == Some(id);
        let fresh = !self.win.controls.selects.contains_key(id);
        let control = self
            .win
            .controls
            .selects
            .entry(id.to_owned())
            .or_insert_with(|| SelectControl {
                choices: Vec::new(),
                selected: selected.to_owned(),
                synced: selected.to_owned(),
                on_change: on_change.clone(),
                highlighted: 0,
                bounds: Rc::new(Cell::new(None)),
                scroll: ScrollHandle::new(),
                opened: 0,
                scrolled_for: 0,
            });
        control.on_change = on_change;
        control.choices = choices;
        if control.synced != selected {
            control.synced = selected.to_owned();
            control.selected = selected.to_owned();
        }
        let shown = control.shown_label();
        let bounds = control.bounds.clone();

        let look = self.look;
        let key: SharedString = SharedString::from(format!("select-{id}"));
        let focus = self.win.focus_handle(&key, self.cx);
        if fresh {
            // Focus moving away (Tab, which Root takes first) keeps the
            // highlighted item and closes the list
            let id = id.to_owned();
            let on_blur = self.cx.on_blur(&focus, self.window, move |this, _, cx| {
                if this.controls.open_select.as_deref() == Some(&id) {
                    let highlighted = this.controls.selects.get(&id).map(|c| c.highlighted);
                    if let Some(index) = highlighted {
                        this.select_choose(&id, index, cx);
                    }
                }
            });
            self.win.subscriptions.push(on_blur);
        }
        let label: SharedString = label.into();
        // Placed at the box's corner: without it the canvas would start
        // after the padding
        let measure = canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full();
        let toggle = {
            let id = id.to_owned();
            self.cx
                .listener(move |this, e: &gpui::ClickEvent, window, cx| {
                    // Enter or Space on an open list chooses the highlighted
                    // item
                    if matches!(e, gpui::ClickEvent::Keyboard(_))
                        && this.controls.open_select.as_deref() == Some(&id)
                    {
                        let highlighted = this.controls.selects.get(&id).map(|c| c.highlighted);
                        if let Some(index) = highlighted {
                            this.select_choose(&id, index, cx);
                        }
                        return;
                    }
                    // The press that closed the list (outside it, on this box)
                    // doesn't open it again
                    let closed_now =
                        this.controls
                            .select_closed
                            .take()
                            .is_some_and(|(closed, at)| {
                                closed == id && at.elapsed() < Duration::from_millis(400)
                            });
                    if this.controls.open_select.as_deref() == Some(&id) {
                        this.select_close(cx);
                    } else if !closed_now {
                        let focus = this.focus_handle(&format!("select-{id}"), cx);
                        window.focus(&focus, cx);
                        this.select_open(&id, cx);
                    }
                })
        };
        let keys = {
            let id = id.to_owned();
            self.cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                if this.select_key(&id, e, cx) {
                    cx.stop_propagation();
                }
            })
        };
        let mut field = div()
            .id(key.clone())
            .relative()
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::ComboBox)
            .aria_label(label)
            .aria_value(shown.clone())
            .aria_expanded(open)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w(px(200.0))
            .max_w(px(360.0))
            .h(px(if look.windows11 { 32.0 } else { 34.0 }))
            .pl(px(11.0))
            .pr(px(11.0))
            .bg(look.control_bg)
            .text_size(px(14.0))
            .text_color(look.text)
            .cursor(CursorStyle::PointingHand)
            .on_click(toggle)
            .on_key_down(keys)
            .child(measure)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(shown),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(look.icon_font)
                    .text_size(px(12.0))
                    .text_color(look.text_mid)
                    .child("\u{E70D}"),
            );
        field = if look.windows11 {
            field
                .rounded(px(look.radius))
                .border_1()
                .border_color(look.control_border)
                .hover(move |s| s.bg(look.control_hover))
                .focus_visible(move |s| s.border_color(look.focus))
        } else {
            field
                .border_2()
                .border_color(look.input_border)
                .hover(move |s| s.border_color(look.input_border_hover))
                .focus_visible(move |s| s.border_color(look.focus))
        };
        if open && let Some(menu) = self.select_menu(id) {
            field = field.child(menu);
        }
        field.into_any_element()
    }

    /// The open list of select `id`, over its box.
    fn select_menu(&mut self, id: &str) -> Option<AnyElement> {
        let look = self.look;
        let viewport = self.window.viewport_size();
        let control = self.win.controls.selects.get_mut(id)?;
        let field = control.bounds.get()?;
        let count = control.choices.len();
        if count == 0 {
            return None;
        }
        let selected = control.index_of(&control.selected).unwrap_or(0);
        let layout = ListLayout::new(&look, count, selected, f32::from(viewport.height));
        if control.scrolled_for != control.opened {
            control.scrolled_for = control.opened;
            control
                .scroll
                .set_offset(point(px(0.0), px(-layout.scroll)));
        }
        // The chosen item over the box, inside the window
        let chosen_top = layout.item_top(selected) + layout.margin;
        let field_middle = f32::from(field.top()) + f32::from(field.size.height) / 2.0;
        let top = (field_middle - ITEM_HEIGHT / 2.0 - chosen_top).clamp(
            WINDOW_MARGIN,
            (f32::from(viewport.height) - WINDOW_MARGIN - layout.shown).max(WINDOW_MARGIN),
        );
        let width = f32::from(field.size.width);
        let left = f32::from(field.left())
            .min(f32::from(viewport.width) - WINDOW_MARGIN - width)
            .max(WINDOW_MARGIN);

        let (bg, edge, hover, chosen_bg) = menu_colours(&look);
        let highlighted = control.highlighted;
        let mut items = Vec::with_capacity(count);
        for (index, choice) in control.choices.iter().enumerate() {
            let is_chosen = index == selected;
            let is_hot = index == highlighted;
            let choose = {
                let id = id.to_owned();
                self.cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    this.select_choose(&id, index, cx);
                })
            };
            let hovered = {
                let id = id.to_owned();
                self.cx.listener(move |this, on: &bool, _, cx| {
                    if *on {
                        this.select_highlight_quietly(&id, index, cx);
                    }
                })
            };
            let mut item = div()
                .id(SharedString::from(format!("select-{id}-{index}")))
                .role(Role::ListBoxOption)
                .aria_label(choice.label.clone())
                .aria_selected(is_chosen)
                .aria_position_in_set(index + 1)
                .aria_size_of_set(count)
                .relative()
                .flex_none()
                .flex()
                .items_center()
                .h(px(ITEM_HEIGHT))
                .mx(px(if look.windows11 { 5.0 } else { 0.0 }))
                .my(px(layout.margin))
                .px(px(if look.windows11 { 11.0 } else { 12.0 }))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .cursor(CursorStyle::PointingHand)
                .on_click(choose)
                .on_hover(hovered)
                .child(choice.label.clone());
            if look.windows11 {
                item = item.rounded(px(4.0));
            }
            if is_chosen {
                item = item.bg(chosen_bg);
            }
            if is_hot && !(is_chosen && !look.windows11) {
                item = item.bg(hover);
            }
            if is_chosen && look.windows11 {
                // The accent pill beside the chosen item
                item = item.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px((ITEM_HEIGHT - 16.0) / 2.0))
                        .w(px(3.0))
                        .h(px(16.0))
                        .rounded(px(1.5))
                        .bg(look.nav_indicator),
                );
            }
            items.push(item.into_any_element());
        }

        let list = div()
            .id(SharedString::from(format!("select-{id}-list")))
            .role(Role::ListBox)
            .size_full()
            .py(px(layout.padding))
            .overflow_y_scroll()
            .track_scroll(&control.scroll)
            .children(items);

        // Opens out from the chosen item, as Windows 11's does
        let band_top = (chosen_top - layout.margin).clamp(0.0, layout.shown);
        let band_bottom = (band_top + layout.pitch).min(layout.shown);
        let shown = layout.shown;
        let close = self.cx.listener({
            let id = id.to_owned();
            move |this, _: &gpui::MouseDownEvent, _, cx| {
                this.controls.select_closed = Some((id.clone(), Instant::now()));
                this.select_close(cx);
            }
        });
        let opened = control.opened;
        let animation = || {
            Animation::new(Duration::from_millis(if look.windows11 {
                200
            } else {
                120
            }))
            .with_easing(ease_out_quint())
        };
        let top_at = move |t: f32| band_top * (1.0 - t);
        // The list keeps its place while the card grows around it
        let content = div()
            .absolute()
            .left_0()
            .w_full()
            .h(px(shown))
            .child(list)
            .with_animation(
                SharedString::from(format!("select-{id}-list-{opened}")),
                animation(),
                move |content, t| content.top(px(-top_at(t))),
            );
        let mut card = div()
            .absolute()
            .left_0()
            .w_full()
            .overflow_hidden()
            .bg(bg)
            .border_1()
            .border_color(edge)
            .text_size(px(14.0))
            .text_color(look.text)
            .on_mouse_down_out(close)
            .occlude()
            .child(content);
        if look.windows11 {
            card = card.rounded(px(8.0)).shadow(vec![BoxShadow {
                color: gpui::black().opacity(if look.dark { 0.26 } else { 0.14 }),
                offset: point(px(0.0), px(8.0)),
                // CSS's 16 px; GPUI's blur is half CSS's
                blur_radius: px(8.0),
                spread_radius: px(0.0),
                inset: false,
            }]);
        }
        let card = card.with_animation(
            SharedString::from(format!("select-{id}-open-{opened}")),
            animation(),
            move |card, t| {
                let top = top_at(t);
                let bottom = band_bottom + (shown - band_bottom) * t;
                card.top(px(top)).h(px(bottom - top))
            },
        );
        Some(
            deferred(
                anchored()
                    .position(point(px(left), px(top)))
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .child(div().relative().w(px(width)).h(px(shown)).child(card)),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl SettingsWindow {
    /// The pointer moved onto an item: highlight it without scrolling.
    fn select_highlight_quietly(&mut self, id: &str, index: usize, cx: &mut Context<Self>) {
        if let Some(control) = self.controls.selects.get_mut(id)
            && control.highlighted != index
        {
            control.highlighted = index;
            cx.notify();
        }
    }
}
