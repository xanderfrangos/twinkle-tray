//! JavaScript value rules, for reading a settings file written by loosely
//! typed code. A number may be saved as `"5"`, a flag as `1`, and the old app
//! coerced them with `Number()`, `parseInt()` and truthiness. Porting those
//! rules once keeps every reader of the file consistent with the old app.

use serde::{Deserialize, Deserializer, Serializer};
use serde_json::Value;

/// `Number(value)`.
pub fn number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => string_to_number(s),
        // `Number([])` is 0 and `Number([x])` is `Number(String(x))`
        Value::Array(items) => match items.as_slice() {
            [] => 0.0,
            [only] => string_to_number(&to_js_string(only)),
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

/// `Number(value)` where `None` stands for `undefined` (NaN).
pub fn number_opt(value: Option<&Value>) -> f64 {
    value.map_or(f64::NAN, number)
}

/// `value ?? fallback`, then `Number()`.
pub fn number_or(value: Option<&Value>, fallback: f64) -> f64 {
    match value {
        None | Some(Value::Null) => fallback,
        Some(v) => number(v),
    }
}

/// The string-to-number conversion `Number("…")` uses.
pub fn string_to_number(s: &str) -> f64 {
    let t = s.trim_matches(is_js_whitespace);
    if t.is_empty() {
        return 0.0;
    }
    let radix = |prefix: &[&str], radix| {
        prefix
            .iter()
            .find_map(|p| t.strip_prefix(p))
            .map(|digits| parse_radix(digits, radix))
    };
    if let Some(v) = radix(&["0x", "0X"], 16)
        .or_else(|| radix(&["0o", "0O"], 8))
        .or_else(|| radix(&["0b", "0B"], 2))
    {
        return v;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Rust accepts "inf", "nan" and "1_0"-free decimals; JS accepts only
    // decimal literals here.
    let decimal = t
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'));
    if !decimal {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

fn parse_radix(digits: &str, radix: u32) -> f64 {
    if digits.is_empty() {
        return f64::NAN;
    }
    let mut out = 0.0;
    for c in digits.chars() {
        match c.to_digit(radix) {
            Some(d) => out = out * f64::from(radix) + f64::from(d),
            None => return f64::NAN,
        }
    }
    out
}

fn is_js_whitespace(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// `String(value)` for the values a settings file can hold.
pub fn to_js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|v| match v {
                Value::Null => String::new(),
                v => to_js_string(v),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// `String(number)`: integers without a decimal point, exponents outside
/// 1e-6 to 1e21.
pub fn number_to_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if n == 0.0 {
        return "0".into();
    }
    let abs = n.abs();
    if (1e-6..1e21).contains(&abs) {
        // Rust prints the shortest round-trip digits, as JS does
        return format!("{n}");
    }
    // 1.5e-7 in Rust, 1.5e-7 in JS; 1e21 in Rust, 1e+21 in JS
    let s = format!("{n:e}");
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

/// `parseInt(value)` (radix 10), which reads the leading digits of `String(value)`.
pub fn parse_int(value: &Value) -> f64 {
    parse_int_str(&to_js_string(value))
}

/// `parseInt(value)` where `None` stands for `undefined` (NaN).
pub fn parse_int_opt(value: Option<&Value>) -> f64 {
    value.map_or(f64::NAN, parse_int)
}

/// `parseInt(number)`.
pub fn parse_int_number(n: f64) -> f64 {
    parse_int_str(&number_to_string(n))
}

/// `parseInt(string)`.
pub fn parse_int_str(s: &str) -> f64 {
    let t = s.trim_start_matches(is_js_whitespace);
    let (sign, rest) = match t.as_bytes().first() {
        Some(b'-') => (-1.0, &t[1..]),
        Some(b'+') => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        let digits: String = hex.chars().take_while(char::is_ascii_hexdigit).collect();
        return if digits.is_empty() {
            f64::NAN
        } else {
            sign * parse_radix(&digits, 16)
        };
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return f64::NAN;
    }
    sign * digits.parse::<f64>().unwrap_or(f64::NAN)
}

/// JS truthiness.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Truthiness where `None` stands for `undefined`.
pub fn truthy_opt(value: Option<&Value>) -> bool {
    value.is_some_and(truthy)
}

/// `Math.round`: halves round up, towards +∞.
pub fn round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `Math.max(lo, Math.min(hi, x))`, which is NaN when x is NaN.
pub fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if x.is_nan() { x } else { x.min(hi).max(lo) }
}

/// `a == b` for the strings and numbers settings compare.
pub fn loose_eq_str(value: Option<&Value>, s: &str) -> bool {
    match value {
        Some(Value::String(v)) => v == s,
        Some(Value::Number(_) | Value::Bool(_)) => {
            number(value.unwrap_or(&Value::Null)) == string_to_number(s)
        }
        _ => false,
    }
}

/// `Utils.getVersionValue`: "v1.2.3-beta4" becomes 100020003. Anything it
/// can't read gives NaN, and every comparison with NaN is false, which is how
/// the old app skipped migrations for unreadable versions.
pub fn version_value(version: &str) -> f64 {
    let base = version
        .split('-')
        .next()
        .unwrap_or_default()
        .replacen('v', "", 1);
    let parts: Vec<&str> = base.split('.').collect();
    let part = |i: usize| parts.get(i).map_or(f64::NAN, |p| string_to_number(p));
    parse_int_number(part(0) * 10000.0 * 10000.0 + part(1) * 10000.0 + part(2))
}

/// `Object.values(value)`: an object's values, an array's items, a string's
/// characters; nothing for numbers and booleans. `None` means the JS call throws.
pub fn object_values(value: &Value) -> Option<Vec<Value>> {
    match value {
        Value::Null => None,
        Value::Object(map) => Some(map.values().cloned().collect()),
        Value::Array(items) => Some(items.clone()),
        Value::String(s) => Some(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Bool(_) | Value::Number(_) => Some(Vec::new()),
    }
}

/// `for (key in value)`: an object's keys, an array's or string's indices.
pub fn for_in_keys(value: &Value) -> Vec<String> {
    match value {
        Value::Object(map) => map.keys().cloned().collect(),
        Value::Array(items) => (0..items.len()).map(|i| i.to_string()).collect(),
        Value::String(s) => (0..s.encode_utf16().count())
            .map(|i| i.to_string())
            .collect(),
        _ => Vec::new(),
    }
}

/// A number as `JSON.stringify` writes it: integers without ".0", and null
/// for NaN and infinities.
pub fn to_json_number(n: f64) -> Value {
    if !n.is_finite() {
        return Value::Null;
    }
    if n == n.trunc() && n.abs() < 9.007_199_254_740_992e15 {
        // Exact: the value is an integer within the safe range
        #[allow(clippy::cast_possible_truncation)]
        return Value::from(n as i64);
    }
    serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
}

// Serde helpers for lenient fields. A settings file must always load, so these
// never fail: a value of the wrong type becomes what the old app made of it.

/// Reads a flag by JS truthiness.
pub fn de_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(truthy(&Value::deserialize(d)?))
}

/// Reads a number with `Number()`.
pub fn de_num<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(number(&Value::deserialize(d)?))
}

/// Reads an optional number with `Number()`; null and absent stay `None`.
pub fn de_opt_num<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        v => Some(number(&v)),
    })
}

/// Reads a string with `String()`; null becomes empty.
pub fn de_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => String::new(),
        v => to_js_string(&v),
    })
}

/// Reads any type, falling back to its default when the shape is wrong.
pub fn de_or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(T::deserialize(Value::deserialize(d)?).unwrap_or_default())
}

/// Writes a number the way `JSON.stringify` does.
pub fn ser_num<S: Serializer>(n: &f64, s: S) -> Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&to_json_number(*n), s)
}

/// Writes an optional number the way `JSON.stringify` does.
pub fn ser_opt_num<S: Serializer>(n: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match n {
        Some(n) => ser_num(n, s),
        None => s.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn number_matches_js() {
        assert_eq!(number(&json!("5")), 5.0);
        assert_eq!(number(&json!(" 5 ")), 5.0);
        assert_eq!(number(&json!("")), 0.0);
        assert_eq!(number(&json!("0x1F")), 31.0);
        assert!(number(&json!("5px")).is_nan());
        assert!(number(&json!("inf")).is_nan());
        assert_eq!(number(&json!(true)), 1.0);
        assert_eq!(number(&json!(null)), 0.0);
        assert_eq!(number(&json!([])), 0.0);
        assert_eq!(number(&json!(["7"])), 7.0);
        assert!(number(&json!({})).is_nan());
    }

    #[test]
    fn parse_int_matches_js() {
        assert_eq!(parse_int(&json!("20abc")), 20.0);
        assert_eq!(parse_int(&json!(20.7)), 20.0);
        assert_eq!(parse_int(&json!(-20.7)), -20.0);
        assert_eq!(parse_int(&json!(" 0x1f")), 31.0);
        assert_eq!(parse_int_number(1e21), 1.0);
        assert_eq!(parse_int_number(5e-7), 5.0);
        assert!(parse_int(&json!("abc")).is_nan());
        assert!(parse_int(&json!(null)).is_nan());
    }

    #[test]
    fn round_matches_js() {
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round(0.499_999_999_999_999_94), 0.0);
        assert!(round(f64::NAN).is_nan());
    }

    #[test]
    fn version_value_matches_js() {
        assert_eq!(version_value("v1.18.0-beta2"), 100_180_000.0);
        assert_eq!(version_value("v1.2.3"), 100_020_003.0);
        assert!(version_value("v1.2").is_nan());
        assert!(version_value("").is_nan());
    }

    #[test]
    fn number_to_string_matches_js() {
        assert_eq!(number_to_string(5.0), "5");
        assert_eq!(number_to_string(0.1), "0.1");
        assert_eq!(number_to_string(1e21), "1e+21");
        assert_eq!(number_to_string(1.5e-7), "1.5e-7");
        assert_eq!(number_to_string(-0.0), "0");
    }
}
