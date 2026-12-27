//! A fake `EventsPlatform`: records the UDP server, tray and flyout hooks.

use std::cell::{Cell, RefCell};
use tt_host::events::{ClientMessageHandler, EventsPlatform, PanelState};

#[derive(Default)]
pub struct FakeEvents {
    /// `(port, remote)` of each UDP start.
    pub udp_starts: RefCell<Vec<(f64, bool)>>,
    /// The handler the last UDP start was given.
    pub udp_handler: RefCell<Option<ClientMessageHandler>>,
    pub udp_stops: Cell<usize>,
    /// Make UDP starts fail.
    pub udp_fails: Cell<bool>,
    pub recreated_trays: Cell<usize>,
    pub panel_state: Cell<PanelState>,
    pub tray_toggles: Cell<usize>,
    pub listeners_added: Cell<usize>,
    pub settings_windows: Cell<usize>,
    pub uuids: Cell<usize>,
}

impl EventsPlatform for FakeEvents {
    fn start_udp_server(
        &self,
        port: f64,
        remote: bool,
        handler: ClientMessageHandler,
    ) -> Result<u16, String> {
        self.udp_starts.borrow_mut().push((port, remote));
        if self.udp_fails.get() {
            return Err("address in use".into());
        }
        *self.udp_handler.borrow_mut() = Some(handler);
        Ok(port as u16)
    }
    fn stop_udp_server(&self) {
        self.udp_stops.set(self.udp_stops.get() + 1);
        *self.udp_handler.borrow_mut() = None;
    }
    fn new_uuid(&self) -> Option<String> {
        self.uuids.set(self.uuids.get() + 1);
        Some(format!("uuid-{}", self.uuids.get()))
    }
    fn recreate_tray(&self) {
        self.recreated_trays.set(self.recreated_trays.get() + 1);
    }
    fn panel_state(&self) -> PanelState {
        self.panel_state.get()
    }
    fn toggle_tray(&self) {
        self.tray_toggles.set(self.tray_toggles.get() + 1);
    }

    fn event_listeners_added(&self) {
        self.listeners_added.set(self.listeners_added.get() + 1);
    }
    fn open_settings_window(&self) {
        self.settings_windows.set(self.settings_windows.get() + 1);
    }
}
