//! The taskbar's saved position, from the `Settings` value under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3`
//! (`getThemeRegistry`, `src/electron.js:2467`). Used only when the taskbar
//! auto-hides, because its window then can't be measured.

/// A screen edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

impl Edge {
    /// The name the old app used: "LEFT", "TOP", "RIGHT", "BOTTOM".
    pub fn name(self) -> &'static str {
        match self {
            Edge::Left => "LEFT",
            Edge::Top => "TOP",
            Edge::Right => "RIGHT",
            Edge::Bottom => "BOTTOM",
        }
    }
}

/// What the registry value says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StuckRects {
    /// Byte 12. `None` for a value outside 0-3, which left the old app's
    /// last known edge unchanged.
    pub edge: Option<Edge>,
    /// Byte 20, in pixels (only the low byte, as the old app read it).
    /// NaN when the value is too short.
    pub height: f64,
    /// Bit 0 of byte 8.
    pub auto_hide: bool,
}

/// Reads the `Settings` bytes.
pub fn parse_stuck_rects(bytes: &[u8]) -> StuckRects {
    let edge = match bytes.get(12) {
        Some(0) => Some(Edge::Left),
        Some(1) => Some(Edge::Top),
        Some(2) => Some(Edge::Right),
        Some(3) => Some(Edge::Bottom),
        _ => None,
    };
    StuckRects {
        edge,
        height: bytes.get(20).map_or(f64::NAN, |b| f64::from(*b)),
        auto_hide: bytes.get(8).is_some_and(|b| b & 1 == 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_real_value() {
        // Windows 11, bottom taskbar, auto-hide on, 48 px
        let mut bytes = [0u8; 48];
        bytes[8] = 3;
        bytes[12] = 3;
        bytes[20] = 48;
        let r = parse_stuck_rects(&bytes);
        assert_eq!(r.edge, Some(Edge::Bottom));
        assert_eq!(r.height, 48.0);
        assert!(r.auto_hide);
        let short = parse_stuck_rects(&[0; 4]);
        assert_eq!(short.edge, None);
        assert!(short.height.is_nan() && !short.auto_hide);
    }
}
