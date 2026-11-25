//! Command-line arguments: `Utils.processArgs` (`src/Utils.js:63`). Matching
//! is case-insensitive and by prefix, and a later argument overrides an
//! earlier one, as in the old app.

use serde::Serialize;
use tt_settings::js::string_to_number;

/// Set or offset brightness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BrightnessType {
    Set,
    Offset,
}

/// What the arguments ask for. Field names in JSON match the old app's.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Args {
    /// `--udp…`: send the command over UDP instead of the pipe.
    #[serde(rename = "UseUDP", skip_serializing_if = "std::ops::Not::not")]
    pub use_udp: bool,
    /// `--list`
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub list: bool,
    /// `--monitornum=N`. NaN when N isn't a number, as in JS.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor_num: Option<f64>,
    /// `--monitorid=…`, lower-cased like the rest of the argument.
    #[serde(rename = "MonitorID", skip_serializing_if = "Option::is_none")]
    pub monitor_id: Option<String>,
    /// `--all`, exactly.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub all: bool,
    /// `--set=N` or `--offset=N`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightness_type: Option<BrightnessType>,
    /// `--usetime`
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub use_time: bool,
    /// `--vcp=code:value`. Only the flag is set here; the first instance
    /// parses the value again from the raw arguments.
    #[serde(rename = "VCP", skip_serializing_if = "std::ops::Not::not")]
    pub vcp: bool,
    /// `--overlay`
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_overlay: bool,
    /// `--panel`
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_panel: bool,
}

/// Reads the arguments the way `processArgs` does.
pub fn process_args<S: AsRef<str>>(command_line: &[S]) -> Args {
    let mut args = Args::default();
    for raw in command_line {
        let arg = raw.as_ref().to_lowercase();
        let after = |prefix: &str| arg.strip_prefix(prefix).map(str::to_owned);

        if arg.starts_with("--udp") {
            args.use_udp = true;
        }
        if arg.starts_with("--list") {
            args.list = true;
        }
        if let Some(n) = after("--monitornum=") {
            args.monitor_num = Some(string_to_number(&n));
        }
        if let Some(id) = after("--monitorid=") {
            args.monitor_id = Some(id);
        }
        if arg == "--all" {
            args.all = true;
        }
        if let Some(n) = after("--set=") {
            args.brightness = Some(string_to_number(&n));
            args.brightness_type = Some(BrightnessType::Set);
        }
        if let Some(n) = after("--offset=") {
            args.brightness = Some(string_to_number(&n));
            args.brightness_type = Some(BrightnessType::Offset);
        }
        if arg.starts_with("--usetime") {
            args.use_time = true;
        }
        // The JS also checks `arg.indexOf(":")`, which is always truthy here
        if arg.starts_with("--vcp=") {
            args.vcp = true;
        }
        if arg.starts_with("--overlay") {
            args.show_overlay = true;
        }
        if arg.starts_with("--panel") {
            args.show_panel = true;
        }
    }
    args
}
