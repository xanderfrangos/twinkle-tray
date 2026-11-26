//! Helpers for the child-process tests.

#![allow(dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tt_host::platform::{EventSink, ProcessEvent};

/// The app executable cargo built for these tests.
pub const EXE: &str = env!("CARGO_BIN_EXE_twinkle-tray");

pub fn exe() -> &'static Path {
    Path::new(EXE)
}

/// Run `f` on a current-thread runtime inside a `LocalSet`, as the host does.
pub fn run_local<F: Future>(f: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&rt, f)
}

/// A sink that records every event.
pub fn recorder() -> (EventSink, Rc<RefCell<Vec<ProcessEvent>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let events2 = events.clone();
    let sink: EventSink = Rc::new(move |event| events2.borrow_mut().push(event));
    (sink, events)
}

/// Wait until an event matches, and return its index.
pub async fn wait_for(
    events: &Rc<RefCell<Vec<ProcessEvent>>>,
    what: &str,
    timeout: Duration,
    matches: impl Fn(&ProcessEvent) -> bool,
) -> usize {
    let started = std::time::Instant::now();
    loop {
        if let Some(i) = events.borrow().iter().position(&matches) {
            return i;
        }
        assert!(
            started.elapsed() < timeout,
            "timed out waiting for {what}; got {:?}",
            events.borrow()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A message event of this `type`.
pub fn message_of(kind: &str) -> impl Fn(&ProcessEvent) -> bool + '_ {
    move |event| matches!(event, ProcessEvent::Message(m) if m.get("type").as_str() == Some(kind))
}

/// A fresh temp directory, removed on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tt-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// The text of the one session log under `logs`.
    pub fn session_log(&self) -> String {
        let logs = self.0.join("logs");
        let entry = std::fs::read_dir(&logs)
            .unwrap()
            .next()
            .expect("a session log")
            .unwrap();
        std::fs::read_to_string(entry.path()).unwrap()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
