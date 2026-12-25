//! The pieces pages are built from: setting cards and child rows
//! (`SettingsOption.jsx`), section titles and paragraphs, and the controls.
//! Text boxes, selects, switches, time fields, sliders and formatted text
//! are gpui-component's (check G2); the hotkey recorder (`hotkey.rs`) and
//! the reorderable list (`reorder.rs`) are ours.
//!
//! Every control is made by a [`Ui`] method from an id, the value the model
//! has now, and an `on_change` that changes the model and returns the
//! messages to send. Controls that keep state between frames (text boxes,
//! selects, time fields, sliders) are kept by id: give each one an id that
//! is unique in the window and stable between frames, such as
//! `"general.theme"` or `format!("monitors.name.{key}")`. When the model's
//! value changes from outside (the host sent new settings), the control
//! follows, except a text box that has focus, so a slow echo can't undo
//! typing.

pub mod hotkey;
pub mod reorder;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, CursorStyle, Entity, FocusHandle, Focusable as _, FontWeight, Role, SharedString,
    Subscription, Window, div, px,
};
use gpui_component::IndexPath;
use gpui_component::Side;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{Select, SelectEvent, SelectState};
use gpui_component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use gpui_component::switch::Switch;
use gpui_component::text::TextView;
use gpui_component::time_field::{TimeField, TimeFieldEvent, TimeFieldState};
use serde_json::Value;

use crate::model::Message;
use crate::settings::model::SettingsModel;
use crate::settings::window::{SettingsWindow, Ui};

/// What a text-like control calls with its new text.
pub type TextHandler = Rc<dyn Fn(&mut SettingsModel, &str, Instant) -> Vec<Message>>;
/// What a slider calls with its new value.
pub type NumberHandler = Rc<dyn Fn(&mut SettingsModel, f64, Instant) -> Vec<Message>>;

/// One choice of a select: the value it stands for (an `<option value>`)
/// and its label.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub value: String,
    pub label: SharedString,
}

impl Choice {
    pub fn new(value: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

impl SearchableListItem for Choice {
    type Value = String;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &String {
        &self.value
    }
}

struct SelectControl {
    state: Entity<SelectState<Vec<Choice>>>,
    choices: Vec<Choice>,
    synced: String,
    on_change: TextHandler,
}

struct InputControl {
    state: Entity<InputState>,
    synced: String,
    placeholder: String,
    on_change: TextHandler,
}

struct TimeControl {
    state: Entity<TimeFieldState>,
    synced: String,
    on_change: TextHandler,
}

struct SliderControl {
    state: Entity<SliderState>,
    synced: f32,
    range: (f32, f32),
    on_change: NumberHandler,
    /// Send only when a drag ends (keys and the accessibility tree end
    /// their change at once).
    release_only: bool,
}

/// The stateful controls, by id.
#[derive(Default)]
pub struct Controls {
    selects: HashMap<String, SelectControl>,
    inputs: HashMap<String, InputControl>,
    times: HashMap<String, TimeControl>,
    sliders: HashMap<String, SliderControl>,
    subscriptions: Vec<Subscription>,
}

/// `HH:MM` from a time field.
pub fn time_text(time: jiff::civil::Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// A time field's value from `HH:MM` (seconds ignored); `None` when it
/// doesn't read as a time.
pub fn parse_time(text: &str) -> Option<jiff::civil::Time> {
    let mut parts = text.trim().split(':');
    let hour: i8 = parts.next()?.trim().parse().ok()?;
    let minute: i8 = parts.next()?.trim().parse().ok()?;
    jiff::civil::Time::new(hour, minute, 0, 0).ok()
}

/// Text that may wrap: descriptions, paragraphs, notes and warnings. It
/// takes font, size, colour and line height from its parent.
///
/// The one place to change how wrapped text is drawn: it is
/// [`crate::text::Paragraph`], which keeps right-to-left lines in order.
pub fn description(text: impl Into<SharedString>) -> AnyElement {
    crate::text::paragraph(text).into_any_element()
}

/// A setting card (`SettingsOption`): an icon, a title, a description and
/// content on the left, the control on the right, and child rows below,
/// behind an expand button when `expandable`.
pub struct Row {
    id: SharedString,
    label: Option<SharedString>,
    icon: Option<&'static str>,
    title: Option<AnyElement>,
    description: Option<AnyElement>,
    content: Option<AnyElement>,
    input: Option<AnyElement>,
    children: Vec<AnyElement>,
    expandable: bool,
    force_expandable: bool,
    win10_background: bool,
}

impl Row {
    /// A card; `id` keeps its expanded state.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            title: None,
            description: None,
            content: None,
            input: None,
            children: Vec::new(),
            expandable: false,
            force_expandable: false,
            win10_background: false,
        }
    }

    /// The title (`option-title`), one line.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        let title: SharedString = title.into();
        self.label = Some(title.clone());
        self.title = Some(div().child(title).into_any_element());
        self
    }

    /// The name screen readers give the card's expand button, when the
    /// title is an element.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// A title that is an element (a profile's name box).
    pub fn title_element(mut self, title: impl IntoElement) -> Self {
        self.title = Some(title.into_any_element());
        self
    }

    /// The description under the title, wrapped.
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        if !text.is_empty() {
            self.description = Some(description(text));
        }
        self
    }

    /// A description that is an element (text with a link in it).
    pub fn description_element(mut self, element: impl IntoElement) -> Self {
        self.description = Some(element.into_any_element());
        self
    }

    /// A glyph before the title (`icon="E7F4"`).
    pub fn icon(mut self, glyph: &'static str) -> Self {
        self.icon = Some(glyph);
        self
    }

    /// Content under the description (`content=`).
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// The control on the right (`input=`).
    pub fn input(mut self, input: impl IntoElement) -> Self {
        self.input = Some(input.into_any_element());
        self
    }

    /// A child row ([`Ui::child`]) or any element.
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = AnyElement>) -> Self {
        self.children.extend(children);
        self
    }

    /// The children hide behind an expand button on Windows 11. On Windows
    /// 10 they always show (SW43).
    pub fn expandable(mut self) -> Self {
        self.expandable = true;
        self
    }

    /// Expandable on both styles (the Debug cards, SW43).
    pub fn force_expandable(mut self) -> Self {
        self.expandable = true;
        self.force_expandable = true;
        self
    }

    /// The Windows 10 background (`win10-has-background`).
    pub fn win10_background(mut self) -> Self {
        self.win10_background = true;
        self
    }
}

/// A row inside a card (`SettingsChild`).
pub struct ChildRow {
    icon: Option<&'static str>,
    title: Option<SharedString>,
    description: Option<AnyElement>,
    content: Option<AnyElement>,
    input: Option<AnyElement>,
    stack: bool,
}

impl ChildRow {
    pub fn new() -> Self {
        Self {
            icon: None,
            title: None,
            description: None,
            content: None,
            input: None,
            stack: false,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        if !text.is_empty() {
            self.description = Some(description(text));
        }
        self
    }

    pub fn description_element(mut self, element: impl IntoElement) -> Self {
        self.description = Some(element.into_any_element());
        self
    }

    pub fn icon(mut self, glyph: &'static str) -> Self {
        self.icon = Some(glyph);
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub fn input(mut self, input: impl IntoElement) -> Self {
        self.input = Some(input.into_any_element());
        self
    }

    /// The control under the title on Windows 10 (`win10-stack-input`).
    pub fn stack(mut self) -> Self {
        self.stack = true;
        self
    }
}

impl Default for ChildRow {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether to call the select's handler: the choice is new.
fn changed(synced: &mut String, value: &str) -> bool {
    if synced == value {
        return false;
    }
    *synced = value.to_owned();
    true
}

impl SettingsWindow {
    fn select_changed(&mut self, id: &str, value: &str, cx: &mut Context<Self>) {
        let Some(control) = self.controls.selects.get_mut(id) else {
            return;
        };
        if !changed(&mut control.synced, value) {
            return;
        }
        let on_change = control.on_change.clone();
        let messages = on_change(&mut self.model, value, Instant::now());
        self.dispatch(messages, cx);
    }

    fn input_changed(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(control) = self.controls.inputs.get_mut(id) else {
            return;
        };
        let value = control.state.read(cx).value().to_string();
        control.synced = value.clone();
        let on_change = control.on_change.clone();
        let messages = on_change(&mut self.model, &value, Instant::now());
        self.dispatch(messages, cx);
    }

    fn time_changed(&mut self, id: &str, time: jiff::civil::Time, cx: &mut Context<Self>) {
        let Some(control) = self.controls.times.get_mut(id) else {
            return;
        };
        let value = time_text(time);
        if !changed(&mut control.synced, &value) {
            return;
        }
        let on_change = control.on_change.clone();
        let messages = on_change(&mut self.model, &value, Instant::now());
        self.dispatch(messages, cx);
    }

    fn slider_changed(&mut self, id: &str, value: f32, released: bool, cx: &mut Context<Self>) {
        let Some(control) = self.controls.sliders.get_mut(id) else {
            return;
        };
        if control.synced == value || (control.release_only && !released) {
            return;
        }
        control.synced = value;
        let on_change = control.on_change.clone();
        let messages = on_change(&mut self.model, f64::from(value), Instant::now());
        self.dispatch(messages, cx);
    }
}

/// The focus ring every focusable piece of ours draws.
fn focus_ring<E: Styled + InteractiveElement>(element: E, ring: gpui::Rgba) -> E {
    element
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |s| s.border_color(ring))
}

impl Ui<'_, '_> {
    // MARK: Layout

    /// A page section (`pageSection`) with an optional 28 px title.
    pub fn section(&mut self, title: Option<String>, children: Vec<AnyElement>) -> AnyElement {
        let look = self.look;
        div()
            .w_full()
            .flex()
            .flex_col()
            .pb(px(40.0))
            .when_some(title, |d, title| {
                d.child(
                    div()
                        .id(SharedString::from(format!("title-{title}")))
                        .mb(px(20.0))
                        .text_size(px(28.0))
                        .line_height(px(30.0))
                        .font_family(look.title_font)
                        .font_weight(if look.variable_font() {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .role(Role::Heading)
                        .child(title),
                )
            })
            .children(children)
            .into_any_element()
    }

    /// A paragraph (`<p>`): 14 px in the paler text colour, wrapped.
    pub fn paragraph(&mut self, text: impl Into<SharedString>) -> AnyElement {
        div()
            .w_full()
            .my(px(14.0))
            .text_size(px(14.0))
            .line_height(px(19.0))
            .text_color(self.look.text_mid)
            .child(description(text))
            .into_any_element()
    }

    /// A setting card.
    pub fn row(&mut self, row: Row) -> AnyElement {
        let look = self.look;
        let id = row.id.to_string();
        let expanded = self.win.is_expanded(&id);
        // SW43: Windows 10 shows the children of plain expandable cards
        let collapsible = row.expandable && (look.windows11 || row.force_expandable);
        let show_children = !row.children.is_empty() && (!collapsible || expanded);
        let win10_bg = !look.windows11 && (row.win10_background || row.force_expandable);

        let mut content = div().flex_1().min_w_0().flex().flex_col();
        content = if look.windows11 || win10_bg {
            content.p(px(10.0))
        } else {
            content.py(px(10.0))
        };
        if let Some(title) = row.title {
            content = content.child(
                div()
                    .text_size(px(16.0))
                    .when(!look.windows11, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(title),
            );
        }
        if let Some(desc) = row.description {
            content = content.child(
                div()
                    .mt(px(2.0))
                    .font_family(look.small_font)
                    .text_size(px(if look.windows11 { 12.5 } else { 13.0 }))
                    .line_height(px(17.0))
                    .opacity(if look.windows11 { 0.75 } else { 0.7 })
                    .child(desc),
            );
        }
        if let Some(extra) = row.content {
            content = content.child(div().mt(px(6.0)).child(extra));
        }

        let mut header = div().flex().flex_row().items_center().w_full();
        if look.windows11 {
            header = header.p(px(10.0));
        } else if win10_bg {
            header = header.py(px(5.0)).px(px(10.0));
        }
        if let Some(icon) = row.icon {
            header = header.child(
                div()
                    .flex_none()
                    .w(px(40.0))
                    .pl(px(4.0))
                    .flex()
                    .justify_center()
                    .font_family(look.icon_font)
                    .text_size(px(20.0))
                    .child(icon),
            );
        }
        header = header.child(content);
        if let Some(input) = row.input {
            header = header.child(div().flex_none().p(px(10.0)).child(input));
        }
        if collapsible {
            // Fix (checklist SW48): the arrow is a button Tab reaches
            let focus = self.win.focus_handle(&format!("expand-{id}"), self.cx);
            let toggle_id = id.clone();
            let label = row.label.clone().unwrap_or_else(|| row.id.clone());
            header = header.child(focus_ring(
                div()
                    .id(SharedString::from(format!("expand-{id}")))
                    .track_focus(&focus)
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(label)
                    .aria_expanded(expanded)
                    .flex_none()
                    .w(px(48.0))
                    .h(px(40.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(look.radius))
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(look.nav_hover))
                    .font_family(look.icon_font)
                    .text_size(px(12.0))
                    // SW36: E70D turned over when open
                    .child(if expanded { "\u{E70E}" } else { "\u{E70D}" })
                    .on_click(
                        self.cx
                            .listener(move |this, _, _, cx| this.toggle_expanded(&toggle_id, cx)),
                    ),
                look.focus,
            ));
        }

        let mut card = div().id(row.id.clone()).w_full().flex().flex_col();
        if look.windows11 {
            card = card
                .mb(px(6.0))
                .rounded(px(look.card_radius))
                .when_some(look.card_bg, |d, bg| d.bg(bg))
                .when_some(look.card_border, |d, c| d.border_1().border_color(c));
        } else if win10_bg {
            card = card.mt(px(15.0)).mb(px(20.0)).bg(look.win10_row_bg);
        } else {
            card = card.mb(px(20.0));
        }
        card.child(header)
            .when(show_children, |d| d.children(row.children))
            .into_any_element()
    }

    /// A row inside a card.
    pub fn child(&mut self, child: ChildRow) -> AnyElement {
        let look = self.look;
        let stacked = child.stack && !look.windows11;
        let mut content = div().flex_1().min_w_0().flex().flex_col();
        content = content.py(px(if look.windows11 { 10.0 } else { 7.0 }));
        if let Some(title) = child.title {
            content = content.child(div().text_size(px(14.0)).child(title));
        }
        if let Some(desc) = child.description {
            content = content.child(
                div()
                    .mt(px(2.0))
                    .font_family(look.small_font)
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .opacity(0.75)
                    .child(desc),
            );
        }
        if let Some(extra) = child.content {
            content = content.child(extra);
        }
        let mut row = div()
            .w_full()
            .flex()
            .border_t_1()
            .border_color(look.child_border)
            .px(px(if look.windows11 { 20.0 } else { 10.0 }))
            .py(px(if look.windows11 { 5.0 } else { 0.0 }));
        row = if stacked {
            row.flex_col()
        } else {
            row.flex_row().items_center()
        };
        if let Some(icon) = child.icon {
            row = row.child(
                div()
                    .flex_none()
                    .pr(px(10.0))
                    .font_family(look.icon_font)
                    .text_size(px(20.0))
                    .child(icon),
            );
        }
        row.child(content)
            .when_some(child.input, |d, input| {
                d.child(
                    div()
                        .flex_none()
                        .py(px(if look.windows11 { 10.0 } else { 7.0 }))
                        .child(input),
                )
            })
            .into_any_element()
    }

    // MARK: Buttons and links

    /// A button (`.button`); `primary` for `.button-primary`. `on_click`
    /// changes the model and returns the messages to send.
    pub fn button(
        &mut self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        primary: bool,
        on_click: impl Fn(&mut SettingsModel, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let handler = self.on(move |model, _: &gpui::ClickEvent, now| on_click(model, now));
        self.button_with(id, label, primary, handler)
    }

    /// A button with any click handler ([`Ui::on`], [`Ui::on_view`]).
    pub fn button_with(
        &mut self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        primary: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        let look = self.look;
        let id: SharedString = id.into();
        let focus = self.win.focus_handle(&format!("button-{id}"), self.cx);
        let (bg, hover, text) = if primary {
            (look.primary_bg, look.primary_hover, look.primary_text)
        } else {
            (look.button_bg, look.button_hover, look.text)
        };
        let mut button = div()
            .id(id)
            // Fix (checklist SW48): buttons drawn as `<a>` weren't reached by
            // Tab
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::Button)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .px(px(12.0))
            .h(px(if look.windows11 { 32.0 } else { 34.0 }))
            .rounded(px(look.button_radius))
            .bg(bg)
            .text_color(text)
            .text_size(px(14.0))
            .whitespace_nowrap()
            .cursor(CursorStyle::PointingHand)
            .hover(move |s| s.bg(hover))
            .on_click(on_click);
        button = if look.windows11 {
            focus_ring(button, look.focus)
        } else {
            button
                .border_2()
                .border_color(look.button_border)
                .focus_visible(move |s| s.border_color(look.focus))
                .font_weight(FontWeight::MEDIUM)
        };
        let label: SharedString = label.into();
        button
            .aria_label(label.clone())
            .child(label)
            .into_any_element()
    }

    /// An underlined link that sends `open-url` (`window.openURL`).
    pub fn link(
        &mut self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        target: &str,
    ) -> AnyElement {
        let look = self.look;
        let id: SharedString = id.into();
        let target = target.to_owned();
        let focus = self.win.focus_handle(&format!("link-{id}"), self.cx);
        let label: SharedString = label.into();
        let handler = self.on(move |model, _: &gpui::ClickEvent, _| model.open_url(&target));
        focus_ring(
            div()
                .id(id)
                .track_focus(&focus)
                .tab_index(0)
                .role(Role::Link)
                .aria_label(label.clone())
                .underline()
                .cursor(CursorStyle::PointingHand)
                .text_color(look.text)
                .hover(move |s| s.text_color(look.text_mid))
                .on_click(handler)
                .child(label),
            look.focus,
        )
        .into_any_element()
    }

    // MARK: Switches

    /// `renderToggle(key)`: a switch for a boolean setting, with "On" or
    /// "Off" beside it, that sends `setSetting(key, checked)`. `inverse`
    /// shows the setting's opposite (the "disable…" settings shown as
    /// "enable…").
    pub fn toggle(
        &mut self,
        key: &str,
        label: impl Into<SharedString>,
        inverse: bool,
    ) -> AnyElement {
        let on = self.model().setting_bool(key);
        let key = key.to_owned();
        self.switch(
            &format!("toggle.{key}"),
            on != inverse,
            label,
            true,
            move |model, shown, now| model.set_toggle(&key, shown != inverse, now),
        )
    }

    /// A switch with any value. `on_off` shows "On"/"Off" beside it.
    pub fn switch(
        &mut self,
        id: &str,
        checked: bool,
        label: impl Into<SharedString>,
        on_off: bool,
        on_change: impl Fn(&mut SettingsModel, bool, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let look = self.look;
        let handler = self.on(move |model, checked: &bool, now| on_change(model, *checked, now));
        let mut switch = Switch::new(SharedString::from(id.to_owned()))
            .checked(checked)
            .color(look.switch_on)
            .accessibility_label(label)
            .on_click(handler);
        if on_off {
            let text = self.t(if checked { "GENERIC_ON" } else { "GENERIC_OFF" });
            // Windows 11 puts the text before the switch, Windows 10 after
            switch = switch.label(text).label_side(if look.windows11 {
                Side::Left
            } else {
                Side::Right
            });
        }
        switch.into_any_element()
    }

    // MARK: Selects

    /// A select (`<select>`) showing `selected` among `choices`.
    pub fn select(
        &mut self,
        id: &str,
        choices: Vec<Choice>,
        selected: &str,
        label: impl Into<SharedString>,
        on_change: impl Fn(&mut SettingsModel, &str, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let on_change: TextHandler = Rc::new(on_change);
        let index = |choices: &[Choice]| {
            choices
                .iter()
                .position(|c| c.value == selected)
                .map(|row| IndexPath::default().row(row))
        };
        if let Some(control) = self.win.controls.selects.get_mut(id) {
            control.on_change = on_change;
            if control.choices != choices {
                control.choices = choices.clone();
                let selected = selected.to_owned();
                control.state.update(self.cx, |state, cx| {
                    state.set_items(choices.clone(), self.window, cx);
                    state.set_selected_value(&selected, self.window, cx);
                });
                control.synced = selected;
            } else if control.synced != selected {
                control.synced = selected.to_owned();
                let selected = selected.to_owned();
                control.state.update(self.cx, |state, cx| {
                    state.set_selected_value(&selected, self.window, cx)
                });
            }
        } else {
            let initial = index(&choices);
            let items = choices.clone();
            let window = &mut *self.window;
            let state = self
                .cx
                .new(|cx| SelectState::new(items, initial, window, cx));
            let key = id.to_owned();
            let subscription = self.cx.subscribe_in(
                &state,
                self.window,
                move |this, _, event: &SelectEvent<Vec<Choice>>, _, cx| {
                    let SelectEvent::Confirm(Some(value)) = event else {
                        return;
                    };
                    this.select_changed(&key, value, cx);
                },
            );
            self.win.controls.subscriptions.push(subscription);
            self.win.controls.selects.insert(
                id.to_owned(),
                SelectControl {
                    state,
                    choices,
                    synced: selected.to_owned(),
                    on_change,
                },
            );
        }
        let state = &self.win.controls.selects[id].state;
        let look = self.look;
        Select::new(state)
            .id(SharedString::from(format!("select-{id}")))
            .accessibility_label(label)
            .min_w(px(200.0))
            .bg(look.control_bg)
            .border_color(look.control_border)
            .into_any_element()
    }

    /// A select bound to a string setting, sent with `setSetting(key,
    /// value)`.
    pub fn select_setting(
        &mut self,
        key: &str,
        choices: Vec<Choice>,
        label: impl Into<SharedString>,
    ) -> AnyElement {
        let selected = self.model().setting_text(key);
        let key = key.to_owned();
        self.select(
            &format!("setting.{key}"),
            choices,
            &selected,
            label,
            move |model, value, now| model.set_setting(&key, Value::String(value.to_owned()), now),
        )
    }

    // MARK: Text boxes

    /// A text box (`<input type="text">`). `on_change` gets the text after
    /// each edit.
    pub fn text_input(
        &mut self,
        id: &str,
        value: &str,
        placeholder: &str,
        label: impl Into<SharedString>,
        on_change: impl Fn(&mut SettingsModel, &str, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        self.text_input_min(id, value, placeholder, label, 235.0, on_change)
    }

    /// A text box at least `min_width` wide that otherwise takes the width
    /// its parent gives it (0 to fill a narrow parent).
    pub fn text_input_min(
        &mut self,
        id: &str,
        value: &str,
        placeholder: &str,
        label: impl Into<SharedString>,
        min_width: f32,
        on_change: impl Fn(&mut SettingsModel, &str, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let on_change: TextHandler = Rc::new(on_change);
        if let Some(control) = self.win.controls.inputs.get_mut(id) {
            control.on_change = on_change;
            let focused = control
                .state
                .read(self.cx)
                .focus_handle(self.cx)
                .is_focused(self.window);
            if control.synced != value && !focused {
                control.synced = value.to_owned();
                let value = value.to_owned();
                control
                    .state
                    .update(self.cx, |state, cx| state.set_value(value, self.window, cx));
            }
            if control.placeholder != placeholder {
                control.placeholder = placeholder.to_owned();
                let placeholder = placeholder.to_owned();
                control.state.update(self.cx, |state, cx| {
                    state.set_placeholder(placeholder, self.window, cx)
                });
            }
        } else {
            let window = &mut *self.window;
            let (initial, hint) = (value.to_owned(), placeholder.to_owned());
            let state = self.cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(initial)
            });
            let key = id.to_owned();
            let subscription = self.cx.subscribe_in(
                &state,
                self.window,
                move |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.input_changed(&key, cx);
                    }
                },
            );
            self.win.controls.subscriptions.push(subscription);
            self.win.controls.inputs.insert(
                id.to_owned(),
                InputControl {
                    state,
                    synced: value.to_owned(),
                    placeholder: placeholder.to_owned(),
                    on_change,
                },
            );
        }
        let look = self.look;
        let state = &self.win.controls.inputs[id].state;
        Input::new(state)
            .id(SharedString::from(format!("input-{id}")))
            .aria_label(label)
            .min_w(px(min_width))
            .bg(look.control_bg)
            .border_color(look.control_border)
            .into_any_element()
    }

    /// A number box (`<input type="number">`): a narrower text box.
    /// `on_change` gets the text as typed, as React's handlers did; parse it
    /// there.
    pub fn number_input(
        &mut self,
        id: &str,
        value: &str,
        label: impl Into<SharedString>,
        on_change: impl Fn(&mut SettingsModel, &str, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let input = self.text_input_min(id, value, "", label, 0.0, on_change);
        div().w(px(120.0)).child(input).into_any_element()
    }

    // MARK: Time, sliders, formatted text

    /// A time field (`<input type="time">`), `HH:MM` in and out, 24-hour.
    pub fn time_field(
        &mut self,
        id: &str,
        value: &str,
        label: impl Into<SharedString>,
        on_change: impl Fn(&mut SettingsModel, &str, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let on_change: TextHandler = Rc::new(on_change);
        let time = parse_time(value);
        if let Some(control) = self.win.controls.times.get_mut(id) {
            control.on_change = on_change;
            if control.synced != value
                && let Some(time) = time
            {
                control.synced = value.to_owned();
                control
                    .state
                    .update(self.cx, |state, cx| state.set_time(time, self.window, cx));
            }
        } else {
            let window = &mut *self.window;
            let state = self.cx.new(|cx| {
                let mut state = TimeFieldState::new(window, cx);
                if let Some(time) = time {
                    state.set_time(time, window, cx);
                }
                state
            });
            let key = id.to_owned();
            let subscription = self.cx.subscribe_in(
                &state,
                self.window,
                move |this, _, event: &TimeFieldEvent, _, cx| {
                    let TimeFieldEvent::Change(time) = event;
                    this.time_changed(&key, *time, cx);
                },
            );
            self.win.controls.subscriptions.push(subscription);
            self.win.controls.times.insert(
                id.to_owned(),
                TimeControl {
                    state,
                    synced: value.to_owned(),
                    on_change,
                },
            );
        }
        let state = &self.win.controls.times[id].state;
        div()
            .id(SharedString::from(format!("time-{id}")))
            .role(Role::Group)
            .aria_label(label)
            .child(TimeField::new(state))
            .into_any_element()
    }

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
        self.slider_sending(id, value, min, max, label, false, on_change)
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
        self.slider_sending(id, value, min, max, label, true, on_change)
    }

    #[allow(clippy::too_many_arguments)]
    fn slider_sending(
        &mut self,
        id: &str,
        value: f64,
        min: f64,
        max: f64,
        label: impl Into<SharedString>,
        release_only: bool,
        on_change: impl Fn(&mut SettingsModel, f64, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let on_change: NumberHandler = Rc::new(on_change);
        let (value, range) = (value as f32, (min as f32, max as f32));
        if let Some(control) = self.win.controls.sliders.get_mut(id) {
            control.on_change = on_change;
            control.release_only = release_only;
            if control.range != range {
                control.range = range;
                control.state.update(self.cx, |state, cx| {
                    state.set_min(range.0, self.window, cx);
                    state.set_max(range.1, self.window, cx);
                });
            }
            if control.synced != value {
                control.synced = value;
                control
                    .state
                    .update(self.cx, |state, cx| state.set_value(value, self.window, cx));
            }
        } else {
            let state = self.cx.new(|_| {
                SliderState::new()
                    .min(range.0)
                    .max(range.1)
                    .step(1.0)
                    .default_value(value)
            });
            let key = id.to_owned();
            let subscription = self.cx.subscribe_in(
                &state,
                self.window,
                move |this, _, event: &SliderEvent, _, cx| {
                    let (released, v) = match event {
                        SliderEvent::Change(v) => (false, v),
                        SliderEvent::Release(v) => (true, v),
                    };
                    if let SliderValue::Single(v) = v {
                        this.slider_changed(&key, *v, released, cx);
                    }
                },
            );
            self.win.controls.subscriptions.push(subscription);
            self.win.controls.sliders.insert(
                id.to_owned(),
                SliderControl {
                    state,
                    synced: value,
                    range,
                    on_change,
                    release_only,
                },
            );
        }
        let state = &self.win.controls.sliders[id].state;
        Slider::new(state)
            .accessibility_label(label)
            .w_full()
            .into_any_element()
    }

    /// Markdown (the changelog, `markdown-to-jsx`). Links open in the
    /// browser through `open-url` (SW28).
    ///
    /// gpui-component wraps this text with GPUI's own wrapping, which puts
    /// right-to-left lines in the wrong order; the changelog is English.
    pub fn markdown(&mut self, id: &str, text: &str) -> AnyElement {
        let view = self.cx.entity().downgrade();
        TextView::markdown(SharedString::from(format!("md-{id}")), text.to_owned())
            .on_link_click(move |url, _, _, cx| {
                let url = url.to_string();
                view.update(cx, |this, cx| {
                    let messages = this.model.open_url(&url);
                    this.dispatch(messages, cx);
                })
                .ok();
            })
            .into_any_element()
    }

    /// A focus handle kept by name (for page code that moves focus).
    pub fn focus_handle(&mut self, key: &str) -> FocusHandle {
        self.win.focus_handle(key, self.cx)
    }

    /// GPUI's window, for page code that needs it.
    pub fn window(&mut self) -> &mut Window {
        self.window
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_round_trip() {
        let t = parse_time("07:05").unwrap();
        assert_eq!(time_text(t), "07:05");
        assert_eq!(
            parse_time("23:59:30").map(time_text).as_deref(),
            Some("23:59")
        );
        assert!(parse_time("25:00").is_none());
        assert!(parse_time("").is_none());
    }
}
