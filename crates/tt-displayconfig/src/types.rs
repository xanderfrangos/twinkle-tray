//! The shapes `win32-displayconfig` returns to JavaScript. Field names and
//! order serialize exactly as the Node module's objects, so `ttctl` output
//! can be compared with it directly.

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

/// Raw bytes of a Win32 struct. Serializes as Node's `Buffer.toJSON()` does.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Buffer(pub Vec<u8>);

impl Serialize for Buffer {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("Buffer", 2)?;
        st.serialize_field("type", "Buffer")?;
        st.serialize_field("data", &self.0)?;
        st.end()
    }
}

/// A graphics adapter's LUID. Not stable across reboots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct AdapterId {
    #[serde(rename = "LowPart")]
    pub low_part: u32,
    #[serde(rename = "HighPart")]
    pub high_part: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rational {
    #[serde(rename = "Numerator")]
    pub numerator: u32,
    #[serde(rename = "Denominator")]
    pub denominator: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcePathInfo {
    pub adapter_id: AdapterId,
    pub id: u32,
    pub status_flags: u32,
    /// Only for paths that support virtual modes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clone_group_id: Option<u32>,
    pub mode_info_idx: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetPathInfo {
    pub adapter_id: AdapterId,
    pub id: u32,
    pub status_flags: u32,
    pub output_technology: &'static str,
    pub rotation: u32,
    pub scaling: &'static str,
    pub refresh_rate: Rational,
    pub scan_line_ordering: &'static str,
    /// A Win32 `BOOL`, so 0 or 1 as in the Node module.
    pub target_available: i32,
    /// Only for paths that support virtual modes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop_mode_info_idx: Option<u32>,
    pub mode_info_idx: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathInfo {
    pub flags: u32,
    pub source_info: SourcePathInfo,
    pub target_info: TargetPathInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PathEntry {
    pub value: PathInfo,
    /// The exact `DISPLAYCONFIG_PATH_INFO`.
    pub buffer: Buffer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PixelRate {
    pub low_part: u32,
    pub high_part: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Region {
    pub cx: u32,
    pub cy: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoSignalInfo {
    pub pixel_rate: PixelRate,
    pub h_sync_freq: Rational,
    pub v_sync_freq: Rational,
    pub active_size: Region,
    pub total_size: Region,
    pub video_standard: u32,
    pub scanline_ordering: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetMode {
    pub target_video_signal_info: VideoSignalInfo,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceMode {
    pub width: u32,
    pub height: u32,
    pub pixel_format: PixelFormat,
    pub position: Point,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[allow(non_snake_case)]
pub struct DesktopImageInfo {
    pub PathSourceSize: Point,
    pub DesktopImageRegion: Rect,
    pub DesktopImageClip: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeInfo {
    /// "target", "source" or "desktopImage"; absent for anything else, as
    /// `undefined` in the Node module.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info_type: Option<&'static str>,
    pub id: u32,
    pub adapter_id: AdapterId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_mode: Option<TargetMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_mode: Option<SourceMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop_image_info: Option<DesktopImageInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModeEntry {
    pub value: ModeInfo,
    /// The exact `DISPLAYCONFIG_MODE_INFO`.
    pub buffer: Buffer,
}

/// `DISPLAYCONFIG_TARGET_DEVICE_NAME` for one target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NameInfo {
    pub adapter_id: AdapterId,
    pub id: u32,
    pub device_flags: u32,
    pub output_technology: &'static str,
    pub edid_manufacture_id: u16,
    pub edid_product_code_id: u16,
    pub connector_instance: u32,
    pub monitor_friendly_device_name: String,
    pub monitor_device_path: String,
}

/// `queryDisplayConfig()`: every path (`QDC_ALL_PATHS`), mode and target name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResults {
    pub path_array: Vec<PathEntry>,
    pub mode_array: Vec<ModeEntry>,
    pub name_array: Vec<NameInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigId {
    pub adapter_id: AdapterId,
    pub id: u32,
}

/// One entry of `extractDisplayConfig()`: a path with its names and modes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractedDisplayConfig {
    /// The monitor's friendly name, e.g. "DELL U2415".
    pub display_name: String,
    /// The NT device path, e.g. `\\?\DISPLAY#GSM7707#5&7a9822e&1&UID4355#{…}`.
    /// Monitor identifiers in settings are taken from it.
    pub device_path: String,
    pub source_config_id: ConfigId,
    pub target_config_id: ConfigId,
    /// The path is active and its target mode was found.
    pub in_use: bool,
    pub output_technology: &'static str,
    pub rotation: u32,
    pub scaling: &'static str,
    pub source_mode: SourceMode,
    pub path_buffer: Buffer,
    pub source_mode_buffer: Buffer,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_video_signal_info: Option<VideoSignalInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_mode_buffer: Option<Buffer>,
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

pub fn rotation_degrees(value: i32) -> u32 {
    match value {
        2 => 90,
        3 => 180,
        4 => 270,
        _ => 0,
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

pub fn scanline_ordering_name(value: i32) -> &'static str {
    match value {
        1 => "progressive",
        2 => "interlaced",
        3 => "interlaced_lowerfieldfirst",
        _ => "unspecified",
    }
}

pub fn pixel_format(value: i32) -> PixelFormat {
    match value {
        1 => PixelFormat::Bits(8),
        2 => PixelFormat::Bits(16),
        3 => PixelFormat::Bits(24),
        4 => PixelFormat::Bits(32),
        _ => PixelFormat::NonGdi,
    }
}

pub fn mode_info_type_name(value: i32) -> Option<&'static str> {
    match value {
        1 => Some("source"),
        2 => Some("target"),
        3 => Some("desktopImage"),
        _ => None,
    }
}
