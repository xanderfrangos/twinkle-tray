//! Small helpers from `src/Utils.js` and `src/electron.js`.

use serde_json::Value;
pub use tt_settings::js;
use tt_settings::js::{number, to_js_string};

/// `minMax` (`src/electron.js:2195`). NaN passes through.
pub fn min_max(value: f64, min: f64, max: f64) -> f64 {
    let mut out = value;
    if value < min {
        out = min;
    }
    if value > max {
        out = max;
    }
    out
}

/// `Utils.lerp`.
pub fn lerp(start: f64, finish: f64, percent: f64) -> f64 {
    start * (1.0 - percent) + finish * percent
}

/// A JS exception: the caller's `try` block stops here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thrown;

/// `Utils.parseTime`: "H:M" to minutes after midnight. Anything other than a
/// string throws, as `.split` does in JS; a string it can't read gives NaN.
pub fn parse_time(time: &Value) -> Result<f64, Thrown> {
    let Value::String(time) = time else {
        return Err(Thrown);
    };
    let mut parts = time.split(':');
    let hours = parts.next().map_or(f64::NAN, js::string_to_number);
    let minutes = parts.next().map_or(f64::NAN, js::string_to_number);
    Ok(js::parse_int_number(hours * 60.0 + minutes))
}

/// `determineTheme` (`src/electron.js:2202`): "dark" or "light", following
/// Windows' app theme unless the user picked one.
pub fn determine_theme(theme_name: &str, system_uses_light_theme: bool) -> &'static str {
    match theme_name.to_lowercase().as_str() {
        "dark" => "dark",
        "light" => "light",
        _ if system_uses_light_theme => "light",
        _ => "dark",
    }
}

/// `parseBrightnessVCP` (`src/electron.js:2367`): a brightness VCP override.
/// Text is hex with or without "0x" ("13" is 0x13); numbers are used as is.
pub fn parse_brightness_vcp(value: &Value) -> Option<u8> {
    let code = match value {
        Value::String(s) => parse_int_radix16(s),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        _ => return None,
    };
    // Number.isInteger and the 0x01-0xFF range
    if code.fract() == 0.0 && (1.0..=255.0).contains(&code) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        return Some(code as u8);
    }
    None
}

/// `parseInt(s, 16)`.
pub fn parse_int_radix16(s: &str) -> f64 {
    let t = s.trim_start();
    let (sign, rest) = match t.as_bytes().first() {
        Some(b'-') => (-1.0, &t[1..]),
        Some(b'+') => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    let rest = rest
        .strip_prefix("0x")
        .or_else(|| rest.strip_prefix("0X"))
        .unwrap_or(rest);
    let mut out = 0.0;
    let mut any = false;
    for c in rest.chars() {
        let Some(d) = c.to_digit(16) else { break };
        out = out * 16.0 + f64::from(d);
        any = true;
    }
    if any { sign * out } else { f64::NAN }
}

/// `Number(value)` where `None` is `undefined`, for loosely typed inputs.
pub fn num(value: Option<&Value>) -> f64 {
    value.map_or(f64::NAN, number)
}

/// `String(value)` where `None` is `undefined`.
pub fn string(value: Option<&Value>) -> String {
    value.map_or_else(|| "undefined".to_owned(), to_js_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn brightness_vcp_overrides_read_as_hex() {
        assert_eq!(parse_brightness_vcp(&json!("13")), Some(0x13));
        assert_eq!(parse_brightness_vcp(&json!("0x10")), Some(0x10));
        assert_eq!(parse_brightness_vcp(&json!(16)), Some(16));
        assert_eq!(parse_brightness_vcp(&json!("100")), None);
        assert_eq!(parse_brightness_vcp(&json!("zz")), None);
        assert_eq!(parse_brightness_vcp(&json!(0)), None);
        assert_eq!(parse_brightness_vcp(&json!(1.5)), None);
        assert_eq!(parse_brightness_vcp(&json!(true)), None);
    }

    #[test]
    fn times_parse_like_js() {
        assert_eq!(parse_time(&json!("07:05")), Ok(425.0));
        assert_eq!(parse_time(&json!("7:5")), Ok(425.0));
        assert!(parse_time(&json!("7")).unwrap().is_nan());
        assert_eq!(parse_time(&json!(null)), Err(Thrown));
    }
}
