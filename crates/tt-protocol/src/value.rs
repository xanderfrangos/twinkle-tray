//! Small types that carry JavaScript's JSON habits into Rust, so messages
//! round-trip exactly: numbers that print without `.0`, fields that can be
//! missing or `null`, `false` in place of a value, and objects whose key
//! order matters.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{self, DeserializeOwned, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// A JavaScript number. It prints the way `JSON.stringify` does: whole
/// numbers without a decimal point, and `NaN` or `Infinity` as `null`.
/// `null` reads back as `NaN`, which is what a `NaN` sent from JS became.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Num(pub f64);

impl Num {
    pub fn get(self) -> f64 {
        self.0
    }

    /// The value as an integer, if it is a whole number.
    pub fn as_i64(self) -> Option<i64> {
        (self.0.is_finite() && self.0.fract() == 0.0 && self.0.abs() < MAX_SAFE)
            .then_some(self.0 as i64)
    }
}

/// 2^53: above this, whole numbers lose precision as f64.
const MAX_SAFE: f64 = 9_007_199_254_740_992.0;

impl From<f64> for Num {
    fn from(v: f64) -> Self {
        Num(v)
    }
}

impl From<i64> for Num {
    fn from(v: i64) -> Self {
        Num(v as f64)
    }
}

impl From<Num> for f64 {
    fn from(v: Num) -> Self {
        v.0
    }
}

impl fmt::Display for Num {
    /// Formats like JavaScript's `String(number)` for ordinary values.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_i64() {
            Some(i) => write!(f, "{i}"),
            None if self.0.is_nan() => f.write_str("NaN"),
            None if self.0.is_infinite() => f.write_str(if self.0 > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            }),
            None => write!(f, "{}", self.0),
        }
    }
}

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.as_i64() {
            Some(i) if i >= 0 => s.serialize_u64(i as u64),
            Some(i) => s.serialize_i64(i),
            None if self.0.is_finite() => s.serialize_f64(self.0),
            None => s.serialize_unit(),
        }
    }
}

impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Num(Option::<f64>::deserialize(d)?.unwrap_or(f64::NAN)))
    }
}

/// A field that JavaScript may leave out (`undefined`) or set to `null`.
/// Use with `#[serde(default, skip_serializing_if = "Maybe::is_absent")]`
/// so a missing field stays missing and a `null` stays `null`.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Maybe<T> {
    #[default]
    Absent,
    Null,
    Some(T),
}

impl<T> Maybe<T> {
    pub fn is_absent(&self) -> bool {
        matches!(self, Maybe::Absent)
    }

    pub fn as_option(&self) -> Option<&T> {
        match self {
            Maybe::Some(v) => Some(v),
            _ => None,
        }
    }

    pub fn into_option(self) -> Option<T> {
        match self {
            Maybe::Some(v) => Some(v),
            _ => None,
        }
    }
}

impl<T> From<T> for Maybe<T> {
    fn from(v: T) -> Self {
        Maybe::Some(v)
    }
}

impl<T: Serialize> Serialize for Maybe<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Maybe::Some(v) => v.serialize(s),
            Maybe::Absent | Maybe::Null => s.serialize_unit(),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Maybe<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(d)? {
            Some(v) => Maybe::Some(v),
            None => Maybe::Null,
        })
    }
}

/// A value or `false`, a common JavaScript stand-in for "nothing"
/// (`latestVersion`, `lastTheme`, a failed enrichment's `monitors`).
#[derive(Debug, Clone, PartialEq)]
pub enum OrFalse<T> {
    False,
    Some(T),
}

impl<T> OrFalse<T> {
    pub fn as_option(&self) -> Option<&T> {
        match self {
            OrFalse::Some(v) => Some(v),
            OrFalse::False => None,
        }
    }
}

impl<T: Serialize> Serialize for OrFalse<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            OrFalse::Some(v) => v.serialize(s),
            OrFalse::False => s.serialize_bool(false),
        }
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for OrFalse<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if value == Value::Bool(false) {
            return Ok(OrFalse::False);
        }
        serde_json::from_value(value)
            .map(OrFalse::Some)
            .map_err(de::Error::custom)
    }
}

/// A JSON object read into a list, so key order survives a round trip
/// (monitors keyed by id, features keyed by VCP code).
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectMap<V>(pub Vec<(String, V)>);

impl<V> Default for ObjectMap<V> {
    fn default() -> Self {
        ObjectMap(Vec::new())
    }
}

impl<V> ObjectMap<V> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Sets a key, keeping its place if it already exists (like a JS object).
    pub fn insert(&mut self, key: impl Into<String>, value: V) {
        let key = key.into();
        match self.get_mut(&key) {
            Some(slot) => *slot = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &V)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(k, _)| k.as_str())
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }
}

impl<K: Into<String>, V> FromIterator<(K, V)> for ObjectMap<V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        let mut map = ObjectMap::new();
        for (k, v) in iter {
            map.insert(k, v);
        }
        map
    }
}

impl<V: Serialize> Serialize for ObjectMap<V> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for ObjectMap<V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct MapVisitor<V>(PhantomData<V>);

        impl<'de, V: Deserialize<'de>> Visitor<'de> for MapVisitor<V> {
            type Value = ObjectMap<V>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut map = ObjectMap::new();
                while let Some((k, v)) = access.next_entry::<String, V>()? {
                    // A repeated key keeps its first place and its last value, like JSON.parse
                    map.insert(k, v);
                }
                Ok(map)
            }
        }

        d.deserialize_map(MapVisitor(PhantomData))
    }
}

/// A number or a string, for fields the JS reads with `parseInt` or `* 1`
/// and so accepts either way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NumOrString {
    Num(Num),
    String(String),
}

impl NumOrString {
    /// The value the way JavaScript's `parseInt` would read it.
    pub fn parse_int(&self) -> Option<i64> {
        match self {
            NumOrString::Num(n) => n.0.is_finite().then(|| n.0.trunc() as i64),
            NumOrString::String(s) => parse_int(s),
        }
    }
}

/// JavaScript's `parseInt(s)` for base 10 and `0x` prefixes: leading
/// whitespace and sign, then as many digits as there are.
pub fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim_start();
    let (negative, s) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let (radix, digits) = if s.len() > 1 && (s.starts_with("0x") || s.starts_with("0X")) {
        (16, &s[2..])
    } else {
        (10, s)
    };
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let value = i64::from_str_radix(&digits[..end], radix).ok()?;
    Some(if negative { -value } else { value })
}
