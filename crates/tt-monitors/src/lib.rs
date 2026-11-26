//! Port of `src/Monitors.js`, the monitor worker: it finds displays, reads
//! and sets brightness and DDC/CI features, and answers the host's messages.
//!
//! The worker reaches hardware only through [`Hardware`], so it can run
//! against the real modules (`real`, Windows only) or against a recorded
//! session (`replay`). See plan section 8, phase 3.

pub mod hardware;
pub use tt_jsval as jsval;
#[cfg(windows)]
pub mod real;
pub mod replay;
pub mod stdio;
pub mod worker;

pub use hardware::{Clock, Hardware, HwError, HwResult, SystemClock, VirtualClock};
pub use worker::{Options, Worker};

mod util {
    pub use tt_settings::js::round as js_round;
}
