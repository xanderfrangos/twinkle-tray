//! What the core needs from the outside: the worker process and everything
//! with a window or a Windows API behind it. `tt-app` implements it for real;
//! the tests implement it with fakes.
//!
//! Every method with a default body is something the headless host can do
//! without (the tray, the windows, dialogs). Phase 5 fills them in; the
//! shell's services are [`crate::shell::ShellPlatform`].

use crate::emitter::Emitter;
use std::rc::Rc;
use tt_jsval::{Js, obj};

/// What a child process reports, as Node's `ChildProcess` events.
#[derive(Debug, Clone)]
pub enum ProcessEvent {
    /// A message from the child (`"message"`).
    Message(Js),
    /// The process couldn't be started, or a message couldn't be sent
    /// (`"error"`).
    Error(String),
    /// The process ended (`"exit"`, then `"close"`). A process ended by
    /// [`ChildProcess::kill`] reports `killed` and no code.
    Exit { code: Option<i32>, killed: bool },
}

/// Where a child process delivers its events. Always called on the core
/// thread, never from inside [`Platform::spawn_worker`] itself.
pub type EventSink = Rc<dyn Fn(ProcessEvent)>;

/// A running child: the parts of Node's `ChildProcess` the core uses.
pub trait ChildProcess {
    /// `child.send(message)`: serializes the value now, so later changes to
    /// it don't travel. Returns false if it couldn't be sent.
    fn send(&self, message: &Js) -> bool;
    /// `child.kill()`: returns whether the signal was delivered.
    fn kill(&self) -> bool;
    /// `child.connected`: messages can still be exchanged.
    fn connected(&self) -> bool;
    /// The process has ended (Node's `exitCode` or `signalCode` is set).
    fn exited(&self) -> bool;
}

/// The host's side effects outside its own state.
pub trait Platform {
    /// Start the monitor worker with these arguments. Events go to `sink`.
    fn spawn_worker(
        &self,
        args: &[String],
        sink: EventSink,
    ) -> Result<Box<dyn ChildProcess>, String>;

    /// Start the WMI probe (`doWMIBridgeTest`): a throwaway process that
    /// sends `{type: "ready"}`, then `{type: "ok"}` or `{type: "failed"}`.
    fn spawn_wmi_probe(&self, sink: EventSink) -> Result<Box<dyn ChildProcess>, String>;

    /// `sendToAllWindows(channel, data)`.
    fn send_to_all_windows(&self, _channel: &str, _data: &Js) {}

    /// Whether the tray icon exists (`if (tray)`).
    fn has_tray(&self) -> bool {
        false
    }

    /// `tray.setToolTip(text)`.
    fn set_tray_tooltip(&self, _text: &str) {}

    /// `DisplayBrightness.setBrightness(path, level)`: the gamma ramp of one
    /// display, set by the host itself (on quit, while the worker is gone).
    fn set_gamma_ramp(&self, _path: &str, _level: f64) -> bool {
        false
    }

    /// The "turn off displays" broadcast (`SC_MONITORPOWER` to every window).
    fn turn_off_displays(&self) {}

    /// The system clock in milliseconds since the Unix epoch, for the time of
    /// day. `None` (the default, and the tests) uses [`crate::App::now`].
    fn wall_clock_ms(&self) -> Option<f64> {
        None
    }

    /// `app.getLocale()`.
    fn locale(&self) -> String {
        "en-US".into()
    }

    /// `logger.setLoggingEnabled(enabled)`.
    fn set_logging_enabled(&self, _enabled: bool) {}

    /// Services for automation (`crate::automation`).
    fn automation(&self) -> Option<&dyn crate::automation::AutomationPlatform> {
        None
    }

    /// Services for events and the outside interfaces (`crate::events`).
    fn events(&self) -> Option<&dyn crate::events::EventsPlatform> {
        None
    }

    /// Services for the tray, theme, start-up entry, updates and the usage
    /// ping (`crate::shell`).
    fn shell(&self) -> Option<&dyn crate::shell::ShellPlatform> {
        None
    }
}

/// A started worker: the child process and its events. JavaScript compares
/// these with `===`, so they live behind `Rc` and compare by pointer.
pub struct Thread {
    pub process: Box<dyn ChildProcess>,
    pub events: Rc<Emitter>,
}

impl Thread {
    /// Start a child through `start`, wiring its events to a new emitter.
    /// A child that fails to start becomes one that reports an error and an
    /// exit, as `fork` does.
    pub fn start(
        start: impl FnOnce(EventSink) -> Result<Box<dyn ChildProcess>, String>,
    ) -> Rc<Thread> {
        let events = Rc::new(Emitter::default());
        let emit = events.clone();
        let sink: EventSink = Rc::new(move |event| match event {
            ProcessEvent::Message(message) => {
                emit.emit("message", &message);
            }
            ProcessEvent::Error(error) => {
                emit.emit("error", &Js::from(error));
            }
            ProcessEvent::Exit { code, killed } => {
                let info = obj([
                    ("code", code.map_or(Js::Null, Js::from)),
                    ("killed", killed.into()),
                ]);
                emit.emit("exit", &info);
                emit.emit("close", &info);
            }
        });
        let process = match start(sink.clone()) {
            Ok(process) => process,
            Err(error) => {
                let process = Box::new(FailedProcess);
                crate::rt::set_timeout(0.0, move || {
                    sink(ProcessEvent::Error(error));
                    sink(ProcessEvent::Exit {
                        code: Some(-2),
                        killed: false,
                    });
                });
                process
            }
        };
        Rc::new(Thread { process, events })
    }

    /// `thread.connected && thread.exitCode === null`.
    pub fn alive(&self) -> bool {
        self.process.connected() && !self.process.exited()
    }

    /// `monitorThreadHasExited`.
    pub fn has_exited(&self) -> bool {
        self.process.exited()
    }

    /// How the process ended, from an `"exit"` event's info, for the log:
    /// `code: 1` or `killed`.
    pub fn exit_text(info: &Js) -> String {
        if info.get("killed").truthy() {
            "killed".to_owned()
        } else {
            format!("code: {}", info.get("code").to_js_string())
        }
    }

    pub fn send(&self, message: &Js) -> bool {
        self.process.send(message)
    }
}

/// A child that never started.
struct FailedProcess;

impl ChildProcess for FailedProcess {
    fn send(&self, _message: &Js) -> bool {
        false
    }
    fn kill(&self) -> bool {
        false
    }
    fn connected(&self) -> bool {
        false
    }
    fn exited(&self) -> bool {
        true
    }
}
