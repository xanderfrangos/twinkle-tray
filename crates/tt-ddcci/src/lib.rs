//! Port of `node-ddcci` (`src/modules/node-ddcci`): finding monitors that
//! answer DDC/CI, matching them to their device keys, and reading and
//! writing VCP codes.
//!
//! [`Ddcci`] holds what the C++ module kept in globals. The Windows calls
//! are in `win`, the only module with `unsafe` code; the capabilities parser
//! and the input-list reader are pure.
#![deny(unsafe_op_in_unsafe_fn)]

pub mod capabilities;
pub mod inputs;
#[cfg(windows)]
mod monitors;
#[cfg(windows)]
mod win;

pub use capabilities::{Capabilities, parse_capabilities};
#[cfg(windows)]
pub use monitors::{DdcError, Ddcci, Logger, Method, MonitorInfo, is_excluded};
