//! `ttctl ddcci`: DDC/CI monitors through tt-ddcci.

use crate::print_json;
use serde_json::{Map, Value, json};
use tt_ddcci::{Ddcci, Method, MonitorInfo, parse_capabilities};

const HELP: &str = "ttctl ddcci <command>

  monitors [method]           refresh and list monitors, as getAllMonitors (default: accurate)
  list [method]               device keys, as getMonitorList (default: fast)
  get <key> <code>            read a VCP code: [current, maximum]
  set <key> <code> <value>    write a VCP code
  caps <key>                  the raw capabilities string
  inputs <key>                [current input, available inputs]
  hl <key>                    high-level brightness and contrast
  report                      the read-only sequence compare/ddcci.cjs runs

Options: --log <0|1|2>, --exclude <key part> (repeatable), --no-previous, --no-high-level.
Codes are decimal or 0x-prefixed hex. get, set, caps and hl refresh with `fast` first.";

struct Options {
    positional: Vec<String>,
    log: i32,
    excluded: Vec<String>,
    use_previous: bool,
    high_level: bool,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        positional: Vec::new(),
        log: 0,
        excluded: Vec::new(),
        use_previous: true,
        high_level: true,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--log" => {
                o.log = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--log needs a number")?
            }
            "--exclude" => o
                .excluded
                .push(it.next().ok_or("--exclude needs a value")?.clone()),
            "--no-previous" => o.use_previous = false,
            "--no-high-level" => o.high_level = false,
            _ => o.positional.push(a.clone()),
        }
    }
    Ok(o)
}

fn code(text: &str) -> Result<u8, String> {
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("not a VCP code: {text}"))
}

/// A monitor as index.js's `getAllMonitors` returns it: the capabilities
/// string parsed into `capabilities` and kept as `capabilitiesRaw`, and
/// `result` removed.
pub fn monitor_json(m: &MonitorInfo) -> Value {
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
                        let values = v
                            .iter()
                            .map(|x| x.map_or(Value::Null, Value::from))
                            .collect();
                        (k.to_owned(), Value::Array(values))
                    })
                    .collect(),
            ),
        };
        o.insert("capabilities".into(), caps);
        o.insert("capabilitiesRaw".into(), json!(m.result));
    }
    Value::Object(o)
}

fn monitors_json(d: &Ddcci) -> Value {
    Value::Array(d.all_monitors().iter().map(monitor_json).collect())
}

/// An error as the comparison sees it: the first line of the message (the
/// rest is the system's localized text) and the Win32 code.
fn err_json(e: &tt_ddcci::DdcError) -> Value {
    json!({ "error": e.message.lines().next().unwrap_or_default(), "win32Code": e.win32_code })
}

pub fn run(args: &[String]) -> Result<(), String> {
    let o = options(args)?;
    let Some((command, rest)) = o.positional.split_first() else {
        return Err(HELP.into());
    };
    let mut d = Ddcci::new();
    d.set_log_level(o.log);
    let arg = |i: usize| {
        rest.get(i)
            .map(String::as_str)
            .ok_or_else(|| HELP.to_owned())
    };
    let refresh = |d: &mut Ddcci, method: &str| {
        d.refresh(
            Method::from_name(method),
            o.use_previous,
            o.high_level,
            &o.excluded,
        )
    };

    match command.as_str() {
        "monitors" => {
            refresh(&mut d, rest.first().map_or("accurate", String::as_str));
            print_json(&monitors_json(&d));
        }
        "list" => {
            refresh(&mut d, rest.first().map_or("fast", String::as_str));
            print_json(&json!(d.monitor_list()));
        }
        "get" => {
            refresh(&mut d, "fast");
            let (cur, max) = d
                .get_vcp(arg(0)?, code(arg(1)?)?)
                .map_err(|e| e.to_string())?;
            print_json(&json!([cur, max]));
        }
        "set" => {
            refresh(&mut d, "fast");
            let value: u32 = arg(2)?.parse().map_err(|_| "value must be a number")?;
            d.set_vcp(arg(0)?, code(arg(1)?)?, value)
                .map_err(|e| e.to_string())?;
            print_json(&json!(true));
        }
        "caps" => {
            refresh(&mut d, "fast");
            println!(
                "{}",
                d.capabilities_string(arg(0)?).map_err(|e| e.to_string())?
            );
        }
        "inputs" => {
            refresh(&mut d, "accurate");
            let inputs = d.monitor_inputs(arg(0)?, None).map_err(|e| e.to_string())?;
            print_json(&inputs.map_or(json!([]), |(cur, all)| json!([cur, all])));
        }
        "hl" => {
            refresh(&mut d, "fast");
            let key = arg(0)?;
            let b = d
                .high_level_brightness(key)
                .map_or_else(|e| err_json(&e), |v| json!([v.0, v.1, v.2]));
            let c = d
                .high_level_contrast(key)
                .map_or_else(|e| err_json(&e), |v| json!([v.0, v.1, v.2]));
            print_json(&json!({ "brightness": b, "contrast": c }));
        }
        "report" => print_json(&report(&mut d, &o.excluded)),
        _ => return Err(HELP.into()),
    }
    Ok(())
}

/// Reads only. The same calls, in the same order, as compare/ddcci.cjs.
/// Displays matching `--exclude` are never probed or read, so a display
/// that stalls the bus can be left out of a report.
fn report(d: &mut Ddcci, excluded: &[String]) -> Value {
    let mut out = Map::new();
    d.refresh(Method::Accurate, true, true, excluded);
    out.insert("accurate".into(), monitors_json(d));
    out.insert("list".into(), json!(d.monitor_list()));

    let keys = d.monitor_list();
    let mut vcp = Map::new();
    let mut inputs = Map::new();
    let mut caps = Map::new();
    for key in keys.iter().filter(|k| !tt_ddcci::is_excluded(k, excluded)) {
        let read = |c: u8| {
            d.get_vcp(key, c)
                .map_or_else(|e| err_json(&e), |(a, b)| json!([a, b]))
        };
        vcp.insert(
            key.clone(),
            json!({ "0x10": read(0x10), "0x12": read(0x12), "0x60": read(0x60), "0x02": read(0x02) }),
        );
        let input = d.monitor_inputs(key, None).map_or_else(
            |e| err_json(&e),
            |i| i.map_or(json!([]), |(c, a)| json!([c, a])),
        );
        inputs.insert(key.clone(), input);
        let raw = d
            .capabilities_string(key)
            .map_or_else(|e| err_json(&e), Value::String);
        caps.insert(key.clone(), raw);
    }
    out.insert("vcp".into(), Value::Object(vcp));
    out.insert("inputs".into(), Value::Object(inputs));
    out.insert("capabilitiesRaw".into(), Value::Object(caps));
    let missing = d.get_vcp("no such monitor", 0x10);
    out.insert(
        "missing".into(),
        missing.map_or_else(|e| err_json(&e), |_| json!("found")),
    );

    // A second refresh reuses the previous results and handles
    d.refresh(Method::Accurate, true, true, excluded);
    out.insert("again".into(), monitors_json(d));

    // Fast detection from scratch, with the first monitor blocked by its instance part
    d.clear_display_cache();
    let block: Vec<String> = match excluded {
        [] => keys
            .first()
            .map(|k| vec![k.rsplit('#').next().unwrap_or(k).to_owned()])
            .unwrap_or_default(),
        e => e.to_vec(),
    };
    d.refresh(Method::Fast, false, false, &block);
    out.insert("blocked".into(), json!(block));
    out.insert("fastWithBlock".into(), monitors_json(d));
    out.insert("listAfterBlock".into(), json!(d.monitor_list()));

    d.refresh(Method::Legacy, false, false, excluded);
    out.insert("legacy".into(), monitors_json(d));
    Value::Object(out)
}
