//! CSS timing for the animations ported from the React windows: cubic
//! Bézier easing and transitions that start at a moment and run for a
//! duration. Views that use them redraw each frame while one runs
//! ([`gpui::Window::request_animation_frame`]).

use std::time::{Duration, Instant};

/// CSS `cubic-bezier(x1, y1, x2, y2)` at `t` (0 to 1): how far along the
/// change is when `t` of its time has passed.
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t == 0.0 || t == 1.0 {
        return t;
    }
    // Bézier with ends at 0 and 1: 3(1-s)²s·a + 3(1-s)s²·b + s³
    let curve = |a: f32, b: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let slope = |a: f32, b: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * a + 6.0 * r * s * (b - a) + 3.0 * s * s * (1.0 - b)
    };
    // Find the curve's s where x is t: Newton's method, then halving if it
    // strays
    let mut s = t;
    for _ in 0..8 {
        let error = curve(x1, x2, s) - t;
        if error.abs() < 1e-5 {
            return curve(y1, y2, s);
        }
        let d = slope(x1, x2, s);
        if d.abs() < 1e-6 {
            break;
        }
        s = (s - error / d).clamp(0.0, 1.0);
    }
    let (mut low, mut high) = (0.0f32, 1.0f32);
    s = t;
    for _ in 0..30 {
        let x = curve(x1, x2, s);
        if (x - t).abs() < 1e-5 {
            break;
        }
        if x < t {
            low = s;
        } else {
            high = s;
        }
        s = (low + high) / 2.0;
    }
    curve(y1, y2, s)
}

/// CSS `ease`, what a transition or animation uses when it names no timing.
pub fn ease(t: f32) -> f32 {
    cubic_bezier(0.25, 0.1, 0.25, 1.0, t)
}

/// `cubic-bezier(0.075, 0.82, 0.165, 1)` (easeOutCirc), the settings pages'
/// slide in.
pub fn ease_out_circ(t: f32) -> f32 {
    cubic_bezier(0.075, 0.82, 0.165, 1.0, t)
}

/// A change that started at a moment and runs for a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    pub start: Instant,
    pub duration: Duration,
}

impl Transition {
    pub fn new(start: Instant, duration: Duration) -> Self {
        Self { start, duration }
    }

    /// How much of its time has passed at `now`, 0 to 1 (not eased).
    pub fn progress(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 1.0;
        }
        let elapsed = now.saturating_duration_since(self.start);
        (elapsed.as_secs_f32() / self.duration.as_secs_f32()).min(1.0)
    }

    /// Whether it is still running at `now`.
    pub fn running(&self, now: Instant) -> bool {
        self.progress(now) < 1.0
    }
}

/// A keyframe stretch: the time from `from` to `to` (fractions of the whole)
/// as 0 to 1, as CSS times a property between the keyframes that name it.
pub fn stretch(t: f32, from: f32, to: f32) -> f32 {
    if to <= from {
        return if t >= to { 1.0 } else { 0.0 };
    }
    ((t - from) / (to - from)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_ends_and_linear() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        for t in [0.1, 0.33, 0.5, 0.9] {
            assert!((cubic_bezier(0.0, 0.0, 1.0, 1.0, t) - t).abs() < 1e-3);
        }
    }

    #[test]
    fn bezier_matches_known_values() {
        // Chromium's `ease` at the half way point is 0.8024
        assert!((ease(0.5) - 0.8024).abs() < 2e-3, "{}", ease(0.5));
        // easeOutCirc is nearly done early on
        assert!(ease_out_circ(0.25) > 0.8);
        assert!(ease_out_circ(0.1) < ease_out_circ(0.2));
    }

    #[test]
    fn transitions_and_stretches() {
        let start = Instant::now();
        let t = Transition::new(start, Duration::from_millis(200));
        assert_eq!(t.progress(start), 0.0);
        assert!((t.progress(start + Duration::from_millis(100)) - 0.5).abs() < 1e-3);
        assert!(!t.running(start + Duration::from_millis(250)));
        assert_eq!(stretch(0.05, 0.1, 1.0), 0.0);
        assert!((stretch(0.55, 0.1, 1.0) - 0.5).abs() < 1e-3);
        assert_eq!(stretch(0.9, 0.0, 0.8), 1.0);
    }
}
