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
    /// [`ChildProcess::kill`] reports the signal `SIGTERM` and no code, as
    /// Node does on Windows.
    Exit {
        code: Option<i32>,
        signal: Option<String>,
    },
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
    /// `child.exitCode`.
    fn exit_code(&self) -> Option<i32>;
    /// `child.signalCode`.
    fn signal_code(&self) -> Option<String>;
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

    /// `dialog.showMessageBox` with a title, message and detail.
    fn show_message_box(&self, _title: &str, _message: &str, _detail: &str) {}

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

    /// The window half of `processSettings` (`electron.js` 1356). With the
    /// flyout open (`mainWindow`): close it when `killWhenIdle` is set and
    /// it isn't always on top, and restart it (`restartPanel()`) when
    /// `order`, `windowsStyle` or `useAcrylic` changed. On a `windowsStyle`
    /// or `useAcrylic` change, update the settings window's material
    /// (`updateSettingsWindowMaterial`); when `useAcrylic` turned on, send
    /// the Mica wallpaper again (`currentWallpaperTime = false;
    /// sendMicaWallpaper()`). The core does the rest: theme, accent,
    /// start-up entry, tray icon and menu, updates, analytics.
    /// `new_settings` holds only the keys that changed.
    fn settings_processed(&self, _new_settings: &Js, _settings: &Js) {}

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
            ProcessEvent::Exit { code, signal } => {
                let info = obj([
                    ("code", code.map_or(Js::Null, Js::from)),
                    ("signal", signal.map_or(Js::Null, Js::from)),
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
                        signal: None,
                    });
                });
                process
            }
        };
        Rc::new(Thread { process, events })
    }

    /// `thread.connected && thread.exitCode === null`.
    pub fn alive(&self) -> bool {
        self.process.connected() && self.process.exit_code().is_none()
    }

    /// `monitorThreadHasExited`: an exit code, or the signal that ended it.
    pub fn has_exited(&self) -> bool {
        self.process.exit_code().is_some() || self.process.signal_code().is_some()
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
    fn exit_code(&self) -> Option<i32> {
        Some(-2)
    }
    fn signal_code(&self) -> Option<String> {
        None
    }
}
