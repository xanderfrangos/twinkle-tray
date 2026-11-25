//! Message types shared by the host, the monitor worker, the pages, and the
//! pipe and UDP servers (plan section 13).
//!
//! Every type reads and writes exactly the JSON the Electron app uses today,
//! so the Rust and JavaScript halves can talk to each other during the swaps.

pub mod command;
pub mod monitor;
pub mod ui;
pub mod value;
pub mod worker;

pub use command::{ClientCommand, CommandReply};
pub use monitor::{FeatureValue, KnownBrightness, Monitor, MonitorType};
pub use ui::{HOST_TO_PAGE_CHANNELS, HostToPage, PAGE_TO_HOST_CHANNELS, PageToHost};
pub use value::{Maybe, Num, NumOrString, ObjectMap, OrFalse};
pub use worker::{HostToWorker, VcpReply, WorkerToHost};
