//! The monitor worker as its own process (plan phase 3, step 3, and 4.1).
//!
//! ```text
//! <exe> --monitor-worker --isdev=… --apppath=… --skiptest=… --datapath=…
//! ```
//!
//! Reads one JSON message per line on standard input, writes one per line
//! on standard output (starting with `{"type":"ready"}`), and logs on
//! standard error. Exits when standard input closes, so it never outlives
//! the app that started it.
//!
//! Both the `tt-monitor-worker` binary (used by the Electron adapter) and
//! the app's `--monitor-worker` mode call [`run`].

use std::io::{BufRead, Write};
use std::process::ExitCode;

/// Run the worker on this process's standard input and output until input
/// closes. `args` are the process arguments without the program name; they
/// must include `--monitor-worker`.
pub fn run(args: &[String]) -> ExitCode {
    if !args.iter().any(|a| a == "--monitor-worker") {
        eprintln!(
            "usage: tt-monitor-worker --monitor-worker --isdev=<bool> --apppath=<path> --skiptest=<bool> --datapath=<dir>"
        );
        return ExitCode::from(2);
    }
    let options = crate::Options::from_args(args);
    lower_priority();

    #[cfg(windows)]
    let hardware = crate::real::RealHardware::new();
    #[cfg(not(windows))]
    let hardware = crate::replay::ReplayHardware::default();

    let send = Box::new(|message: serde_json::Value| {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{message}");
        let _ = out.flush();
    });
    let log = Box::new(|line: &str| eprintln!("{line}"));
    let mut worker =
        crate::Worker::new(hardware, crate::SystemClock::default(), &options, send, log);

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<serde_json::Value>(&line) {
            Ok(message) => worker.handle_message(&message),
            Err(e) => eprintln!("Ignoring a message that isn't JSON: {e}"),
        }
    }
    // A graceful exit mid-operation isn't crash evidence
    worker.sentinel_end();
    ExitCode::SUCCESS
}

/// Below-normal priority, as Monitors.js set for itself, so DDC/CI scans
/// don't compete with the app or games.
#[cfg(windows)]
pub fn lower_priority() {
    use windows::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
    };
    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing.
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };
}

/// Below-normal priority (nothing to do off Windows).
#[cfg(not(windows))]
pub fn lower_priority() {}
