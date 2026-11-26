//! `ttctl`: drives the hardware crates from the command line (plan section 5.9).
//!
//! ```text
//! ttctl <group> <command> [arguments]
//! ```
//!
//! Output is JSON in the same shape as the matching Node module, so the
//! comparison scripts in `crates/ttctl/compare` can diff the two.

mod ddcci;
mod displayconfig;
mod gamma;
mod hdr;
mod wmi;

use std::process::ExitCode;

const USAGE: &str = "usage: ttctl <group> <command> [arguments]

groups:
  ddcci          DDC/CI monitors (tt-ddcci)
  displayconfig  display paths and names (tt-displayconfig)
  hdr            HDR state and SDR white level (tt-hdr)
  wmi            internal panel brightness over WMI (tt-wmi)
  gamma          gamma-ramp brightness (tt-windows-utils)

Run `ttctl <group> help` for a group's commands.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((group, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let result = match group.as_str() {
        "ddcci" => ddcci::run(rest),
        "displayconfig" => displayconfig::run(rest),
        "hdr" => hdr::run(rest),
        "wmi" => wmi::run(rest),
        "gamma" => gamma::run(rest),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Prints a value as pretty JSON.
pub fn print_json(value: &serde_json::Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_default()
    );
}
