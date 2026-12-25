//! The hotkey recorder: a read-only box that, while focused, turns the keys
//! held into an Electron accelerator such as `Control+Alt+Up`, the format
//! `tt_core::accelerator` parses (`getHotkeyList` in SettingsWindow.jsx,
//! checklist SH7 to SH10).
//!
//! How recording works, as today:
//!
//! - Focus sends `set-native-hotkey-recording true`, so the host hands
//!   brightness keys to the window (`native-brightness-key`); losing focus
//!   sends `false` and forgets the keys held.
//! - Each key pressed that isn't already held is added to the held keys, in
//!   the order pressed, and the hotkey's accelerator becomes the held keys
//!   joined by `+`, sent at once (through the throttle). Releasing a key
//!   takes it out of the held keys and changes nothing else.
//! - Key names are the browser's `KeyboardEvent.key` cleaned up by
//!   `cleanUpKeyboardKeys`: modifiers `Control`, `Alt`, `Shift`, `Super`;
//!   single characters in upper case; `Space`, `Up`, `Down`, `Left`,
//!   `Right`, `Plus`, `Minus`; other names as the browser spells them
//!   (`Escape`, `Backspace`, `Enter`, `F5`, `PageUp`).
//! - Esc and Backspace have no special meaning: they are recorded like any
//!   key. "Clear" empties the accelerator.
//!
//! Changed:
//!
//! - Tab and Shift+Tab move focus, so the box is no keyboard trap (it took
//!   them as keys). Tab with Control or Alt is still recorded.
//! - Keys are joined in the order pressed. React kept them as object keys,
//!   which puts digit keys first, so Control then 1 gave `1+Control`
//!   (Electron reads both the same).
//! - A shifted character is recorded by its key, as Electron reads it:
//!   Shift then 1 gives `Shift+1`, where the browser gave `Shift+!`.
//! - GPUI doesn't tell the number pad's keys from the others, so `num0` to
//!   `num9`, `nummult`, `numadd`, `numsub`, `numdec` and `numdiv` can't be
//!   recorded yet: the pad's 1 records as `1`.

use std::collections::HashSet;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, CursorStyle, KeyDownEvent, KeyUpEvent, Modifiers, ModifiersChangedEvent,
    MouseButton, Role, SharedString, div, px,
};
use serde_json::Value;

use crate::model::Message;
use crate::settings::model::{SettingsModel, change, message};
use crate::settings::window::Ui;

/// The recorders' focus subscriptions made so far, and the modifiers last
/// seen.
#[derive(Default)]
struct RecorderState {
    watched: HashSet<String>,
    modifiers: Modifiers,
}

/// The keys held while recording, in the order pressed (`this.downKeys`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HotkeyRecorder {
    down: Vec<String>,
}

impl HotkeyRecorder {
    /// A key went down. Returns the new accelerator when the key wasn't
    /// already held (a held key repeating changes nothing).
    pub fn press(&mut self, key: &str) -> Option<String> {
        if self.down.iter().any(|k| k == key) {
            return None;
        }
        self.down.push(key.to_owned());
        Some(self.down.join("+"))
    }

    /// A key came up.
    pub fn release(&mut self, key: &str) {
        self.down.retain(|k| k != key);
    }

    /// Forget every key held.
    pub fn clear(&mut self) {
        self.down.clear();
    }

    /// The keys held.
    pub fn held(&self) -> &[String] {
        &self.down
    }
}

/// The accelerator name of a GPUI key (`Keystroke::key`), as
/// `cleanUpKeyboardKeys` spells the browser's key. `None` for keys the
/// recorder ignores.
pub fn key_name(key: &str) -> Option<String> {
    let name = match key {
        "" => return None,
        "space" => "Space",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "+" => "Plus",
        "-" => "Minus",
        "escape" => "Escape",
        "backspace" => "Backspace",
        "enter" => "Enter",
        "tab" => "Tab",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "insert" => "Insert",
        "delete" => "Delete",
        "menu" => "ContextMenu",
        "back" => "BrowserBack",
        "forward" => "BrowserForward",
        // Modifier keys arrive as modifier changes, not keys
        "shift" | "control" | "alt" | "platform" | "function" => return None,
        other => {
            if other.chars().count() == 1 {
                return Some(other.to_uppercase());
            }
            if let Some(n) = other.strip_prefix('f')
                && n.parse::<u8>().is_ok()
            {
                return Some(other.to_uppercase());
            }
            return Some(other.to_owned());
        }
    };
    Some(name.to_owned())
}

/// The modifier keys that went down and came up between two states, as
/// accelerator names.
pub fn modifier_changes(
    before: Modifiers,
    after: Modifiers,
) -> (Vec<&'static str>, Vec<&'static str>) {
    let pairs = [
        (before.control, after.control, "Control"),
        (before.alt, after.alt, "Alt"),
        (before.shift, after.shift, "Shift"),
        (before.platform, after.platform, "Super"),
    ];
    let mut down = Vec::new();
    let mut up = Vec::new();
    for (was, is, name) in pairs {
        match (was, is) {
            (false, true) => down.push(name),
            (true, false) => up.push(name),
            _ => {}
        }
    }
    (down, up)
}

impl SettingsModel {
    /// The hotkey being recorded, by id.
    pub fn recording_hotkey(&self) -> Option<&str> {
        self.recording.as_deref()
    }

    /// The recorder got focus (SH8).
    pub fn start_hotkey_recording(&mut self, hotkey_id: &str) -> Vec<Message> {
        self.recording = Some(hotkey_id.to_owned());
        vec![message("set-native-hotkey-recording", Value::Bool(true))]
    }

    /// The recorder lost focus (SH8).
    pub fn stop_hotkey_recording(&mut self) -> Vec<Message> {
        self.recording = None;
        self.recorder.clear();
        vec![message("set-native-hotkey-recording", Value::Bool(false))]
    }

    /// A key went down in the recorder, by accelerator name (SH7).
    pub fn hotkey_key_down(&mut self, key: &str, now: Instant) -> Vec<Message> {
        let Some(id) = self.recording.clone() else {
            return Vec::new();
        };
        match self.recorder.press(key) {
            Some(accelerator) => self.set_hotkey_accelerator(&id, &accelerator, now),
            None => Vec::new(),
        }
    }

    /// A key came up in the recorder.
    pub fn hotkey_key_up(&mut self, key: &str) {
        self.recorder.release(key);
    }

    /// "Clear" beside the recorder.
    pub fn clear_hotkey(&mut self, hotkey_id: &str, now: Instant) -> Vec<Message> {
        self.recorder.clear();
        self.set_hotkey_accelerator(hotkey_id, "", now)
    }

    /// `recievedNativeBrightnessKey` (SH9): a brightness key pressed while
    /// a recorder has focus becomes its whole accelerator.
    pub(crate) fn native_brightness_key(
        &mut self,
        accelerator: &str,
        now: Instant,
    ) -> Vec<Message> {
        let Some(id) = self.recording.clone() else {
            return Vec::new();
        };
        self.recorder.clear();
        self.set_hotkey_accelerator(&id, accelerator, now)
    }

    /// Sets one hotkey's accelerator and sends every hotkey
    /// (`updateHotkey`). Does nothing for an unknown id.
    pub fn set_hotkey_accelerator(
        &mut self,
        hotkey_id: &str,
        accelerator: &str,
        now: Instant,
    ) -> Vec<Message> {
        let mut hotkeys = match self.setting("hotkeys") {
            Some(Value::Array(list)) => list.clone(),
            _ => return Vec::new(),
        };
        let Some(hotkey) = hotkeys
            .iter_mut()
            .find(|h| h.get("id").and_then(Value::as_str) == Some(hotkey_id))
        else {
            return Vec::new();
        };
        hotkey["accelerator"] = Value::String(accelerator.to_owned());
        let hotkeys = Value::Array(hotkeys);
        self.apply_local("hotkeys", hotkeys.clone());
        self.send_settings(change("hotkeys", hotkeys), now)
    }
}

impl Ui<'_, '_> {
    /// The recorder box for the hotkey with this id, showing `accelerator`
    /// or, when empty, `placeholder` (`SETTINGS_HOTKEYS_PRESS_KEYS_HINT`).
    pub fn hotkey_field(
        &mut self,
        hotkey_id: &str,
        accelerator: &str,
        placeholder: &str,
        label: impl Into<SharedString>,
    ) -> AnyElement {
        let look = self.look;
        let focus = self
            .win
            .focus_handle(&format!("hotkey-{hotkey_id}"), self.cx);
        if self
            .win
            .page_state::<RecorderState>()
            .watched
            .insert(hotkey_id.to_owned())
        {
            let id = hotkey_id.to_owned();
            let on_focus = self.cx.on_focus(&focus, self.window, move |this, _, cx| {
                let messages = this.model.start_hotkey_recording(&id);
                this.dispatch(messages, cx);
            });
            let on_blur = self.cx.on_blur(&focus, self.window, |this, _, cx| {
                this.page_state::<RecorderState>().modifiers = Modifiers::default();
                let messages = this.model.stop_hotkey_recording();
                this.dispatch(messages, cx);
            });
            self.win.subscriptions.extend([on_focus, on_blur]);
        }
        let focused = focus.is_focused(self.window);
        let empty = accelerator.is_empty();
        let shown: SharedString = if empty {
            placeholder.to_owned().into()
        } else {
            accelerator.to_owned().into()
        };
        let focus_down = focus.clone();
        div()
            .id(SharedString::from(format!("hotkey-{hotkey_id}")))
            .track_focus(&focus)
            .tab_index(0)
            .role(Role::TextInput)
            .aria_label(label)
            .aria_value(accelerator.to_owned())
            .aria_placeholder(placeholder.to_owned())
            .min_w(px(235.0))
            .h(px(32.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(look.radius))
            .bg(look.control_bg)
            .border_1()
            // SW49: the box shows focus with the accent
            .border_color(if focused {
                look.accent
            } else {
                look.control_border
            })
            .cursor(CursorStyle::IBeam)
            .when(empty, |d| d.text_color(look.text_mid))
            .child(shown)
            .when(look.windows11, |d| {
                d.relative().child(super::bottom_line(&look, focused))
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.focus(&focus_down, cx);
            })
            .on_key_down(self.cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let stroke = &e.keystroke;
                // Plain Tab and Shift+Tab already moved focus (Root's keys)
                if stroke.key == "tab"
                    && !(stroke.modifiers.control
                        || stroke.modifiers.alt
                        || stroke.modifiers.platform)
                {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
                if let Some(name) = key_name(&stroke.key) {
                    let messages = this.model.hotkey_key_down(&name, Instant::now());
                    this.dispatch(messages, cx);
                }
            }))
            .on_key_up(self.cx.listener(|this, e: &KeyUpEvent, _, _| {
                if let Some(name) = key_name(&e.keystroke.key) {
                    this.model.hotkey_key_up(&name);
                }
            }))
            .on_modifiers_changed(self.cx.listener(|this, e: &ModifiersChangedEvent, _, cx| {
                let before = std::mem::replace(
                    &mut this.page_state::<RecorderState>().modifiers,
                    e.modifiers,
                );
                let (down, up) = modifier_changes(before, e.modifiers);
                for name in up {
                    this.model.hotkey_key_up(name);
                }
                let now = Instant::now();
                let mut messages = Vec::new();
                for name in down {
                    messages.extend(this.model.hotkey_key_down(name, now));
                }
                this.dispatch(messages, cx);
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_join_in_the_order_pressed() {
        let mut r = HotkeyRecorder::default();
        assert_eq!(r.press("Control").as_deref(), Some("Control"));
        assert_eq!(r.press("Alt").as_deref(), Some("Control+Alt"));
        assert_eq!(r.press("Alt"), None);
        assert_eq!(r.press("Up").as_deref(), Some("Control+Alt+Up"));
        r.release("Up");
        assert_eq!(r.press("1").as_deref(), Some("Control+Alt+1"));
        r.clear();
        assert_eq!(r.press("Escape").as_deref(), Some("Escape"));
    }

    #[test]
    fn names_follow_clean_up_keyboard_keys() {
        assert_eq!(key_name("a").as_deref(), Some("A"));
        assert_eq!(key_name("space").as_deref(), Some("Space"));
        assert_eq!(key_name("up").as_deref(), Some("Up"));
        assert_eq!(key_name("+").as_deref(), Some("Plus"));
        assert_eq!(key_name("-").as_deref(), Some("Minus"));
        assert_eq!(key_name("f12").as_deref(), Some("F12"));
        assert_eq!(key_name("pageup").as_deref(), Some("PageUp"));
        assert_eq!(key_name("escape").as_deref(), Some("Escape"));
        assert_eq!(key_name("backspace").as_deref(), Some("Backspace"));
        assert_eq!(key_name("control"), None);
    }

    #[test]
    fn recorded_accelerators_parse() {
        for a in [
            "Control+Alt+Up",
            "Super+Shift+F12",
            "Control+Plus",
            "Alt+Space",
        ] {
            assert!(tt_core::accelerator::parse(a).is_some(), "{a}");
        }
    }

    #[test]
    fn modifiers_diff() {
        let none = Modifiers::default();
        let ctrl = Modifiers {
            control: true,
            ..none
        };
        let ctrl_shift = Modifiers {
            shift: true,
            ..ctrl
        };
        assert_eq!(modifier_changes(none, ctrl), (vec!["Control"], vec![]));
        assert_eq!(modifier_changes(ctrl, ctrl_shift), (vec!["Shift"], vec![]));
        assert_eq!(
            modifier_changes(ctrl_shift, none),
            (vec![], vec!["Control", "Shift"])
        );
    }
}
