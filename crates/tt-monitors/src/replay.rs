//! A [`Hardware`] that plays back the calls of a recorded session
//! (`fixtures/worker/*.json`) and checks the worker makes the same calls,
//! with the same arguments, in the same order.

use crate::hardware::{Hardware, HwError, HwResult};
use serde_json::Value;
use std::collections::VecDeque;

/// One recorded call.
#[derive(Debug, Clone)]
pub struct RecordedCall {
    pub module: String,
    pub function: String,
    pub args: Vec<Value>,
    pub result: Result<Option<Value>, HwError>,
}

impl RecordedCall {
    /// From a recording's `call` event.
    pub fn from_json(call: &Value) -> Option<Self> {
        let result = match call.get("error") {
            Some(e) => Err(HwError {
                message: e
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                win32_code: e.get("win32Code").and_then(Value::as_f64),
            }),
            None => Ok(untag(call.get("result"))),
        };
        Some(Self {
            module: call.get("module")?.as_str()?.to_owned(),
            function: call.get("fn")?.as_str()?.to_owned(),
            args: call
                .get("args")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            result,
        })
    }
}

/// `{"$js": "undefined"}` (and a missing field) is `undefined`.
fn untag(value: Option<&Value>) -> Option<Value> {
    match value {
        None => None,
        Some(v) if v.get("$js").and_then(Value::as_str) == Some("undefined") => None,
        Some(v) => Some(v.clone()),
    }
}

/// Arguments as JSON with `undefined` tagged, for comparing with a recording.
fn tag_args(args: &[Option<Value>]) -> Vec<Value> {
    args.iter()
        .map(|a| {
            a.clone()
                .unwrap_or_else(|| serde_json::json!({ "$js": "undefined" }))
        })
        .collect()
}

/// Two JSON values equal as JavaScript would see them (numbers by value).
pub fn same_json(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_json(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_json(v, w)))
        }
        _ => a == b,
    }
}

/// Plays back recorded calls. Mismatches are collected, not panicked on, so
/// a test can report all of them.
#[derive(Debug, Default)]
pub struct ReplayHardware {
    calls: VecDeque<RecordedCall>,
    /// Calls made so far, for messages.
    pub made: usize,
    /// What went wrong, in order.
    pub mismatches: Vec<String>,
}

impl ReplayHardware {
    pub fn new(calls: Vec<RecordedCall>) -> Self {
        Self {
            calls: calls.into(),
            made: 0,
            mismatches: Vec::new(),
        }
    }

    /// Calls the recording has that the worker never made.
    pub fn remaining(&self) -> &VecDeque<RecordedCall> {
        &self.calls
    }
}

impl Hardware for ReplayHardware {
    fn call(&mut self, module: &str, function: &str, args: &[Option<Value>]) -> HwResult {
        self.made += 1;
        let args = tag_args(args);
        let Some(expected) = self.calls.pop_front() else {
            self.mismatches.push(format!(
                "call #{}: {module}.{function}({}) was not recorded",
                self.made,
                Value::Array(args)
            ));
            return Err(HwError::new("replay: no more recorded calls"));
        };
        let same_args = expected.args.len() == args.len()
            && expected
                .args
                .iter()
                .zip(&args)
                .all(|(e, a)| same_json(e, a));
        if expected.module != module || expected.function != function || !same_args {
            self.mismatches.push(format!(
                "call #{}: made {module}.{function}({}), recorded {}.{}({})",
                self.made,
                Value::Array(args),
                expected.module,
                expected.function,
                Value::Array(expected.args.clone())
            ));
        }
        expected.result
    }
}
