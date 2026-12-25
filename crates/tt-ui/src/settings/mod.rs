//! The settings window (plan section 4.5, phase 5d), ported from
//! `src/components/SettingsWindow.jsx`, `SettingsOption.jsx`, `Titlebar.jsx`
//! and `settings-preload.js`. Rows of `FEATURE_CHECKLIST.md` section 4 (SW,
//! SG, SM, …) are named in comments where they drive the code. How to add a
//! page's settings is in `README.md` next to this file.
//!
//! # Using it
//!
//! ```ignore
//! tt_ui::settings::init(cx); // once, before the first window
//! let options = WindowOptions { window_bounds, titlebar: None, window_min_size, .. };
//! cx.open_window(options, |window, cx| {
//!     let view = cx.new(|cx| SettingsWindow::new(SettingsOptions { send, app, settings, theme, dark_frame: None }, window, cx));
//!     tt_ui::settings::root(view, window, cx)
//! });
//! // Every host-to-page message, by channel:
//! view.update(cx, |view, cx| view.host_event("settings-updated", &settings, cx));
//! ```
//!
//! # What the window needs from the app
//!
//! - **Frameless** (SW4): `titlebar: None`. The view draws its title bar;
//!   its caption buttons and drag area are GPUI window-control areas, so
//!   Windows handles presses on them (Snap included). Title "Twinkle Tray
//!   Settings", icon `logo.ico`, a taskbar button.
//! - **Size** (SW2): [`default_size`] for the primary display's work area,
//!   [`MIN_SIZE`] as `window_min_size`, no maximum. Resizable, maximisable,
//!   minimisable. Not remembered between opens (SW3).
//! - **One window** (SW1): focus the open one instead of making another.
//! - **Mica** (SW5): pass [`AppInfo::native_mica`] (Windows 11 22H2, build
//!   22621 or later). The view sets `WindowBackgroundAppearance::MicaBackdrop`
//!   itself when Mica applies ([`Look::mica`]) and `Opaque` otherwise, and
//!   switches live. The window can start with either; `MicaBackdrop` when
//!   [`SettingsWindow::look`] says so avoids a first opaque frame.
//! - **Init**: call [`init`] once; wrap the view with [`root`].
//! - **Closing**: dropping the view sends [`SettingsModel::close_messages`]
//!   (pending settings, then `set-native-hotkey-recording false`). The core's
//!   `settings_window_closed` should still run when the window goes.
//! - **Opening**: the core's `settings_window_opened` (sorting the time
//!   adjustments, SW19) should run before the view is made.
//!
//! # Messages
//!
//! Everything the window sends goes to `SettingsOptions::send`. Most are for
//! the core's `App::handle_ui_message` (MS1 to MS23). The shell handles:
//!
//! - `open-url` `"<name or address>"`: `ms-store`, `privacy-policy` and
//!   `troubleshooting-features` (SW29), and any `http`/`https` address (the
//!   changelog's links, SW28). Nothing else.
//! - `open-settings-file` (MS10).
//! - `windowToggleMaximize`, only to restore a maximised window from the
//!   keyboard or a screen reader: GPUI can maximise, minimise and close, and
//!   the view calls those itself.
//! - `set-native-hotkey-recording` must only be honoured from this window
//!   (MS15), since `channels.rs` doesn't check the sender.
//!
//! Dropped: `sendSettingsWindowPos` (MS24, the fake Mica), `log` (MS27),
//! `windowMinimize` and `windowClose` (GPUI does them).
//!
//! The view handles every host-to-page event the preload did (ME1 to
//! ME10, ME13) through [`SettingsWindow::host_event`]; `settingsWindowMove`
//! and `mica-wallpaper` are ignored.

pub mod controls;
pub mod look;
pub mod model;
pub mod pages;
mod window;

use gpui::{App, AppContext as _, Entity, Size, Window, px, size};

pub use controls::{ChildRow, Choice, Row, description};
pub use look::Look;
pub use model::{AppInfo, Page, SettingsModel, UpdateInfo};
pub use window::{DarkFrame, NARROW_WIDTH, SettingsOptions, SettingsWindow, TITLE_BAR_HEIGHT, Ui};

/// The smallest the window can be made (SW2).
pub const MIN_SIZE: Size<gpui::Pixels> = Size {
    width: px(600.0),
    height: px(450.0),
};

/// The window's size as it opens, for the primary display's work area in
/// DIPs (SW2): 1024 wide when the area is at least 1200 wide, else 600; 720
/// high when it is at least 768 high, else 500.
pub fn default_size(work_area: Size<gpui::Pixels>) -> Size<gpui::Pixels> {
    size(
        px(if f32::from(work_area.width) >= 1200.0 {
            1024.0
        } else {
            600.0
        }),
        px(if f32::from(work_area.height) >= 768.0 {
            720.0
        } else {
            500.0
        }),
    )
}

/// Sets up gpui-component (its key bindings, theme and text views). Call
/// once at start, before opening the settings window.
pub fn init(cx: &mut App) {
    gpui_component::init(cx);
}

/// The window's root view: gpui-component's `Root` around the settings
/// view, which gives Tab its focus order.
pub fn root(
    view: Entity<SettingsWindow>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<gpui_component::Root> {
    cx.new(|cx| gpui_component::Root::new(view, window, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_size_follows_the_work_area() {
        assert_eq!(
            default_size(size(px(1920.0), px(1040.0))),
            size(px(1024.0), px(720.0))
        );
        assert_eq!(
            default_size(size(px(1199.0), px(767.0))),
            size(px(600.0), px(500.0))
        );
    }
}
