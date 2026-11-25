//! Port of `node-ddcci` (`src/modules/node-ddcci`).
//!
//! Phase 1 holds only the capabilities-string parser, which is pure. Phase 2
//! adds the Windows calls; it will relax `forbid(unsafe_code)` to the FFI
//! module only.
#![forbid(unsafe_code)]

pub mod capabilities;

pub use capabilities::{Capabilities, parse_capabilities};
