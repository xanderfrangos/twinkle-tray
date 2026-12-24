//! Electron's `screen` events, rebuilt from Windows messages.
//!
//! Chromium keeps a list of displays and, on `WM_DISPLAYCHANGE` and on
//! `WM_SETTINGCHANGE` with `SPI_SETWORKAREA`, compares it with a fresh one
//! (`DisplayChangeNotifier::NotifyDisplaysChanged` in
//! `ui/display/display_change_notifier.cc`). The helper window does the
//! same with [`MonitorSnapshot`]s and [`diff`].

use crate::{Rect, ShellEvent};

/// What Chromium compares for one display: its GDI device name (the key),
/// its bounds, its work area and its scale (effective DPI).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MonitorSnapshot {
    /// `MONITORINFOEXW::szDevice`, such as `\\.\DISPLAY1`.
    pub device: String,
    pub rect: Rect,
    pub work: Rect,
    /// `GetDpiForMonitor(MDT_EFFECTIVE_DPI)`; 0 when it couldn't be read.
    pub dpi: u32,
}

/// The `screen` events between two lists, in Chromium's order: first a
/// "display-removed" for each old display that is gone, then, going through
/// the new list, "display-added" for each new display and
/// "display-metrics-changed" for each display whose bounds, work area or
/// scale changed.
///
/// Port: Electron's events carry the display; these only say that it
/// happened, as the core refreshes everything on any of them.
pub(crate) fn diff(old: &[MonitorSnapshot], new: &[MonitorSnapshot]) -> Vec<ShellEvent> {
    let removed = old
        .iter()
        .filter(|o| !new.iter().any(|n| n.device == o.device))
        .count();
    let mut events = vec![ShellEvent::DisplayRemoved; removed];
    for display in new {
        match old.iter().find(|o| o.device == display.device) {
            None => events.push(ShellEvent::DisplayAdded),
            Some(before) if before != display => events.push(ShellEvent::DisplayMetricsChanged),
            Some(_) => {}
        }
    }
    events
}

/// The displays now, in `EnumDisplayMonitors` order.
#[cfg(windows)]
pub(crate) fn snapshot() -> Vec<MonitorSnapshot> {
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::core::BOOL;

    fn rect(r: RECT) -> Rect {
        Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }

    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the Vec passed to EnumDisplayMonitors below,
        // which is borrowed for the whole enumeration.
        let list = unsafe { &mut *(list.0 as *mut Vec<MonitorSnapshot>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info` is a MONITORINFOEXW with its size set, which
        // GetMonitorInfoW fills including the device name.
        let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
        if ok.as_bool() {
            let (mut dpi, mut unused) = (0u32, 0u32);
            // SAFETY: both outputs are valid u32s.
            if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused) }
                .is_err()
            {
                dpi = 0;
            }
            let name = &info.szDevice;
            let length = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            list.push(MonitorSnapshot {
                device: String::from_utf16_lossy(&name[..length]),
                rect: rect(info.monitorInfo.rcMonitor),
                work: rect(info.monitorInfo.rcWork),
                dpi,
            });
        }
        true.into()
    }

    let mut list: Vec<MonitorSnapshot> = Vec::new();
    // SAFETY: the callback only uses `list`, which outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM((&raw mut list) as isize)) };
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShellEvent::{
        DisplayAdded as Added, DisplayMetricsChanged as Changed, DisplayRemoved as Removed,
    };

    fn display(device: &str, left: i32, dpi: u32) -> MonitorSnapshot {
        let rect = Rect {
            left,
            top: 0,
            right: left + 1920,
            bottom: 1080,
        };
        MonitorSnapshot {
            device: device.into(),
            rect,
            work: Rect {
                bottom: 1032,
                ..rect
            },
            dpi,
        }
    }

    #[test]
    fn the_same_displays_are_no_change() {
        let displays = [
            display("\\\\.\\DISPLAY1", 0, 96),
            display("\\\\.\\DISPLAY2", 1920, 144),
        ];
        assert_eq!(diff(&displays, &displays), []);
        assert_eq!(diff(&[], &[]), []);
    }

    #[test]
    fn displays_added_and_removed() {
        let one = display("\\\\.\\DISPLAY1", 0, 96);
        let two = display("\\\\.\\DISPLAY2", 1920, 96);
        assert_eq!(
            diff(std::slice::from_ref(&one), &[one.clone(), two.clone()]),
            [Added]
        );
        assert_eq!(
            diff(&[one.clone(), two.clone()], std::slice::from_ref(&one)),
            [Removed]
        );
        assert_eq!(diff(&[], &[one.clone(), two.clone()]), [Added, Added]);
        assert_eq!(diff(&[one.clone(), two.clone()], &[]), [Removed, Removed]);
    }

    #[test]
    fn bounds_work_area_and_scale_are_metrics_changes() {
        let before = display("\\\\.\\DISPLAY1", 0, 96);

        let moved = display("\\\\.\\DISPLAY1", -1920, 96);
        assert_eq!(diff(std::slice::from_ref(&before), &[moved]), [Changed]);

        let mut taskbar_moved = before.clone();
        taskbar_moved.work.top = 48;
        assert_eq!(
            diff(std::slice::from_ref(&before), &[taskbar_moved]),
            [Changed]
        );

        let rescaled = display("\\\\.\\DISPLAY1", 0, 120);
        assert_eq!(diff(std::slice::from_ref(&before), &[rescaled]), [Changed]);

        // A change in order alone is not a change
        let other = display("\\\\.\\DISPLAY2", 1920, 96);
        assert_eq!(diff(&[before.clone(), other.clone()], &[other, before]), []);
    }

    #[test]
    fn removed_come_first_then_the_new_list_in_order() {
        let one = display("\\\\.\\DISPLAY1", 0, 96);
        let two = display("\\\\.\\DISPLAY2", 1920, 96);
        let three = display("\\\\.\\DISPLAY3", 3840, 96);
        let one_rescaled = display("\\\\.\\DISPLAY1", 0, 144);
        // DISPLAY2 goes, DISPLAY3 arrives before DISPLAY1 in the new list,
        // and DISPLAY1 changes scale
        assert_eq!(
            diff(&[one, two], &[three, one_rescaled]),
            [Removed, Added, Changed]
        );
    }

    #[cfg(windows)]
    #[test]
    fn this_machine_has_displays_with_names_and_scales() {
        let displays = snapshot();
        assert!(!displays.is_empty());
        for display in &displays {
            assert!(display.device.starts_with("\\\\.\\"), "{display:?}");
            assert!(display.rect.right > display.rect.left, "{display:?}");
            assert!(display.dpi >= 96, "{display:?}");
        }
        // Nothing changed between two reads
        assert_eq!(diff(&displays, &snapshot()), []);
    }
}
