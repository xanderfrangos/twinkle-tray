//! The UI, drawn with GPUI (plan section 4.5).
//!
//! Phase 5b brings GPUI into the workspace; the views arrive with phase 5c
//! (the flyout panel and overlay, starting from `experiments/flyout-gpui`) and
//! 5d (settings and intro). This crate has no Win32 code: `tt-shell` creates the
//! windows and the flyout's composition card, and the views talk to the core
//! only through the UI messages `tt-host` already sends and receives.
//!
//! `examples/text_check.rs` is check G3: the translations' right-to-left and
//! complex-script strings drawn by GPUI, to compare with Chromium.

#![forbid(unsafe_code)]

use gpui::Rgba;

/// What the views need to know about the system's look, as one value
/// (section 4.5) instead of the React UI's `body` attributes and CSS
/// variables.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// Dark mode, from `AppsUseLightTheme` or the user's theme setting.
    pub dark: bool,
    /// Windows 11 styles (rounded, Mica) rather than Windows 10's.
    pub windows11: bool,
    /// Transparency effects are on (`EnableTransparency`).
    pub transparency: bool,
    /// The accent colour the sliders use, `0xRRGGBB`.
    pub accent: u32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            dark: true,
            windows11: true,
            transparency: true,
            accent: 0x60cdff,
        }
    }
}

impl Theme {
    /// The main text colour.
    pub fn text(&self) -> Rgba {
        gpui::rgb(if self.dark { 0xffffff } else { 0x000000 })
    }

    /// The accent colour.
    pub fn accent(&self) -> Rgba {
        gpui::rgb(self.accent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_follows_dark_mode() {
        let dark = Theme::default();
        let light = Theme {
            dark: false,
            ..dark
        };
        assert_eq!(dark.text(), gpui::rgb(0xffffff));
        assert_eq!(light.text(), gpui::rgb(0x000000));
        assert_eq!(dark.accent(), gpui::rgb(0x60cdff));
    }
}
