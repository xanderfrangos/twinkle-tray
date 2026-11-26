//! The Windows side of the app executable, `twinkle-tray.exe` (plan 4.1):
//! the pieces tt-host's core uses through its `Platform`, and the modes the
//! executable starts in.
//!
//! - [`worker_process`]: the monitor worker and the WMI probe as child
//!   processes (`tt_host::platform::ChildProcess`).
//! - [`single_instance`]: one app per user session, and handing a second
//!   launch's command line to the first.
//! - [`logger`]: session log files, as `src/Logger.js`.
//! - [`pipe`] and [`udp`]: the command transports.
//! - [`probe`]: the `--probe-wmi` mode. The `--monitor-worker` mode is
//!   `tt_monitors::stdio::run`.
//! - [`host`]: the app itself.

#![cfg(windows)]

pub mod host;
pub mod logger;
pub mod pipe;
pub mod platform;
pub mod probe;
pub mod single_instance;
pub mod udp;
pub mod win;
pub mod worker_process;
