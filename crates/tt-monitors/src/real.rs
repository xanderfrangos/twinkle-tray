//! The real [`Hardware`]: each call goes to the phase 2 crate that replaced
//! the Node module, and returns what that module's JavaScript returned.
//! Argument checks follow the C++ addons, which throw a `TypeError` for an
//! argument of the wrong type.

use crate::hardware::{Hardware, HwError, HwResult};
use serde_json::{Map, Value, json};
use tt_ddcci::{DdcError, Ddcci, Method, MonitorInfo, parse_capabilities};
use tt_studio_display::StudioDisplay;

/// The hardware crates. tt-ddcci's state lives here, as node-ddcci's
/// globals lived in the addon.
pub struct RealHardware {
    ddcci: Option<Ddcci>,
    /// The Studio Displays the last `getDisplays` or `getDeviceList` found,
    /// for the calls on one display that follow, as the module's objects
    /// held their device.
    studio_displays: Vec<StudioDisplay>,
}

impl Default for RealHardware {
    fn default() -> Self {
        Self::new()
    }
}

impl RealHardware {
    pub fn new() -> Self {
        Self {
            ddcci: None,
            studio_displays: Vec::new(),
        }
    }

    /// Loading the module runs its warm-up enumeration, as `require` did.
    fn ddcci(&mut self) -> &mut Ddcci {
        self.ddcci.get_or_insert_with(|| {
            let mut d = Ddcci::new();
            d.set_logger(Box::new(|line| eprintln!("[ddcci] {line}")));
            d
        })
    }
}

fn type_error(message: &str) -> HwError {
    HwError::new(message)
}

fn arg(args: &[Option<Value>], i: usize) -> Option<&Value> {
    args.get(i).and_then(Option::as_ref)
}

fn string_arg(args: &[Option<Value>], i: usize) -> Result<String, HwError> {
    arg(args, i)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| type_error("Invalid arguments"))
}

fn number_arg(args: &[Option<Value>], i: usize) -> Result<f64, HwError> {
    arg(args, i)
        .and_then(Value::as_f64)
        .ok_or_else(|| type_error("Invalid arguments"))
}

/// An index.js default: `undefined` takes the default, anything else is used.
fn or_default(args: &[Option<Value>], i: usize, default: Value) -> Value {
    arg(args, i).cloned().unwrap_or(default)
}

/// JavaScript's ToInt32.
fn to_int32(value: f64) -> i32 {
    tt_hdr::js_to_int32(value)
}

/// node-ddcci's error, with the first line of its message as recorded.
fn ddc_error(e: DdcError) -> HwError {
    HwError {
        message: e.message.lines().next().unwrap_or_default().to_owned(),
        win32_code: e.win32_code.map(f64::from),
    }
}

/// A monitor as index.js's `getAllMonitors` returns it.
fn monitor_json(m: &MonitorInfo) -> Value {
    let mut o = Map::new();
    o.insert("ddcciSupported".into(), json!(m.ddcci_supported));
    o.insert(
        "hlBrightnessSupported".into(),
        json!(m.hl_brightness_supported),
    );
    o.insert("hlContrastSupported".into(), json!(m.hl_contrast_supported));
    o.insert("handleIsValid".into(), json!(m.handle_is_valid));
    o.insert("name".into(), json!(m.name));
    o.insert("fullName".into(), json!(m.full_name));
    o.insert("physicalName".into(), json!(m.physical_name));
    o.insert("deviceKey".into(), json!(m.device_key));
    o.insert("deviceID".into(), json!(m.device_id));
    if !m.result.is_empty() && !["ok", "invalid", "blocked"].contains(&m.result.as_str()) {
        let caps = match parse_capabilities(&m.result) {
            None => json!(false),
            Some(c) => Value::Object(
                c.iter()
                    .map(|(k, v)| {
                        (
                            k.to_owned(),
                            Value::Array(
                                v.iter()
                                    .map(|x| x.map_or(Value::Null, Value::from))
                                    .collect(),
                            ),
                        )
                    })
                    .collect(),
            ),
        };
        o.insert("capabilities".into(), caps);
        o.insert("capabilitiesRaw".into(), json!(m.result));
    }
    Value::Object(o)
}

impl RealHardware {
    /// node-ddcci's native `refresh`, with index.js's defaults applied.
    fn ddc_refresh(&mut self, args: &[Option<Value>]) -> Result<(), HwError> {
        let method = or_default(args, 0, json!("accurate"));
        let use_previous = or_default(args, 1, json!(true));
        let high_level = or_default(args, 2, json!(true));
        let excluded = or_default(args, 3, json!([]));
        let (Some(method), Some(use_previous), Some(high_level)) = (
            method.as_str(),
            use_previous.as_bool(),
            high_level.as_bool(),
        ) else {
            return Err(type_error("Invalid arguments"));
        };
        let excluded: Vec<String> = excluded
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let method = Method::from_name(method);
        self.ddcci()
            .refresh(method, use_previous, high_level, &excluded);
        Ok(())
    }

    fn ddcci_call(&mut self, function: &str, args: &[Option<Value>]) -> HwResult {
        match function {
            "_setLogLevel" => {
                let level = number_arg(args, 0)?;
                self.ddcci().set_log_level(to_int32(level));
                Ok(None)
            }
            "getAllMonitors" => {
                self.ddc_refresh(args)?;
                Ok(Some(Value::Array(
                    self.ddcci()
                        .all_monitors()
                        .iter()
                        .map(monitor_json)
                        .collect(),
                )))
            }
            "_refresh" => self.ddc_refresh(args).map(|()| None),
            "_getVCP" => {
                let (m, code) = (string_arg(args, 0)?, number_arg(args, 1)?);
                let (cur, max) = self
                    .ddcci()
                    .get_vcp(&m, to_int32(code) as u8)
                    .map_err(ddc_error)?;
                Ok(Some(json!([cur, max])))
            }
            "_setVCP" => {
                let (m, code, value) = (
                    string_arg(args, 0)?,
                    number_arg(args, 1)?,
                    number_arg(args, 2)?,
                );
                self.ddcci()
                    .set_vcp(&m, to_int32(code) as u8, to_int32(value) as u32)
                    .map_err(ddc_error)?;
                Ok(None)
            }
            "_getHighLevelBrightness" => {
                let m = string_arg(args, 0)?;
                let (c, x, n) = self.ddcci().high_level_brightness(&m).map_err(ddc_error)?;
                Ok(Some(json!([c, x, n])))
            }
            "_setHighLevelBrightness" => {
                let (m, value) = (string_arg(args, 0)?, number_arg(args, 1)?);
                self.ddcci()
                    .set_high_level_brightness(&m, to_int32(value) as u32)
                    .map_err(ddc_error)?;
                Ok(None)
            }
            "getCapabilitiesRaw" => {
                let m = string_arg(args, 0)?;
                Ok(Some(Value::String(
                    self.ddcci().capabilities_string(&m).map_err(ddc_error)?,
                )))
            }
            "getMonitorInputs" => {
                let m = string_arg(args, 0)?;
                // The addon reads the second argument only when it's a number
                let current = arg(args, 1)
                    .and_then(Value::as_f64)
                    .map(|n| to_int32(n) as u32);
                let inputs = self
                    .ddcci()
                    .monitor_inputs(&m, current)
                    .map_err(ddc_error)?;
                Ok(Some(inputs.map_or(json!([]), |(c, all)| json!([c, all]))))
            }
            "_clearDisplayCache" => {
                self.ddcci().clear_display_cache();
                Ok(None)
            }
            _ => Err(type_error(&format!("ddcci.{function} is not a function"))),
        }
    }
}

fn studio_error(e: tt_studio_display::Error) -> HwError {
    HwError::new(e.to_string())
}

/// A module `Display` as `getDisplays` lists it (see hardware.rs).
fn module_display_json(d: &StudioDisplay) -> Value {
    let mut o = Map::new();
    if let Some(serial) = d.serial_number() {
        o.insert("serialNumber".into(), json!(serial));
    }
    o.insert("productId".into(), json!(d.product_id()));
    o.insert("modelName".into(), json!(d.model_name()));
    Value::Object(o)
}

impl RealHardware {
    /// Lists the Studio Displays, and keeps them for the calls that follow.
    fn list_studio_displays(&mut self) -> Result<&[StudioDisplay], HwError> {
        self.studio_displays = tt_studio_display::displays().map_err(studio_error)?;
        Ok(&self.studio_displays)
    }

    /// The listed display with this serial number.
    fn studio_display(&self, serial: &str) -> Result<&StudioDisplay, HwError> {
        self.studio_displays
            .iter()
            .find(|d| d.serial_number() == Some(serial))
            .ok_or_else(|| HwError::new("Studio Display not found"))
    }

    fn studio_call(&mut self, function: &str, args: &[Option<Value>]) -> HwResult {
        match function {
            "getDisplays" => Ok(Some(Value::Array(
                self.list_studio_displays()?
                    .iter()
                    .map(module_display_json)
                    .collect(),
            ))),
            "Display.getBrightness" => {
                let serial = string_arg(args, 0)?;
                let display = self.studio_display(&serial)?;
                Ok(Some(json!(display.brightness().map_err(studio_error)?)))
            }
            "Display.setBrightness" => {
                // Port: a NaN level arrives as null and is refused; the
                // module let it through and wrote 0 (tt-studio-display docs)
                let (serial, percent) = (string_arg(args, 0)?, number_arg(args, 1)?);
                let display = self.studio_display(&serial)?;
                display.set_brightness(percent).map_err(studio_error)?;
                Ok(None)
            }
            _ => Err(type_error(&format!(
                "studio-display-control.{function} is not a function"
            ))),
        }
    }
}

fn wmi_failure(e: tt_wmi::WmiError) -> Value {
    match e {
        tt_wmi::WmiError::Unsupported => json!({ "failed": true, "unsupported": true }),
        tt_wmi::WmiError::Failed { .. } => json!({ "failed": true }),
    }
}

impl Hardware for RealHardware {
    fn call(&mut self, module: &str, function: &str, args: &[Option<Value>]) -> HwResult {
        match (module, function) {
            ("@hensm/ddcci", f) => self.ddcci_call(f, args),
            ("win32-displayconfig", "extractDisplayConfig") => {
                let config = tt_displayconfig::extract_display_config()
                    .map_err(|e| HwError::new(e.to_string()))?;
                serde_json::to_value(config)
                    .map(Some)
                    .map_err(|e| HwError::new(e.to_string()))
            }
            ("wmi-bridge", "getMonitors") => Ok(Some(match tt_wmi::get_monitors() {
                Ok(monitors) => {
                    let mut map = Map::new();
                    for m in monitors {
                        let mut entry = Map::new();
                        entry.insert("InstanceName".into(), json!(m.instance_name));
                        if let Some(name) = m.user_friendly_name {
                            entry.insert("UserFriendlyName".into(), json!(name));
                        }
                        map.insert(m.instance_name, Value::Object(entry));
                    }
                    Value::Object(map)
                }
                Err(e) => wmi_failure(e),
            })),
            ("wmi-bridge", "getBrightness") => Ok(Some(match tt_wmi::get_brightness() {
                Ok(b) => json!({ "InstanceName": b.instance_name, "Brightness": b.brightness }),
                Err(e) => wmi_failure(e),
            })),
            ("wmi-bridge", "setBrightness") => {
                // wmi-bridge's default of 50 is for a missing level. A NaN
                // level reaches here as null, and the C++ refused NaN rather
                // than setting the panel to 50%.
                match arg(args, 0) {
                    None => Ok(Some(json!(tt_wmi::set_brightness(50.0)))),
                    Some(level) => Ok(Some(json!(
                        level.as_f64().is_some_and(tt_wmi::set_brightness)
                    ))),
                }
            }
            ("windows-hdr", "getDisplays") => serde_json::to_value(tt_hdr::get_displays())
                .map(Some)
                .map_err(|e| HwError::new(e.to_string())),
            ("windows-hdr", "setSDRBrightness") => {
                let (path, nits) = (string_arg(args, 0)?, number_arg(args, 1)?);
                Ok(Some(json!(tt_hdr::set_sdr_brightness(&path, nits))))
            }
            ("tt-windows-utils", "DisplayBrightness.getBrightness") => {
                let path = string_arg(args, 0)?;
                Ok(Some(json!(
                    tt_windows_utils::display_brightness::get_brightness(&path)
                )))
            }
            ("tt-windows-utils", "DisplayBrightness.setBrightness") => {
                let (path, level) = (string_arg(args, 0)?, number_arg(args, 1)?);
                Ok(Some(json!(
                    tt_windows_utils::display_brightness::set_brightness(&path, level)
                )))
            }
            ("studio-display-control", f) => self.studio_call(f, args),
            _ => Err(type_error(&format!(
                "{module}.{function} is not a function"
            ))),
        }
    }

    fn powershell_set_wmi_brightness(&mut self, level: f64) {
        tt_wmi::set_brightness(level);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(hw: &mut RealHardware, module: &str, function: &str, args: Value) -> HwResult {
        let args: Vec<Option<Value>> = args.as_array().unwrap().iter().cloned().map(Some).collect();
        hw.call(module, function, &args)
    }

    fn refusal(hw: &mut RealHardware, module: &str, function: &str, args: Value) -> String {
        call(hw, module, function, args).unwrap_err().message
    }

    /// Nothing is listed, so no display is known and nothing is sent: these
    /// hold on any machine.
    #[test]
    fn studio_display_requests_are_checked_before_any_device() {
        let hw = &mut RealHardware::new();
        let module = "studio-display-control";
        assert_eq!(
            refusal(hw, module, "Display.setBrightness", json!(["X", null])),
            "Invalid arguments"
        );
        assert_eq!(
            refusal(hw, module, "Display.setBrightness", json!(["X", 50])),
            "Studio Display not found"
        );
        assert_eq!(
            refusal(hw, module, "Display.getBrightness", json!(["X"])),
            "Studio Display not found"
        );
        assert_eq!(
            refusal(hw, "usb", "getDeviceList", json!([])),
            "usb.getDeviceList is not a function"
        );
    }

    /// Listing only reads. This machine may or may not have a Studio Display.
    #[test]
    fn lists_studio_displays() {
        let hw = &mut RealHardware::new();
        let displays = call(hw, "studio-display-control", "getDisplays", json!([]))
            .unwrap()
            .unwrap();
        for display in displays.as_array().unwrap() {
            assert!(
                display["modelName"]
                    .as_str()
                    .unwrap()
                    .starts_with("Apple Studio Display")
            );
        }
        println!("{} Studio Displays", displays.as_array().unwrap().len());
    }
}
