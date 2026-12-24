//! The UI thread (plan 4.1, 4.4 and 7.3): GPUI's app and message loop, the
//! flyout window with the panel view in it, and the helper window, which
//! lives on this thread with no loop of its own.
//!
//! The core thread reaches it through [`UiCommand`]s; the panel's messages
//! go back as [`CoreEvent::Ui`]. Everything here runs on this thread, in
//! one GPUI task that takes, in order of arrival, the core's commands and
//! the window events below.

use crate::core_thread::{CoreEvent, CoreSender};
use crate::ui_link::{PanelMirror, UiCommand, UiReceiver};
use futures::StreamExt;
use gpui::prelude::*;
use gpui::{
    Anchor, AsyncApp, Bounds, Entity, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, point, px, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tt_host::events::PanelState;
use tt_shell::flyout::{
    Corner, Edge, Flyout, FlyoutEvent, FlyoutStyle, Material, Monitor, Phase, Placement,
    TaskbarOverride,
};
use tt_shell::{Shell, ShellEvent};
use tt_ui::{CardLayout, DisplayMode, Panel, PanelOptions};

/// Something that happened on this thread, for the UI task.
#[derive(Debug)]
pub enum UiEvent {
    /// The panel laid its card out.
    Card(CardLayout),
    /// A message from the panel that the window handles here.
    Panel {
        channel: String,
        data: Value,
    },
    Flyout(FlyoutEvent),
    /// The flyout window became active or inactive.
    Activation(bool),
    /// The taskbar, work area or displays changed: place the flyout again.
    Reposition,
    /// The helper window is gone ([`Shell::quit`] ran): end GPUI's app.
    ShellClosed,
}

pub type UiSender = futures::channel::mpsc::UnboundedSender<UiEvent>;
pub type UiEvents = futures::channel::mpsc::UnboundedReceiver<UiEvent>;

/// The helper window's events that move the flyout.
pub fn repositions(event: &ShellEvent) -> bool {
    matches!(
        event,
        ShellEvent::TaskbarCreated
            | ShellEvent::WmDisplayChange
            | ShellEvent::DisplayAdded
            | ShellEvent::DisplayRemoved
            | ShellEvent::DisplayMetricsChanged
    )
}

/// What the UI thread starts with.
pub struct UiSetup {
    pub shell: Shell,
    pub commands: UiReceiver,
    pub events: UiEvents,
    pub ui_events: UiSender,
    pub panel: Arc<PanelMirror>,
    pub core: CoreSender,
}

/// The panel's messages that are the window's business, not the core's
/// (`channels.rs` leaves them to the shell). The Mica and height messages
/// were Electron workarounds and are dropped.
const WINDOW_CHANNELS: &[&str] = &[
    "blur-panel",
    "panel-hidden",
    "open-settings",
    "show-acrylic",
    "panel-height",
    "log",
    "mica-wallpaper-same",
    "mica-wallpaper-data",
];

/// The size the card gets before the panel first reports it.
const FIRST_CARD: (f32, f32) = (tt_ui::CARD_WIDTH, 300.0);

/// Runs GPUI's app on this thread until the helper window closes.
pub fn run(app: gpui::Application, setup: UiSetup) {
    app.run(move |cx| {
        let UiSetup {
            shell,
            commands,
            events,
            ui_events,
            panel,
            core,
        } = setup;

        // Ending the session: GPUI runs this, gives it 200 ms, then exits the
        // process. Hold the thread here (still answering the core's calls on
        // the helper window) until the core has done its quit steps. After
        // an ordinary quit the core is already done and this returns at once
        let quit_shell = shell.clone();
        let quit_core = core.clone();
        cx.on_app_quit(move |_| {
            let _ = quit_core.send(CoreEvent::Shell(ShellEvent::EndSession));
            quit_shell.wait_for_quit(Duration::from_secs(5));
            async {}
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.0), px(0.0)),
                size: size(px(FIRST_CARD.0 + 24.0), px(FIRST_CARD.1 + 24.0)),
            })),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };

        let send = panel_sender(core.clone(), ui_events.clone());
        let card_events = ui_events.clone();
        let flyout_events = ui_events.clone();
        let opened = cx.open_window(options, move |window, cx| {
            let activation = card_events.clone();
            cx.new(|cx| {
                cx.observe_window_activation(window, move |_, window, _| {
                    let _ =
                        activation.unbounded_send(UiEvent::Activation(window.is_window_active()));
                })
                .detach();
                Panel::new(
                    PanelOptions {
                        send,
                        on_card: Rc::new(move |layout| {
                            let _ = card_events.unbounded_send(UiEvent::Card(layout));
                        }),
                    },
                    window,
                    cx,
                )
            })
        });
        cx.spawn(async move |cx| {
            let handle = match opened.await {
                Ok(handle) => handle,
                Err(e) => {
                    log::error!("Couldn't open the flyout window: {e}");
                    shell.quit();
                    return;
                }
            };
            // Claimed once GPUI is done opening it: the style changes reach
            // GPUI's window procedure, which can't run inside the opening
            let hwnd = handle
                .update(cx, |_, window, _| {
                    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
                        Ok(RawWindowHandle::Win32(raw)) => raw.hwnd.get(),
                        _ => 0,
                    }
                })
                .unwrap_or(0);
            let style = FlyoutStyle {
                dark: true,
                windows11: true,
                material: Material::Solid,
            };
            let on_flyout = Box::new(move |event| {
                let _ = flyout_events.unbounded_send(UiEvent::Flyout(event));
            });
            let flyout = match Flyout::attach(hwnd, style, on_flyout) {
                Ok(flyout) => Rc::new(flyout),
                Err(e) => {
                    log::error!("Couldn't set up the flyout window: {e}");
                    shell.quit();
                    return;
                }
            };
            panel.set_has_window(true);
            let state = Rc::new(UiState {
                flyout,
                handle,
                mirror: panel,
                core,
                card: Cell::new(FIRST_CARD),
                overlay: Cell::new(false),
                pending: Cell::new(None),
            });
            state.run(commands, events, cx).await;
        })
        .detach();
    });
}

/// The panel's `send`: the core's channels to the core, the window's here.
fn panel_sender(core: CoreSender, ui: UiSender) -> tt_ui::Send {
    Rc::new(move |channel: &str, data: Value| {
        if WINDOW_CHANNELS.contains(&channel) {
            let _ = ui.unbounded_send(UiEvent::Panel {
                channel: channel.to_owned(),
                data,
            });
        } else {
            let _ = core.send(CoreEvent::Ui {
                channel: channel.to_owned(),
                data,
            });
        }
    })
}

/// A show waiting for the panel to lay out in its new display mode.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PendingShow {
    overlay: bool,
}

struct UiState {
    flyout: Rc<Flyout>,
    handle: WindowHandle<Panel>,
    mirror: Arc<PanelMirror>,
    core: CoreSender,
    /// The card's size in DIPs, as last laid out.
    card: Cell<(f32, f32)>,
    /// The panel is in the overlay's display mode.
    overlay: Cell<bool>,
    pending: Cell<Option<PendingShow>>,
}

enum Input {
    Command(UiCommand),
    Event(UiEvent),
}

impl UiState {
    async fn run(self: Rc<Self>, commands: UiReceiver, events: UiEvents, cx: &mut AsyncApp) {
        let mut inputs =
            futures::stream::select(commands.map(Input::Command), events.map(Input::Event));
        while let Some(input) = inputs.next().await {
            // The flyout's window calls run outside GPUI's updates: moving or
            // resizing the window inside one would reach GPUI's window
            // procedure while the app is borrowed, and GPUI would miss it
            let quit = match input {
                Input::Command(command) => {
                    self.command(command, cx);
                    false
                }
                Input::Event(event) => self.event(event, cx),
            };
            if quit {
                break;
            }
        }
        self.mirror.set_has_window(false);
        cx.update(|cx| cx.quit());
    }

    fn panel(&self, cx: &mut AsyncApp) -> Option<Entity<Panel>> {
        cx.update(|cx| self.handle.entity(cx).ok())
    }

    fn command(&self, command: UiCommand, cx: &mut AsyncApp) {
        match command {
            UiCommand::HostEvent { channel, data } => self.host_event(&channel, &data, cx),
            UiCommand::Toggle => {
                if self.flyout.is_overlay() && self.flyout.phase() != Phase::Hidden {
                    // `toggleTray` with the overlay up closes it and stops
                    self.begin_hide(cx);
                } else {
                    self.open(false, true, cx);
                }
            }
            UiCommand::ShowOverlay { .. } => {
                if self.mirror.state() != PanelState::Visible {
                    self.open(true, false, cx);
                }
            }
            UiCommand::HideOverlay | UiCommand::HidePanel => self.begin_hide(cx),
            UiCommand::RestartPanel { show } => {
                // Port: GPUI's window is kept; the panel starts over from
                // hidden, which is what the restart was for
                self.begin_hide(cx);
                if show {
                    self.open(false, false, cx);
                }
            }
            UiCommand::OpenSettings => {
                log::info!("The settings window comes with phase 5d.");
            }
        }
    }

    /// Returns true when the app should end.
    fn event(&self, event: UiEvent, cx: &mut AsyncApp) -> bool {
        match event {
            UiEvent::Card(layout) => self.card_laid_out(layout, cx),
            UiEvent::Panel { channel, data } => self.window_message(&channel, &data, cx),
            UiEvent::Flyout(FlyoutEvent::Shown) => {}
            UiEvent::Flyout(FlyoutEvent::Hidden) => {
                self.hidden(cx);
            }
            UiEvent::Activation(active) => {
                self.mirror.set_focused(active);
                // Losing focus dismisses the panel; the overlay never has it
                if !active && self.mirror.state() == PanelState::Visible {
                    self.begin_hide(cx);
                }
            }
            UiEvent::Reposition => {
                if let Some(placement) = self.flyout.reposition() {
                    self.place_view(&placement, cx);
                }
            }
            UiEvent::ShellClosed => return true,
        }
        false
    }

    fn host_event(&self, channel: &str, data: &Value, cx: &mut AsyncApp) {
        let Some(panel) = self.panel(cx) else {
            return;
        };
        panel.update(cx, |panel, cx| panel.host_event(channel, data, cx));
        match channel {
            "settings-updated" => {
                self.flyout.set_taskbar_override(taskbar_override(data));
                self.restyle(&panel, cx);
            }
            "theme-settings" | "update-colors" => self.restyle(&panel, cx),
            _ => {}
        }
    }

    /// The material and style follow the panel's theme.
    fn restyle(&self, panel: &Entity<Panel>, cx: &mut AsyncApp) {
        let theme = cx.update(|cx| panel.read(cx).theme());
        let style = FlyoutStyle {
            dark: theme.dark,
            windows11: theme.windows11,
            material: if theme.transparency {
                Material::Acrylic
            } else {
                Material::Solid
            },
        };
        if style != self.flyout.style() {
            self.flyout.set_style(style);
        }
    }

    /// `toggleTray` (panel) or `hotkeyOverlayShow` (overlay).
    fn open(&self, overlay: bool, toggle: bool, cx: &mut AsyncApp) {
        let showing = self.flyout.phase() != Phase::Hidden;
        if toggle && showing && !self.flyout.is_overlay() {
            self.begin_hide(cx);
            return;
        }
        if overlay != self.overlay.get() {
            // Lay out in the other mode first; the show follows the new card
            self.overlay.set(overlay);
            if let Some(panel) = self.panel(cx) {
                let mode = if overlay {
                    DisplayMode::Overlay
                } else {
                    DisplayMode::Normal
                };
                panel.update(cx, |panel, cx| panel.set_display_mode(mode, cx));
            }
            self.pending.set(Some(PendingShow { overlay }));
            return;
        }
        self.show_now(overlay, cx);
    }

    fn show_now(&self, overlay: bool, cx: &mut AsyncApp) {
        let (w, h) = self.card.get();
        let placement = self
            .flyout
            .placement(Monitor::PrimaryTaskbar, w, h, overlay);
        self.place_view(&placement, cx);
        self.flyout.show(&placement, !overlay);
        self.mirror.set_state(if overlay {
            PanelState::Overlay
        } else {
            PanelState::Visible
        });
        self.set_window_rect(&placement);
        if !overlay {
            // `showPanel(true)`: watch the mouse for clicks outside
            let _ = self.core.send(CoreEvent::PanelShown(true));
        }
        let handle = self.handle;
        let _ = handle.update(cx, |panel, window, cx| panel.set_visible(true, window, cx));
    }

    /// Hide whatever shows. The mirror goes to hidden at once, as
    /// `showPanel(false)` set `panelSize.visible`.
    fn begin_hide(&self, cx: &mut AsyncApp) {
        self.pending.set(None);
        if self.flyout.phase() == Phase::Hidden {
            return;
        }
        let was = self.mirror.state();
        self.mirror.set_state(PanelState::Hidden);
        self.flyout.hide_later();
        if was == PanelState::Visible {
            let _ = self.core.send(CoreEvent::PanelShown(false));
        }
        let handle = self.handle;
        let _ = handle.update(cx, |panel, window, cx| panel.set_visible(false, window, cx));
    }

    /// The slide out ended: back to the panel's normal mode for next time.
    fn hidden(&self, cx: &mut AsyncApp) {
        if self.mirror.state() != PanelState::Hidden {
            // Hidden by the shell itself (Esc in the window, a second tray
            // click it handled)
            let was = self.mirror.state();
            self.mirror.set_state(PanelState::Hidden);
            if was == PanelState::Visible {
                let _ = self.core.send(CoreEvent::PanelShown(false));
            }
            let handle = self.handle;
            let _ = handle.update(cx, |panel, window, cx| panel.set_visible(false, window, cx));
        }
        if self.overlay.get() {
            self.overlay.set(false);
            if let Some(panel) = self.panel(cx) {
                panel.update(cx, |panel, cx| {
                    panel.set_display_mode(DisplayMode::Normal, cx)
                });
            }
        }
    }

    fn card_laid_out(&self, layout: CardLayout, cx: &mut AsyncApp) {
        let bounds = layout.bounds;
        let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        self.flyout.set_card(x, y, w, h, layout.corner_radius);
        let resized = (w, h) != self.card.get();
        self.card.set((w, h));
        if let Some(pending) = self.pending.take() {
            self.show_now(pending.overlay, cx);
        } else if resized {
            // The card grew or shrank: the window follows, shown or not
            let overlay = self.overlay.get();
            let placement = self
                .flyout
                .placement(Monitor::PrimaryTaskbar, w, h, overlay);
            self.flyout.place(&placement);
            self.set_window_rect(&placement);
            self.place_view(&placement, cx);
        }
    }

    fn window_message(&self, channel: &str, data: &Value, cx: &mut AsyncApp) {
        match channel {
            "blur-panel" => self.begin_hide(cx),
            "open-settings" => log::info!("The settings window comes with phase 5d."),
            "log" => log::info!(
                "{}",
                data.as_str()
                    .map_or_else(|| data.to_string(), str::to_owned)
            ),
            _ => {}
        }
    }

    /// The view's corner and inset follow the window's placement.
    fn place_view(&self, placement: &Placement, cx: &mut AsyncApp) {
        let anchor = match placement.corner {
            Corner::TopLeft => Anchor::TopLeft,
            Corner::TopRight => Anchor::TopRight,
            Corner::BottomLeft => Anchor::BottomLeft,
            Corner::BottomRight => Anchor::BottomRight,
        };
        let view = tt_ui::Placement {
            anchor,
            inset: placement.inset,
        };
        if let Some(panel) = self.panel(cx) {
            panel.update(cx, |panel, cx| panel.set_placement(view, cx));
        }
    }

    fn set_window_rect(&self, placement: &Placement) {
        let r = placement.window;
        self.mirror
            .set_window_rect(Some((r.left, r.top, r.right, r.bottom)));
    }
}

/// `overrideTaskbarPosition` (`"TOP"`, … or false) and `overrideTaskbarGap`
/// (a number or false).
fn taskbar_override(settings: &Value) -> TaskbarOverride {
    let edge = settings
        .get("overrideTaskbarPosition")
        .and_then(Value::as_str)
        .and_then(|name| {
            [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom]
                .into_iter()
                .find(|edge| edge.name().eq_ignore_ascii_case(name))
        });
    let gap = settings
        .get("overrideTaskbarGap")
        .and_then(Value::as_f64)
        .map(|gap| gap as f32);
    TaskbarOverride { edge, gap }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn taskbar_overrides_read_the_old_settings() {
        let none = taskbar_override(&json!({
            "overrideTaskbarPosition": false,
            "overrideTaskbarGap": false
        }));
        assert_eq!(none.edge, None);
        assert_eq!(none.gap, None);
        let set = taskbar_override(&json!({
            "overrideTaskbarPosition": "TOP",
            "overrideTaskbarGap": 40
        }));
        assert_eq!(set.edge, Some(Edge::Top));
        assert_eq!(set.gap, Some(40.0));
        assert_eq!(
            taskbar_override(&json!({"overrideTaskbarPosition": "left"})).edge,
            Some(Edge::Left)
        );
    }

    #[test]
    fn window_messages_stay_here_and_the_rest_go_to_the_core() {
        let (core, mut core_rx) = tokio::sync::mpsc::unbounded_channel();
        let (ui, mut ui_rx) = futures::channel::mpsc::unbounded();
        let send = panel_sender(core, ui);
        send("blur-panel", Value::Null);
        send("update-brightness", json!({"index": "a", "level": 40}));
        assert!(matches!(
            ui_rx.try_recv(),
            Ok(UiEvent::Panel { channel, .. }) if channel == "blur-panel"
        ));
        assert!(matches!(
            core_rx.try_recv(),
            Ok(CoreEvent::Ui { channel, .. }) if channel == "update-brightness"
        ));
        assert!(ui_rx.try_recv().is_err());
        assert!(core_rx.try_recv().is_err());
    }

    #[test]
    fn displays_and_the_taskbar_move_the_flyout() {
        assert!(repositions(&ShellEvent::TaskbarCreated));
        assert!(repositions(&ShellEvent::DisplayMetricsChanged));
        assert!(!repositions(&ShellEvent::TrayClick));
    }
}
