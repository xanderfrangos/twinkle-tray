//! The foreground window, and whether it fills its display. Port of the
//! parts of `windows_window_utils.cc` the idle detection uses:
//! `getForegroundWindow` and `getWindowFullscreen`.
//!
//! The idle detection doesn't dim while the focused window is fullscreen (a
//! game or a video), when that setting is on.
//!
//! The file's other functions (`setWindowPos`, `getWindowPos`,
//! `getClientPos`, `getWindowLong` and `setForegroundWindow`) each wrapped
//! one Win32 call for JavaScript; the shell makes those calls directly
//! (plan section 5.5).

/// A rectangle in screen coordinates, edge by edge as Win32's `RECT`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// `GetWindowFullscreen`'s rule (`windows_window_utils.cc:120`): the window
/// counts as fullscreen when its rectangle is exactly its display's, all
/// four edges, taskbar included. A maximized window doesn't count (it stops
/// at the taskbar and its invisible borders stick out past the display),
/// and neither does a window a pixel larger or smaller.
pub fn fills_monitor(window: Rect, monitor: Rect) -> bool {
    window.left == monitor.left
        && window.right == monitor.right
        && window.top == monitor.top
        && window.bottom == monitor.bottom
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};

    fn rect(rect: RECT) -> Rect {
        Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }

    pub fn foreground_window() -> isize {
        // SAFETY: takes nothing; a null handle means no window has focus.
        unsafe { GetForegroundWindow() }.0 as isize
    }

    pub fn window_fullscreen(hwnd: isize) -> bool {
        let hwnd = HWND(hwnd as *mut _);
        // SAFETY: takes any handle; the display is chosen by position, the
        // primary one when the window touches none.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is a MONITORINFO with its size set.
        if monitor.is_invalid() || !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return false;
        }
        let mut window = RECT::default();
        // SAFETY: writes one RECT; a bad handle makes the call fail.
        if unsafe { GetWindowRect(hwnd, &mut window) }.is_err() {
            return false;
        }
        fills_monitor(rect(window), rect(info.rcMonitor))
    }
}

/// `getForegroundWindow` (`windows_window_utils.cc:127`): the window with
/// the keyboard focus, as a handle; 0 when none has it (while the focus is
/// changing, or on the lock screen).
pub fn foreground_window() -> isize {
    #[cfg(windows)]
    {
        win::foreground_window()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// `getWindowFullscreen` (line 101): whether `hwnd` fills the display it is
/// mostly on (the primary display if it's on none), by [`fills_monitor`].
/// False when the window or its display can't be read, including for 0.
///
/// Both rectangles come in the calling thread's DPI awareness. The app is
/// per-monitor aware (as Electron was), so both are in physical pixels.
pub fn window_fullscreen(hwnd: isize) -> bool {
    // The C++ made the calls for 0 too; GetWindowRect fails and the answer
    // is the same.
    if hwnd == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        win::window_fullscreen(hwnd)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether the foreground window is fullscreen: `electron.js`'s
/// `isFocusedWindowFullscreen` without its setting check.
///
/// Never Err: the C++ answered false for every failure (no foreground
/// window, a window closed between the calls), and so does this.
pub fn foreground_window_fullscreen() -> Result<bool, String> {
    Ok(window_fullscreen(foreground_window()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    const PRIMARY: Rect = rect(0, 0, 1920, 1080);
    /// A display left of the primary one, so its coordinates are negative.
    const LEFT: Rect = rect(-2560, -200, 0, 1240);

    #[test]
    fn a_window_exactly_covering_its_display_is_fullscreen() {
        assert!(fills_monitor(PRIMARY, PRIMARY));
        assert!(fills_monitor(LEFT, LEFT));
    }

    #[test]
    fn a_maximized_window_is_not() {
        // Stops at a 48-pixel taskbar; the 8-pixel invisible borders stick
        // out past the display on the other three sides.
        assert!(!fills_monitor(rect(-8, -8, 1928, 1040), PRIMARY));
        // Even one that hides the taskbar
        assert!(!fills_monitor(rect(-8, -8, 1928, 1088), PRIMARY));
    }

    #[test]
    fn every_edge_must_match() {
        assert!(!fills_monitor(rect(1, 0, 1920, 1080), PRIMARY));
        assert!(!fills_monitor(rect(0, 1, 1920, 1080), PRIMARY));
        assert!(!fills_monitor(rect(0, 0, 1919, 1080), PRIMARY));
        assert!(!fills_monitor(rect(0, 0, 1920, 1081), PRIMARY));
        // Larger than the display on every side
        assert!(!fills_monitor(rect(-1, -1, 1921, 1081), PRIMARY));
    }

    #[test]
    fn a_window_filling_another_display_is_not() {
        assert!(!fills_monitor(LEFT, PRIMARY));
        // The same size, moved
        assert!(!fills_monitor(rect(1920, 0, 3840, 1080), PRIMARY));
    }

    #[test]
    fn no_window_is_not_fullscreen() {
        assert!(!window_fullscreen(0));
    }

    #[cfg(windows)]
    #[test]
    fn the_foreground_window_can_be_asked_about() {
        // Whatever has focus while the tests run; only that it answers.
        assert!(foreground_window_fullscreen().is_ok());
        // A handle no window has
        assert!(!window_fullscreen(0x7FFF_FFF0));
    }
}
