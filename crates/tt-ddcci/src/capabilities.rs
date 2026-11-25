//! Literal port of `parseCapabilitiesString` (`src/modules/node-ddcci/index.js`).
//!
//! The JavaScript works on UTF-16 code units and keeps several quirks; this
//! port keeps them all so a monitor reports exactly the same codes:
//!
//! - No `vcp(` list (any case, whitespace allowed before the parenthesis):
//!   the result is `None` (`false` in JavaScript). A list that is present but
//!   empty gives an empty map.
//! - The last character of the string is never read while looking for the
//!   end of the list, so a list that runs to the end loses its last character.
//! - Spaces and NUL characters are removed; tabs and newlines are not.
//! - A code is any two characters other than `(`, upper-cased, with `0x` in
//!   front. A lone character at the end becomes `0x` + char + `UNDEFINED`,
//!   because JavaScript reads past the end as the string `"undefined"`.
//! - A value is `parseInt("0x" + two characters)`. JavaScript reads as many hex
//!   digits as it can, so `"1)"` is 1 (and the `)` is skipped as part of the
//!   value) and a pair that starts with a non-hex digit is NaN. NaN is `None`.
//! - Nested sub-lists inside a value list are skipped.
//! - A code that appears twice keeps its first position and its last values,
//!   like a JavaScript object key. Order matters: the worker walks the codes in
//!   this order and the settings window lists them in it.

/// A capabilities report: VCP code (`"0x10"`) → values the monitor lists for
/// it. A value of `None` is a pair JavaScript parsed as NaN.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    codes: Vec<(String, Vec<Option<u8>>)>,
}

impl Capabilities {
    /// Codes in the order the report lists them.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[Option<u8>])> {
        self.codes.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    pub fn get(&self, code: &str) -> Option<&[Option<u8>]> {
        self.codes
            .iter()
            .find(|(k, _)| k == code)
            .map(|(_, v)| v.as_slice())
    }

    pub fn len(&self) -> usize {
        self.codes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
    }

    fn insert(&mut self, code: String, values: Vec<Option<u8>>) {
        match self.codes.iter_mut().find(|(k, _)| *k == code) {
            Some(entry) => entry.1 = values,
            None => self.codes.push((code, values)),
        }
    }
}

const OPEN: u16 = b'(' as u16;
const CLOSE: u16 = b')' as u16;

/// JavaScript's `\s` and `String.prototype.trim` whitespace.
fn is_js_space(c: u16) -> bool {
    matches!(
        c,
        0x09..=0x0D
            | 0x20
            | 0xA0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
            | 0xFEFF
    )
}

/// Index just after the first match of `/vcp\s*\(/i`.
fn find_vcp_list(s: &[u16]) -> Option<usize> {
    let lower = |c: u16| {
        if (b'A' as u16..=b'Z' as u16).contains(&c) {
            c + 32
        } else {
            c
        }
    };
    (0..s.len().saturating_sub(2)).find_map(|i| {
        if lower(s[i]) != b'v' as u16
            || lower(s[i + 1]) != b'c' as u16
            || lower(s[i + 2]) != b'p' as u16
        {
            return None;
        }
        let mut j = i + 3;
        while j < s.len() && is_js_space(s[j]) {
            j += 1;
        }
        (j < s.len() && s[j] == OPEN).then_some(j + 1)
    })
}

fn hex_digit(c: u16) -> Option<u8> {
    char::from_u32(u32::from(c))?.to_digit(16).map(|d| d as u8)
}

/// `parseInt("0x" + a + b)` where `b` may be past the end (`"undefined"`,
/// whose first letter is not a hex digit).
fn parse_pair(a: u16, b: Option<u16>) -> Option<u8> {
    let high = hex_digit(a)?;
    match b.and_then(hex_digit) {
        Some(low) => Some(high * 16 + low),
        None => Some(high),
    }
}

/// Parses a DDC/CI capabilities string. `None` when it has no `vcp(` list.
pub fn parse_capabilities(report: &str) -> Option<Capabilities> {
    let report: Vec<u16> = report.encode_utf16().collect();
    let mut position = find_vcp_list(&report)?;

    // Collect the list, stopping at its closing parenthesis.
    let mut layers = 1;
    let mut list = Vec::new();
    while layers > 0 && position + 1 < report.len() {
        let c = report[position];
        if c == OPEN {
            layers += 1;
        } else if c == CLOSE {
            layers -= 1;
            if layers <= 0 {
                break;
            }
        }
        list.push(c);
        position += 1;
    }

    // replaceAll('\0', '').replaceAll(' ', '').trim()
    list.retain(|&c| c != 0 && c != b' ' as u16);
    let start = list
        .iter()
        .position(|&c| !is_js_space(c))
        .unwrap_or(list.len());
    let end = list
        .iter()
        .rposition(|&c| !is_js_space(c))
        .map_or(start, |i| i + 1);
    let out = &list[start..end];

    let mut result = Capabilities::default();
    let mut pos = 0;
    while pos < out.len() {
        let cur = out[pos];
        pos += 1;
        if cur == OPEN {
            continue;
        }

        let mut code = String::from_utf16_lossy(&[cur]);
        match out.get(pos) {
            Some(&c) => code.push_str(&String::from_utf16_lossy(&[c])),
            None => code.push_str("undefined"),
        }
        pos += 1;

        let mut values = Vec::new();
        if out.get(pos) == Some(&OPEN) {
            pos += 1;
            while pos < out.len() && out[pos] != CLOSE {
                if out[pos] == OPEN {
                    // A nested sub-list: skip it.
                    pos += 1;
                    let mut depth = 1;
                    while depth > 0 && pos < out.len() {
                        if out[pos] == OPEN {
                            depth += 1;
                        } else if out[pos] == CLOSE {
                            depth -= 1;
                        }
                        pos += 1;
                    }
                } else {
                    values.push(parse_pair(out[pos], out.get(pos + 1).copied()));
                    pos += 2;
                }
            }
            pos += 1;
        }
        result.insert(format!("0x{}", code.to_uppercase()), values);
    }
    Some(result)
}
