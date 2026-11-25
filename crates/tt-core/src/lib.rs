//! Twinkle Tray's app logic: no Windows imports and no unsafe code, so it
//! builds and tests on any platform (plan section 4.3).
//!
//! Phase 1 holds the pure functions ported from `electron.js`, `Utils.js`,
//! `feature-utils.js` and `volume-utils.js`. Each is checked against fixtures
//! generated from the JavaScript (`fixtures/generate.cjs`).
#![forbid(unsafe_code)]

pub mod accelerator;
pub mod args;
pub mod brightness;
pub mod features;
pub mod locale;
pub mod schedule;
pub mod suncalc;
pub mod taskbar;
pub mod util;
