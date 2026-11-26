//! Port of `src/modules/windows-hdr` (plan section 5.4): each active display's
//! HDR state and SDR white level, and setting that level.
//!
//! `Monitors.js:1208` turns each entry into the display's `hdr` state
//! ("active", "supported" or "unsupported") and its SDR slider level, and
//! keys it by the third part of `path`.

use serde::Serialize;

/// One active display, as the Node module's `getDisplays()` returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HdrDisplay {
    /// The monitor's friendly name.
    pub name: String,
    /// The device path up to "#{", e.g. `\\?\DISPLAY#GSM7707#5&7a9822e&1&UID4355`.
    pub path: String,
    /// The SDR white level in nits.
    pub nits: i32,
    /// HDR can be turned on (`highDynamicRangeSupported`; on Windows before
    /// 11 24H2, advanced colour is supported).
    pub hdr_supported: bool,
    /// HDR is switched on by the user (before 24H2: advanced colour is on,
    /// which also covers SDR with Auto Color Management).
    pub hdr_enabled: bool,
    /// The display is in HDR mode now.
    pub hdr_active: bool,
    /// Bits per colour channel.
    pub bits: i32,
}

/// The display path as the module keys it: the device path up to "#{".
pub fn trim_device_path(device_path: &str) -> &str {
    device_path
        .find("#{")
        .map_or(device_path, |i| &device_path[..i])
}

/// The level `setSDRBrightness` actually sets: 80 to 480 nits, rounded up to
/// a multiple of 4.
pub fn clamp_sdr_nits(nits: i32) -> i32 {
    let mut nits = nits.clamp(80, 480);
    if nits % 4 != 0 {
        nits += 4 - (nits % 4);
    }
    nits
}

/// JavaScript's ToInt32, which the Node module applied to the `nits`
/// argument: truncates, wraps modulo 2³², and turns NaN and infinities into 0.
pub fn js_to_int32(value: f64) -> i32 {
    if !value.is_finite() {
        return 0;
    }
    let wrapped = value.trunc().rem_euclid(4_294_967_296.0);
    #[allow(clippy::cast_possible_truncation)]
    let unsigned = wrapped as u32;
    unsigned as i32
}

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::{get_displays, set_sdr_brightness};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdr_levels_round_up_to_four() {
        assert_eq!(clamp_sdr_nits(0), 80);
        assert_eq!(clamp_sdr_nits(81), 84);
        assert_eq!(clamp_sdr_nits(84), 84);
        assert_eq!(clamp_sdr_nits(479), 480);
        assert_eq!(clamp_sdr_nits(1000), 480);
    }

    #[test]
    fn nits_convert_like_napi() {
        assert_eq!(js_to_int32(279.9), 279);
        assert_eq!(js_to_int32(-3.7), -3);
        assert_eq!(js_to_int32(f64::NAN), 0);
        assert_eq!(js_to_int32(4_294_967_376.0), 80);
    }

    #[test]
    fn paths_are_trimmed_at_the_interface_guid() {
        assert_eq!(
            trim_device_path(r"\\?\DISPLAY#A#B#{e6f07b5f}"),
            r"\\?\DISPLAY#A#B"
        );
        assert_eq!(trim_device_path("no guid"), "no guid");
    }

    #[test]
    fn serializes_like_the_node_module() {
        let d = HdrDisplay {
            name: "n".into(),
            path: "p".into(),
            nits: 80,
            hdr_supported: true,
            hdr_enabled: false,
            hdr_active: false,
            bits: 10,
        };
        assert_eq!(
            serde_json::to_string(&d).unwrap(),
            r#"{"name":"n","path":"p","nits":80,"hdrSupported":true,"hdrEnabled":false,"hdrActive":false,"bits":10}"#
        );
    }
}
