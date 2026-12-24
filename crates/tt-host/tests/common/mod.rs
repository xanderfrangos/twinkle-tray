//! A fake worker and platform for driving the core with paused time.
//!
//! The fake worker answers the host's messages the way the real one does,
//! after delays the test chooses, and can be told to crash, hang or drop
//! replies. Everything the host sends to the worker and to the windows is
//! recorded with the (virtual) time it was sent.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use tt_host::platform::{ChildProcess, EventSink, Platform, ProcessEvent};
use tt_host::{App, Options};
use tt_jsval::Js;

mod automation;
mod events;
mod shell;
pub use automation::FakeAutomation;
pub use events::FakeEvents;
pub use shell::FakeShell;

/// Run a test body on a paused current-thread runtime inside a `LocalSet`.
pub fn run<F: Future<Output = ()>>(f: impl FnOnce() -> F) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&rt, f());
}

/// Let virtual time pass, running everything due meanwhile.
pub async fn advance(ms: u64) {
    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
}

/// How the fake worker behaves. Delays are in milliseconds.
#[derive(Clone)]
pub struct Script {
    pub ready_after: Option<u64>,
    pub refresh_after: u64,
    pub enrich_after: Option<u64>,
    pub known_brightness_after: Option<u64>,
    pub vcp_after: Option<u64>,
    /// Whether refresh replies say a capabilities scan can follow.
    pub can_enrich: bool,
    /// The monitors the worker reports.
    pub monitors: Value,
    /// Ids `readKnownBrightness` reports as unreadable.
    pub unreadable: Vec<String>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            ready_after: Some(10),
            refresh_after: 50,
            enrich_after: Some(100),
            known_brightness_after: Some(20),
            vcp_after: Some(20),
            can_enrich: false,
            monitors: monitors(&[("UID1", 50.0)]),
            unreadable: Vec::new(),
        }
    }
}

/// A DDC/CI monitor as the worker reports it, keyed by `hwid[2]`.
pub fn monitor(uid: &str, brightness: f64) -> Value {
    let id = format!("\\\\?\\DISPLAY#GBT2729#{uid}");
    json!({
        "id": id,
        "key": uid,
        "num": 0,
        "name": "G27Q",
        "type": "ddcci",
        "min": 0,
        "max": 100,
        "brightness": brightness,
        "brightnessMax": 100,
        "brightnessRaw": brightness,
        "brightnessType": 16,
        "hwid": ["\\\\?\\DISPLAY", "GBT2729", uid],
        "hdr": "unsupported",
        "features": { "0x10": [brightness, 100], "0x12": [50, 100] },
        "order": 0
    })
}

pub fn monitors(list: &[(&str, f64)]) -> Value {
    let mut map = serde_json::Map::new();
    for (uid, b) in list {
        map.insert((*uid).to_owned(), monitor(uid, *b));
    }
    Value::Object(map)
}

/// The id `monitor(uid, _)` has.
pub fn id(uid: &str) -> String {
    format!("\\\\?\\DISPLAY#GBT2729#{uid}")
}

#[derive(Debug, Clone)]
pub struct Sent {
    pub at: u64,
    pub worker: usize,
    pub message: Value,
}

#[derive(Default)]
pub struct Recorder {
    pub to_worker: RefCell<Vec<Sent>>,
    pub to_windows: RefCell<Vec<(u64, String, Value)>>,
    pub dialogs: RefCell<Vec<(u64, String)>>,
    pub spawns: RefCell<Vec<u64>>,
    pub kills: RefCell<Vec<(u64, usize)>>,
    pub gamma_restores: RefCell<Vec<String>>,
    pub probes: Cell<usize>,
    /// When the WMI probe was killed.
    pub probe_kills: RefCell<Vec<u64>>,
    /// Worker kills (`kill:<worker>`) and gamma restores (`gamma:<path>`),
    /// in the order they happened.
    pub log: RefCell<Vec<String>>,
}

pub struct FakePlatform {
    pub script: RefCell<Script>,
    pub rec: Rc<Recorder>,
    pub start: tokio::time::Instant,
    pub workers: RefCell<Vec<Rc<FakeWorker>>>,
    /// Whether the WMI probe reports success.
    pub wmi_ok: Cell<bool>,
    /// The WMI probe never answers and stays connected until killed.
    pub probe_hangs: Cell<bool>,
    /// Like the real worker: a refresh reply that allows a capabilities scan
    /// marks its monitors `featuresPending`, and the scan's reply clears it.
    pub mark_features_pending: Cell<bool>,
    /// The events platform (UDP, tray and flyout hooks).
    pub events: FakeEvents,
    /// The automation platform (idle, sensors, hotkeys, the overlay).
    pub automation: FakeAutomation,
    /// The shell platform (tray, theme, start-up, network, dialogs).
    pub shell: FakeShell,
}

impl FakePlatform {
    pub fn new(script: Script) -> Rc<Self> {
        Rc::new(Self {
            script: RefCell::new(script),
            rec: Rc::new(Recorder::default()),
            start: tokio::time::Instant::now(),
            workers: RefCell::new(Vec::new()),
            wmi_ok: Cell::new(false),
            probe_hangs: Cell::new(false),
            mark_features_pending: Cell::new(false),
            events: FakeEvents::default(),
            automation: FakeAutomation::default(),
            shell: FakeShell::default(),
        })
    }

    pub fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// The current (last started) fake worker.
    pub fn worker(&self) -> Rc<FakeWorker> {
        self.workers
            .borrow()
            .last()
            .cloned()
            .expect("a worker was started")
    }

    /// Messages of this type sent to any worker.
    pub fn sent(&self, kind: &str) -> Vec<Sent> {
        self.rec
            .to_worker
            .borrow()
            .iter()
            .filter(|s| s.message["type"] == kind)
            .cloned()
            .collect()
    }

    pub fn window_messages(&self, channel: &str) -> Vec<Value> {
        self.rec
            .to_windows
            .borrow()
            .iter()
            .filter(|(_, c, _)| c == channel)
            .map(|(_, _, v)| v.clone())
            .collect()
    }

    pub fn clear(&self) {
        self.rec.to_worker.borrow_mut().clear();
        self.rec.to_windows.borrow_mut().clear();
    }
}

pub struct FakeWorker {
    pub index: usize,
    sink: EventSink,
    platform: std::rc::Weak<FakePlatform>,
    connected: Cell<bool>,
    exit_code: Cell<Option<i32>>,
    signal: RefCell<Option<String>>,
    /// Stop answering (a hung driver call).
    pub hung: Cell<bool>,
}

impl FakeWorker {
    fn script(&self) -> Script {
        self.platform.upgrade().unwrap().script.borrow().clone()
    }

    fn reply_after(self: &Rc<Self>, ms: u64, message: Value) {
        let me = self.clone();
        tokio::task::spawn_local(async move {
            advance(ms).await;
            if me.connected.get() && !me.hung.get() {
                (me.sink)(ProcessEvent::Message(Js::from_json(&message)));
            }
        });
    }

    /// The process ends on its own (a crash).
    pub fn crash(&self, code: i32) {
        if !self.connected.get() {
            return;
        }
        self.connected.set(false);
        self.exit_code.set(Some(code));
        (self.sink)(ProcessEvent::Exit {
            code: Some(code),
            signal: None,
        });
    }

    pub fn is_connected(&self) -> bool {
        self.connected.get()
    }

    /// The process is ended by a signal from outside (no exit code). With
    /// `emit` false, the exit event hasn't been delivered yet.
    pub fn exit_by_signal(&self, signal: &str, emit: bool) {
        if !self.connected.get() {
            return;
        }
        self.connected.set(false);
        *self.signal.borrow_mut() = Some(signal.to_owned());
        if emit {
            (self.sink)(ProcessEvent::Exit {
                code: None,
                signal: Some(signal.to_owned()),
            });
        }
    }

    fn features_pending(&self, monitors: &Value, pending: bool) -> Value {
        let mut monitors = monitors.clone();
        let mark = self
            .platform
            .upgrade()
            .is_some_and(|p| p.mark_features_pending.get());
        if mark && let Some(map) = monitors.as_object_mut() {
            for m in map.values_mut() {
                m["featuresPending"] = json!(pending);
            }
        }
        monitors
    }

    fn handle(self: &Rc<Self>, message: &Value) {
        let script = self.script();
        let kind = message["type"].as_str().unwrap_or_default();
        match kind {
            "refreshMonitors" => self.reply_after(
                script.refresh_after,
                json!({
                    "type": "refreshMonitors",
                    "monitors": self.features_pending(&script.monitors, script.can_enrich),
                    "generation": message["generation"],
                    "canEnrichCapabilities": script.can_enrich,
                }),
            ),
            "enrichMonitorCapabilities" => {
                if let Some(ms) = script.enrich_after {
                    self.reply_after(
                        ms,
                        json!({
                            "type": "monitorsEnriched",
                            "monitors": self.features_pending(&script.monitors, false),
                            "generation": message["generation"],
                        }),
                    );
                }
            }
            "readKnownBrightness" => {
                if let Some(ms) = script.known_brightness_after {
                    let mut brightness = serde_json::Map::new();
                    for m in script.monitors.as_object().unwrap().values() {
                        if !script
                            .unreadable
                            .contains(&m["id"].as_str().unwrap().to_owned())
                        {
                            brightness.insert(
                                m["id"].as_str().unwrap().to_owned(),
                                json!({ "brightness": m["brightness"], "brightnessRaw": m["brightnessRaw"] }),
                            );
                        }
                    }
                    self.reply_after(
                        ms,
                        json!({
                            "type": "knownBrightness",
                            "brightness": brightness,
                            "unreadable": script.unreadable,
                            "requestId": message["requestId"],
                        }),
                    );
                }
            }
            "getReport" => self.reply_after(
                20,
                json!({ "type": "getReport", "report": { "monitors": script.monitors, "note": "fake" } }),
            ),
            "getVCP" => {
                if let Some(ms) = script.vcp_after {
                    self.reply_after(
                        ms,
                        json!({
                            "type": format!("getVCP::{}::{}", message["monitor"].as_str().unwrap_or_default(), message["code"]),
                            "monitor": message["monitor"],
                            "code": message["code"],
                            "value": [40, 100],
                        }),
                    );
                }
            }
            _ => {}
        }
    }
}

struct Child(Rc<FakeWorker>);

impl ChildProcess for Child {
    fn send(&self, message: &Js) -> bool {
        let w = &self.0;
        if !w.connected.get() {
            return false;
        }
        let value = message.to_json().unwrap_or(Value::Null);
        let platform = w.platform.upgrade().unwrap();
        platform.rec.to_worker.borrow_mut().push(Sent {
            at: platform.now(),
            worker: w.index,
            message: value.clone(),
        });
        if !w.hung.get() {
            w.handle(&value);
        }
        true
    }

    fn kill(&self) -> bool {
        let w = self.0.clone();
        if !w.connected.get() {
            return false;
        }
        let platform = w.platform.upgrade().unwrap();
        platform
            .rec
            .kills
            .borrow_mut()
            .push((platform.now(), w.index));
        platform
            .rec
            .log
            .borrow_mut()
            .push(format!("kill:{}", w.index));
        w.connected.set(false);
        *w.signal.borrow_mut() = Some("SIGTERM".into());
        tokio::task::spawn_local(async move {
            tokio::task::yield_now().await;
            (w.sink)(ProcessEvent::Exit {
                code: None,
                signal: Some("SIGTERM".into()),
            });
        });
        true
    }

    fn connected(&self) -> bool {
        self.0.connected.get()
    }

    fn exit_code(&self) -> Option<i32> {
        self.0.exit_code.get()
    }

    fn signal_code(&self) -> Option<String> {
        self.0.signal.borrow().clone()
    }
}

/// The WMI probe: reports ready, then ok or failed (or nothing, while
/// `probe_hangs`).
struct Probe {
    connected: Cell<bool>,
    platform: Rc<FakePlatform>,
}

impl ChildProcess for Probe {
    fn send(&self, _message: &Js) -> bool {
        false
    }
    fn kill(&self) -> bool {
        if self.connected.replace(false) {
            let p = &self.platform;
            p.rec.probe_kills.borrow_mut().push(p.now());
        }
        true
    }
    fn connected(&self) -> bool {
        self.connected.get()
    }
    fn exit_code(&self) -> Option<i32> {
        Some(0)
    }
    fn signal_code(&self) -> Option<String> {
        None
    }
}

/// The platform the app holds: a handle on the shared fake.
pub struct Handle(pub Rc<FakePlatform>);

impl std::ops::Deref for Handle {
    type Target = Rc<FakePlatform>;
    fn deref(&self) -> &Rc<FakePlatform> {
        &self.0
    }
}

impl Platform for Handle {
    fn events(&self) -> Option<&dyn tt_host::events::EventsPlatform> {
        Some(&self.0.events)
    }

    fn automation(&self) -> Option<&dyn tt_host::automation::AutomationPlatform> {
        Some(&self.0.automation)
    }

    fn shell(&self) -> Option<&dyn tt_host::shell::ShellPlatform> {
        Some(&self.0.shell)
    }

    fn has_tray(&self) -> bool {
        self.0.shell.has_tray.get()
    }

    fn set_tray_tooltip(&self, text: &str) {
        self.0.shell.tooltips.borrow_mut().push(text.to_owned());
    }

    fn spawn_worker(
        &self,
        _args: &[String],
        sink: EventSink,
    ) -> Result<Box<dyn ChildProcess>, String> {
        let index = self.workers.borrow().len();
        let worker = Rc::new(FakeWorker {
            index,
            sink,
            platform: Rc::downgrade(&self.0),
            connected: Cell::new(true),
            exit_code: Cell::new(None),
            signal: RefCell::new(None),
            hung: Cell::new(false),
        });
        self.rec.spawns.borrow_mut().push(self.now());
        self.workers.borrow_mut().push(worker.clone());
        if let Some(ms) = self.script.borrow().ready_after {
            worker.reply_after(ms, json!({ "type": "ready" }));
        }
        Ok(Box::new(Child(worker)))
    }

    fn spawn_wmi_probe(&self, sink: EventSink) -> Result<Box<dyn ChildProcess>, String> {
        self.rec.probes.set(self.rec.probes.get() + 1);
        let ok = self.wmi_ok.get();
        let hangs = self.probe_hangs.get();
        tokio::task::spawn_local(async move {
            advance(5).await;
            sink(ProcessEvent::Message(Js::from_json(
                &json!({ "type": "ready" }),
            )));
            if !hangs {
                sink(ProcessEvent::Message(Js::from_json(
                    &json!({ "type": if ok { "ok" } else { "failed" } }),
                )));
            }
        });
        Ok(Box::new(Probe {
            connected: Cell::new(hangs),
            platform: self.0.clone(),
        }))
    }

    fn send_to_all_windows(&self, channel: &str, data: &Js) {
        self.rec.to_windows.borrow_mut().push((
            self.now(),
            channel.to_owned(),
            data.to_json().unwrap_or(Value::Null),
        ));
    }

    fn show_message_box(&self, _title: &str, _message: &str, detail: &str) {
        self.rec
            .dialogs
            .borrow_mut()
            .push((self.now(), detail.to_owned()));
    }

    fn set_gamma_ramp(&self, path: &str, _level: f64) -> bool {
        self.rec.gamma_restores.borrow_mut().push(path.to_owned());
        self.rec.log.borrow_mut().push(format!("gamma:{path}"));
        true
    }
}

/// A host on a fake platform, with settings and files in a fresh folder.
pub struct Harness {
    pub app: Rc<App>,
    pub platform: Rc<FakePlatform>,
    pub dir: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Unique across the test threads (`rt::next_id` counts per thread).
static NEXT_DIR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn harness(script: Script, settings: Value) -> Harness {
    harness_with(script, settings, |_| {})
}

/// [`harness`] with the options changed first (such as `is_dev`).
pub fn harness_with(
    script: Script,
    settings: Value,
    configure: impl FnOnce(&mut Options),
) -> Harness {
    let dir = std::env::temp_dir().join(format!(
        "tt-host-test-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let platform = FakePlatform::new(script);
    let mut env = tt_settings::Env {
        is_dev: false,
        app_version: "1.18.0".into(),
        app_build: None,
        is_really_win11: true,
        new_uuid: Box::new(|| "test-uuid".into()),
    };
    let (live, _) = tt_host::settings::load_settings(&dir.join("settings.json"), &mut env);
    live.assign(&Js::from_json(&settings));
    let mut opts = Options {
        config_dir: dir.clone(),
        user_data_dir: dir.clone(),
        app_path: dir.clone(),
        is_dev: false,
        app_version: "1.18.0".into(),
        app_build: None,
        monitor_rules: json!({ "ddcBrightnessCodes": {}, "skipReapply": [] }),
        localization_dir: dir.clone(),
        is_really_win11: true,
    };
    configure(&mut opts);
    let app = App::new(
        Rc::new(Handle(platform.clone())),
        opts,
        live,
        1_700_000_000_000.0,
    );
    Harness { app, platform, dir }
}

/// Start the host and let its first refresh finish.
pub async fn started(h: &Harness) {
    h.app.on_ready().await;
    advance(1000).await;
}
