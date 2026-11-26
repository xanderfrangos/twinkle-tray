//! JavaScript values with JavaScript's sharing rules.
//!
//! `Monitors.js` relies on objects and arrays being shared references: one
//! brightness array sits in the VCP cache, in a display's feature list and
//! in its `brightnessValues` at once, and a write through one is seen
//! through the others. It also relies on `undefined` (a field set to it is
//! left out of every message). Porting it onto plain Rust structs would
//! change what the worker reports. [`Js`] keeps both behaviours, so the
//! port can follow the JavaScript line by line.

use serde_json::{Map, Number, Value};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use tt_settings::js as conv;

pub type Obj = Rc<RefCell<Vec<(String, Js)>>>;
pub type Arr = Rc<RefCell<Vec<Js>>>;

/// A JavaScript value. Cloning an object or array copies the reference.
#[derive(Clone, Debug, Default)]
pub enum Js {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Arr(Arr),
    Obj(Obj),
}

impl From<bool> for Js {
    fn from(b: bool) -> Self {
        Js::Bool(b)
    }
}
impl From<f64> for Js {
    fn from(n: f64) -> Self {
        Js::Num(n)
    }
}
impl From<i32> for Js {
    fn from(n: i32) -> Self {
        Js::Num(f64::from(n))
    }
}
impl From<&str> for Js {
    fn from(s: &str) -> Self {
        Js::Str(s.into())
    }
}
impl From<String> for Js {
    fn from(s: String) -> Self {
        Js::Str(s.into())
    }
}

/// `{ key: value, ... }`, in order.
pub fn obj<const N: usize>(entries: [(&str, Js); N]) -> Js {
    Js::Obj(Rc::new(RefCell::new(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )))
}

/// `[a, b, ...]`.
pub fn arr(items: Vec<Js>) -> Js {
    Js::Arr(Rc::new(RefCell::new(items)))
}

/// A key JavaScript treats as an array index, which object enumeration
/// lists first, in numeric order.
fn index_key(key: &str) -> Option<u32> {
    if key == "0" {
        return Some(0);
    }
    if key.starts_with('0') || key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    key.parse::<u32>().ok().filter(|&n| n < u32::MAX)
}

impl Js {
    pub fn obj() -> Js {
        obj([])
    }

    pub fn is_undefined(&self) -> bool {
        matches!(self, Js::Undefined)
    }

    pub fn is_nullish(&self) -> bool {
        matches!(self, Js::Undefined | Js::Null)
    }

    /// `x?.[key]` and `x[key]` (reading from undefined/null gives undefined;
    /// the callers that must throw check first).
    pub fn get(&self, key: &str) -> Js {
        match self {
            Js::Obj(o) => o
                .borrow()
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_default(),
            Js::Arr(a) => {
                if key == "length" {
                    return Js::Num(a.borrow().len() as f64);
                }
                index_key(key)
                    .and_then(|i| a.borrow().get(i as usize).cloned())
                    .unwrap_or_default()
            }
            Js::Str(s) => {
                if key == "length" {
                    return Js::Num(s.encode_utf16().count() as f64);
                }
                Js::Undefined
            }
            _ => Js::Undefined,
        }
    }

    pub fn at(&self, index: usize) -> Js {
        self.get(&index.to_string())
    }

    /// `x[key] = value` on an object or array. Ignored on primitives, as in
    /// sloppy-mode JavaScript; `Err` where JavaScript throws (undefined/null).
    pub fn set(&self, key: &str, value: impl Into<Js>) -> Result<(), JsThrow> {
        let value = value.into();
        match self {
            Js::Obj(o) => {
                let mut o = o.borrow_mut();
                match o.iter_mut().find(|(k, _)| k == key) {
                    Some(entry) => entry.1 = value,
                    None => o.push((key.to_owned(), value)),
                }
                Ok(())
            }
            Js::Arr(a) => {
                if let Some(i) = index_key(key) {
                    let mut a = a.borrow_mut();
                    let i = i as usize;
                    if i >= a.len() {
                        a.resize(i + 1, Js::Undefined);
                    }
                    a[i] = value;
                }
                Ok(())
            }
            Js::Undefined | Js::Null => Err(JsThrow::new(format!(
                "Cannot set properties of {} (setting '{key}')",
                self.type_name()
            ))),
            _ => Ok(()),
        }
    }

    /// Like [`Js::set`] where the target is known to be an object.
    pub fn put(&self, key: &str, value: impl Into<Js>) {
        let _ = self.set(key, value);
    }

    pub fn delete(&self, key: &str) {
        if let Js::Obj(o) = self {
            o.borrow_mut().retain(|(k, _)| k != key);
        }
    }

    pub fn has(&self, key: &str) -> bool {
        match self {
            Js::Obj(o) => o.borrow().iter().any(|(k, _)| k == key),
            Js::Arr(a) => index_key(key).is_some_and(|i| (i as usize) < a.borrow().len()),
            _ => false,
        }
    }

    /// `Object.keys(x)` / `for (k in x)`: index-like keys first, in order.
    pub fn keys(&self) -> Vec<String> {
        match self {
            Js::Obj(o) => {
                let o = o.borrow();
                let mut indices: Vec<(u32, String)> = o
                    .iter()
                    .filter_map(|(k, _)| index_key(k).map(|i| (i, k.clone())))
                    .collect();
                indices.sort_by_key(|(i, _)| *i);
                let mut keys: Vec<String> = indices.into_iter().map(|(_, k)| k).collect();
                keys.extend(
                    o.iter()
                        .filter(|(k, _)| index_key(k).is_none())
                        .map(|(k, _)| k.clone()),
                );
                keys
            }
            Js::Arr(a) => (0..a.borrow().len()).map(|i| i.to_string()).collect(),
            Js::Str(s) => (0..s.encode_utf16().count())
                .map(|i| i.to_string())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// `Object.values(x)`.
    pub fn values(&self) -> Vec<Js> {
        self.keys().iter().map(|k| self.get(k)).collect()
    }

    /// The items of an array (`for...of`); empty for anything else.
    pub fn items(&self) -> Vec<Js> {
        match self {
            Js::Arr(a) => a.borrow().clone(),
            _ => Vec::new(),
        }
    }

    pub fn push(&self, value: impl Into<Js>) {
        if let Js::Arr(a) = self {
            a.borrow_mut().push(value.into());
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Js::Arr(a) => a.borrow().len(),
            Js::Obj(o) => o.borrow().len(),
            _ => 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Same object or array, or equal primitives (`===`).
    pub fn strict_eq(&self, other: &Js) -> bool {
        match (self, other) {
            (Js::Undefined, Js::Undefined) | (Js::Null, Js::Null) => true,
            (Js::Bool(a), Js::Bool(b)) => a == b,
            (Js::Num(a), Js::Num(b)) => a == b,
            (Js::Str(a), Js::Str(b)) => a == b,
            (Js::Arr(a), Js::Arr(b)) => Rc::ptr_eq(a, b),
            (Js::Obj(a), Js::Obj(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// `==` for the primitive comparisons Monitors.js makes.
    pub fn loose_eq(&self, other: &Js) -> bool {
        match (self, other) {
            (Js::Undefined | Js::Null, Js::Undefined | Js::Null) => true,
            (Js::Undefined | Js::Null, _) | (_, Js::Undefined | Js::Null) => false,
            (Js::Str(a), Js::Str(b)) => a == b,
            (Js::Arr(_) | Js::Obj(_), Js::Arr(_) | Js::Obj(_)) => self.strict_eq(other),
            (Js::Arr(_) | Js::Obj(_), _) => Js::from(self.to_js_string()).loose_eq(other),
            (_, Js::Arr(_) | Js::Obj(_)) => other.loose_eq(self),
            _ => self.to_number() == other.to_number(),
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Js::Undefined | Js::Null => false,
            Js::Bool(b) => *b,
            Js::Num(n) => *n != 0.0 && !n.is_nan(),
            Js::Str(s) => !s.is_empty(),
            Js::Arr(_) | Js::Obj(_) => true,
        }
    }

    /// `Number(x)`, and what arithmetic and `<` do to their operands.
    pub fn to_number(&self) -> f64 {
        match self {
            Js::Undefined => f64::NAN,
            Js::Null => 0.0,
            Js::Bool(b) => f64::from(u8::from(*b)),
            Js::Num(n) => *n,
            Js::Str(s) => conv::string_to_number(s),
            Js::Arr(_) | Js::Obj(_) => conv::string_to_number(&self.to_js_string()),
        }
    }

    /// `String(x)` and template-literal interpolation.
    pub fn to_js_string(&self) -> String {
        match self {
            Js::Undefined => "undefined".into(),
            Js::Null => "null".into(),
            Js::Bool(b) => b.to_string(),
            Js::Num(n) => conv::number_to_string(*n),
            Js::Str(s) => s.to_string(),
            Js::Arr(a) => a
                .borrow()
                .iter()
                .map(|v| {
                    if v.is_nullish() {
                        String::new()
                    } else {
                        v.to_js_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(","),
            Js::Obj(_) => "[object Object]".into(),
        }
    }

    /// `parseInt(x)`.
    pub fn parse_int(&self) -> f64 {
        conv::parse_int_str(&self.to_js_string())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Js::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn is_string(&self) -> bool {
        matches!(self, Js::Str(_))
    }

    pub fn is_number(&self) -> bool {
        matches!(self, Js::Num(_))
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Js::Arr(_))
    }

    fn type_name(&self) -> &'static str {
        match self {
            Js::Undefined => "undefined",
            Js::Null => "null",
            _ => "value",
        }
    }

    /// `Object.assign(target, source)`: copies the source's own properties,
    /// `undefined` ones included, sharing nested objects.
    pub fn assign(&self, source: &Js) {
        for key in source.keys() {
            let _ = self.set(&key, source.get(&key));
        }
    }

    /// `Object.assign({}, x)`.
    pub fn shallow_copy(&self) -> Js {
        let out = Js::obj();
        out.assign(self);
        out
    }

    /// `JSON.parse(JSON.stringify(x))`, or `false` when `x` can't be
    /// stringified (deepCopy's fallback).
    pub fn deep_copy(&self) -> Js {
        match self.to_json() {
            Some(v) => Js::from_json(&v),
            None => Js::Bool(false),
        }
    }

    /// A fresh value from JSON.
    pub fn from_json(value: &Value) -> Js {
        match value {
            Value::Null => Js::Null,
            Value::Bool(b) => Js::Bool(*b),
            Value::Number(n) => Js::Num(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => Js::Str(s.as_str().into()),
            Value::Array(items) => arr(items.iter().map(Js::from_json).collect()),
            Value::Object(map) => Js::Obj(Rc::new(RefCell::new(
                map.iter()
                    .map(|(k, v)| (k.clone(), Js::from_json(v)))
                    .collect(),
            ))),
        }
    }

    /// `JSON.stringify` as a value: undefined object fields are left out,
    /// undefined array items become null, NaN and infinities become null.
    /// `None` for a bare `undefined`.
    pub fn to_json(&self) -> Option<Value> {
        Some(match self {
            Js::Undefined => return None,
            Js::Null => Value::Null,
            Js::Bool(b) => Value::Bool(*b),
            Js::Num(n) => conv::to_json_number(*n),
            Js::Str(s) => Value::String(s.to_string()),
            Js::Arr(a) => Value::Array(
                a.borrow()
                    .iter()
                    .map(|v| v.to_json().unwrap_or(Value::Null))
                    .collect(),
            ),
            Js::Obj(_) => {
                let mut map = Map::new();
                for key in self.keys() {
                    if let Some(v) = self.get(&key).to_json() {
                        map.insert(key, v);
                    }
                }
                Value::Object(map)
            }
        })
    }

    /// `JSON.stringify(x)` as text, for the comparisons Monitors.js makes with it.
    pub fn stringify(&self) -> String {
        self.to_json()
            .map_or_else(|| "undefined".to_owned(), |v| v.to_string())
    }
}

/// A JavaScript exception: its message and, for DDC/CI errors, the Win32
/// code node-ddcci attaches as `win32Code`.
#[derive(Debug, Clone, PartialEq)]
pub struct JsThrow {
    pub message: String,
    pub win32_code: Option<f64>,
}

impl JsThrow {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            win32_code: None,
        }
    }
}

impl std::fmt::Display for JsThrow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// `vcpStr(code)`: `0x` + upper-case hex of `parseInt(code)`.
pub fn vcp_str(code: &Js) -> String {
    let n = code.parse_int();
    if n.is_nan() {
        return "0xNAN".into(); // `NaN.toString(16).toUpperCase()`
    }
    let neg = n < 0.0;
    let mag = n.abs();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let hex = if mag < 9.007_199_254_740_992e15 {
        format!("{:X}", mag as u64)
    } else {
        conv::number_to_string(mag)
    };
    format!("{}0x{hex}", if neg { "-" } else { "" }).replacen("-0x", "0x-", 1)
}

/// Sets that keep insertion order, as `new Set()` does.
#[derive(Debug, Clone, Default)]
pub struct JsSet(Vec<String>);

impl JsSet {
    pub fn add(&mut self, v: impl Into<String>) {
        let v = v.into();
        if !self.0.contains(&v) {
            self.0.push(v);
        }
    }
    pub fn has(&self, v: &str) -> bool {
        self.0.iter().any(|x| x == v)
    }
    pub fn delete(&mut self, v: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|x| x != v);
        self.0.len() != before
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &String> {
        self.0.iter()
    }
    pub fn to_set(&self) -> BTreeSet<String> {
        self.0.iter().cloned().collect()
    }
}

/// A number as a JSON value, for messages built in Rust.
pub fn json_number(n: f64) -> Value {
    Number::from_f64(n).map_or(Value::Null, |_| conv::to_json_number(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrays_are_shared() {
        let values = arr(vec![Js::Num(41.0), Js::Num(100.0)]);
        let features = Js::obj();
        features.put("0x10", values.clone());
        let monitor = obj([("brightnessValues", values.clone())]);
        monitor.get("brightnessValues").put("0", 42.0);
        assert_eq!(features.get("0x10").at(0).to_number(), 42.0);
        let copy = monitor.deep_copy();
        copy.get("brightnessValues").put("0", 1.0);
        assert_eq!(values.at(0).to_number(), 42.0);
    }

    #[test]
    fn undefined_fields_are_left_out() {
        let m = obj([("a", Js::Num(1.0)), ("serial", Js::Null)]);
        m.assign(&obj([("serial", Js::Undefined), ("b", Js::Num(f64::NAN))]));
        assert_eq!(m.to_json().unwrap().to_string(), r#"{"a":1,"b":null}"#);
        assert!(m.has("serial"));
    }

    #[test]
    fn index_keys_come_first() {
        let o = obj([
            ("b", Js::Null),
            ("2", Js::Null),
            ("a", Js::Null),
            ("1", Js::Null),
        ]);
        assert_eq!(o.keys(), ["1", "2", "b", "a"]);
    }

    #[test]
    fn vcp_strings() {
        assert_eq!(vcp_str(&Js::Num(16.0)), "0x10");
        assert_eq!(vcp_str(&Js::from("0x62")), "0x62");
        assert_eq!(vcp_str(&Js::from("214")), "0xD6");
    }
}
