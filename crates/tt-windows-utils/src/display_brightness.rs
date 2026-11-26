//! Brightness through the display's gamma ramp, for displays without a
//! hardware control and for the extended minimum range. Port of
//! `windows_display_brightness.cc`.
//!
//! [`curve`] holds the maths, which is pure and tested against the C++
//! compiled as is (`fixtures/gamma-curve.json`). The functions here open the
//! display, read and write its ramp, and keep the per-display state the old
//! module kept: the ramp the display had before dimming, and the level.

pub mod curve;

#[cfg(windows)]
mod gdi;

/// Displays are named as GDI names them (`\\.\DISPLAY1`); a `\Monitor…`
/// suffix (`\\.\DISPLAY1\Monitor0`) is dropped.
pub fn normalize_display_name(name: &str) -> &str {
    name.find("\\Monitor").map_or(name, |i| &name[..i])
}

/// The display's level from 20 to 100, worked out from the ramp it has now,
/// or -1 when the display can't be opened or its ramp can't be read.
///
/// The ramp is re-read every time rather than trusting the last level set:
/// another app, a display reset or an earlier session may have changed it.
pub fn get_brightness(display_name: &str) -> i32 {
    #[cfg(windows)]
    {
        gdi::get_brightness(display_name)
    }
    #[cfg(not(windows))]
    {
        let _ = display_name;
        -1
    }
}

/// Sets the level. `level` must be a whole number from 0 to 100; levels
/// below 20 are raised to 20. The ramp is checked after setting, with up to
/// three attempts. Returns false when it couldn't be set.
pub fn set_brightness(display_name: &str, level: f64) -> bool {
    if !level.is_finite() || !(0.0..=100.0).contains(&level) || level.floor() != level {
        return false;
    }
    #[allow(clippy::cast_possible_truncation)]
    let requested = (level as i32).max(curve::MINIMUM_BRIGHTNESS);
    #[cfg(windows)]
    {
        gdi::set_brightness(display_name, requested)
    }
    #[cfg(not(windows))]
    {
        let _ = (display_name, requested);
        false
    }
}

/// The ramp a display has now, as 768 values (red, green, blue), for tools
/// and tests. `None` when it can't be read.
pub fn read_ramp(display_name: &str) -> Option<Vec<u16>> {
    #[cfg(windows)]
    {
        gdi::read_ramp_by_name(display_name)
    }
    #[cfg(not(windows))]
    {
        let _ = display_name;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_lose_the_monitor_suffix() {
        assert_eq!(
            normalize_display_name("\\\\.\\DISPLAY1\\Monitor0"),
            "\\\\.\\DISPLAY1"
        );
        assert_eq!(normalize_display_name("\\\\.\\DISPLAY2"), "\\\\.\\DISPLAY2");
    }

    #[test]
    fn rejects_levels_the_old_module_rejected() {
        for level in [-1.0, 100.5, 50.5, f64::NAN] {
            assert!(!set_brightness("\\\\.\\DISPLAY1", level), "{level}");
        }
    }
}
