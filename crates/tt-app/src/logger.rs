//! Port of `src/Logger.js`: one log file per session, as a [`log::Log`].
//!
//! Files are `<config dir>\logs\session-YYYYMMDD-HHMMSS-<pid>[-dev].log`.
//! Dev and normal sessions rotate as separate pools of [`MAX_KEEP`] files,
//! a session stops writing at [`MAX_BYTES`], and every line reads
//!
//! ```text
//! [HH:MM:SS.mmm] [TAG] message          (log, info, debug)
//! [HH:MM:SS.mmm] [TAG:WAR] message      (warn)
//! [HH:MM:SS.mmm] [TAG:ERR] message      (error)
//! ```
//!
//! with CRLF line ends and ANSI colour codes removed, exactly as before
//! (plan 9, item 14).
//!
//! The tag is the record's `target` when that is a bare upper-case word
//! (`log::info!(target: "MON", …)` for the worker's output), and `MAIN`
//! otherwise, so plain `log::info!` from the host is `MAIN`.
//!
//! Use: [`install`] first (lines are held in memory until the session
//! opens), then [`init_session`] once settings are loaded, and
//! [`set_logging_enabled`] when the `logging` setting changes.
//!
//! One difference from Logger.js: lines are written to the file as they
//! are logged rather than through a buffered stream, so the last lines
//! before a crash are on disk (what `writeLogSync` was for).

use crate::win::LocalTime;
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Session files kept per pool (dev or normal), the new one included.
pub const MAX_KEEP: usize = 3;
/// A session stops writing once its file would pass this size.
pub const MAX_BYTES: u64 = 50 * 1024 * 1024;
/// Lines held before the session opens. Logger.js had no limit; this only
/// guards against a session that never opens.
const MAX_PENDING: usize = 10_000;

/// `HH:MM:SS.mmm`, as `timestamp()` in Logger.js.
pub fn clock(t: &LocalTime) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        t.hour, t.minute, t.second, t.millis
    )
}

/// Removes ANSI colour codes (`\x1b[…m`), as `stripAnsi` did.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("\x1b[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let params = after
            .find(|c: char| !(c.is_ascii_digit() || c == ';'))
            .unwrap_or(after.len());
        if after[params..].starts_with('m') {
            rest = &after[params + 1..];
        } else {
            // Not a colour code: keep the escape and carry on after it
            out.push('\x1b');
            rest = &rest[start + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// One log line, CRLF included (`formatLine`).
pub fn format_line(time: &LocalTime, tag: &str, level: Level, message: &str) -> String {
    let lvl = match level {
        Level::Warn => ":WAR",
        Level::Error => ":ERR",
        _ => "",
    };
    format!("[{}] [{tag}{lvl}] {}\r\n", clock(time), strip_ansi(message))
}

/// The tag for a record target: the target itself when it is a bare
/// upper-case word (`MON`, `WMI-TEST`), otherwise `MAIN`.
pub fn tag_for(target: &str) -> &str {
    let is_tag = !target.is_empty()
        && target
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if is_tag { target } else { "MAIN" }
}

/// `session-YYYYMMDD-HHMMSS-<pid>[-dev].log`. Zero-padded so sorting by
/// name sorts by time; the PID separates two sessions in the same second.
pub fn session_file_name(t: &LocalTime, pid: u32, dev: bool) -> String {
    format!(
        "session-{:04}{:02}{:02}-{:02}{:02}{:02}-{pid}{}.log",
        t.year,
        t.month,
        t.day,
        t.hour,
        t.minute,
        t.second,
        if dev { "-dev" } else { "" }
    )
}

/// Whether `name` is a session file of the dev or the normal pool. The
/// same tests as Logger.js: `^session-.*-dev\.log$` for dev, and
/// `^session-(?!.*-dev\.log).*\.log$` otherwise.
pub fn is_session_file(name: &str, dev: bool) -> bool {
    let Some(rest) = name.strip_prefix("session-") else {
        return false;
    };
    if dev {
        rest.ends_with("-dev.log")
    } else {
        rest.ends_with(".log") && !rest.contains("-dev.log")
    }
}

/// Deletes the oldest session files of one pool so that, with the new one,
/// `keep` remain.
pub fn rotate(log_dir: &Path, dev: bool, keep: usize) -> io::Result<()> {
    let mut existing: Vec<String> = fs::read_dir(log_dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| is_session_file(name, dev))
        .collect();
    existing.sort();
    let remove = existing.len().saturating_sub(keep.saturating_sub(1));
    for old in &existing[..remove] {
        let _ = fs::remove_file(log_dir.join(old));
    }
    Ok(())
}

/// The file side of the logger: the state Logger.js kept in module
/// variables. Time and PID are passed in so tests control them.
#[derive(Debug)]
pub struct SessionLog {
    /// Set by the first `open` (`initOpts`).
    options: Option<(PathBuf, bool)>,
    file: Option<File>,
    path: Option<PathBuf>,
    bytes_written: u64,
    capped: bool,
    disabled: bool,
    pending: Vec<String>,
    max_bytes: u64,
}

impl Default for SessionLog {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionLog {
    pub const fn new() -> Self {
        Self {
            options: None,
            file: None,
            path: None,
            bytes_written: 0,
            capped: false,
            disabled: false,
            pending: Vec::new(),
            max_bytes: MAX_BYTES,
        }
    }

    /// A smaller size cap, for tests.
    pub fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// `initMainLogger({ dir, isDev, enabled })`. With `enabled` false, no
    /// file is created or rotated and every later line is dropped.
    pub fn open(&mut self, dir: &Path, dev: bool, enabled: bool, now: &LocalTime, pid: u32) {
        self.options = Some((dir.to_path_buf(), dev));
        if !enabled {
            self.disabled = true;
            self.pending.clear();
            return;
        }
        self.disabled = false;
        self.capped = false;
        self.bytes_written = 0;
        let log_dir = dir.join("logs");
        let opened = fs::create_dir_all(&log_dir)
            .and_then(|()| rotate(&log_dir, dev, MAX_KEEP))
            .and_then(|()| {
                let path = log_dir.join(session_file_name(now, pid, dev));
                let file = OpenOptions::new().create(true).append(true).open(&path)?;
                Ok((path, file))
            });
        match opened {
            Ok((path, file)) => {
                self.path = Some(path);
                self.file = Some(file);
            }
            Err(e) => {
                // File logging unavailable (permissions, disk); the console
                // keeps working
                let _ = writeln!(io::stderr(), "Logger init failed: {e}\r");
                self.capped = true;
                return;
            }
        }
        for line in std::mem::take(&mut self.pending) {
            self.append(&line, now);
        }
    }

    /// `appendLine`: held until the session opens, dropped when disabled or
    /// past the cap.
    pub fn append(&mut self, line: &str, now: &LocalTime) {
        if self.capped || self.disabled {
            return;
        }
        let Some(file) = self.file.as_mut() else {
            if self.pending.len() < MAX_PENDING {
                self.pending.push(line.to_owned());
            }
            return;
        };
        self.bytes_written += line.len() as u64;
        if self.bytes_written > self.max_bytes {
            self.capped = true;
            let _ = write!(
                file,
                "[{}] [LOGGER] Log size cap reached ({} bytes); file logging stopped for this session.\r\n",
                clock(now),
                self.max_bytes
            );
            return;
        }
        if file.write_all(line.as_bytes()).is_err() {
            // As the stream's "error" handler: stop writing
            self.file = None;
            self.capped = true;
        }
    }

    /// `setLoggingEnabled`: turning it on starts a new session file,
    /// turning it off writes a last line and closes the file. Does nothing
    /// before the first `open`.
    pub fn set_enabled(&mut self, enabled: bool, now: &LocalTime, pid: u32) {
        let Some((dir, dev)) = self.options.clone() else {
            return;
        };
        if enabled {
            if !self.disabled && self.file.is_some() {
                return;
            }
            self.open(&dir, dev, true, now, pid);
            self.append(
                &format_line(now, "MAIN", Level::Info, "Logging enabled by user."),
                now,
            );
        } else {
            if self.disabled {
                return;
            }
            self.append(
                &format_line(now, "MAIN", Level::Info, "Logging disabled by user."),
                now,
            );
            self.file = None;
            self.disabled = true;
        }
    }

    /// `closeLogger`.
    pub fn close(&mut self) {
        if let Some(file) = self.file.as_mut() {
            let _ = file.flush();
        }
        self.file = None;
    }

    /// `getSessionLogPath`.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// `isLoggingEnabled`.
    pub fn is_enabled(&self) -> bool {
        !self.disabled
    }
}

/// The process-wide logger.
pub struct Logger {
    session: Mutex<SessionLog>,
    mirror: AtomicBool,
}

static LOGGER: Logger = Logger {
    session: Mutex::new(SessionLog::new()),
    mirror: AtomicBool::new(false),
};

impl Logger {
    fn session(&self) -> std::sync::MutexGuard<'_, SessionLog> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Debug
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let now = LocalTime::now();
        let line = format_line(&now, tag_for(record.target()), record.level(), &message);
        self.session().append(&line, &now);
        // As the patched console: warn and error always reach the console,
        // the rest only with --console or --dev
        match record.level() {
            Level::Warn | Level::Error => {
                let _ = writeln!(io::stderr(), "{message}");
            }
            _ if self.mirror.load(Ordering::Relaxed) => {
                let _ = writeln!(io::stdout(), "{message}");
            }
            _ => {}
        }
    }

    fn flush(&self) {
        if let Some(file) = self.session().file.as_mut() {
            let _ = file.flush();
        }
    }
}

/// `patchConsole`: make this the `log` logger. `mirror` copies log, info
/// and debug lines to standard output (`--dev` or `--console`). Lines are
/// held until [`init_session`]. Safe to call more than once.
pub fn install(mirror: bool) {
    LOGGER.mirror.store(mirror, Ordering::Relaxed);
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(LevelFilter::Debug);
    }
}

/// `initMainLogger`: open the session file under `<config_dir>\logs`.
pub fn init_session(config_dir: &Path, dev: bool, enabled: bool) {
    LOGGER.session().open(
        config_dir,
        dev,
        enabled,
        &LocalTime::now(),
        std::process::id(),
    );
}

/// `setLoggingEnabled`, for the `logging` setting.
pub fn set_logging_enabled(enabled: bool) {
    LOGGER
        .session()
        .set_enabled(enabled, &LocalTime::now(), std::process::id());
}

/// `isLoggingEnabled`.
pub fn is_logging_enabled() -> bool {
    LOGGER.session().is_enabled()
}

/// `getSessionLogPath`.
pub fn session_log_path() -> Option<PathBuf> {
    LOGGER.session().path().map(Path::to_path_buf)
}

/// `closeLogger`, on quit.
pub fn close() {
    LOGGER.session().close();
}

/// Writes panics to the session log as `UNCAUGHT EXCEPTION:` (the
/// `uncaughtException` handler), with a backtrace, then runs the previous
/// hook.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        log::error!("UNCAUGHT EXCEPTION: {info}\n{backtrace}");
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u16, minute: u16, second: u16, millis: u16) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 3,
            day: 7,
            hour,
            minute,
            second,
            millis,
        }
    }

    /// A fresh directory under the system temp folder, removed on drop.
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("tt-app-logger-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn logs(&self) -> PathBuf {
            self.0.join("logs")
        }
        fn files(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.logs())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn formats_lines_like_logger_js() {
        let t = at(9, 5, 3, 7);
        assert_eq!(
            format_line(&t, "MAIN", Level::Info, "Starting Twinkle Tray..."),
            "[09:05:03.007] [MAIN] Starting Twinkle Tray...\r\n"
        );
        assert_eq!(
            format_line(&t, "MAIN", Level::Debug, "x"),
            "[09:05:03.007] [MAIN] x\r\n"
        );
        assert_eq!(
            format_line(&t, "MON", Level::Warn, "w"),
            "[09:05:03.007] [MON:WAR] w\r\n"
        );
        assert_eq!(
            format_line(&t, "MAIN", Level::Error, "e"),
            "[09:05:03.007] [MAIN:ERR] e\r\n"
        );
    }

    #[test]
    fn strips_colour_codes_only() {
        assert_eq!(
            strip_ansi("\x1b[45mRunning wmi-bridge test...\x1b[0m"),
            "Running wmi-bridge test..."
        );
        assert_eq!(strip_ansi("\x1b[1;36mA\x1b[0m B"), "A B");
        assert_eq!(strip_ansi("a\x1b[2Kb"), "a\x1b[2Kb");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn tags_from_targets() {
        assert_eq!(tag_for("MON"), "MON");
        assert_eq!(tag_for("WMI-TEST"), "WMI-TEST");
        assert_eq!(tag_for("tt_app::pipe"), "MAIN");
        assert_eq!(tag_for(""), "MAIN");
    }

    #[test]
    fn names_session_files() {
        let t = LocalTime {
            year: 2026,
            month: 1,
            day: 2,
            hour: 3,
            minute: 4,
            second: 5,
            millis: 0,
        };
        assert_eq!(
            session_file_name(&t, 4242, false),
            "session-20260102-030405-4242.log"
        );
        assert_eq!(
            session_file_name(&t, 4242, true),
            "session-20260102-030405-4242-dev.log"
        );
    }

    #[test]
    fn tells_the_pools_apart() {
        assert!(is_session_file("session-20260102-030405-1.log", false));
        assert!(!is_session_file("session-20260102-030405-1-dev.log", false));
        assert!(is_session_file("session-20260102-030405-1-dev.log", true));
        assert!(!is_session_file("session-20260102-030405-1.log", true));
        assert!(!is_session_file("debug.log", false));
        assert!(!is_session_file("session-1.txt", false));
    }

    #[test]
    fn rotation_keeps_three_per_pool() {
        let dir = TempDir::new("rotate");
        fs::create_dir_all(dir.logs()).unwrap();
        for name in [
            "session-20260101-000000-1.log",
            "session-20260102-000000-1.log",
            "session-20260103-000000-1.log",
            "session-20260104-000000-1.log",
            "session-20260101-000000-1-dev.log",
            "session-20260102-000000-1-dev.log",
            "other.txt",
        ] {
            fs::write(dir.logs().join(name), "x").unwrap();
        }
        let mut log = SessionLog::new();
        log.open(&dir.0, false, true, &at(12, 0, 0, 0), 77);
        assert_eq!(
            dir.files(),
            [
                "other.txt",
                "session-20260101-000000-1-dev.log",
                "session-20260102-000000-1-dev.log",
                "session-20260103-000000-1.log",
                "session-20260104-000000-1.log",
                "session-20260307-120000-77.log",
            ]
        );

        // A dev session rotates only the dev pool
        let mut dev = SessionLog::new();
        dev.open(&dir.0, true, true, &at(12, 0, 1, 0), 78);
        dev.close();
        let mut dev2 = SessionLog::new();
        dev2.open(&dir.0, true, true, &at(12, 0, 2, 0), 79);
        let files = dir.files();
        assert_eq!(
            files
                .iter()
                .filter(|f| is_session_file(f, true))
                .collect::<Vec<_>>(),
            [
                "session-20260102-000000-1-dev.log",
                "session-20260307-120001-78-dev.log",
                "session-20260307-120002-79-dev.log",
            ]
            .iter()
            .collect::<Vec<_>>()
        );
        assert_eq!(
            files.iter().filter(|f| is_session_file(f, false)).count(),
            3
        );
    }

    #[test]
    fn holds_lines_until_the_session_opens() {
        let dir = TempDir::new("pending");
        let t = at(1, 2, 3, 4);
        let mut log = SessionLog::new();
        log.append(&format_line(&t, "MAIN", Level::Info, "early"), &t);
        log.open(&dir.0, false, true, &t, 5);
        log.append(&format_line(&t, "MON", Level::Info, "later"), &t);
        let text = fs::read_to_string(log.path().unwrap()).unwrap();
        assert_eq!(
            text,
            "[01:02:03.004] [MAIN] early\r\n[01:02:03.004] [MON] later\r\n"
        );
    }

    #[test]
    fn disabled_creates_no_file_and_drops_lines() {
        let dir = TempDir::new("disabled");
        let t = at(1, 2, 3, 4);
        let mut log = SessionLog::new();
        log.append("early\r\n", &t);
        log.open(&dir.0, false, false, &t, 5);
        log.append("later\r\n", &t);
        assert!(!dir.logs().exists());
        assert!(log.path().is_none());
        assert!(!log.is_enabled());
    }

    #[test]
    fn stops_at_the_size_cap() {
        let dir = TempDir::new("cap");
        let t = at(1, 2, 3, 4);
        let mut log = SessionLog::new().with_max_bytes(40);
        log.open(&dir.0, false, true, &t, 5);
        log.append("0123456789012345678\r\n", &t); // 21 bytes
        log.append("0123456789012345678\r\n", &t); // 42: past the cap
        log.append("never\r\n", &t);
        let text = fs::read_to_string(log.path().unwrap()).unwrap();
        assert_eq!(
            text,
            "0123456789012345678\r\n[01:02:03.004] [LOGGER] Log size cap reached (40 bytes); file logging stopped for this session.\r\n"
        );
    }

    #[test]
    fn toggles_at_runtime() {
        let dir = TempDir::new("toggle");
        let t1 = at(1, 0, 0, 0);
        let mut log = SessionLog::new();
        // Before the first open, set_enabled does nothing
        log.set_enabled(true, &t1, 5);
        assert!(log.path().is_none());

        log.open(&dir.0, false, false, &t1, 5);
        log.set_enabled(true, &t1, 5);
        let first = log.path().unwrap().to_path_buf();
        log.append("one\r\n", &t1);
        log.set_enabled(false, &t1, 5);
        log.append("dropped\r\n", &t1);
        assert_eq!(
            fs::read_to_string(&first).unwrap(),
            "[01:00:00.000] [MAIN] Logging enabled by user.\r\none\r\n[01:00:00.000] [MAIN] Logging disabled by user.\r\n"
        );

        // Turning it back on starts a new session file
        let t2 = at(2, 0, 0, 0);
        log.set_enabled(true, &t2, 5);
        let second = log.path().unwrap().to_path_buf();
        assert_ne!(first, second);
        log.append("two\r\n", &t2);
        assert_eq!(
            fs::read_to_string(&second).unwrap(),
            "[02:00:00.000] [MAIN] Logging enabled by user.\r\ntwo\r\n"
        );
        assert_eq!(dir.files().len(), 2);
    }
}
