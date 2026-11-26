//! `ttctl wmi`: internal panel brightness over WMI (tt-wmi). Output has the
//! shape of `src/modules/wmi-bridge`.

use crate::print_json;
use serde_json::{Map, Value, json};
use tt_wmi::WmiError;

const HELP: &str = "usage: ttctl wmi <command>

commands:
  monitors        list WmiMonitorID instances
  get             brightness of the first display that reports one
  set <level>     set brightness, 0-100 (whole numbers)";

fn failure(error: WmiError) -> Value {
    match error {
        WmiError::Unsupported => json!({ "failed": true, "unsupported": true }),
        WmiError::Failed { .. } => json!({ "failed": true }),
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("monitors") => {
            let value = match tt_wmi::get_monitors() {
                Ok(monitors) => {
                    let mut map = Map::new();
                    for m in monitors {
                        let mut entry = Map::new();
                        entry.insert("InstanceName".into(), json!(m.instance_name));
                        if let Some(name) = m.user_friendly_name {
                            entry.insert("UserFriendlyName".into(), json!(name));
                        }
                        // A repeated instance replaces the earlier one, as in JS
                        map.insert(m.instance_name, Value::Object(entry));
                    }
                    Value::Object(map)
                }
                Err(e) => {
                    eprintln!("{e}");
                    failure(e)
                }
            };
            print_json(&value);
            Ok(())
        }
        Some("get") => {
            let value = match tt_wmi::get_brightness() {
                Ok(b) => json!({ "InstanceName": b.instance_name, "Brightness": b.brightness }),
                Err(e) => {
                    eprintln!("{e}");
                    failure(e)
                }
            };
            print_json(&value);
            Ok(())
        }
        Some("set") => {
            let level: f64 = args
                .get(1)
                .and_then(|l| l.parse().ok())
                .ok_or("usage: ttctl wmi set <level>")?;
            print_json(&json!(tt_wmi::set_brightness(level)));
            Ok(())
        }
        _ => Err(HELP.into()),
    }
}
