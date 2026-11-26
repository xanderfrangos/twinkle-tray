//! The named pipe command server (`pipe` in `src/electron.js`), transport
//! only. The command logic (`handleClientMessage`) stays in tt-host and is
//! passed in as a [`PipeHandler`].
//!
//! Framing, as Node's `net` server gave it: there is none. Each read from a
//! connection (up to 64 KiB, what libuv reads at a time) is one message,
//! handed to the handler as text. Clients (`pipeSendCommand` in
//! `src/Utils.js`) write one JSON object without a line end and take the
//! first chunk that comes back as the reply. Each message is handled on its
//! own, so replies go out in the order the handlers finish, and the
//! connection stays open until the client closes it. Every message gets a
//! reply: the handler's text, written as is.
//!
//! Unlike the Electron pipe, the pipe's DACL admits only the current user
//! and refuses network clients (plan 9, item 16).
//!
//! Must be used inside a `tokio::task::LocalSet`.

use crate::win::UserOnlySecurity;
use futures::future::LocalBoxFuture;
use std::io;
use std::rc::Rc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, spawn_local};

/// The pipe the CLI and scripts use.
pub const PIPE_NAME: &str = r"\\.\pipe\twinkle-tray\cmds";

/// How much one read takes: one message.
const READ_SIZE: usize = 64 * 1024;

/// `handleClientMessage(message)` for the pipe: the message text in, the
/// reply text out. JavaScript replied with `` `${response}` ``, so a
/// handler that returned `undefined` must reply `"undefined"`.
pub type PipeHandler = Rc<dyn Fn(String) -> LocalBoxFuture<'static, String>>;

/// Create one instance of a pipe that only the current user can open.
/// `first` fails when another process already serves this name.
pub(crate) fn create_instance(
    name: &str,
    first: bool,
    security: &UserOnlySecurity,
) -> io::Result<NamedPipeServer> {
    let mut attributes = security.attributes();
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    // SAFETY: `attributes` and the descriptor it points at (owned by
    // `security`) outlive the call, which copies what it needs.
    unsafe { options.create_with_security_attributes_raw(name, (&raw mut attributes).cast()) }
}

/// Serve `name`: create the first instance now (so a name already in use
/// is an error here), then accept connections in a local task, handing
/// each to `on_connect`.
pub(crate) fn listen(
    name: &str,
    on_connect: impl Fn(NamedPipeServer) + 'static,
) -> io::Result<JoinHandle<()>> {
    let security = UserOnlySecurity::new()?;
    let first = create_instance(name, true, &security)?;
    let name = name.to_owned();
    Ok(spawn_local(async move {
        let mut server = first;
        loop {
            let connected = server.connect().await;
            // The next instance waits while this one is served
            let next = match create_instance(&name, false, &security) {
                Ok(next) => next,
                Err(e) => {
                    log::error!("[PIPE] Server error:\n{e}");
                    return;
                }
            };
            let current = std::mem::replace(&mut server, next);
            // A client that came and went before we saw it is not an error
            if connected.is_ok() {
                on_connect(current);
            }
        }
    }))
}

/// A running pipe server. Stopping it (or dropping it) stops accepting
/// connections; open connections carry on, as `server.close()` did.
pub struct PipeServer {
    accept: JoinHandle<()>,
    name: String,
}

impl PipeServer {
    /// `pipe.start()`: serve `name` (normally [`PIPE_NAME`]).
    pub fn start(name: &str, handler: PipeHandler) -> io::Result<Self> {
        log::info!("[PIPE] Starting named pipe...");
        let accept = listen(name, move |connection| {
            spawn_local(serve_connection(connection, handler.clone()));
        })
        .inspect_err(|e| log::info!("[PIPE] Server error:\n{e}"))?;
        log::info!("[PIPE] Server listening at {name}");
        Ok(Self {
            accept,
            name: name.to_owned(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// `pipe.stop()`.
    pub fn stop(&self) {
        self.accept.abort();
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn serve_connection(connection: NamedPipeServer, handler: PipeHandler) {
    let (mut reader, mut writer) = tokio::io::split(connection);
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    spawn_local(async move {
        while let Some(reply) = rx.recv().await {
            if writer.write_all(reply.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let mut buf = vec![0u8; READ_SIZE];
    loop {
        let n = match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let message = String::from_utf8_lossy(&buf[..n]).into_owned();
        log::info!("server data: {}", redact_key(&message));
        let handler = handler.clone();
        let tx = tx.clone();
        spawn_local(async move {
            let reply = handler(message).await;
            let _ = tx.send(reply);
        });
    }
}

/// A message for the log with its `key` hidden (plan 9, item 17). Text that
/// isn't a JSON object is returned as is.
pub fn redact_key(message: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(message) {
        Ok(serde_json::Value::Object(mut map)) if map.contains_key("key") => {
            map.insert("key".into(), "<hidden>".into());
            serde_json::Value::Object(map).to_string()
        }
        _ => message.to_owned(),
    }
}

/// `pipeSendCommand`: connect to `name`, write `message`, and return the
/// first chunk that comes back, within `timeout`. For the second instance
/// (`--List`) and tests.
pub async fn send_command(name: &str, message: &str, timeout: Duration) -> io::Result<String> {
    tokio::time::timeout(timeout, async {
        let mut client = connect_client(name).await?;
        client.write_all(message.as_bytes()).await?;
        let mut buf = vec![0u8; READ_SIZE];
        let n = client.read(&mut buf).await?;
        if n == 0 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "No response"))?
}

/// Open a client end, waiting while every instance is busy.
pub(crate) async fn connect_client(
    name: &str,
) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    const ERROR_PIPE_BUSY: i32 = 231;
    loop {
        match ClientOptions::new().open(name) {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            other => return other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;
    use std::cell::RefCell;

    fn test_pipe(name: &str) -> String {
        format!(r"\\.\pipe\tt-app-test\{name}-{}", std::process::id())
    }

    fn run_local<F: Future>(f: F) -> F::Output {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&rt, f)
    }

    #[test]
    fn redacts_the_key() {
        assert_eq!(
            redact_key(r#"{"type":"list","data":false,"key":"abc"}"#),
            r#"{"type":"list","data":false,"key":"<hidden>"}"#
        );
        assert_eq!(redact_key(r#"{"type":"list"}"#), r#"{"type":"list"}"#);
        assert_eq!(redact_key("not json"), "not json");
    }

    #[test]
    fn replies_to_each_message() {
        run_local(async {
            let name = test_pipe("reply");
            let seen = Rc::new(RefCell::new(Vec::new()));
            let seen2 = seen.clone();
            let handler: PipeHandler = Rc::new(move |message: String| {
                seen2.borrow_mut().push(message.clone());
                async move {
                    if message.contains("\"list\"") {
                        "{\"a\":1}".to_owned()
                    } else {
                        "undefined".to_owned()
                    }
                }
                .boxed_local()
            });
            let server = PipeServer::start(&name, handler).unwrap();

            let t = Duration::from_secs(5);
            let reply = send_command(&name, r#"{"type":"list","data":false}"#, t).await;
            assert_eq!(reply.unwrap(), "{\"a\":1}");
            let reply = send_command(&name, r#"{"type":"refresh"}"#, t).await;
            assert_eq!(reply.unwrap(), "undefined");

            // Several clients at once
            let replies = futures::future::join_all(
                (0..5).map(|_| send_command(&name, r#"{"type":"list"}"#, t)),
            )
            .await;
            assert!(replies.iter().all(|r| r.as_ref().unwrap() == "{\"a\":1}"));
            assert_eq!(seen.borrow().len(), 7);

            // One connection, two messages: two replies, in handler order
            let mut client = connect_client(&name).await.unwrap();
            client.write_all(br#"{"type":"list"}"#).await.unwrap();
            let mut buf = [0u8; 64];
            let n = client.read(&mut buf).await.unwrap();
            assert_eq!(&buf[..n], b"{\"a\":1}");
            client.write_all(br#"{"type":"x"}"#).await.unwrap();
            let n = client.read(&mut buf).await.unwrap();
            assert_eq!(&buf[..n], b"undefined");

            server.stop();
        });
    }

    #[test]
    fn slow_replies_finish_out_of_order() {
        run_local(async {
            let name = test_pipe("order");
            let handler: PipeHandler = Rc::new(|message: String| {
                async move {
                    if message == "slow" {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                    }
                    message
                }
                .boxed_local()
            });
            let _server = PipeServer::start(&name, handler).unwrap();
            let mut client = connect_client(&name).await.unwrap();
            client.write_all(b"slow").await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
            client.write_all(b"fast").await.unwrap();
            let mut buf = [0u8; 64];
            let n = client.read(&mut buf).await.unwrap();
            assert_eq!(&buf[..n], b"fast");
            let n = client.read(&mut buf).await.unwrap();
            assert_eq!(&buf[..n], b"slow");
        });
    }

    #[test]
    fn only_the_current_user_may_connect() {
        let name = test_pipe("dacl");
        let security = UserOnlySecurity::new().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let server = create_instance(&name, true, &security).unwrap();
        let sddl = crate::win::dacl_sddl(&server).unwrap();
        let sid = crate::win::current_user_sid().unwrap();
        // Protected; network logons denied; the user alone allowed
        assert_eq!(sddl, format!("D:P(D;;FA;;;NU)(A;;FA;;;{sid})"));
    }

    #[test]
    fn a_second_server_on_the_same_name_fails() {
        run_local(async {
            let name = test_pipe("twice");
            let handler: PipeHandler = Rc::new(|m: String| async move { m }.boxed_local());
            let _first = PipeServer::start(&name, handler.clone()).unwrap();
            assert!(PipeServer::start(&name, handler).is_err());
        });
    }

    #[test]
    fn stopping_refuses_new_clients() {
        run_local(async {
            let name = test_pipe("stop");
            let handler: PipeHandler = Rc::new(|m: String| async move { m }.boxed_local());
            let server = PipeServer::start(&name, handler).unwrap();
            assert_eq!(
                send_command(&name, "hi", Duration::from_secs(5))
                    .await
                    .unwrap(),
                "hi"
            );
            drop(server);
            // Let the aborted accept task drop its waiting instance
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(
                send_command(&name, "hi", Duration::from_secs(1))
                    .await
                    .is_err()
            );
        });
    }
}
