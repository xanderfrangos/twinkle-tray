//! The outside interfaces: the command line of a second launch, and the
//! commands of the named pipe and UDP servers. Port of `src/electron.js`
//! `handleCommandLine` (6233–6379), `handleClientMessage` with `findMonitor`,
//! `determineVCP` and `getMonitorProperty` (6443–6560), the `udpEnabled`
//! part of `processSettings` (1434) and `udp.start`/`udp.stop`; and of
//! `Utils.handleProcessedArgs` (`src/Utils.js`), what the second instance
//! prints.
//!
//! The transports (the pipe, the UDP socket, the second-instance hand-off)
//! are tt-app's. They call [`App::handle_command_line`] and
//! [`App::handle_client_message`]; the UDP server is started and stopped
//! from here through [`EventsPlatform`].
//!
//! [`EventsPlatform`]: crate::events::EventsPlatform

use crate::app::App;
use crate::brightness::min_max;
use crate::events::{ClientMessageHandler, PanelState};
use crate::worker::join_hwid;
use futures::FutureExt;
use log::info;
use serde_json::Value;
use std::net::SocketAddr;
use std::rc::Rc;
use tt_jsval::{Js, obj, vcp_str};
use tt_settings::js::string_to_number;

/// The help `handleProcessedArgs` prints when arguments are missing.
const HELP: &str = "
Supported args:

\x1b[36m--List\x1b[0m
List all displays.

\x1b[36m--MonitorNum\x1b[0m
Select monitor by number. Starts at 1.
\x1b[2mExample: --MonitorNum=2\x1b[0m

\x1b[36m--MonitorID\x1b[0m
Select monitor by internal ID. Partial or whole matches accepted.
\x1b[2mExample: --MonitorID=\"UID2353\"\x1b[0m

\x1b[36m--All\x1b[0m
Flag to update all monitors.
\x1b[2mExample: --All\x1b[0m

\x1b[36m--Set\x1b[0m
Set brightness percentage.
\x1b[2mExample: --Set=95\x1b[0m

\x1b[36m--Offset\x1b[0m
Adjust brightness percentage.
\x1b[2mExample: --Offset=-20\x1b[0m

\x1b[36m--UseTime\x1b[0m
Adjust brightness using Time of Day Adjustments.
\x1b[2mExample: --UseTime\x1b[0m

\x1b[36m--VCP\x1b[0m
Send a specific DDC/CI VCP code and value instead of brightness. The first part is the VCP code (decimal or hexadecimal), and the second is the value.
\x1b[2mExample: --VCP=\"0xD6:5\"\x1b[0m

\x1b[36m--Overlay\x1b[0m
Flag to show brightness levels in the overlay
\x1b[2mExample: --Overlay\x1b[0m

\x1b[36m--Panel\x1b[0m
Flag to show brightness levels in the panel
\x1b[2mExample: --Panel\x1b[0m
";

/// A message for the log with its `key` hidden.
fn redact_key(message: &str) -> String {
    match serde_json::from_str::<Value>(message) {
        Ok(Value::Object(mut map)) if map.contains_key("key") => {
            map.insert("key".into(), "<hidden>".into());
            Value::Object(map).to_string()
        }
        _ => message.to_owned(),
    }
}

/// `determineVCP(vcp)`: a VCP code from its name or number.
pub fn determine_vcp(vcp: &Js) -> Js {
    match vcp.as_str() {
        Some("brightness") => Js::Num(f64::from(0x10)),
        Some("contrast") => Js::Num(f64::from(0x12)),
        Some("power") => Js::Num(f64::from(0xD6)),
        Some("volume") => Js::Num(f64::from(0x62)),
        _ => Js::Num(vcp.parse_int()),
    }
}

/// `getMonitorProperty(monitor, property)`.
pub fn get_monitor_property(monitor: &Js, property: &Js) -> Result<Js, String> {
    let error = || "Error getting monitor property".to_owned();
    let features = monitor.get("features");
    // Fix (plan section 11): the features are keyed by VCP code ("0x12"),
    // not by name, so these always gave -1.
    let feature = |code: u8, index: usize| -> Result<Js, String> {
        if features.is_nullish() {
            return Err(error());
        }
        let values = features.get(&vcp_str(&Js::Num(f64::from(code))));
        Ok(if values.truthy() {
            values.at(index)
        } else {
            Js::Num(-1.0)
        })
    };
    Ok(match property.as_str() {
        Some("brightness") => monitor.get("brightness"),
        Some("maxbrightness") => monitor.get("brightnessMax"),
        Some("rawbrightness") => monitor.get("brightnessRaw"),
        Some("brightnesstype") => monitor.get("brightnessType"),
        Some("id") => monitor.get("id"),
        Some("key") => monitor.get("key"),
        Some("name") => monitor.get("name"),
        Some("hwid") => Js::from(join_hwid(&monitor.get("hwid")).ok_or_else(error)?),
        Some("type") => monitor.get("type"),
        Some("connector") => monitor.get("connector"),
        Some("serial") => monitor.get("serial"),
        Some("order") => monitor.get("order"),
        Some("contrast") => feature(0x12, 0)?,
        Some("maxcontrast") => feature(0x12, 1)?,
        Some("powerstate") => feature(0xD6, 0)?,
        Some("maxpowerstate") => feature(0xD6, 1)?,
        Some("volume") => feature(0x62, 0)?,
        Some("maxvolume") => feature(0x62, 1)?,
        // "Invalid property!", reported as the generic error
        _ => return Err(error()),
    })
}

impl App {
    /// A second launch's command line: do what it asks (`handleCommandLine`)
    /// and return what the second instance prints (`handleProcessedArgs`),
    /// lines joined with `\n` and no final line end. `argv` is the second
    /// process's whole command line, program included.
    ///
    /// Port: in Electron the second instance printed this itself, asking
    /// the first over the pipe (or UDP with `--UDP`) for `--List`. The first
    /// instance now answers with its own display list.
    pub fn handle_command_line(&self, argv: &[String]) -> String {
        self.handle_command_line_args(argv);
        self.processed_args_output(argv)
    }

    /// `handleCommandLine(event, argv, directory, additionalData)`: act on
    /// the `--` flags of `additional_data`. One monitor argument and one
    /// brightness argument are required; later arguments override earlier
    /// ones.
    pub fn handle_command_line_args(&self, additional_data: &[String]) {
        if let Err(e) = self.try_handle_command_line(additional_data) {
            info!("{e}");
        }
    }

    fn try_handle_command_line(&self, additional_data: &[String]) -> Result<(), String> {
        // Extract flags
        let command_line: Vec<String> = additional_data
            .iter()
            .filter(|flag| flag.starts_with("--"))
            .map(|flag| flag.to_lowercase())
            .collect();
        if command_line.is_empty() {
            return Ok(());
        }

        let monitors = self.monitors();
        // A monitor, the text "all", or undefined
        let mut display = Js::Undefined;
        let mut kind: Option<&str> = None;
        let mut brightness: Option<f64> = None;
        let mut usetime = false;
        let mut ddcci_vcp: Option<(f64, f64)> = None;

        for arg in &command_line {
            // Get display by index
            if let Some(n) = arg.strip_prefix("--monitornum=") {
                let index = string_to_number(n) - 1.0;
                let values = monitors.values();
                display = if index >= 0.0 && index.fract() == 0.0 && index < values.len() as f64 {
                    values[index as usize].clone()
                } else {
                    Js::Undefined
                };
            }

            // Get display by ID (partial or whole)
            if let Some(search) = arg.strip_prefix("--monitorid=") {
                let mon_id = monitors
                    .keys()
                    .into_iter()
                    .find(|id| id.to_lowercase().contains(search));
                display = mon_id.map_or(Js::Undefined, |id| monitors.get(&id));
            }

            // Run on all displays
            if arg == "--all" {
                display = Js::from("all");
            }

            // Use absolute brightness
            if let Some(n) = arg.strip_prefix("--set=") {
                brightness = Some(string_to_number(n));
                kind = Some("set");
            }

            // Use relative brightness
            if let Some(n) = arg.strip_prefix("--offset=") {
                brightness = Some(string_to_number(n));
                kind = Some("offset");
            }

            // Use time adjustments
            if arg.starts_with("--usetime") {
                usetime = true;
            }

            // DDC/CI command. The JavaScript's `arg.indexOf(":")` check is
            // always truthy here.
            if let Some(rest) = arg.strip_prefix("--vcp=") {
                // Port: `.replace('"')` with no replacement puts the text
                // "undefined" in place of the first quote, as here. A quoted
                // value therefore doesn't parse; Windows normally removes the
                // quotes before the app sees them.
                let rest = rest
                    .replacen('"', "undefined", 1)
                    .replacen('"', "undefined", 1);
                let mut values = rest.split(':');
                let code = Js::from(values.next().unwrap_or_default()).parse_int();
                let value = values.next().map_or(Js::Undefined, Js::from).parse_int();
                ddcci_vcp = Some((code, value));
            }

            let panel_visible = self
                .events_platform()
                .is_some_and(|p| p.panel_state() == PanelState::Visible);

            // Show overlay
            if arg.starts_with("--overlay") && !panel_visible {
                self.hotkey_overlay_start(3000.0, true);
            }

            // Show panel
            if arg.starts_with("--panel")
                && !panel_visible
                && let Some(platform) = self.events_platform()
            {
                platform.toggle_tray(true, false);
            }
        }

        // Fix (plan section 11): `--Set=abc` stored NaN as the brightness
        if brightness.is_some_and(|b| !b.is_finite()) {
            info!("Ignoring a brightness that isn't a number.");
            brightness = None;
        }
        // If value input, update brightness
        if let (true, Some(kind), Some(brightness)) = (display.truthy(), kind, brightness) {
            if display.strict_eq(&Js::from("all")) {
                info!(
                    "Setting brightness via command line: All @ {}%",
                    Js::Num(brightness).to_js_string()
                );
                self.update_all_brightness(brightness, kind);
            } else {
                let new_brightness = min_max(
                    if kind == "set" {
                        brightness
                    } else {
                        display.get("brightness").to_number() + brightness
                    },
                    0.0,
                    100.0,
                );
                info!(
                    "Setting brightness via command line: Display #{} ({}) @ {}%",
                    display.get("num").to_js_string(),
                    display.get("name").to_js_string(),
                    Js::Num(new_brightness).to_js_string()
                );
                self.update_brightness_throttle(
                    &display.get("id"),
                    &Js::Num(new_brightness),
                    true,
                    true,
                    &Js::from("brightness"),
                    false,
                );
            }
        }

        if let (true, Some((code, value))) = (display.truthy(), ddcci_vcp) {
            let targets = if display.strict_eq(&Js::from("all")) {
                monitors.values()
            } else {
                vec![display.clone()]
            };
            for monitor in targets {
                let hwid =
                    join_hwid(&monitor.get("hwid")).ok_or("Couldn't read the monitor's hwid.")?;
                self.monitors_thread_send(obj([
                    ("type", "vcp".into()),
                    ("code", code.into()),
                    ("value", value.into()),
                    ("monitor", hwid.into()),
                ]));
            }
        }

        if usetime {
            self.apply_current_adjustment_event(true, false);
        }
        Ok(())
    }

    /// `Utils.handleProcessedArgs(Utils.processArgs(argv))`: what the second
    /// instance prints.
    pub fn processed_args_output(&self, argv: &[String]) -> String {
        let args = tt_core::args::process_args(argv);
        let mut out: Vec<String> = Vec::new();
        let mut failed = false;

        if args.show_panel {
            out.push("Showing panel".into());
        } else if args.list {
            // The pipe's "list" reply, parsed again
            let displays = self.monitors().deep_copy();
            for display in displays.values() {
                out.push(format!(
                    "\n\x1b[36mMonitorNum:\x1b[0m {}\n\x1b[36mMonitorID:\x1b[0m {}\n\x1b[36mName:\x1b[0m {}\n\x1b[36mBrightness:\x1b[0m {}\n\x1b[36mType:\x1b[0m {}",
                    display.get("num").to_js_string(),
                    display.get("key").to_js_string(),
                    display.get("name").to_js_string(),
                    display.get("brightness").to_js_string(),
                    display.get("type").to_js_string(),
                ));
            }
            return out.join("\n");
        } else {
            if !(args.monitor_id.is_some()
                || args.monitor_num.is_some()
                || args.all
                || args.use_time)
            {
                out.push("\x1b[41mMissing monitor argument.\x1b[0m".into());
                failed = true;
            }
            if args.brightness.is_none() && !args.vcp && !args.use_time {
                out.push("\x1b[41mMissing brightness argument.\x1b[0m".into());
                failed = true;
            }
        }

        out.push(if failed { HELP.into() } else { "OK".into() });
        out.join("\n")
    }

    /// The handler the pipe and UDP transports call: [`App::handle_client_message`].
    pub fn client_message_handler(&self) -> ClientMessageHandler {
        let me = Rc::downgrade(&self.rc());
        Rc::new(move |message: String, remote: Option<SocketAddr>| {
            let me = me.clone();
            async move {
                match me.upgrade() {
                    Some(app) => app.handle_client_message(&message, remote).await,
                    None => None,
                }
            }
            .boxed_local()
        })
    }

    /// `handleClientMessage(message, remote)`: run a pipe (`remote` is
    /// `None`) or UDP command and return the reply. `None` is JavaScript's
    /// `undefined`, which the transports send as the text `undefined`.
    pub async fn handle_client_message(
        &self,
        message: &str,
        remote: Option<SocketAddr>,
    ) -> Option<String> {
        let kind = if remote.is_some() { "UDP" } else { "PIPE" };
        // Fix (plan section 11): the key is never written to the log
        match remote {
            Some(remote) => info!("[{kind}] Got: {} from {remote}", redact_key(message)),
            None => info!("[{kind}] Got: {}", redact_key(message)),
        }
        match self
            .run_client_message(message, remote.is_some(), kind)
            .await
        {
            Ok(response) if response.is_undefined() => None,
            Ok(response) => Some(response.to_js_string()),
            Err(e) => {
                info!("[{kind}] Error: {e}");
                None
            }
        }
    }

    async fn run_client_message(
        &self,
        message: &str,
        remote: bool,
        kind: &str,
    ) -> Result<Js, String> {
        let data = serde_json::from_str::<Value>(message)
            .map(|v| Js::from_json(&v))
            .map_err(|e| format!("{e}"))?;
        if !matches!(data, Js::Obj(_)) || !data.get("type").truthy() {
            return Err(format!("[{kind}] Invalid command"));
        }

        if remote && !data.get("key").strict_eq(&self.settings().get("udpKey")) {
            return Err("[UDP] Missing or invalid key".into());
        }

        // Fix (plan section 11): the bundled client (`Utils.pipeSendCommand`
        // and `udpSendCommand`) sends its arguments under `data`, but only
        // the top level was read. Both are accepted; the top level wins.
        let arg = |name: &str| -> Js {
            let value = data.get(name);
            let nested = data.get("data");
            if value.is_undefined() && matches!(nested, Js::Obj(_)) {
                nested.get(name)
            } else {
                value
            }
        };

        // Run recieved command
        let command = data.get("type");
        let is = |name: &str| command.strict_eq(&Js::from(name));
        if is("list") {
            // List all current monitors
            Ok(Js::from(self.monitors().stringify()))
        } else if is("get") {
            // Get property of specific monitor
            let (monitor, property) = (arg("monitor"), arg("property"));
            if !(monitor.truthy() && property.truthy()) {
                return Err("Missing parameter!".into());
            }
            let monitor = self.find_monitor(&monitor);
            if !monitor.truthy() {
                return Err("Couldn't find monitor!".into());
            }
            if property.strict_eq(&Js::from("vcp")) {
                Ok(self.get_vcp(&monitor, &arg("code")).await)
            } else {
                get_monitor_property(&monitor, &property).map_err(|e| format!("[{kind}]  {e}"))
            }
        } else if is("set") || is("setvcp") {
            // Set property of specific monitor
            let (monitor, vcp) = (arg("monitor"), arg("vcp"));
            if !(monitor.truthy() && vcp.truthy()) {
                return Err("Missing parameters!".into());
            }
            let value = arg("value").parse_int();
            // Fix (plan section 11): a non-numeric value stored NaN as the
            // brightness of every display
            if !value.is_finite() {
                return Err("Invalid value!".into());
            }
            let mode = arg("mode");
            let is_brightness = vcp.strict_eq(&Js::from("brightness"));

            if monitor.strict_eq(&Js::from("all")) {
                if is_brightness {
                    let mode = if mode.is_nullish() {
                        "set".to_owned()
                    } else {
                        mode.to_js_string()
                    };
                    self.update_all_brightness(value, &mode);
                } else {
                    // Fix (plan section 11): "all" always set brightness,
                    // whatever `vcp` said. Other codes go to each display.
                    for monitor in self.monitors().values() {
                        self.send_vcp_command(&monitor, &vcp, value)?;
                    }
                }
                return Ok(Js::Bool(true));
            }

            let monitor = self.find_monitor(&monitor);
            if !monitor.truthy() {
                return Err("Couldn't find monitor!".into());
            }
            if is_brightness {
                let new_brightness = min_max(
                    if !mode.strict_eq(&Js::from("offset")) {
                        value
                    } else {
                        monitor.get("brightness").to_number() + value
                    },
                    0.0,
                    100.0,
                );
                self.update_brightness_throttle(
                    &monitor.get("id"),
                    &Js::Num(new_brightness),
                    true,
                    true,
                    &Js::from("brightness"),
                    false,
                );
            } else {
                self.send_vcp_command(&monitor, &vcp, value)?;
            }
            Ok(Js::Undefined)
        } else if is("checktime") {
            // Use time adjustments
            self.apply_current_adjustment_event(true, false);
            Ok(Js::Undefined)
        } else if is("refresh") {
            // Force refresh monitors
            crate::rt::spawn(
                self.refresh_monitors(true, true, false, false, false, None)
                    .map(|_| ()),
            );
            Ok(Js::Undefined)
        } else {
            Ok(Js::Undefined)
        }
    }

    /// The `vcp` message of a `set` command.
    fn send_vcp_command(&self, monitor: &Js, vcp: &Js, value: f64) -> Result<(), String> {
        let hwid = join_hwid(&monitor.get("hwid")).ok_or("Couldn't read the monitor's hwid.")?;
        self.monitors_thread_send(obj([
            ("type", "vcp".into()),
            ("code", determine_vcp(vcp)),
            ("value", value.into()),
            ("monitor", hwid.into()),
        ]));
        Ok(())
    }

    /// `findMonitor(monitor)`: the first display whose key contains the
    /// text, ignoring case; `false` for anything but text.
    pub fn find_monitor(&self, monitor: &Js) -> Js {
        let Some(search_id) = monitor.as_str().map(str::to_lowercase) else {
            return Js::Bool(false);
        };
        let monitors = self.monitors();
        monitors
            .keys()
            .into_iter()
            .find(|id| id.to_lowercase().contains(&search_id))
            .map_or(Js::Undefined, |id| monitors.get(&id))
    }

    /// The `udpEnabled` part of `processSettings`: start or stop the UDP
    /// server. `restart` when `udpRemote` or `udpPortStart` changed.
    ///
    /// Fix (checklist SD11): those two were read only as the server
    /// started, so changing them while it ran did nothing until a restart.
    /// A running server now starts again with them.
    pub fn apply_udp_setting(&self, restart: bool) {
        let settings = self.settings();
        let enabled = settings.get("udpEnabled");
        if enabled.strict_eq(&Js::Bool(true)) {
            if restart && self.st().events.udp_server {
                self.udp_stop();
            }
            if !self.st().events.udp_server {
                // Fix (plan section 11): this read `udpPort`, which nothing
                // sets, so `udpPortStart` was ignored.
                self.udp_start(&settings.get("udpPortStart"));
            }
        } else if enabled.strict_eq(&Js::Bool(false)) && self.st().events.udp_server {
            self.udp_stop();
        }
    }

    /// `udp.start(port)`. The platform binds the socket and tries the
    /// fallback ports; the port it got is saved as `udpPortActive`.
    pub fn udp_start(&self, port: &Js) {
        if self.st().events.udp_server {
            return;
        }
        info!("[UDP] Starting local UDP Server...");
        let port = if port.is_undefined() {
            14715.0
        } else {
            port.to_number()
        };
        let remote = self.settings().get("udpRemote").truthy();
        let Some(platform) = self.events_platform() else {
            info!("[UDP] UDP server error:\nUDP isn't available.");
            return;
        };
        match platform.start_udp_server(port, remote, self.client_message_handler()) {
            Ok(active) => {
                self.st().events.udp_server = true;
                info!("[UDP] UDP server listening on port {active}");
                self.write_settings(
                    &obj([("udpPortActive", f64::from(active).into())]),
                    true,
                    true,
                );
            }
            Err(e) => info!("[UDP] UDP server error:\n{e}"),
        }
    }

    /// `udp.stop()`.
    pub fn udp_stop(&self) {
        if !self.st().events.udp_server {
            return;
        }
        info!("[UDP] Stopping local UDP Server.");
        self.st().events.udp_server = false;
        if let Some(platform) = self.events_platform() {
            platform.stop_udp_server();
        }
    }
}
