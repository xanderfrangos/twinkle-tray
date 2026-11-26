//! The Win32 side of `windows-hdr.cc`.

use crate::{HdrDisplay, clamp_sdr_nits, js_to_int32, trim_device_path};
use std::collections::BTreeMap;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};

/// The undocumented `DISPLAYCONFIG_DEVICE_INFO_SET_SDR_WHITE_LEVEL`.
const SET_SDR_WHITE_LEVEL: DISPLAYCONFIG_DEVICE_INFO_TYPE =
    DISPLAYCONFIG_DEVICE_INFO_TYPE(0xFFFF_FFEE_u32 as i32);
/// `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2` (Windows 11 24H2+).
const GET_ADVANCED_COLOR_INFO_2: DISPLAYCONFIG_DEVICE_INFO_TYPE =
    DISPLAYCONFIG_DEVICE_INFO_TYPE(15);
/// `DISPLAYCONFIG_ADVANCED_COLOR_MODE_HDR`
const ADVANCED_COLOR_MODE_HDR: i32 = 2;

/// The undocumented set request, defined by hand as in the C++.
#[repr(C)]
pub(crate) struct SetSdrWhiteLevel {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    sdr_white_level: u32,
    final_value: u8,
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`, defined here because the
/// `windows` crate doesn't have it. The bit field holds, from bit 0:
/// advancedColorSupported, advancedColorActive, reserved,
/// advancedColorLimitedByPolicy, highDynamicRangeSupported,
/// highDynamicRangeUserEnabled, wideColorSupported, wideColorUserEnabled.
#[repr(C)]
pub(crate) struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: i32,
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`. Bit 0 is advancedColorSupported,
/// bit 1 advancedColorEnabled.
#[repr(C)]
pub(crate) struct AdvancedColorInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
}

fn header<T>(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    path: &DISPLAYCONFIG_PATH_INFO,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size_of::<T>() as u32,
        adapterId: path.targetInfo.adapterId,
        id: path.targetInfo.id,
    }
}

/// `DisplayConfigGetDeviceInfo` on a request that starts with its header.
fn get_info<T>(request: &mut T) -> i32 {
    // SAFETY: every request type here is #[repr(C)] and starts with the
    // header, whose `size` field says how large the whole request is.
    unsafe { DisplayConfigGetDeviceInfo((request as *mut T).cast()) }
}

/// `pathSetSdrWhite`
fn path_set_sdr_white(path: &DISPLAYCONFIG_PATH_INFO, nits: i32) -> i32 {
    let request = SetSdrWhiteLevel {
        header: header::<SetSdrWhiteLevel>(SET_SDR_WHITE_LEVEL, path),
        sdr_white_level: (nits.wrapping_mul(1000) / 80) as u32,
        final_value: 1,
    };
    // SAFETY: the request is #[repr(C)], starts with its header, and is the
    // size its header says.
    unsafe { DisplayConfigSetDeviceInfo(&request.header) }
}

/// `setSDRBrightness(target, nits, silent)`: clamps and sets the level.
fn set_level(path: &DISPLAYCONFIG_PATH_INFO, nits: i32) -> bool {
    path_set_sdr_white(path, clamp_sdr_nits(nits)) == ERROR_SUCCESS.0 as i32
}

fn utf16_until_nul(units: &[u16]) -> String {
    let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

/// Every active path, as the C++ queries them.
fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    loop {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        // SAFETY: both pointers are to live u32s.
        if unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        } != ERROR_SUCCESS
        {
            return Vec::new();
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        // SAFETY: the arrays hold the counts passed.
        let result = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if result == ERROR_SUCCESS {
            paths.truncate(path_count as usize);
            return paths;
        }
        if result != ERROR_INSUFFICIENT_BUFFER {
            return Vec::new();
        }
    }
}

/// One display and the path that reaches it.
struct Found {
    display: HdrDisplay,
    path: DISPLAYCONFIG_PATH_INFO,
}

/// The C++ `getDisplays()`: sorted by path, first path wins for a display
/// reached twice. Paths whose name, white level or colour info can't be read
/// are left out.
fn find_displays() -> BTreeMap<String, Found> {
    let mut displays = BTreeMap::new();
    for path in active_paths() {
        let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: header::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(
                DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                &path,
            ),
            ..Default::default()
        };
        if get_info(&mut name) != 0 {
            continue;
        }
        let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(
                DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                &path,
            ),
            SDRWhiteLevel: 0,
        };
        if get_info(&mut white) != 0 {
            continue;
        }
        let nits = (white.SDRWhiteLevel as i32).wrapping_mul(80) / 1000;
        let device_path = utf16_until_nul(&name.monitorDevicePath);
        let mut display = HdrDisplay {
            name: utf16_until_nul(&name.monitorFriendlyDeviceName),
            path: trim_device_path(&device_path).to_owned(),
            nits,
            hdr_supported: false,
            hdr_enabled: false,
            hdr_active: false,
            bits: 0,
        };

        // Prefer the newer info, which reports the active colour mode
        let mut info2 = AdvancedColorInfo2 {
            header: header::<AdvancedColorInfo2>(GET_ADVANCED_COLOR_INFO_2, &path),
            value: 0,
            color_encoding: 0,
            bits_per_color_channel: 0,
            active_color_mode: 0,
        };
        if get_info(&mut info2) == 0 {
            display.hdr_supported = info2.value >> 4 & 1 == 1;
            display.hdr_enabled = info2.value >> 5 & 1 == 1;
            display.bits = info2.bits_per_color_channel as i32;
            display.hdr_active = info2.active_color_mode == ADVANCED_COLOR_MODE_HDR;
        } else {
            let mut info = AdvancedColorInfo {
                header: header::<AdvancedColorInfo>(
                    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                    &path,
                ),
                value: 0,
                color_encoding: 0,
                bits_per_color_channel: 0,
            };
            if get_info(&mut info) != 0 {
                continue;
            }
            display.hdr_supported = info.value & 1 == 1;
            display.hdr_enabled = info.value >> 1 & 1 == 1;
            display.bits = info.bits_per_color_channel as i32;
            // The older info doesn't say whether HDR is active, so the C++
            // probes by setting the current white level, which only works in
            // HDR. This writes to the display from a read.
            display.hdr_active = display.hdr_enabled && set_level(&path, nits);
        }
        displays
            .entry(display.path.clone())
            .or_insert(Found { display, path });
    }
    displays
}

/// `getDisplays()`: every active display's HDR state, sorted by path.
pub fn get_displays() -> Vec<HdrDisplay> {
    find_displays().into_values().map(|f| f.display).collect()
}

/// `setSDRBrightness(path, nits)`: sets the SDR white level of the display
/// with this `path` (as [`get_displays`] gives it). `nits` is converted as
/// the Node module did (truncated), then clamped to 80-480 and rounded up to
/// a multiple of 4. False when no display has the path or Windows refuses,
/// which it does when the display is not in HDR mode.
pub fn set_sdr_brightness(path: &str, nits: f64) -> bool {
    let nits = js_to_int32(nits);
    find_displays()
        .get(path)
        .is_some_and(|f| set_level(&f.path, nits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_defined_structs_have_the_c_sizes() {
        // Header 20 bytes, level 4, flag 1, padded to 4
        assert_eq!(size_of::<SetSdrWhiteLevel>(), 28);
        assert_eq!(size_of::<AdvancedColorInfo2>(), 36);
        assert_eq!(size_of::<AdvancedColorInfo>(), 32);
        assert_eq!(size_of::<DISPLAYCONFIG_DEVICE_INFO_HEADER>(), 20);
    }

    #[test]
    fn reads_this_machine() {
        for display in get_displays() {
            assert!(display.path.starts_with(r"\\?\"), "{display:?}");
            assert!(display.nits >= 80 || display.nits == 0, "{display:?}");
        }
    }

    #[test]
    fn unknown_path_is_refused() {
        assert!(!set_sdr_brightness("no such display", 80.0));
    }
}
