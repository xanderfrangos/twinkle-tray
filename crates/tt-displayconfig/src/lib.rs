//! Port of `src/modules/win32-displayconfig` (plan section 5.2).
//!
//! - [`query_display_config`]: `QueryDisplayConfig` over every path, with the
//!   target names, shaped as the Node module's `queryDisplayConfig()`.
//! - [`extract_display_config`]: the Node module's `extractDisplayConfig()`,
//!   one entry per path with its name and modes. `Monitors.js` builds monitor
//!   identifiers from its `devicePath`.
//! - [`DisplayChangeListener`]: calls back with a fresh extract whenever
//!   Windows broadcasts a display change.
//! - [`VerticalRefreshRateContext`]: the refresh rate at a screen point.
//!
//! `toggleEnabledDisplays`, `displayConfigForRestoration` and
//! `restoreDisplayConfig` are not ported: the app does not call them.

mod types;
pub use types::*;

#[cfg(windows)]
mod listener;
#[cfg(windows)]
mod query;
#[cfg(windows)]
pub use listener::{DisplayChangeListener, VerticalRefreshRateContext};
#[cfg(windows)]
pub use query::query_display_config;

/// `extractDisplayConfig()`: queries and shapes in one call.
#[cfg(windows)]
pub fn extract_display_config() -> Result<Vec<ExtractedDisplayConfig>, Win32Error> {
    Ok(extract(&query_display_config()?))
}

/// The shaping `extractDisplayConfig` does in `index.js:242`: one entry per
/// path that has a target name with a device path and a source mode.
pub fn extract(config: &QueryResults) -> Vec<ExtractedDisplayConfig> {
    let mut out = Vec::new();
    for PathEntry {
        value,
        buffer: path_buffer,
    } in &config.path_array
    {
        // `value.flags & (1 === 1)` in the JS: DISPLAYCONFIG_PATH_ACTIVE
        let mut in_use = value.flags & 1 != 0;
        let source = &value.source_info;
        let target = &value.target_info;

        let Some(name) = config.name_array.iter().find(|n| {
            n.adapter_id == target.adapter_id
                && n.id == target.id
                && !n.monitor_device_path.is_empty()
        }) else {
            continue;
        };

        let source_mode = config.mode_array.get(source.mode_info_idx as usize);
        let target_mode = config.mode_array.get(target.mode_info_idx as usize);
        let Some(source_mode) = source_mode else {
            continue;
        };
        if target_mode.is_none() {
            // The source mode without a target mode means the monitor is off
            in_use = false;
        }
        if source_mode.value.info_type != Some("source") {
            continue;
        }
        let Some(source_mode_value) = source_mode.value.source_mode.clone() else {
            continue;
        };

        let mut entry = ExtractedDisplayConfig {
            display_name: name.monitor_friendly_device_name.clone(),
            device_path: name.monitor_device_path.clone(),
            source_config_id: ConfigId {
                adapter_id: source.adapter_id,
                id: source.id,
            },
            target_config_id: ConfigId {
                adapter_id: target.adapter_id,
                id: target.id,
            },
            in_use,
            output_technology: target.output_technology,
            rotation: target.rotation,
            scaling: target.scaling,
            source_mode: source_mode_value,
            path_buffer: path_buffer.clone(),
            source_mode_buffer: source_mode.buffer.clone(),
            target_video_signal_info: None,
            target_mode_buffer: None,
        };
        if let Some(target_mode) = target_mode
            && target_mode.value.info_type == Some("target")
            && let Some(mode) = &target_mode.value.target_mode
        {
            entry.target_video_signal_info = Some(mode.target_video_signal_info.clone());
            entry.target_mode_buffer = Some(target_mode.buffer.clone());
        }
        out.push(entry);
    }
    out
}

/// One in-use display's desktop rectangle and refresh rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayGeometry {
    pub top: i64,
    pub bottom: i64,
    pub left: i64,
    pub right: i64,
    pub v_refresh_rate: f64,
}

/// The geometry `VerticalRefreshRateContext` keeps (`index.js:676`). In the
/// JS an in-use entry without target signal info throws, which empties the
/// whole list; that is kept.
pub fn refresh_rate_geometry(config: &[ExtractedDisplayConfig]) -> Vec<DisplayGeometry> {
    let mut geometry = Vec::new();
    for entry in config.iter().filter(|e| e.in_use) {
        let Some(signal) = &entry.target_video_signal_info else {
            return Vec::new();
        };
        let v = signal.v_sync_freq;
        // 30 Hz for outputs that report no rate
        let v_refresh_rate = if v.numerator == 0 || v.denominator == 0 {
            30.0
        } else {
            f64::from(v.numerator) / f64::from(v.denominator)
        };
        let (x, y) = (
            i64::from(entry.source_mode.position.x),
            i64::from(entry.source_mode.position.y),
        );
        geometry.push(DisplayGeometry {
            top: y,
            bottom: y + i64::from(entry.source_mode.height),
            left: x,
            right: x + i64::from(entry.source_mode.width),
            v_refresh_rate,
        });
    }
    geometry
}

/// `findVerticalRefreshRateForDisplayPoint`: the lowest refresh rate of the
/// displays covering the point, or `None` outside every display.
pub fn refresh_rate_at(geometry: &[DisplayGeometry], x: f64, y: f64) -> Option<f64> {
    geometry
        .iter()
        .filter(|g| {
            g.left as f64 <= x && x < g.right as f64 && g.top as f64 <= y && y < g.bottom as f64
        })
        .map(|g| g.v_refresh_rate)
        .reduce(f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter() -> AdapterId {
        AdapterId {
            low_part: 7,
            high_part: 0,
        }
    }

    fn path(flags: u32, target_id: u32, source_idx: u32, target_idx: u32) -> PathEntry {
        PathEntry {
            value: PathInfo {
                flags,
                source_info: SourcePathInfo {
                    adapter_id: adapter(),
                    id: 0,
                    status_flags: 1,
                    clone_group_id: None,
                    mode_info_idx: source_idx,
                },
                target_info: TargetPathInfo {
                    adapter_id: adapter(),
                    id: target_id,
                    status_flags: 1,
                    output_technology: "hdmi",
                    rotation: 0,
                    scaling: "identity",
                    refresh_rate: Rational {
                        numerator: 60,
                        denominator: 1,
                    },
                    scan_line_ordering: "progressive",
                    target_available: 1,
                    desktop_mode_info_idx: None,
                    mode_info_idx: target_idx,
                },
            },
            buffer: Buffer(vec![1]),
        }
    }

    fn name(id: u32, device_path: &str) -> NameInfo {
        NameInfo {
            adapter_id: adapter(),
            id,
            device_flags: 0,
            output_technology: "hdmi",
            edid_manufacture_id: 0,
            edid_product_code_id: 0,
            connector_instance: 0,
            monitor_friendly_device_name: format!("Monitor {id}"),
            monitor_device_path: device_path.into(),
        }
    }

    fn source_mode(x: i32) -> ModeEntry {
        ModeEntry {
            value: ModeInfo {
                info_type: Some("source"),
                id: 0,
                adapter_id: adapter(),
                target_mode: None,
                source_mode: Some(SourceMode {
                    width: 100,
                    height: 50,
                    pixel_format: PixelFormat::Bits(32),
                    position: Point { x, y: 0 },
                }),
                desktop_image_info: None,
            },
            buffer: Buffer(vec![2]),
        }
    }

    fn target_mode(numerator: u32) -> ModeEntry {
        let region = Region { cx: 100, cy: 50 };
        let rate = Rational {
            numerator,
            denominator: 1,
        };
        ModeEntry {
            value: ModeInfo {
                info_type: Some("target"),
                id: 1,
                adapter_id: adapter(),
                target_mode: Some(TargetMode {
                    target_video_signal_info: VideoSignalInfo {
                        pixel_rate: PixelRate {
                            low_part: 0,
                            high_part: 0,
                        },
                        h_sync_freq: rate,
                        v_sync_freq: rate,
                        active_size: region,
                        total_size: region,
                        video_standard: 255,
                        scanline_ordering: "progressive",
                    },
                }),
                source_mode: None,
                desktop_image_info: None,
            },
            buffer: Buffer(vec![3]),
        }
    }

    #[test]
    fn extract_follows_index_js() {
        let config = QueryResults {
            path_array: vec![
                path(1, 1, 0, 1),        // active with both modes
                path(1, 2, 0, u32::MAX), // active, no target mode: off
                path(0, 3, u32::MAX, 1), // no source mode: skipped
                path(1, 4, 0, 1),        // name without a device path: skipped
                path(1, 9, 0, 1),        // no name: skipped
                path(0, 1, 1, 1),        // source index points at a target mode: skipped
            ],
            mode_array: vec![source_mode(0), target_mode(60)],
            name_array: vec![name(1, "A"), name(2, "B"), name(3, "C"), name(4, "")],
        };
        let out = extract(&config);
        assert_eq!(out.len(), 2);
        assert!(out[0].in_use && out[0].target_mode_buffer.is_some());
        assert_eq!(out[0].device_path, "A");
        assert!(!out[1].in_use && out[1].target_video_signal_info.is_none());
        let json = serde_json::to_value(&out[1]).unwrap();
        assert!(json.get("targetModeBuffer").is_none());
        assert_eq!(
            json["pathBuffer"],
            serde_json::json!({ "type": "Buffer", "data": [1] })
        );
    }

    #[test]
    fn refresh_rate_takes_the_lowest_overlap() {
        let mut a = extract(&QueryResults {
            path_array: vec![path(1, 1, 0, 1)],
            mode_array: vec![source_mode(0), target_mode(144)],
            name_array: vec![name(1, "A")],
        });
        let b = extract(&QueryResults {
            path_array: vec![path(1, 1, 0, 1)],
            mode_array: vec![source_mode(50), target_mode(0)],
            name_array: vec![name(1, "B")],
        });
        a.extend(b);
        let geometry = refresh_rate_geometry(&a);
        assert_eq!(refresh_rate_at(&geometry, 10.0, 10.0), Some(144.0));
        assert_eq!(refresh_rate_at(&geometry, 60.0, 10.0), Some(30.0));
        assert_eq!(refresh_rate_at(&geometry, 200.0, 10.0), None);
    }
}
