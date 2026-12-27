//! Reading the host's JSON payloads with JavaScript's rules, as the React
//! panel did.

use serde_json::Value;

/// JavaScript truthiness; a missing value is `undefined`.
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// `value == 0`. `undefined` and `null` are not equal to 0.
pub fn loose_eq_zero(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => !*b,
        Some(Value::Number(n)) => n.as_f64() == Some(0.0),
        Some(Value::String(s)) => to_number(&Value::String(s.clone())) == 0.0,
        Some(Value::Array(a)) => a.is_empty() || (a.len() == 1 && loose_eq_zero(a.first())),
        Some(Value::Object(_)) => false,
    }
}

/// `Number(value)`.
pub fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                i64::from_str_radix(hex, 16).map_or(f64::NAN, |v| v as f64)
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        Value::Array(a) => match a.as_slice() {
            [] => 0.0,
            [one] => to_number(one),
            _ => f64::NAN,
        },
        Value::Object(_) => f64::NAN,
    }
}

/// `Number(value)` for a field that may be missing (`undefined` is NaN).
pub fn number(value: Option<&Value>) -> f64 {
    value.map_or(f64::NAN, to_number)
}

/// `parseInt(text)`: leading whitespace, a sign, `0x` for hex, then as many
/// digits as there are.
pub fn parse_int(text: &str) -> Option<i64> {
    let t = text.trim_start();
    let (negative, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let (radix, digits) = match t.get(..2) {
        Some("0x" | "0X") => (16, &t[2..]),
        _ => (10, t),
    };
    let end = digits
        .char_indices()
        .find(|(_, c)| !c.is_digit(radix))
        .map_or(digits.len(), |(i, _)| i);
    let value = i64::from_str_radix(&digits[..end], radix).ok()?;
    Some(if negative { -value } else { value })
}

/// A string field.
pub fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// `value[a][b]…`, `None` where any step is missing.
pub fn path<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().try_fold(value, |v, k| v.get(*k))
}

/// `usesGammaSlider`: the main slider drives the display's gamma ramp.
/// `gamma_main` is the display's `gammaAsMainSliderDisplays` entry.
pub fn uses_gamma_slider(monitor: &Value, gamma_main: Option<&Value>) -> bool {
    truthy(gamma_main)
        && str_field(monitor, "hdr") != Some("active")
        && monitor
            .get("gammaBrightness")
            .is_some_and(|g| to_number(g) >= 0.0)
}

/// A display's `order` for sorting (`monitorSort`): missing or not a number
/// sorts last.
pub fn display_order(monitor: &Value) -> f64 {
    let o = monitor.get("order").map_or(999.0, to_number);
    if o.is_nan() { 999.0 } else { o }
}

/// JavaScript's `Math.round`: halves round up.
pub fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn truthiness() {
        assert!(!truthy(None));
        assert!(!truthy(Some(&json!(0))));
        assert!(!truthy(Some(&json!(""))));
        assert!(truthy(Some(&json!([]))));
        assert!(truthy(Some(&json!(16))));
    }

    #[test]
    fn loose_zero() {
        assert!(loose_eq_zero(Some(&json!(0))));
        assert!(loose_eq_zero(Some(&json!(false))));
        assert!(loose_eq_zero(Some(&json!("0"))));
        assert!(loose_eq_zero(Some(&json!(""))));
        assert!(!loose_eq_zero(None));
        assert!(!loose_eq_zero(Some(&Value::Null)));
        assert!(!loose_eq_zero(Some(&json!(1))));
    }

    #[test]
    fn parse_int_like_javascript() {
        assert_eq!(parse_int("0x12"), Some(18));
        assert_eq!(parse_int("0xD6"), Some(214));
        assert_eq!(parse_int("42abc"), Some(42));
        assert_eq!(parse_int("  -7"), Some(-7));
        assert_eq!(parse_int("x"), None);
    }

    #[test]
    fn numbers() {
        assert_eq!(to_number(&json!("12")), 12.0);
        assert!(number(None).is_nan());
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
    }
}
