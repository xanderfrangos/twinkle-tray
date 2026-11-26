//! Child processes that speak newline-delimited JSON on stdin and stdout:
//! the monitor worker (`--monitor-worker`) and the WMI probe
//! (`--probe-wmi`), as [`ChildProcess`]es for tt-host.
//!
//! Behaves like `src/monitor-worker/adapter.js` with `Logger.attachChild`:
//!
//! - one JSON value per line each way; a stdout line that isn't JSON is
//!   logged and dropped; stderr lines are logged under the child's tag
//!   (`MON` for the worker, `WMI-TEST` for the probe);
//! - [`ChildProcess::send`] serializes at call time; sending `undefined`
//!   writes nothing and returns true; sending after disconnect returns false
//!   and reports `"Channel closed"` as an error event a moment later;
//! - `connected` is true until stdin fails or the process ends;
//! - [`ChildProcess::kill`] is `TerminateProcess`; the exit event then
//!   reports `code: None, signal: Some("SIGTERM")`, as Node does on Windows;
//! - the exit event comes after every message the child wrote (stdout is
//!   drained first, for at most two seconds), and is logged as
//!   `Child exited (code=…, signal=…)`.
//!
//! Every child joins a job object with kill-on-close, so none outlives the
//! app (plan 4.2).
//!
//! Must be used inside a `tokio::task::LocalSet` on a runtime with I/O and
//! time enabled. Events are delivered from local tasks, never from inside
//! [`StdioChild::spawn`].

use crate::win;
use std::cell::{Cell, RefCell};
use std::io;
use std::os::windows::io::OwnedHandle;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, spawn_local};
use tt_host::platform::{ChildProcess, EventSink, ProcessEvent};
use tt_jsval::Js;

/// `CREATE_NO_WINDOW`: no console window for the child.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How long the exit event waits for the child's output to drain.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// The app's own executable: the worker and the probe are the app started
/// in another mode (plan 4.1).
pub fn app_exe() -> io::Result<PathBuf> {
    std::env::current_exe()
}

/// Start the monitor worker: `exe --monitor-worker <args>`, where `args` are
/// the host's `--isdev=… --apppath=… --skiptest=… --datapath=…`. Its stderr
/// is logged as `MON`. On failure, the error text for tt-host's
/// `Thread::start` (which turns it into an error and an exit event).
pub fn spawn_worker(
    exe: &Path,
    args: &[String],
    sink: EventSink,
) -> Result<Box<dyn ChildProcess>, String> {
    let mut all = Vec::with_capacity(args.len() + 1);
    all.push("--monitor-worker".to_owned());
    all.extend_from_slice(args);
    StdioChild::spawn(exe, &all, "MON", sink)
        .map(|child| Box::new(child) as Box<dyn ChildProcess>)
        .map_err(|e| format!("spawn {} {e}", exe.display()))
}

/// Start the WMI probe: `exe --probe-wmi`. It sends `ready`, then `ok` or
/// `failed`, then waits to be killed. Its stderr is logged as `WMI-TEST`.
pub fn spawn_wmi_probe(exe: &Path, sink: EventSink) -> Result<Box<dyn ChildProcess>, String> {
    StdioChild::spawn(exe, &["--probe-wmi".to_owned()], "WMI-TEST", sink)
        .map(|child| Box::new(child) as Box<dyn ChildProcess>)
        .map_err(|e| format!("spawn {} {e}", exe.display()))
}

/// A child process with a JSON-lines channel on its stdio.
pub struct StdioChild {
    shared: Rc<Shared>,
}

struct Shared {
    tag: &'static str,
    sink: EventSink,
    pid: u32,
    /// Our own handle, for `TerminateProcess` while tokio waits on its own.
    process: OwnedHandle,
    /// Lines for the stdin writer; `None` once disconnected, which also
    /// closes the child's stdin.
    stdin: RefCell<Option<mpsc::UnboundedSender<Vec<u8>>>>,
    connected: Cell<bool>,
    exited: Cell<bool>,
    killed: Cell<bool>,
    exit_code: Cell<Option<i32>>,
    signal: RefCell<Option<String>>,
}

impl Shared {
    fn disconnect(&self) {
        self.connected.set(false);
        self.stdin.borrow_mut().take();
    }

    fn error(self: &Rc<Self>, message: String) {
        log::error!(target: self.tag, "Child error: {message}");
        (self.sink)(ProcessEvent::Error(message));
    }
}

impl StdioChild {
    /// Start `exe args` with piped stdio, in the kill-on-close job. `tag` is
    /// the log tag for its stderr.
    pub fn spawn(
        exe: &Path,
        args: &[String],
        tag: &'static str,
        sink: EventSink,
    ) -> io::Result<Self> {
        let mut command = Command::new(exe);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false)
            .creation_flags(CREATE_NO_WINDOW);
        let mut child = command.spawn()?;

        let process = match child
            .raw_handle()
            .ok_or_else(|| io::Error::other("the process ended at once"))
            .and_then(win::duplicate_process_handle)
        {
            Ok(process) => process,
            Err(e) => {
                let _ = child.start_kill();
                return Err(e);
            }
        };
        if let Err(e) = win::assign_to_job(&process) {
            log::warn!("Couldn't put the {tag} process in a job object: {e}");
        }

        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.start_kill();
            return Err(io::Error::other("the child's stdio isn't piped"));
        };

        let (tx, rx) = mpsc::unbounded_channel();
        let shared = Rc::new(Shared {
            tag,
            sink,
            pid: child.id().unwrap_or(0),
            process,
            stdin: RefCell::new(Some(tx)),
            connected: Cell::new(true),
            exited: Cell::new(false),
            killed: Cell::new(false),
            exit_code: Cell::new(None),
            signal: RefCell::new(None),
        });

        spawn_local(write_stdin(stdin, rx, shared.clone()));
        let out = spawn_local(read_stdout(stdout, shared.clone()));
        let err = spawn_local(read_stderr(stderr, tag));
        spawn_local(wait_exit(child, out, err, shared.clone()));
        Ok(Self { shared })
    }

    /// The child's process id.
    pub fn pid(&self) -> u32 {
        self.shared.pid
    }

    /// Whether the child is in the kill-on-close job.
    pub fn in_kill_on_close_job(&self) -> bool {
        win::is_in_job(&self.shared.process)
    }
}

impl ChildProcess for StdioChild {
    fn send(&self, message: &Js) -> bool {
        let shared = &self.shared;
        if shared.connected.get()
            && let Some(tx) = shared.stdin.borrow().as_ref()
        {
            // undefined has no JSON form: nothing is written
            let Some(value) = message.to_json() else {
                return true;
            };
            let mut line = value.to_string();
            line.push('\n');
            return tx.send(line.into_bytes()).is_ok();
        }
        // As the adapter: false now, an "error" event on the next tick
        let shared = shared.clone();
        spawn_local(async move { shared.error("Channel closed".to_owned()) });
        false
    }

    fn kill(&self) -> bool {
        let shared = &self.shared;
        if shared.exited.get() {
            return false;
        }
        // Node's kill() on Windows is TerminateProcess with exit code 1. It
        // fails (and returns false) when the process has already ended.
        if win::terminate_process(&shared.process, 1) {
            shared.killed.set(true);
            true
        } else {
            false
        }
    }

    fn connected(&self) -> bool {
        self.shared.connected.get()
    }

    fn exit_code(&self) -> Option<i32> {
        self.shared.exit_code.get()
    }

    fn signal_code(&self) -> Option<String> {
        self.shared.signal.borrow().clone()
    }
}

async fn write_stdin(
    mut stdin: ChildStdin,
    mut rx: mpsc::UnboundedReceiver<Vec<u8>>,
    shared: Rc<Shared>,
) {
    while let Some(line) = rx.recv().await {
        let written = async {
            stdin.write_all(&line).await?;
            stdin.flush().await
        };
        if written.await.is_err() {
            // A worker that has gone away mustn't break the app: just stop
            shared.disconnect();
            break;
        }
    }
    // Dropping stdin closes it, which tells the worker to exit
}

/// Read lines as raw bytes (a child may print anything) and pass each,
/// without its line end, to `each`.
async fn read_lines(stream: impl AsyncRead + Unpin, mut each: impl FnMut(String)) {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                while buf.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                    buf.pop();
                }
                each(String::from_utf8_lossy(&buf).into_owned());
            }
        }
    }
}

async fn read_stdout(stdout: impl AsyncRead + Unpin, shared: Rc<Shared>) {
    read_lines(stdout, |line| {
        if line.trim().is_empty() {
            return;
        }
        match serde_json::from_str::<serde_json::Value>(&line) {
            Ok(value) => (shared.sink)(ProcessEvent::Message(Js::from_json(&value))),
            Err(_) => log::info!(
                target: shared.tag,
                "Ignored a line from the worker that isn't a message: {line}"
            ),
        }
    })
    .await;
}

async fn read_stderr(stderr: impl AsyncRead + Unpin, tag: &'static str) {
    read_lines(stderr, |line| log::info!(target: tag, "{line}")).await;
}

async fn wait_exit(mut child: Child, out: JoinHandle<()>, err: JoinHandle<()>, shared: Rc<Shared>) {
    let status = child.wait().await;
    // Deliver everything the child wrote before it ended, as Node's "close"
    let _ = tokio::time::timeout(DRAIN_TIMEOUT, async {
        let _ = out.await;
        let _ = err.await;
    })
    .await;

    let (code, signal) = match status {
        _ if shared.killed.get() => (None, Some("SIGTERM".to_owned())),
        Ok(status) => (status.code(), None),
        Err(e) => {
            shared.error(e.to_string());
            (None, None)
        }
    };
    shared.exited.set(true);
    shared.exit_code.set(code);
    *shared.signal.borrow_mut() = signal.clone();
    shared.disconnect();
    log::info!(
        target: shared.tag,
        "Child exited (code={}, signal={})",
        code.map_or_else(|| "null".to_owned(), |c| c.to_string()),
        signal.as_deref().unwrap_or("null")
    );
    (shared.sink)(ProcessEvent::Exit { code, signal });
}
