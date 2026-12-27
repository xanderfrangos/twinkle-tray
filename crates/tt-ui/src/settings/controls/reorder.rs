//! A list the user puts in order (`react-beautiful-dnd` in the Monitors
//! page's "Reorder displays", checklist SM). Drag a row onto another to put
//! it there, or, with the keyboard, focus a row and press Alt+Up or
//! Alt+Down; Up and Down move between rows. Each row tells screen readers
//! its place ("2 of 3") and the keys.
//!
//! The list holds no order of its own: it draws the items it is given and
//! reports a move as `(from, to)` indices, which the page applies to the
//! model (see [`move_item`]).

use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, Context, CursorStyle, KeyDownEvent, Role, SharedString, Window, div, px};

use crate::model::Message;
use crate::settings::look::Look;
use crate::settings::model::SettingsModel;
use crate::settings::window::{SettingsWindow, Ui};

/// `reorder(list, from, to)`: the item at `from` taken out and put back at
/// `to`. Indices past the end leave the list as it is.
pub fn move_item<T>(list: &mut Vec<T>, from: usize, to: usize) {
    if from >= list.len() || to >= list.len() || from == to {
        return;
    }
    let item = list.remove(from);
    list.insert(to, item);
}

/// What a row carries while it is dragged; it also draws the drag preview.
#[derive(Clone)]
pub struct DraggedRow {
    list: SharedString,
    index: usize,
    label: SharedString,
    look: Look,
}

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let look = self.look;
        row_body(&look, &self.label)
            .bg(look.menu_bg())
            .text_color(look.text)
            .font_family(look.font)
            .opacity(0.9)
            .w(px(320.0))
    }
}

/// A row's look: the monitor glyph and the label, as `sectionSubtitle`.
fn row_body(look: &Look, label: &SharedString) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .p(px(15.0))
        .text_size(px(18.0))
        // `line-height: 1`, with the 22 px glyph a 21 px line
        .line_height(px(21.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(
            div()
                .font_family(look.icon_font)
                .text_size(px(22.0))
                .font_weight(gpui::FontWeight::NORMAL)
                .child("\u{E7F4}"),
        )
        .child(div().min_w_0().child(label.clone()))
}

type MoveHandler = Rc<dyn Fn(&mut SettingsModel, usize, usize, Instant) -> Vec<Message>>;

/// One list's id, item keys and move handler, shared by its rows.
struct ListInfo {
    list: SharedString,
    keys: Vec<String>,
    on_move: MoveHandler,
}

impl SettingsWindow {
    fn reorder_key(
        &mut self,
        info: &ListInfo,
        index: usize,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (list, keys, on_move) = (&info.list, &info.keys, &info.on_move);
        let last = keys.len().saturating_sub(1);
        let to = match event.keystroke.key.as_str() {
            "up" => index.saturating_sub(1),
            "down" => (index + 1).min(last),
            "home" if !event.keystroke.modifiers.alt => 0,
            "end" if !event.keystroke.modifiers.alt => last,
            _ => return,
        };
        cx.stop_propagation();
        if to == index {
            return;
        }
        if event.keystroke.modifiers.alt {
            let messages = on_move(&mut self.model, index, to, Instant::now());
            self.dispatch(messages, cx);
        }
        // Focus follows the row moved, or moves to the next row; handles
        // are keyed by the item, so a moved row keeps its handle
        let key = if event.keystroke.modifiers.alt {
            &keys[index]
        } else {
            &keys[to]
        };
        let focus = self.focus_handle(&format!("reorder-{list}-{key}"), cx);
        window.focus(&focus, cx);
    }
}

impl Ui<'_, '_> {
    /// A reorderable list of `(key, label)` items. `on_move(model, from, to,
    /// now)` applies a move and returns the messages to send.
    pub fn reorder_list(
        &mut self,
        id: &str,
        items: Vec<(String, SharedString)>,
        on_move: impl Fn(&mut SettingsModel, usize, usize, Instant) -> Vec<Message> + 'static,
    ) -> AnyElement {
        let look = self.look;
        let on_move: MoveHandler = Rc::new(on_move);
        let list: SharedString = id.to_owned().into();
        let info = Rc::new(ListInfo {
            list: list.clone(),
            keys: items.iter().map(|(k, _)| k.clone()).collect(),
            on_move: on_move.clone(),
        });
        let count = items.len();
        let hint = "Alt+Up or Alt+Down to move";
        let mut rows = Vec::with_capacity(count);
        for (index, (key, label)) in items.into_iter().enumerate() {
            let focus = self
                .win
                .focus_handle(&format!("reorder-{id}-{key}"), self.cx);
            let dragged = DraggedRow {
                list: list.clone(),
                index,
                label: label.clone(),
                look,
            };
            let drop_move = on_move.clone();
            let drop_list = list.clone();
            let key_info = info.clone();
            let hover = look.nav_hover;
            rows.push(
                row_body(&look, &label)
                    .id(SharedString::from(format!("reorder-{id}-{key}")))
                    .track_focus(&focus)
                    .tab_index(0)
                    .role(Role::ListItem)
                    .aria_label(label.clone())
                    .aria_position_in_set(index + 1)
                    .aria_size_of_set(count)
                    .aria_description(hint)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.border_color(look.focus))
                    .cursor(CursorStyle::OpenHand)
                    .on_drag(dragged, |row, _, _, cx| cx.new(|_| row.clone()))
                    .drag_over::<DraggedRow>(move |s, _, _, _| s.bg(hover))
                    .on_drop(self.cx.listener(move |this, row: &DraggedRow, _, cx| {
                        if row.list != drop_list || row.index == index {
                            return;
                        }
                        let messages = drop_move(&mut this.model, row.index, index, Instant::now());
                        this.dispatch(messages, cx);
                    }))
                    .on_key_down(self.cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                        this.reorder_key(&key_info, index, e, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        div()
            .id(SharedString::from(format!("reorder-{id}")))
            .role(Role::List)
            .w_full()
            .when(!look.windows11, |d| d.max_w(px(360.0)))
            .when(!look.windows11, |d| {
                d.border_1().border_color(look.control_border)
            })
            .flex()
            .flex_col()
            .children(rows)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_like_reorder() {
        let mut list = vec!['a', 'b', 'c', 'd'];
        move_item(&mut list, 0, 2);
        assert_eq!(list, ['b', 'c', 'a', 'd']);
        move_item(&mut list, 3, 0);
        assert_eq!(list, ['d', 'b', 'c', 'a']);
        move_item(&mut list, 1, 9);
        assert_eq!(list, ['d', 'b', 'c', 'a']);
    }
}
