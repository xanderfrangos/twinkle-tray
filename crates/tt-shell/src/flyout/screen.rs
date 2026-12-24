//! Reads the monitor and taskbar for [`super::geometry::place`].

use super::geometry::{Edge, Screen, Taskbar, edge_of};
use crate::Rect;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETSTATE, ABM_GETTASKBARPOS, ABS_AUTOHIDE,
    APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetCursorPos, GetWindowRect,
};
use windows::core::w;

/// Which monitor the flyout opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Monitor {
    /// The primary taskbar's monitor: the tray icon is only ever there.
    PrimaryTaskbar,
    /// The monitor under the pointer (a hotkey).
    UnderCursor,
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn primary_tray() -> Option<HWND> {
    // SAFETY: a class-name lookup.
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()
}

fn monitor_handle(which: Monitor) -> HMONITOR {
    match which {
        Monitor::PrimaryTaskbar => match primary_tray() {
            // SAFETY: plain lookups.
            Some(tray) => unsafe { MonitorFromWindow(tray, MONITOR_DEFAULTTOPRIMARY) },
            None => unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) },
        },
        Monitor::UnderCursor => {
            let mut point = POINT::default();
            // SAFETY: reads the pointer position into `point`.
            if unsafe { GetCursorPos(&mut point) }.is_err() {
                return unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
            }
            // SAFETY: a plain lookup.
            unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) }
        }
    }
}

fn auto_hide() -> bool {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: a complete APPBARDATA.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) };
    state & ABS_AUTOHIDE as usize != 0
}

/// The taskbar on `monitor`, if it shows one.
fn taskbar(monitor: HMONITOR, monitor_rect: Rect) -> Option<Taskbar> {
    let auto_hide = auto_hide();
    if let Some(tray) = primary_tray() {
        // SAFETY: a plain lookup.
        if unsafe { MonitorFromWindow(tray, MONITOR_DEFAULTTONEAREST) } == monitor {
            let mut data = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: tray,
                ..Default::default()
            };
            // SAFETY: a complete APPBARDATA.
            if unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) } != 0 {
                let r = rect(data.rc);
                let edge = match data.uEdge {
                    ABE_LEFT => Edge::Left,
                    ABE_TOP => Edge::Top,
                    ABE_RIGHT => Edge::Right,
                    ABE_BOTTOM => Edge::Bottom,
                    _ => edge_of(r, monitor_rect),
                };
                return Some(Taskbar {
                    edge,
                    rect: r,
                    auto_hide,
                });
            }
        }
    }
    // The taskbars on other monitors
    let mut after: Option<HWND> = None;
    loop {
        // SAFETY: a class-name lookup among top-level windows.
        let next =
            unsafe { FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) }.ok()?;
        // SAFETY: plain lookups on a window handle.
        if unsafe { MonitorFromWindow(next, MONITOR_DEFAULTTONEAREST) } == monitor {
            let mut r = RECT::default();
            unsafe { GetWindowRect(next, &mut r) }.ok()?;
            let r = rect(r);
            return Some(Taskbar {
                edge: edge_of(r, monitor_rect),
                rect: r,
                auto_hide,
            });
        }
        after = Some(next);
    }
}

/// The monitor and its taskbar now.
pub(crate) fn read(which: Monitor) -> Option<Screen> {
    let handle = monitor_handle(which);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` has its size set.
    if !unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool() {
        return None;
    }
    let (mut dpi, mut unused) = (96u32, 96u32);
    // SAFETY: both outputs are valid.
    if unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused) }.is_err() {
        dpi = 96;
    }
    let monitor = rect(info.rcMonitor);
    Some(Screen {
        monitor,
        work: rect(info.rcWork),
        scale: dpi as f32 / 96.0,
        taskbar: taskbar(handle, monitor),
    })
}
