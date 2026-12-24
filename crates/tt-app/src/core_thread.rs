//! The core thread (plan 4.1 and 4.3): the tokio runtime that owns the app's
//! state, fed by the UI thread's events.
//!
//! Events reach it on one channel from three places: the UI thread's
//! helper window ([`tt_shell::ShellEvent`]), the mouse hook's thread and the
//! display-change listener's thread. Each is handed to the matching
//! [`tt_host::App`] entry point here, on the core thread.

use std::rc::Rc;
use tt_host::App;
use tt_host::events::SystemEvent;
use tt_shell::{Shell, ShellEvent};

/// Something for the core thread to handle.
#[derive(Debug)]
pub enum CoreEvent {
    Shell(ShellEvent),
    Mouse(tt_mouse_hook::MouseEvent),
    /// `win32-displayconfig`'s change listener fired.
    DisplayConfigChanged,
    /// A message from a window (`ipcRenderer.send(channel, data)`).
    Ui {
        channel: String,
        data: serde_json::Value,
    },
    /// The flyout is about to open from `toggleTray(true)`: the core's
    /// refresh (`App::toggle_tray_refresh`).
    TrayRefresh,
    /// The panel opened or closed (`showPanel`): the mouse hook watches for
    /// clicks outside it while it's open.
    PanelShown(bool),
}

/// The sending half, for the threads that produce events.
pub type CoreSender = tokio::sync::mpsc::UnboundedSender<CoreEvent>;

/// Ends the UI thread's message loop when the core thread stops, also when
/// it stops by panicking, so the app never lingers without its core.
pub struct QuitShellOnDrop(pub Shell);

impl Drop for QuitShellOnDrop {
    fn drop(&mut self) {
        self.0.quit();
    }
}

/// Hand one event to the core.
pub fn dispatch(app: &Rc<App>, shell: &Shell, ui: &crate::ui_link::UiLink, event: CoreEvent) {
    match event {
        CoreEvent::Shell(event) => dispatch_shell(app, event),
        CoreEvent::Ui { channel, data } => {
            if !app.handle_ui_message(&channel, &tt_jsval::Js::from_json(&data)) {
                log::info!("Unhandled window message: {channel}");
            }
        }
        CoreEvent::TrayRefresh => app.toggle_tray_refresh(),
        CoreEvent::PanelShown(shown) => app.pause_mouse_events(!shown),
        // "Handle edge cases where the blur event doesn't fire": a click
        // outside the panel closes it, outside the overlay hides it
        CoreEvent::Mouse(tt_mouse_hook::MouseEvent::Down { x, y, .. })
            if ui.panel.click_is_outside(x, y) =>
        {
            if ui.panel.state() == tt_host::events::PanelState::Overlay {
                app.hotkey_overlay_hide(true);
            } else {
                ui.send(crate::ui_link::UiCommand::HidePanel);
            }
        }
        CoreEvent::DisplayConfigChanged => {
            app.handle_system_event(SystemEvent::DisplayConfigChanged);
        }
        // Either wheel: like the JavaScript, the handler ignored the axis
        CoreEvent::Mouse(tt_mouse_hook::MouseEvent::Wheel { x, y, delta, .. }) => {
            // The mouse hook's "mousewheel" handler only acts over the tray
            // icon, whose bounds the last mouse move over it recorded
            let over_tray = shell
                .tray_rect()
                .is_some_and(|r| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
            if over_tray {
                app.tray_scroll(f64::from(delta) / 120.0);
            }
        }
        // Clicking outside the flyout or overlay hides it: phase 5c
        CoreEvent::Mouse(_) => {}
    }
}

fn dispatch_shell(app: &Rc<App>, event: ShellEvent) {
    let system = |event| app.handle_system_event(event);
    match event {
        ShellEvent::PowerSettingChange { name, guid, data } => {
            system(SystemEvent::PowerSettingChange {
                name,
                guid,
                data: f64::from(data),
            });
        }
        ShellEvent::Suspend => system(SystemEvent::Suspend),
        ShellEvent::Resume => system(SystemEvent::Resume),
        ShellEvent::LockScreen => system(SystemEvent::LockScreen),
        ShellEvent::UnlockScreen => system(SystemEvent::UnlockScreen),
        ShellEvent::WmDisplayChange => system(SystemEvent::WmDisplayChange),
        ShellEvent::MonitorPower { state } => system(SystemEvent::MonitorPower {
            state: state as i64,
        }),
        ShellEvent::DisplayAdded => system(SystemEvent::DisplayAdded),
        ShellEvent::DisplayRemoved => system(SystemEvent::DisplayRemoved),
        ShellEvent::DisplayMetricsChanged => system(SystemEvent::DisplayMetricsChanged),
        ShellEvent::ThemeChanged => app.theme_changed(),
        ShellEvent::TaskbarCreated => {
            log::info!("The taskbar restarted. Tray icon added again.");
            app.tray_created();
        }
        ShellEvent::TrayClick => app.tray_clicked(),
        ShellEvent::TrayMouseMove => app.tray_mouse_move(),
        ShellEvent::TrayMenu(id) => {
            // The rest are the DEBUG menu's window items: phase 5c
            if !app.tray_menu_command(id) {
                log::info!("That menu item needs the flyout (phase 5c).");
            }
        }
        ShellEvent::Hotkey(token) => app.hotkey_pressed(token),
        ShellEvent::BrightnessKey(key) => app.handle_native_brightness_key(key),
        // The core loop ends on this before dispatching
        ShellEvent::EndSession => {}
    }
}
