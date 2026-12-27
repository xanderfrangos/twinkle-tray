//! The display list the monitor worker reads: `extractDisplayConfig()` of
//! `src/modules/win32-displayconfig` (plan section 5.2), cut down to the
//! fields `Monitors.js`'s `getMonitorsWin32` uses.
//!
//! One entry per display path that has a monitor device path and a source
//! mode, from `QueryDisplayConfig(QDC_ALL_PATHS)` and each target's
//! `DISPLAYCONFIG_TARGET_DEVICE_NAME`. Field names serialize as the Node
//! module's, so the worker reads them unchanged.
//!
//! Port: the Node module also returned the raw path and mode structs (as
//! `Buffer` JSON), the target's mode and signal timing, the rotation and the
//! target id, and had `queryDisplayConfig`, a change listener and a
//! refresh-rate lookup. Nothing in the app read them. The change listener
//! is the shell's helper window (`UxdDisplayChangeMessage` in tt-shell).

use serde::{Serialize, Serializer};

/// A Win32 error code, as the module's `Win32Error` carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Win32Error {
    pub code: u32,
}

impl std::fmt::Display for Win32Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Win32 error code {}", self.code)
    }
}

impl std::error::Error for Win32Error {}

/// A graphics adapter's LUID. Not stable across reboots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct AdapterId {
    #[serde(rename = "LowPart")]
    pub low_part: u32,
    #[serde(rename = "HighPart")]
    pub high_part: i32,
}

/// A path end: its adapter and its id on that adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigId {
    pub adapter_id: AdapterId,
    pub id: u32,
}

/// Bits per pixel, or "nongdi".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bits(u32),
    NonGdi,
}

impl Serialize for PixelFormat {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            PixelFormat::Bits(b) => s.serialize_u32(*b),
            PixelFormat::NonGdi => s.serialize_str("nongdi"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// The desktop area a display shows: the worker keeps it as the display's
/// `bounds`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceMode {
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,
    pub position: Point,
}

/// One display path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayConfig {
    /// The monitor's friendly name, e.g. "DELL U2415".
    pub display_name: String,
    /// The NT device path, e.g. `\\?\DISPLAY#GSM7707#5&7a9822e&1&UID4355#{…}`.
    /// Monitor identifiers in settings are taken from it.
    pub device_path: String,
    pub source_config_id: ConfigId,
    /// The path is active and has a target mode (a display that is off has
    /// none).
    pub in_use: bool,
    /// The connector, as the C++ module named it (see
    /// [`output_technology_name`]).
    pub output_technology: &'static str,
    pub scaling: &'static str,
    pub source_mode: SourceMode,
}

/// Names as the C++ module spells them, including its typos ("ldvs" for
/// LVDS, "scaling" for centred scaling): `Monitors.js` matches on them.
pub fn output_technology_name(value: i32) -> &'static str {
    match value {
        0 => "hd15",
        1 => "svideo",
        2 => "composite",
        3 => "component",
        4 => "dvi",
        5 => "hdmi",
        6 => "ldvs",
        8 => "d_jpn",
        9 => "sdi",
        10 => "displayport_external",
        11 => "displayport_embedded",
        12 => "udi_external",
        13 => "udi_embedded",
        14 => "sdtvdongle",
        15 => "miracast",
        16 => "indirect_wired",
        17 => "indirect_virtual",
        // DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL is 0x80000000
        i32::MIN => "internal",
        _ => "other",
    }
}

pub fn scaling_name(value: i32) -> &'static str {
    match value {
        2 => "scaling",
        3 => "stretched",
        4 => "aspectratiocenteredmax",
        5 => "custom",
        128 => "preferred",
        _ => "identity",
    }
}

fn pixel_format(value: i32) -> PixelFormat {
    match value {
        1 => PixelFormat::Bits(8),
        2 => PixelFormat::Bits(16),
        3 => PixelFormat::Bits(24),
        4 => PixelFormat::Bits(32),
        _ => PixelFormat::NonGdi,
    }
}

/// What [`shape`] needs of one `DISPLAYCONFIG_PATH_INFO`.
#[derive(Debug, Clone, Copy)]
struct Path {
    active: bool,
    source: ConfigId,
    target: ConfigId,
    /// Indexes into the mode list; out of range when there is none.
    source_mode: usize,
    target_mode: usize,
    output_technology: i32,
    scaling: i32,
}

/// What [`shape`] needs of one `DISPLAYCONFIG_MODE_INFO`.
#[derive(Debug, Clone, Copy)]
enum Mode {
    Source(SourceMode),
    Target,
    Other,
}

/// A target's names: (friendly name, device path).
type Names = (String, String);

/// `extractDisplayConfig` (`index.js:242`): one entry per path whose target
/// has a device path and whose source mode is a source mode.
fn shape(
    paths: &[Path],
    modes: &[Mode],
    name: impl Fn(ConfigId) -> Option<Names>,
) -> Vec<DisplayConfig> {
    let mut out = Vec::new();
    for path in paths {
        let Some((display_name, device_path)) = name(path.target).filter(|(_, p)| !p.is_empty())
        else {
            continue;
        };
        let Some(Mode::Source(source_mode)) = modes.get(path.source_mode) else {
            continue;
        };
        // The source mode without a target mode means the monitor is off
        let has_target_mode = modes.get(path.target_mode).is_some();
        out.push(DisplayConfig {
            display_name,
            device_path,
            source_config_id: path.source,
            in_use: path.active && has_target_mode,
            output_technology: output_technology_name(path.output_technology),
            scaling: scaling_name(path.scaling),
            source_mode: *source_mode,
        });
    }
    out
}

#[cfg(windows)]
pub use query::extract_display_config;

#[cfg(windows)]
mod query {
    use super::*;
    use std::collections::HashMap;
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE, DISPLAYCONFIG_MODE_INFO_TYPE_TARGET,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
        GetDisplayConfigBufferSizes, QDC_ALL_PATHS, QueryDisplayConfig,
    };
    use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID};

    /// DISPLAYCONFIG_PATH_ACTIVE
    const PATH_ACTIVE: u32 = 0x1;
    /// DISPLAYCONFIG_PATH_SUPPORT_VIRTUAL_MODE
    const PATH_SUPPORT_VIRTUAL_MODE: u32 = 0x8;

    fn adapter(luid: LUID) -> AdapterId {
        AdapterId {
            low_part: luid.LowPart,
            high_part: luid.HighPart,
        }
    }

    fn utf16_until_nul(units: &[u16]) -> String {
        let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..len])
    }

    /// `extractDisplayConfig()`: queries every path, sizing the buffers
    /// again if the configuration changed in between, then shapes them.
    pub fn extract_display_config() -> Result<Vec<DisplayConfig>, Win32Error> {
        let (paths, modes) = query()?;
        let paths: Vec<Path> = paths.iter().map(convert_path).collect();
        let modes: Vec<Mode> = modes.iter().map(convert_mode).collect();
        let names = device_names(&paths);
        Ok(shape(&paths, &modes, |target| {
            names.get(&(target.adapter_id, target.id)).cloned()
        }))
    }

    fn query() -> Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>), Win32Error> {
        let (mut path_max, mut mode_max) = (0u32, 0u32);
        loop {
            let (mut path_count, mut mode_count) = (0u32, 0u32);
            // SAFETY: both pointers are to live u32s.
            let error = unsafe {
                GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut path_count, &mut mode_count)
            };
            if error != ERROR_SUCCESS {
                return Err(Win32Error { code: error.0 });
            }
            path_max = path_max.max(path_count);
            mode_max = mode_max.max(mode_count);
            let (mut path_count, mut mode_count) = (path_max, mode_max);
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
            // SAFETY: the arrays hold `path_count` and `mode_count` elements.
            let error = unsafe {
                QueryDisplayConfig(
                    QDC_ALL_PATHS,
                    &mut path_count,
                    paths.as_mut_ptr(),
                    &mut mode_count,
                    modes.as_mut_ptr(),
                    None,
                )
            };
            if error == ERROR_SUCCESS {
                paths.truncate(path_count as usize);
                modes.truncate(mode_count as usize);
                return Ok((paths, modes));
            } else if error != ERROR_INSUFFICIENT_BUFFER {
                return Err(Win32Error { code: error.0 });
            }
        }
    }

    fn convert_path(path: &DISPLAYCONFIG_PATH_INFO) -> Path {
        let virtual_mode = path.flags & PATH_SUPPORT_VIRTUAL_MODE == PATH_SUPPORT_VIRTUAL_MODE;
        let (s, t) = (&path.sourceInfo, &path.targetInfo);
        // SAFETY: both union members are a u32. With virtual modes the high
        // 16 bits are the mode index.
        let (source_raw, target_raw) =
            unsafe { (s.Anonymous.modeInfoIdx, t.Anonymous.modeInfoIdx) };
        let index = |raw: u32| (if virtual_mode { raw >> 16 } else { raw }) as usize;
        Path {
            active: path.flags & PATH_ACTIVE != 0,
            source: ConfigId {
                adapter_id: adapter(s.adapterId),
                id: s.id,
            },
            target: ConfigId {
                adapter_id: adapter(t.adapterId),
                id: t.id,
            },
            source_mode: index(source_raw),
            target_mode: index(target_raw),
            output_technology: t.outputTechnology.0,
            scaling: t.scaling.0,
        }
    }

    fn convert_mode(mode: &DISPLAYCONFIG_MODE_INFO) -> Mode {
        match mode.infoType {
            DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE => {
                // SAFETY: infoType says the union holds a source mode.
                let source = unsafe { mode.Anonymous.sourceMode };
                Mode::Source(SourceMode {
                    width: source.width,
                    height: source.height,
                    pixel_format: pixel_format(source.pixelFormat.0),
                    position: Point {
                        x: source.position.x,
                        y: source.position.y,
                    },
                })
            }
            DISPLAYCONFIG_MODE_INFO_TYPE_TARGET => Mode::Target,
            _ => Mode::Other,
        }
    }

    /// Each target's names, looked up once per target. A target whose
    /// lookup fails has none, as in the C++.
    fn device_names(paths: &[Path]) -> HashMap<(AdapterId, u32), Names> {
        let mut names = HashMap::new();
        for path in paths {
            let key = (path.target.adapter_id, path.target.id);
            if names.contains_key(&key) {
                continue;
            }
            let mut request = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            request.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            request.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            request.header.adapterId = LUID {
                LowPart: key.0.low_part,
                HighPart: key.0.high_part,
            };
            request.header.id = key.1;
            // SAFETY: the header starts a correctly sized
            // DISPLAYCONFIG_TARGET_DEVICE_NAME.
            if unsafe { DisplayConfigGetDeviceInfo(&mut request.header) } != ERROR_SUCCESS.0 as i32
            {
                continue;
            }
            names.insert(
                key,
                (
                    utf16_until_nul(&request.monitorFriendlyDeviceName),
                    utf16_until_nul(&request.monitorDevicePath),
                ),
            );
        }
        names
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::Devices::Display as D;

        #[test]
        fn names_follow_the_windows_constants() {
            let tech = |t: D::DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY| output_technology_name(t.0);
            assert_eq!(tech(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS), "ldvs");
            assert_eq!(
                tech(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL),
                "internal"
            );
            assert_eq!(
                tech(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED),
                "displayport_embedded"
            );
            assert_eq!(
                tech(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL),
                "indirect_virtual"
            );
            assert_eq!(tech(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_OTHER), "other");
            assert_eq!(scaling_name(D::DISPLAYCONFIG_SCALING_CENTERED.0), "scaling");
            assert_eq!(
                scaling_name(D::DISPLAYCONFIG_SCALING_PREFERRED.0),
                "preferred"
            );
            assert_eq!(
                pixel_format(D::DISPLAYCONFIG_PIXELFORMAT_NONGDI.0),
                PixelFormat::NonGdi
            );
            assert_eq!(
                pixel_format(D::DISPLAYCONFIG_PIXELFORMAT_32BPP.0),
                PixelFormat::Bits(32)
            );
        }

        #[test]
        fn reads_this_machine() {
            let displays = extract_display_config().expect("QueryDisplayConfig");
            assert!(displays.iter().all(|d| !d.device_path.is_empty()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(id: u32) -> ConfigId {
        ConfigId {
            adapter_id: AdapterId {
                low_part: 7,
                high_part: 0,
            },
            id,
        }
    }

    fn path(active: bool, target: u32, source_mode: usize, target_mode: usize) -> Path {
        Path {
            active,
            source: id(0),
            target: id(target),
            source_mode,
            target_mode,
            output_technology: 10,
            scaling: 1,
        }
    }

    #[test]
    fn shape_follows_index_js() {
        let source = Mode::Source(SourceMode {
            width: 1920,
            height: 1080,
            pixel_format: PixelFormat::Bits(32),
            position: Point { x: 0, y: 0 },
        });
        let paths = [
            path(true, 1, 0, 1),           // active with both modes
            path(true, 2, 0, usize::MAX),  // active, no target mode: off
            path(false, 3, usize::MAX, 1), // no source mode: skipped
            path(true, 4, 0, 1),           // name without a device path: skipped
            path(true, 9, 0, 1),           // no name: skipped
            path(false, 1, 1, 1),          // source index points at a target mode: skipped
        ];
        let names = |target: ConfigId| match target.id {
            1 => Some(("One".to_owned(), "A".to_owned())),
            2 => Some(("Two".to_owned(), "B".to_owned())),
            3 => Some(("Three".to_owned(), "C".to_owned())),
            4 => Some(("Four".to_owned(), String::new())),
            _ => None,
        };
        let out = shape(&paths, &[source, Mode::Target], names);
        assert_eq!(out.len(), 2);
        assert!(out[0].in_use);
        assert_eq!(out[0].device_path, "A");
        assert!(!out[1].in_use);
        let json = serde_json::to_value(&out[0]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "displayName": "One",
                "devicePath": "A",
                "sourceConfigId": { "adapterId": { "LowPart": 7, "HighPart": 0 }, "id": 0 },
                "inUse": true,
                "outputTechnology": "displayport_external",
                "scaling": "identity",
                "sourceMode": {
                    "width": 1920, "height": 1080, "pixelFormat": 32,
                    "position": { "x": 0, "y": 0 }
                }
            })
        );
    }
}
