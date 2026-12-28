//! The flyout and overlay window (plan section 7.3): GPUI's window, kept
//! still inside one monitor's work area, with a composition card that
//! slides in and is clipped by the window, so it never shows on the taskbar
//! or another display.
//!
//! Everything here runs on the UI thread, which is GPUI's. GPUI draws the
//! panel into a swap chain; [`install_swap_chain_hook`] makes the patched
//! renderer hand that swap chain over, and [`Flyout::attach`] puts it in the
//! card. [`geometry`] and [`state`] are the pure parts: where the window goes
//! and the show and hide rules.

pub mod geometry;
pub mod state;

#[cfg(windows)]
mod card;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod material;
#[cfg(windows)]
mod screen;
#[cfg(windows)]
mod window;

pub use geometry::{Corner, Edge, Motion, Placement, TaskbarOverride};
pub use state::{Phase, REOPEN_GUARD_MS};

#[cfg(windows)]
pub use host::{install_swap_chain_hook, swap_chain_hook_installed};
#[cfg(windows)]
pub use material::Material;
#[cfg(windows)]
pub use screen::Monitor;
#[cfg(windows)]
pub use window::Flyout;
pub use window::{borderless, dark_frame};

/// How the flyout looks.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlyoutStyle {
    pub dark: bool,
    /// The Windows 11 style. Off, the card is flush with the edges and the
    /// material is solid (plan 7.3, "Windows 10").
    pub windows11: bool,
    /// Pass [`Material::Solid`] when transparency effects are off, energy
    /// saver is on or high contrast is on.
    pub material: Material,
}

/// What [`Flyout`] reports, from the message loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FlyoutEvent {
    /// The slide in finished.
    Shown,
    /// The slide out finished and the window is cloaked and hidden.
    Hidden,
}
