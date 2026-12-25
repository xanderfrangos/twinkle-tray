//! Port of the npm module `@paymoapp/active-window`
//! (`src/modules/node-active-window`): the Windows code in
//! `module/windows/src/ActiveWindow.cpp`, its N-API glue in
//! `module/windows/napi/module.cpp` and the JavaScript in `src/index.ts`.
//! Twinkle Tray uses it for app profiles (`electron.js:4448`): each time the
//! foreground window changes, its executable path is matched against every
//! profile's paths.
//!
//! [`get_active_window`] describes the foreground window now. [`subscribe`]
//! hooks foreground changes and title changes of the foreground window with
//! `SetWinEventHook`, on a thread of its own with a message loop, and calls
//! back with the new foreground window each time.
//!
//! Store (UWP) apps show their windows through `ApplicationFrameHost.exe`.
//! For those the lookup goes on to the app's process, found through the
//! frame's child windows, so the path is the app's and not the frame host's.
//!
//! Port: the npm module also reports the app icon, whether the app is a
//! Store app and its package family name (`windows.isUWPApp`,
//! `windows.uwpPackage`). Twinkle Tray uses none of them, so they are left
//! out.

/// The foreground window, as node-active-window reports it.
///
/// Port: the C++ keeps strings as UTF-16, which JavaScript keeps exactly.
/// Here they are `String`s, so a lone surrogate (possible in a window
/// title, in theory in a path) becomes U+FFFD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// The window's title bar text; "" when it has none.
    pub title: String,
    /// The app's name: the executable's `FileDescription` version string
    /// (in the file's first listed language), or the executable's file name
    /// when it has none. "Windows Explorer" for `explorer.exe`,
    /// `myapp.exe` for an exe without version information. For a Store app
    /// it is the app's executable's, not the frame host's.
    pub application: String,
    /// The executable's full path, `C:\Windows\explorer.exe`. For a Store
    /// app it is the app's executable inside its package folder, such as
    /// `C:\Program Files\WindowsApps\Microsoft.WindowsCalculator_…\CalculatorApp.exe`.
    pub path: String,
    /// The id of the process that owns the window. For a Store app this is
    /// `ApplicationFrameHost.exe`'s, as in the C++, which looks the app's
    /// process up only for its path.
    pub pid: u32,
}

mod rules;

#[cfg(windows)]
mod watch;
#[cfg(windows)]
mod window;

#[cfg(windows)]
pub use watch::{Subscription, subscribe};
#[cfg(windows)]
pub use window::get_active_window;
