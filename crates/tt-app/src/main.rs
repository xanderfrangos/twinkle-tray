//! `twinkle-tray.exe`: one executable, started in three modes (plan 4.1).
//!
//! ```text
//! twinkle-tray [--dev] [--console] [CLI arguments]   the app
//! twinkle-tray --monitor-worker --isdev=… …           the monitor worker
//! twinkle-tray --probe-wmi                            the WMI probe
//! ```

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args_os()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let args = argv.get(1..).unwrap_or_default();
    if args.iter().any(|a| a == "--monitor-worker") {
        return tt_monitors::stdio::run(args);
    }
    if args.iter().any(|a| a == "--probe-wmi") {
        return tt_app::probe::run();
    }
    tt_app::host::run_host(argv)
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("Twinkle Tray runs on Windows only.");
    ExitCode::FAILURE
}
