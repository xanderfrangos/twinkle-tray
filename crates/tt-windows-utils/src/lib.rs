//! Port of `tt-windows-utils` (`src/modules/tt-windows-utils`), one module
//! per C++ file (plan section 5.5):
//!
//! - [`display_brightness`]: brightness through the gamma ramp
//!   (`windows_display_brightness.cc`).
//! - [`power_events`]: power-setting notifications and their decoding
//!   (`windows_power_events.cc`).
//! - [`brightness_keys`]: the keyboard's brightness keys as raw HID input
//!   (`windows_brightness_keys.cc`).
//! - [`app_startup`]: the Store build's startup task
//!   (`windows_app_startup.cc`).
//! - [`media_status`]: whether the current media session is playing, for
//!   the idle detection (`windows_media_status.cc`).
//! - [`window_utils`]: whether the foreground window is fullscreen, for the
//!   idle detection (`windows_window_utils.cc`, the parts still needed).
//!
//! `window_material` follows with the shell and UI (phase 5).

pub mod app_startup;
pub mod brightness_keys;
pub mod display_brightness;
pub mod media_status;
pub mod power_events;
pub mod window_utils;
#[cfg(windows)]
mod winrt;
