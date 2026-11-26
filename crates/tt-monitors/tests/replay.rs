//! Replays the recorded sessions of the JavaScript worker
//! (fixtures/worker/*.json) through the Rust worker: it must make the same
//! hardware calls, with the same arguments, in the same order, and send the
//! same messages.

use serde_json::Value;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use tt_monitors::replay::{RecordedCall, ReplayHardware, same_json};
use tt_monitors::{Options, VirtualClock, Worker};

fn sessions() -> Vec<PathBuf> {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/worker"
    ));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("fixtures/worker")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
}

/// The first path where two values differ, for the failure message.
fn first_difference(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                match y.get(k) {
                    None => return Some(format!("{at}/{k}: recorded {v}, missing in Rust")),
                    Some(w) => {
                        if let Some(d) = first_difference(v, w, &format!("{at}/{k}")) {
                            return Some(d);
                        }
                    }
                }
            }
            y.keys()
                .find(|k| !x.contains_key(*k))
                .map(|k| format!("{at}/{k}: only in Rust ({})", y[k]))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!(
                    "{at}: recorded {} items, Rust {}",
                    x.len(),
                    y.len()
                ));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (v, w))| first_difference(v, w, &format!("{at}/{i}")))
        }
        _ => (!same_json(a, b)).then(|| format!("{at}: recorded {a}, Rust {b}")),
    }
}

/// Fields that name the implementation, not what it found.
fn strip_implementation(message: &mut Value) {
    if let Some(report) = message.get_mut("report").and_then(Value::as_object_mut) {
        report.remove("ddcciBackend");
        report.remove("ddcciBackendFallbackReason");
    }
}

fn replay(path: &PathBuf) -> Vec<String> {
    let session: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let events = session["events"].as_array().unwrap();
    let calls: Vec<RecordedCall> = events
        .iter()
        .filter_map(|e| e.get("call"))
        .map(|c| RecordedCall::from_json(c).unwrap())
        .collect();
    let inputs: Vec<&Value> = events.iter().filter_map(|e| e.get("in")).collect();
    let mut expected: Vec<Value> = events
        .iter()
        .filter_map(|e| e.get("out"))
        .cloned()
        .collect();

    let dir = std::env::temp_dir().join(format!(
        "tt-monitors-replay-{}-{}",
        std::process::id(),
        path.file_stem().unwrap().to_string_lossy()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    if let Some(files) = session.get("files").and_then(Value::as_object) {
        for (name, text) in files {
            std::fs::write(dir.join(name), text.as_str().unwrap()).unwrap();
        }
    }
    let mut args: Vec<String> = session["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_owned())
        .collect();
    args.push(format!("--datapath={}", dir.display()));

    let sent = Rc::new(RefCell::new(Vec::new()));
    let sink = sent.clone();
    let mut worker = Worker::new(
        ReplayHardware::new(calls),
        VirtualClock::default(),
        &Options::from_args(&args),
        Box::new(move |m| sink.borrow_mut().push(m)),
        Box::new(|_| {}),
    );
    for message in &inputs {
        worker.handle_message(message);
    }
    worker.sentinel_end();
    let hardware = worker.into_hardware();
    let _ = std::fs::remove_dir_all(&dir);

    let mut problems: Vec<String> = hardware.mismatches.iter().take(5).cloned().collect();
    if !hardware.remaining().is_empty() {
        let next = &hardware.remaining()[0];
        problems.push(format!(
            "{} recorded calls never made; next: {}.{}({:?})",
            hardware.remaining().len(),
            next.module,
            next.function,
            next.args
        ));
    }
    let mut got = sent.borrow().clone();
    if got.len() != expected.len() {
        let kinds = |v: &[Value]| {
            v.iter()
                .map(|m| m["type"].as_str().unwrap_or("?").to_owned())
                .collect::<Vec<_>>()
                .join(", ")
        };
        problems.push(format!(
            "recorded {} messages ({}), Rust sent {} ({})",
            expected.len(),
            kinds(&expected),
            got.len(),
            kinds(&got)
        ));
    }
    for (i, (e, g)) in expected.iter_mut().zip(got.iter_mut()).enumerate() {
        strip_implementation(e);
        strip_implementation(g);
        if let Some(d) = first_difference(e, g, "") {
            problems.push(format!("message {i} ({}): {d}", e["type"]));
        }
    }
    problems
}

#[test]
fn recorded_sessions_replay_identically() {
    let files = sessions();
    assert!(!files.is_empty(), "no recordings in fixtures/worker");
    let mut failures = Vec::new();
    for path in &files {
        let problems = replay(path);
        let name = path.file_name().unwrap().to_string_lossy();
        if problems.is_empty() {
            println!("{name}: identical");
        } else {
            failures.push(format!("{name}:\n  {}", problems.join("\n  ")));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} sessions differ:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}
