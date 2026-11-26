//! Port of `wmi-bridge` (`src/modules/wmi-bridge/wmi-bridge.cc`): the
//! internal panel's brightness through WMI, in the `ROOT\WMI` namespace.
//!
//! Three calls, each on its own COM connection like the old module:
//! [`get_monitors`] (`WmiMonitorID`), [`get_brightness`]
//! (`WmiMonitorBrightness`) and [`set_brightness`]
//! (`WmiMonitorBrightnessMethods.WmiSetBrightness`).

#[cfg(windows)]
mod com;

/// A display listed by `WmiMonitorID`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WmiMonitor {
    /// e.g. `DISPLAY\BOE0900\4&...&UID8388688_0`
    pub instance_name: String,
    /// The EDID name, when the property could be read.
    pub user_friendly_name: Option<String>,
}

/// The brightness of the first display that reports one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WmiBrightness {
    pub instance_name: String,
    pub brightness: i32,
}

/// Why a call returned nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WmiError {
    /// The query worked, but no display reports brightness through WMI
    /// (desktops, and panels whose brightness the OEM controls). Retrying
    /// won't help. The old module returned `{ failed: true, unsupported: true }`.
    Unsupported,
    /// Something failed: COM, the connection, the query, or reading the
    /// result. `code` is the HRESULT where there was one. The old module
    /// returned `{ failed: true }`.
    Failed {
        stage: &'static str,
        code: Option<i32>,
    },
}

impl std::fmt::Display for WmiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WmiError::Unsupported => write!(f, "no display reports brightness through WMI"),
            WmiError::Failed {
                stage,
                code: Some(code),
            } => {
                write!(f, "WMI {stage} failed: 0x{code:08X}")
            }
            WmiError::Failed { stage, code: None } => write!(f, "WMI {stage} failed"),
        }
    }
}

impl std::error::Error for WmiError {}

/// Lists the displays `WmiMonitorID` knows. A display without an instance
/// name is skipped. Fails only when WMI can't be queried at all.
pub fn get_monitors() -> Result<Vec<WmiMonitor>, WmiError> {
    #[cfg(windows)]
    {
        com::get_monitors()
    }
    #[cfg(not(windows))]
    {
        Err(WmiError::Failed {
            stage: "platform",
            code: None,
        })
    }
}

/// Reads the brightness of the first display that reports one.
pub fn get_brightness() -> Result<WmiBrightness, WmiError> {
    #[cfg(windows)]
    {
        com::get_brightness()
    }
    #[cfg(not(windows))]
    {
        Err(WmiError::Unsupported)
    }
}

/// Sets brightness on the first display WMI can set it on. `level` must be a
/// whole number from 0 to 100; anything else returns false without calling
/// WMI, as the old module did.
pub fn set_brightness(level: f64) -> bool {
    valid_level(level).is_some_and(|level| try_set_brightness(level).is_ok())
}

/// A whole number from 0 to 100, as the old module required.
fn valid_level(level: f64) -> Option<u8> {
    if !level.is_finite() || !(0.0..=100.0).contains(&level) || level.floor() != level {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(level as u8)
}

/// Sets brightness and says why it failed.
pub fn try_set_brightness(level: u8) -> Result<(), WmiError> {
    if level > 100 {
        return Err(WmiError::Failed {
            stage: "argument",
            code: None,
        });
    }
    #[cfg(windows)]
    {
        com::set_brightness(level)
    }
    #[cfg(not(windows))]
    {
        Err(WmiError::Failed {
            stage: "platform",
            code: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_levels_the_old_module_rejected() {
        for level in [-1.0, 100.5, 101.0, 50.5, f64::NAN, f64::INFINITY] {
            assert_eq!(valid_level(level), None, "{level}");
        }
        assert_eq!(valid_level(0.0), Some(0));
        assert_eq!(valid_level(100.0), Some(100));
    }
}
