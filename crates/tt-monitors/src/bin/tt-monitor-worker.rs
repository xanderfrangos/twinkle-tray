//! The monitor worker as its own process, for the Electron adapter
//! (`src/monitor-worker/adapter.js`) and `fixtures/worker/compare-live.cjs`.
//! The Rust app runs the same code as `twinkle-tray --monitor-worker`.
//!
//! ```text
//! tt-monitor-worker --monitor-worker --isdev=… --apppath=… --skiptest=… --datapath=…
//! ```
//!
//! See [`tt_monitors::stdio`] for the protocol.

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    tt_monitors::stdio::run(&args)
}
