//! The link between the core thread and the UI thread's windows (plan 4.1).
//!
//! The core sends [`UiCommand`]s: the host-to-page events the React panel
//! listened for (`sendToAllWindows`), and the flyout's show, hide and overlay
//! requests. The UI thread answers nothing directly; it keeps [`PanelMirror`]
//! current instead, so the core's questions about the flyout (`panelState`,
//! `mainWindow.isFocused()`) never wait on the UI thread.
//!
//! Messages from the windows travel the other way as
//! [`crate::core_thread::CoreEvent::Ui`].

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use tt_host::events::PanelState;

/// Something for the UI thread to do.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCommand {
    /// `sendToAllWindows(channel, data)`.
    HostEvent {
        channel: String,
        data: serde_json::Value,
    },
    /// `toggleTray(doRefresh, false)`: open the flyout when hidden, close it
    /// otherwise.
    Toggle,
    /// The window half of `hotkeyOverlayShow`.
    ShowOverlay {
        monitor_count: usize,
        overlay_type: String,
    },
    /// The window half of `hotkeyOverlayHide`.
    HideOverlay,
    /// `showPanel(false)` after a click outside the panel (the mouse hook's
    /// `mousedown`).
    HidePanel,
    /// `restartPanel(show)`.
    RestartPanel { show: bool },
    /// `createSettings()`, with what the window opens with (`jsVars`).
    OpenSettings {
        settings: serde_json::Value,
        theme: serde_json::Value,
        app: tt_ui::settings::AppInfo,
    },
    /// `showIntro()`: the first-run window.
    OpenIntro {
        settings: serde_json::Value,
        theme: serde_json::Value,
    },
    /// `settingsWindow.webContents.send(channel, data)`.
    SettingsEvent {
        channel: String,
        data: serde_json::Value,
    },
}

/// The core's view of the flyout, written by the UI thread.
#[derive(Debug, Default)]
pub struct PanelMirror {
    state: AtomicU8,
    focused: AtomicBool,
    window: AtomicBool,
    settings_focused: AtomicBool,
    /// The flyout window's rectangle on screen, in physical pixels: left,
    /// top, right, bottom.
    rect: Mutex<Option<(i32, i32, i32, i32)>>,
}

impl PanelMirror {
    pub fn state(&self) -> PanelState {
        match self.state.load(Ordering::SeqCst) {
            1 => PanelState::Visible,
            2 => PanelState::Overlay,
            _ => PanelState::Hidden,
        }
    }

    pub fn set_state(&self, state: PanelState) {
        let value = match state {
            PanelState::Hidden => 0,
            PanelState::Visible => 1,
            PanelState::Overlay => 2,
        };
        self.state.store(value, Ordering::SeqCst);
    }

    /// `mainWindow.isFocused()`.
    pub fn focused(&self) -> bool {
        self.focused.load(Ordering::SeqCst)
    }

    pub fn set_focused(&self, focused: bool) {
        self.focused.store(focused, Ordering::SeqCst);
    }

    /// `!!mainWindow`: the flyout window exists.
    pub fn has_window(&self) -> bool {
        self.window.load(Ordering::SeqCst)
    }

    pub fn set_has_window(&self, exists: bool) {
        self.window.store(exists, Ordering::SeqCst);
    }

    /// `settingsWindow?.isFocused()`.
    pub fn settings_focused(&self) -> bool {
        self.settings_focused.load(Ordering::SeqCst)
    }

    pub fn set_settings_focused(&self, focused: bool) {
        self.settings_focused.store(focused, Ordering::SeqCst);
    }

    pub fn window_rect(&self) -> Option<(i32, i32, i32, i32)> {
        *self.rect.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_window_rect(&self, rect: Option<(i32, i32, i32, i32)>) {
        *self.rect.lock().unwrap_or_else(|e| e.into_inner()) = rect;
    }

    /// The mouse hook's `mousedown` check: outside the window while the
    /// panel or overlay shows.
    pub fn click_is_outside(&self, x: i32, y: i32) -> bool {
        if self.state() == PanelState::Hidden {
            return false;
        }
        self.window_rect()
            .is_some_and(|(left, top, right, bottom)| {
                x < left || x > right || y < top || y > bottom
            })
    }
}

/// The core thread's end of the link.
#[derive(Clone)]
pub struct UiLink {
    commands: futures::channel::mpsc::UnboundedSender<UiCommand>,
    pub panel: Arc<PanelMirror>,
}

/// The UI thread's end of the link.
pub type UiReceiver = futures::channel::mpsc::UnboundedReceiver<UiCommand>;

/// A connected pair: the core keeps the link, the UI thread the receiver
/// and a second handle on the mirror.
pub fn link() -> (UiLink, UiReceiver) {
    let (commands, receiver) = futures::channel::mpsc::unbounded();
    let link = UiLink {
        commands,
        panel: Arc::new(PanelMirror::default()),
    };
    (link, receiver)
}

impl UiLink {
    /// Hand a command to the UI thread. Dropped once the UI thread has gone.
    pub fn send(&self, command: UiCommand) {
        let _ = self.commands.unbounded_send(command);
    }

    /// `sendToAllWindows`: the payload as JSON, `null` for `undefined`.
    pub fn host_event(&self, channel: &str, data: &tt_jsval::Js) {
        self.send(UiCommand::HostEvent {
            channel: channel.to_owned(),
            data: data.to_json().unwrap_or_default(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mirror_round_trips_every_state() {
        let mirror = PanelMirror::default();
        assert_eq!(mirror.state(), PanelState::Hidden);
        for state in [PanelState::Visible, PanelState::Overlay, PanelState::Hidden] {
            mirror.set_state(state);
            assert_eq!(mirror.state(), state);
        }
        mirror.set_focused(true);
        mirror.set_has_window(true);
        assert!(mirror.focused() && mirror.has_window());
    }

    #[test]
    fn clicks_outside_count_only_while_something_shows() {
        let mirror = PanelMirror::default();
        mirror.set_window_rect(Some((100, 100, 200, 200)));
        assert!(!mirror.click_is_outside(0, 0));
        mirror.set_state(PanelState::Visible);
        assert!(mirror.click_is_outside(0, 0));
        assert!(!mirror.click_is_outside(150, 200));
        mirror.set_state(PanelState::Overlay);
        assert!(mirror.click_is_outside(201, 150));
    }

    #[test]
    fn host_events_arrive_as_json_in_order() {
        let (link, mut receiver) = link();
        link.host_event("sliders-locked", &tt_jsval::Js::from(true));
        link.host_event("request-height", &tt_jsval::Js::Undefined);
        link.send(UiCommand::Toggle);
        drop(link);
        let received: Vec<_> = std::iter::from_fn(|| receiver.try_recv().ok()).collect();
        assert_eq!(
            received,
            vec![
                UiCommand::HostEvent {
                    channel: "sliders-locked".into(),
                    data: serde_json::json!(true)
                },
                UiCommand::HostEvent {
                    channel: "request-height".into(),
                    data: serde_json::Value::Null
                },
                UiCommand::Toggle,
            ]
        );
    }
}
