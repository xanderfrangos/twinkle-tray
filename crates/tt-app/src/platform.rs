//! The real [`tt_host::Platform`]: the worker and probe processes, the
//! gamma ramp, the locale, logging, the monitor-off broadcast and the UDP
//! server. Windows and the tray come with phase 5.

use crate::{logger, udp, win, worker_process};
use futures::FutureExt;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use tt_host::automation::AutomationPlatform;
use tt_host::events::{ClientMessageHandler, EventsPlatform};
use tt_host::platform::{ChildProcess, EventSink, Platform};

pub struct AppPlatform {
    /// This executable, started again with `--monitor-worker` or `--probe-wmi`.
    pub exe: PathBuf,
    udp: RefCell<Option<udp::UdpServer>>,
}

impl AppPlatform {
    pub fn new(exe: PathBuf) -> Self {
        Self {
            exe,
            udp: RefCell::new(None),
        }
    }
}

impl Platform for AppPlatform {
    fn spawn_worker(
        &self,
        args: &[String],
        sink: EventSink,
    ) -> Result<Box<dyn ChildProcess>, String> {
        worker_process::spawn_worker(&self.exe, args, sink)
    }

    fn spawn_wmi_probe(&self, sink: EventSink) -> Result<Box<dyn ChildProcess>, String> {
        worker_process::spawn_wmi_probe(&self.exe, sink)
    }

    fn set_gamma_ramp(&self, path: &str, level: f64) -> bool {
        tt_windows_utils::display_brightness::set_brightness(path, level)
    }

    fn turn_off_displays(&self) {
        win::turn_off_displays();
    }

    fn wall_clock_ms(&self) -> Option<f64> {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_millis() as f64)
    }

    fn locale(&self) -> String {
        win::user_locale()
    }

    fn set_logging_enabled(&self, enabled: bool) {
        logger::set_logging_enabled(enabled);
    }

    fn events(&self) -> Option<&dyn EventsPlatform> {
        Some(self)
    }

    fn automation(&self) -> Option<&dyn AutomationPlatform> {
        Some(self)
    }
}

/// Phase 2 step 4 adds the foreground window, media status, sensors and
/// hotkeys; phase 5 the windows. Until then those report unavailable.
impl AutomationPlatform for AppPlatform {
    fn utc_offset_minutes(&self, epoch_ms: f64) -> i64 {
        win::utc_offset_minutes(epoch_ms)
    }

    fn system_idle_seconds(&self) -> f64 {
        win::system_idle_seconds()
    }
}

impl EventsPlatform for AppPlatform {
    fn start_udp_server(
        &self,
        port: f64,
        remote: bool,
        handler: ClientMessageHandler,
    ) -> Result<u16, String> {
        let handler: udp::UdpHandler = Rc::new(move |message, from| {
            let reply = handler(message, Some(from));
            async move { reply.await.unwrap_or_else(|| "undefined".into()) }.boxed_local()
        });
        let server = udp::UdpServer::start(port, remote, handler).map_err(|e| e.to_string())?;
        let bound = server.port();
        *self.udp.borrow_mut() = Some(server);
        Ok(bound)
    }

    fn stop_udp_server(&self) {
        if let Some(server) = self.udp.borrow_mut().take() {
            server.stop();
        }
    }

    fn new_uuid(&self) -> Option<String> {
        Some(win::new_uuid())
    }
}
