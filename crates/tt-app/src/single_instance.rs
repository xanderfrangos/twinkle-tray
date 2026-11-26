//! One app per user session: `app.requestSingleInstanceLock` and the
//! `second-instance` event.
//!
//! The lock is a named mutex in the session's `Local\` namespace, named
//! after the user's SID, so another user (fast user switching, `runas`) has
//! their own. The names differ from the Electron build's, so the two can
//! run side by side during the beta, and `--dev` has its own (`-dev`), as
//! `settings-dev.json` does.
//!
//! A second launch hands its command line to the first over a named pipe
//! (user-only DACL, like the command pipe) and waits for a reply:
//!
//! ```text
//! second → first:  {"argv":["C:\\…\\twinkle-tray.exe","--MonitorNum=1","--Set=50"]}\n
//! first → second:  "OK"\n          (a JSON string; "" for nothing to print)
//! ```
//!
//! `argv` is the second process's whole command line, program included,
//! as Electron passed `process.argv` as the `additionalData` that
//! `handleCommandLine` reads. Electron didn't have a reply: the second
//! instance validated the arguments itself (`Utils.processArgs` and
//! `handleProcessedArgs`), printed `OK` or the help, and for `--List` asked
//! the first over the command pipe or UDP. With the reply, the first
//! instance can do all of that and the second just prints what it gets.
//!
//! The first instance's side is a [`SecondInstanceHandler`], started with
//! [`InstanceLock::listen`] inside a `tokio::task::LocalSet`.

use crate::pipe;
use crate::win::{self, NamedMutex};
use futures::future::LocalBoxFuture;
use std::io;
use std::rc::Rc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::NamedPipeServer;
use tokio::task::{JoinHandle, spawn_local};

/// The first instance's `second-instance` handler: the second instance's
/// command line in, the text it should print out (`""` for nothing).
pub type SecondInstanceHandler = Rc<dyn Fn(Vec<String>) -> LocalBoxFuture<'static, String>>;

/// The largest command line accepted.
const MAX_REQUEST: u64 = 1024 * 1024;

/// The mutex and pipe names for one app identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceNames {
    /// `Local\twinkle-tray-rs-<SID>[-dev]`
    pub mutex: String,
    /// `\\.\pipe\twinkle-tray-rs\instance-<SID>-<session>[-dev]`
    pub pipe: String,
}

impl InstanceNames {
    /// The names for the current user and session.
    pub fn for_current_user(dev: bool) -> io::Result<Self> {
        let sid = win::current_user_sid()?;
        let session = win::session_id();
        let dev = if dev { "-dev" } else { "" };
        Ok(Self {
            mutex: format!(r"Local\twinkle-tray-rs-{sid}{dev}"),
            // Pipe names are machine-wide, so the session is part of it
            pipe: format!(r"\\.\pipe\twinkle-tray-rs\instance-{sid}-{session}{dev}"),
        })
    }

    /// Names built from `base`, for tests.
    pub fn custom(base: &str) -> Self {
        Self {
            mutex: format!(r"Local\{base}"),
            pipe: format!(r"\\.\pipe\{base}"),
        }
    }
}

/// The outcome of [`acquire`].
pub enum Instance {
    /// This is the only instance: keep the lock for the life of the app.
    Primary(InstanceLock),
    /// Another instance holds the lock: hand it the command line with
    /// [`forward`] and exit.
    Secondary(InstanceNames),
}

/// The held lock. Dropping it releases the lock.
pub struct InstanceLock {
    _mutex: NamedMutex,
    names: InstanceNames,
}

/// `app.requestSingleInstanceLock()`.
pub fn acquire(names: InstanceNames) -> io::Result<Instance> {
    let mutex = win::create_mutex(&names.mutex)?;
    if mutex.existed {
        return Ok(Instance::Secondary(names));
    }
    Ok(Instance::Primary(InstanceLock {
        _mutex: mutex,
        names,
    }))
}

impl InstanceLock {
    pub fn names(&self) -> &InstanceNames {
        &self.names
    }

    /// Start taking command lines from later launches (`app.on
    /// ("second-instance")`). Must run inside a `LocalSet`. Each connection
    /// carries one request; several are handled at once. Stop by aborting
    /// the returned task.
    pub fn listen(&self, handler: SecondInstanceHandler) -> io::Result<JoinHandle<()>> {
        pipe::listen(&self.names.pipe, move |connection| {
            spawn_local(serve(connection, handler.clone()));
        })
    }
}

async fn serve(connection: NamedPipeServer, handler: SecondInstanceHandler) {
    let (reader, mut writer) = tokio::io::split(connection);
    let mut reader = BufReader::new(tokio::io::AsyncReadExt::take(reader, MAX_REQUEST));
    let mut line = Vec::new();
    if reader.read_until(b'\n', &mut line).await.is_err() {
        return;
    }
    let argv = match serde_json::from_slice::<serde_json::Value>(&line) {
        Ok(request) => request.get("argv").and_then(|v| v.as_array()).map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        }),
        Err(_) => None,
    };
    let Some(argv) = argv else {
        log::info!("Ignored a second-instance request that isn't valid");
        return;
    };
    let reply = handler(argv).await;
    let mut out = serde_json::Value::String(reply).to_string();
    out.push('\n');
    let _ = writer.write_all(out.as_bytes()).await;
    let _ = writer.flush().await;
}

/// The second instance's side: send `argv` to the first instance on `pipe`
/// and return its reply. Retries while the first instance is still
/// starting (it takes the lock before it opens the pipe), up to `timeout`
/// in all.
pub async fn forward(pipe: &str, argv: &[String], timeout: Duration) -> io::Result<String> {
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    tokio::time::timeout(timeout, async {
        let client = loop {
            match pipe::connect_client(pipe).await {
                Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                other => break other?,
            }
        };
        let (reader, mut writer) = tokio::io::split(client);
        let mut request = serde_json::json!({ "argv": argv }).to_string();
        request.push('\n');
        writer.write_all(request.as_bytes()).await?;
        writer.flush().await?;
        let mut line = Vec::new();
        BufReader::new(reader).read_until(b'\n', &mut line).await?;
        match serde_json::from_slice::<serde_json::Value>(&line) {
            Ok(serde_json::Value::String(reply)) => Ok(reply),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the running instance sent no reply",
            )),
        }
    })
    .await
    .map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "the running instance didn't answer",
        )
    })?
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;
    use std::cell::RefCell;

    fn run_local<F: Future>(f: F) -> F::Output {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&rt, f)
    }

    fn names(test: &str) -> InstanceNames {
        InstanceNames::custom(&format!(
            "tt-app-test-instance-{test}-{}",
            std::process::id()
        ))
    }

    #[test]
    fn user_names_are_per_user_and_dev() {
        let normal = InstanceNames::for_current_user(false).unwrap();
        let dev = InstanceNames::for_current_user(true).unwrap();
        let sid = win::current_user_sid().unwrap();
        assert!(normal.mutex.starts_with(r"Local\twinkle-tray-rs-S-1-"));
        assert!(normal.mutex.ends_with(&sid));
        assert_eq!(dev.mutex, format!("{}-dev", normal.mutex));
        assert_eq!(dev.pipe, format!("{}-dev", normal.pipe));
        assert!(
            normal
                .pipe
                .starts_with(r"\\.\pipe\twinkle-tray-rs\instance-S-1-")
        );
        // Never the Electron build's names
        assert!(!normal.pipe.contains(r"twinkle-tray\"));
    }

    #[test]
    fn only_one_primary() {
        let first = acquire(names("lock")).unwrap();
        assert!(matches!(first, Instance::Primary(_)));
        assert!(matches!(
            acquire(names("lock")).unwrap(),
            Instance::Secondary(_)
        ));
        drop(first);
        // Released with the first instance
        assert!(matches!(
            acquire(names("lock")).unwrap(),
            Instance::Primary(_)
        ));
    }

    #[test]
    fn hands_the_command_line_over_and_gets_a_reply() {
        run_local(async {
            let Instance::Primary(lock) = acquire(names("forward")).unwrap() else {
                panic!("expected the lock");
            };
            let Instance::Secondary(second) = acquire(names("forward")).unwrap() else {
                panic!("expected a second instance");
            };
            let seen = Rc::new(RefCell::new(Vec::new()));
            let seen2 = seen.clone();
            let handler: SecondInstanceHandler = Rc::new(move |argv: Vec<String>| {
                seen2.borrow_mut().push(argv.clone());
                async move {
                    if argv.iter().any(|a| a == "--List") {
                        "\nMonitorNum: 1\nName: \"A\"".to_owned()
                    } else {
                        "OK".to_owned()
                    }
                }
                .boxed_local()
            });
            let _listener = lock.listen(handler).unwrap();

            let t = Duration::from_secs(5);
            let argv = vec![
                "tt.exe".to_owned(),
                "--MonitorNum=1".to_owned(),
                "--Set=50".to_owned(),
            ];
            assert_eq!(forward(&second.pipe, &argv, t).await.unwrap(), "OK");
            let list = vec!["tt.exe".to_owned(), "--List".to_owned()];
            assert_eq!(
                forward(&second.pipe, &list, t).await.unwrap(),
                "\nMonitorNum: 1\nName: \"A\""
            );
            assert_eq!(*seen.borrow(), [argv, list]);
        });
    }

    #[test]
    fn waits_for_a_first_instance_that_is_still_starting() {
        run_local(async {
            let Instance::Primary(lock) = acquire(names("late")).unwrap() else {
                panic!("expected the lock");
            };
            let pipe_name = lock.names().pipe.clone();
            let send = spawn_local(async move {
                forward(&pipe_name, &["x".to_owned()], Duration::from_secs(5)).await
            });
            tokio::time::sleep(Duration::from_millis(300)).await;
            let handler: SecondInstanceHandler =
                Rc::new(|argv: Vec<String>| async move { argv.join(",") }.boxed_local());
            let _listener = lock.listen(handler).unwrap();
            assert_eq!(send.await.unwrap().unwrap(), "x");
        });
    }

    #[test]
    fn times_out_without_a_first_instance() {
        run_local(async {
            let result = forward(
                &names("nobody").pipe,
                &["x".to_owned()],
                Duration::from_millis(200),
            )
            .await;
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        });
    }
}
