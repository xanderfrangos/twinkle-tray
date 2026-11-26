//! `QueryDisplayConfig` and the target names, from `win32-displayconfig.cc`.

use crate::types::*;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ALL_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID};

/// DISPLAYCONFIG_PATH_SUPPORT_VIRTUAL_MODE
const PATH_SUPPORT_VIRTUAL_MODE: u32 = 0x8;

/// A zero-filled array of a plain-data Win32 struct.
fn zeroed_vec<T: Copy>(len: usize) -> Vec<T> {
    let mut v = Vec::<T>::with_capacity(len);
    // SAFETY: the DISPLAYCONFIG structs are plain data for which all-zero
    // bytes are valid; the capacity covers `len` elements.
    unsafe {
        std::ptr::write_bytes(v.as_mut_ptr(), 0, len);
        v.set_len(len);
    }
    v
}

/// The bytes of a plain-data struct, as the Node module copies into a Buffer.
fn bytes_of<T: Copy>(value: &T) -> Buffer {
    // SAFETY: `value` points at `size_of::<T>()` initialized bytes: the
    // arrays are zero-filled before Windows writes them and these structs have
    // no padding.
    let slice =
        unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) };
    Buffer(slice.to_vec())
}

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

/// `DoQueryDisplayConfig`: sizes the buffers, queries every path, and grows
/// the buffers if the configuration changed in between.
pub fn query_display_config() -> Result<QueryResults, Win32Error> {
    let (mut path_max, mut mode_max) = (0u32, 0u32);
    loop {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        // SAFETY: both pointers are to live u32s.
        let error =
            unsafe { GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut path_count, &mut mode_count) };
        if error != ERROR_SUCCESS {
            return Err(Win32Error { code: error.0 });
        }
        path_max = path_max.max(path_count);
        mode_max = mode_max.max(mode_count);
        let (mut path_count, mut mode_count) = (path_max, mode_max);

        let mut paths = zeroed_vec::<DISPLAYCONFIG_PATH_INFO>(path_count as usize);
        let mut modes = zeroed_vec::<DISPLAYCONFIG_MODE_INFO>(mode_count as usize);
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
            let names = device_names(&paths);
            return Ok(QueryResults {
                path_array: paths
                    .iter()
                    .map(|p| PathEntry {
                        value: convert_path(p),
                        buffer: bytes_of(p),
                    })
                    .collect(),
                mode_array: modes
                    .iter()
                    .map(|m| ModeEntry {
                        value: convert_mode(m),
                        buffer: bytes_of(m),
                    })
                    .collect(),
                name_array: names,
            });
        } else if error != ERROR_INSUFFICIENT_BUFFER {
            return Err(Win32Error { code: error.0 });
        }
    }
}

/// `AcquireDeviceNames`: one name per target, skipping targets already named.
/// A target whose lookup fails is tried again at its next path, as in the C++.
fn device_names(paths: &[DISPLAYCONFIG_PATH_INFO]) -> Vec<NameInfo> {
    let mut names: Vec<NameInfo> = Vec::new();
    for path in paths {
        let target = &path.targetInfo;
        let adapter_id = adapter(target.adapterId);
        if names
            .iter()
            .any(|n| n.adapter_id == adapter_id && n.id == target.id)
        {
            continue;
        }
        let mut request = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        request.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
        request.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
        request.header.adapterId = target.adapterId;
        request.header.id = target.id;
        // SAFETY: the header starts a correctly sized DISPLAYCONFIG_TARGET_DEVICE_NAME.
        if unsafe { DisplayConfigGetDeviceInfo(&mut request.header) } != ERROR_SUCCESS.0 as i32 {
            continue;
        }
        names.push(NameInfo {
            adapter_id,
            id: target.id,
            // SAFETY: both union members are a u32.
            device_flags: unsafe { request.flags.Anonymous.value },
            output_technology: output_technology_name(request.outputTechnology.0),
            edid_manufacture_id: request.edidManufactureId,
            edid_product_code_id: request.edidProductCodeId,
            connector_instance: request.connectorInstance,
            monitor_friendly_device_name: utf16_until_nul(&request.monitorFriendlyDeviceName),
            monitor_device_path: utf16_until_nul(&request.monitorDevicePath),
        });
    }
    names
}

fn rational(r: windows::Win32::Devices::Display::DISPLAYCONFIG_RATIONAL) -> Rational {
    Rational {
        numerator: r.Numerator,
        denominator: r.Denominator,
    }
}

fn convert_path(path: &DISPLAYCONFIG_PATH_INFO) -> PathInfo {
    let virtual_mode = path.flags & PATH_SUPPORT_VIRTUAL_MODE == PATH_SUPPORT_VIRTUAL_MODE;
    let s = &path.sourceInfo;
    let t = &path.targetInfo;
    // SAFETY: both union members are a u32. With virtual modes the low 16
    // bits are the clone group (source) or desktop mode index (target) and
    // the high 16 bits the mode index.
    let (source_raw, target_raw) = unsafe { (s.Anonymous.modeInfoIdx, t.Anonymous.modeInfoIdx) };
    PathInfo {
        flags: path.flags,
        source_info: SourcePathInfo {
            adapter_id: adapter(s.adapterId),
            id: s.id,
            status_flags: s.statusFlags,
            clone_group_id: virtual_mode.then_some(source_raw & 0xffff),
            mode_info_idx: if virtual_mode {
                source_raw >> 16
            } else {
                source_raw
            },
        },
        target_info: TargetPathInfo {
            adapter_id: adapter(t.adapterId),
            id: t.id,
            status_flags: t.statusFlags,
            output_technology: output_technology_name(t.outputTechnology.0),
            rotation: rotation_degrees(t.rotation.0),
            scaling: scaling_name(t.scaling.0),
            refresh_rate: rational(t.refreshRate),
            scan_line_ordering: scanline_ordering_name(t.scanLineOrdering.0),
            target_available: t.targetAvailable.0,
            desktop_mode_info_idx: virtual_mode.then_some(target_raw & 0xffff),
            mode_info_idx: if virtual_mode {
                target_raw >> 16
            } else {
                target_raw
            },
        },
    }
}

fn convert_mode(mode: &DISPLAYCONFIG_MODE_INFO) -> ModeInfo {
    let info_type = mode_info_type_name(mode.infoType.0);
    let mut out = ModeInfo {
        info_type,
        id: mode.id,
        adapter_id: adapter(mode.adapterId),
        target_mode: None,
        source_mode: None,
        desktop_image_info: None,
    };
    match info_type {
        Some("target") => {
            // SAFETY: infoType says the union holds a target mode.
            let signal = unsafe { mode.Anonymous.targetMode.targetVideoSignalInfo };
            out.target_mode = Some(TargetMode {
                target_video_signal_info: VideoSignalInfo {
                    pixel_rate: PixelRate {
                        low_part: (signal.pixelRate & 0xffff_ffff) as u32,
                        high_part: (signal.pixelRate >> 32) as u32,
                    },
                    h_sync_freq: rational(signal.hSyncFreq),
                    v_sync_freq: rational(signal.vSyncFreq),
                    active_size: Region {
                        cx: signal.activeSize.cx,
                        cy: signal.activeSize.cy,
                    },
                    total_size: Region {
                        cx: signal.totalSize.cx,
                        cy: signal.totalSize.cy,
                    },
                    // SAFETY: both union members are a u32.
                    video_standard: unsafe { signal.Anonymous.videoStandard },
                    scanline_ordering: scanline_ordering_name(signal.scanLineOrdering.0),
                },
            });
        }
        Some("source") => {
            // SAFETY: infoType says the union holds a source mode.
            let source = unsafe { mode.Anonymous.sourceMode };
            out.source_mode = Some(SourceMode {
                width: source.width,
                height: source.height,
                pixel_format: pixel_format(source.pixelFormat.0),
                position: Point {
                    x: source.position.x,
                    y: source.position.y,
                },
            });
        }
        Some("desktopImage") => {
            // SAFETY: infoType says the union holds desktop image info.
            let image = unsafe { mode.Anonymous.desktopImageInfo };
            let rect = |r: windows::Win32::Foundation::RECTL| Rect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            };
            out.desktop_image_info = Some(DesktopImageInfo {
                PathSourceSize: Point {
                    x: image.PathSourceSize.x,
                    y: image.PathSourceSize.y,
                },
                DesktopImageRegion: rect(image.DesktopImageRegion),
                DesktopImageClip: rect(image.DesktopImageClip),
            });
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Devices::Display as D;

    #[test]
    fn names_follow_the_windows_constants() {
        assert_eq!(
            output_technology_name(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS.0),
            "ldvs"
        );
        assert_eq!(
            output_technology_name(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL.0),
            "internal"
        );
        assert_eq!(
            output_technology_name(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED.0),
            "displayport_embedded"
        );
        assert_eq!(
            output_technology_name(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL.0),
            "indirect_virtual"
        );
        assert_eq!(
            output_technology_name(D::DISPLAYCONFIG_OUTPUT_TECHNOLOGY_OTHER.0),
            "other"
        );
        assert_eq!(rotation_degrees(D::DISPLAYCONFIG_ROTATION_ROTATE270.0), 270);
        assert_eq!(scaling_name(D::DISPLAYCONFIG_SCALING_CENTERED.0), "scaling");
        assert_eq!(
            scaling_name(D::DISPLAYCONFIG_SCALING_PREFERRED.0),
            "preferred"
        );
        assert_eq!(
            scanline_ordering_name(D::DISPLAYCONFIG_SCANLINE_ORDERING_INTERLACED_LOWERFIELDFIRST.0),
            "interlaced_lowerfieldfirst"
        );
        assert_eq!(
            pixel_format(D::DISPLAYCONFIG_PIXELFORMAT_NONGDI.0),
            PixelFormat::NonGdi
        );
        assert_eq!(
            mode_info_type_name(D::DISPLAYCONFIG_MODE_INFO_TYPE_DESKTOP_IMAGE.0),
            Some("desktopImage")
        );
        assert_eq!(size_of::<DISPLAYCONFIG_PATH_INFO>(), 72);
        assert_eq!(size_of::<DISPLAYCONFIG_MODE_INFO>(), 64);
    }

    #[test]
    fn queries_this_machine() {
        let config = query_display_config().expect("QueryDisplayConfig");
        assert!(config.path_array.iter().all(|p| p.buffer.0.len() == 72));
        assert!(config.mode_array.iter().all(|m| m.buffer.0.len() == 64));
    }
}
