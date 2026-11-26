//! `--probe-wmi`: the WMI probe, ported from `src/wmi-bridge-test.js`.
//!
//! The host starts it (`doWMIBridgeTest`) to learn whether WMI works on
//! this machine without risking its own process: a broken WMI provider can
//! hang or crash the caller. It writes `{"type":"ready"}`, lists the
//! monitors through WMI, then writes `{"type":"ok"}` or `{"type":"failed"}`
//! on stdout. Like the forked script, it then stays until it is killed
//! (the host kills it on the result, or after 2 s) or its stdin closes.

use std::io::{self, Write};
use std::process::ExitCode;

fn send(kind: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{}", serde_json::json!({ "type": kind }));
    let _ = out.flush();
}

/// Run the probe on this process's stdio.
pub fn run() -> ExitCode {
    eprintln!("Running wmi-bridge test...");
    tt_monitors::stdio::lower_priority();

    send("ready");
    // Only a failed query fails the test, as in the script: a monitor it
    // couldn't read is still a working WMI
    match tt_wmi::get_monitors() {
        Ok(_) => send("ok"),
        Err(e) => {
            eprintln!("wmi-bridge-test: Recieved FAILED response from getMonitors() ({e})");
            send("failed");
        }
    }

    let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
    ExitCode::SUCCESS
}
