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
//! - [`net`]: HTTP through WinHTTP (updates, geolocation, the usage ping).
//! - [`authenticode`]: the update installer's signature check.
//! - [`desktop`]: the save dialog, the desktop folder, `os.release()`,
//!   starting the installer, and the console switches.
//! - [`host`]: the app itself, and [`core_thread`]: the thread that owns its
//!   state.
//! - [`variant`]: which build this is (installed, portable, Store) and its
//!   folders.

#![cfg(windows)]

pub mod authenticode;
pub mod core_thread;
pub mod desktop;
pub mod host;
pub mod logger;
pub mod net;
pub mod pipe;
pub mod platform;
pub mod probe;
pub mod single_instance;
pub mod udp;
pub mod ui;
pub mod ui_link;
pub mod variant;
pub mod win;
pub mod worker_process;
