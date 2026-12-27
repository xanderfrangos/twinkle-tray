//! The window shell (plan sections 4.1, 4.4 and 7): the UI thread's hidden
//! helper window, and the flyout window's composition card ([`flyout`]).
//!
//! The helper window gives the core the operating-system events Electron
//! used to give `electron.js`: power, session, display and theme changes,
//! the tray icon and its menu, global hotkeys, the keyboard's brightness
//! keys and the end of the Windows session. Each one arrives as a
//! [`ShellEvent`] through the `sink` passed to [`create`]; the core sends
//! its requests back through the [`Shell`] handle, from any thread.
//!
//! [`create`] runs on the UI thread, and [`MessageLoop::run`] runs that
//! thread's message loop. With GPUI, [`create_hosted`] makes the same window
//! for GPUI's loop, which delivers its messages (section 4.4).
//!
//! [`system`] holds the reads that need no window: the theme and taskbar
//! registry values, the accent colours, and the Run key.

pub mod flyout;
mod menu;
mod monitors;
pub mod system;
mod tray;
#[cfg(windows)]
mod window;

#[cfg(windows)]
pub use window::{MessageLoop, Shell, create, create_hosted};

/// What [`create`] sets up.
#[derive(Clone, Debug, Default)]
pub struct ShellOptions {
    /// The tray icon, or `None` for no icon at all (tests). Without one, the
    /// tray calls on [`Shell`] do nothing.
    pub tray: Option<TrayOptions>,
}

/// The tray icon as first shown.
#[derive(Clone, Debug, PartialEq)]
pub struct TrayOptions {
    /// Shown on hover; cut to the 127 characters Windows keeps.
    pub tooltip: String,
    pub icon: TrayIcon,
    /// The right-click menu.
    pub menu: Vec<MenuItem>,
}

/// Which of the app's six tray icons to show
/// (`getTrayIconPath`, `electron.js:2581`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayIcon {
    /// Use the `light/` set, for a light taskbar: the registry's
    /// `SystemUsesLightTheme`.
    pub light: bool,
    pub style: IconStyle,
}

/// The `icon` setting: `"icon"`, `"mdl2"` or `"fluent"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconStyle {
    Icon,
    Mdl2,
    Fluent,
}

/// One entry of the tray menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    /// Choosing it sends [`ShellEvent::TrayMenu`] with `id`.
    Item {
        id: u32,
        label: String,
    },
    /// As `Item`, drawn with a tick when `checked`. The shell doesn't flip
    /// the tick itself (Electron did); send the menu again with the new
    /// state.
    Check {
        id: u32,
        label: String,
        checked: bool,
    },
    Separator,
    Submenu {
        label: String,
        items: Vec<MenuItem>,
    },
}

/// A rectangle in physical screen pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// What the helper window reports, one value per Windows message (or per
/// display, for the three `Display…` events). The core debounces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellEvent {
    /// `PBT_POWERSETTINGCHANGE` for one of the settings registered by
    /// [`Shell::register_power_notifications`]: the
    /// `PowerEvents.getPowerSetting` result (`electron.js:4171`).
    PowerSettingChange {
        name: String,
        guid: String,
        data: u32,
    },
    /// `powerMonitor` "suspend": `PBT_APMSUSPEND`.
    Suspend,
    /// `powerMonitor` "resume": `PBT_APMRESUMEAUTOMATIC`, which Windows
    /// sends on every wake. `PBT_APMRESUMESUSPEND`, which follows it when a
    /// person woke the PC, is ignored so a resume is reported once, as
    /// Chromium's power monitor does.
    Resume,
    /// `powerMonitor` "lock-screen": `WTS_SESSION_LOCK`.
    LockScreen,
    /// `powerMonitor` "unlock-screen": `WTS_SESSION_UNLOCK`.
    UnlockScreen,
    /// `WM_DISPLAYCHANGE` itself (`electron.js:4152`); the display events
    /// below follow it when the displays changed.
    WmDisplayChange,
    /// Windows broadcast `UxdDisplayChangeMessage`: a display was added,
    /// removed or reconfigured. `win32-displayconfig`'s change listener
    /// reacted to it on a thread and window of its own; it comes here now.
    DisplayConfigChanged,
    /// `WM_SYSCOMMAND` with `SC_MONITORPOWER`: `state` is its `lParam`
    /// (2 when a display is being turned off, `electron.js:4230`).
    MonitorPower { state: isize },
    /// `screen` "display-added", once per new display.
    DisplayAdded,
    /// `screen` "display-removed", once per display gone.
    DisplayRemoved,
    /// `screen` "display-metrics-changed", once per display whose bounds,
    /// work area or scale changed.
    DisplayMetricsChanged,
    /// `nativeTheme` "updated" or `systemPreferences` "color-changed" /
    /// "accent-color-changed" (`electron.js:5539`).
    ThemeChanged,
    /// Explorer started again. The tray icon has already been added back.
    TaskbarCreated,
    /// The tray icon was clicked with the left button (on button down, as
    /// Electron's tray "click"), or chosen with the keyboard.
    TrayClick,
    /// The pointer moved over the tray icon. [`Shell::tray_rect`] is fresh.
    TrayMouseMove,
    /// A tray menu entry was chosen: its `id`.
    TrayMenu(u32),
    /// A hotkey registered with [`Shell::register_hotkey`] was pressed (it
    /// repeats while held): its token.
    Hotkey(usize),
    /// A raw input report: what
    /// `tt_windows_utils::brightness_keys::get_key` made of it (`"up"`,
    /// `"down"`, `"release"`, `"other"` or `""`), for every report, as
    /// Electron called its handler for every `WM_INPUT`.
    BrightnessKey(&'static str),
    /// Windows is ending the session (`WM_ENDSESSION`). The window waits up
    /// to 5 s for [`Shell::quit`] before letting Windows go on, so the core
    /// should run its quit steps and call it.
    EndSession,
}
