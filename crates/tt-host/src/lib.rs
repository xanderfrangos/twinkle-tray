//! The core of the Rust host: `src/electron.js` without its windows.
//!
//! Plan section 4.3: all app state lives on one thread, in [`App`], and runs
//! on a single-threaded tokio runtime (`LocalSet`). The port follows the
//! JavaScript function by function; [`rt`] gives it JavaScript's timers and
//! promise behaviour, and `tt_jsval::Js` its objects. Everything outside the
//! state (the worker process, windows, Windows APIs) goes through
//! [`Platform`], so the core builds and is tested anywhere.
#![forbid(unsafe_code)]
// `!(x >= 0)` is how the JavaScript makes NaN take the fallback; kept as written
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod app;
pub mod automation;
pub mod brightness;
pub mod channels;
pub mod displays;
pub mod emitter;
pub mod events;
pub mod hotkeys;
pub mod idle;
pub mod interfaces;
pub mod lifecycle;
pub mod light_sensor;
pub mod platform;
pub mod profiles;
pub mod refresh;
pub mod rt;
pub mod settings;
pub mod shell;
pub mod theme;
pub mod time_of_day;
pub mod tray;
pub mod updates;
pub mod worker;

pub use app::{App, Options};
pub use platform::{ChildProcess, EventSink, Platform, ProcessEvent, Thread};
