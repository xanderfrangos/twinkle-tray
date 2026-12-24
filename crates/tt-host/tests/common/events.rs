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
    /// Whether `relaunch` succeeds; counts the calls.
    pub can_relaunch: Cell<bool>,
    pub relaunches: Cell<usize>,
    pub recreated_trays: Cell<usize>,
    pub restarted_panels: RefCell<Vec<bool>>,
    pub panel_visible: Cell<bool>,
    pub panel_state: Cell<PanelState>,
    pub tray_toggles: RefCell<Vec<(bool, bool)>>,
    pub listeners_added: Cell<usize>,
    pub accent_sends: Cell<usize>,
    pub update_checks: Cell<usize>,
    pub background_update_checks: Cell<usize>,
    pub update_notices_hidden: Cell<usize>,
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
    fn relaunch(&self) -> bool {
        self.relaunches.set(self.relaunches.get() + 1);
        self.can_relaunch.get()
    }
    fn recreate_tray(&self) {
        self.recreated_trays.set(self.recreated_trays.get() + 1);
    }
    fn restart_panel(&self, show: bool) {
        self.restarted_panels.borrow_mut().push(show);
    }
    fn panel_visible(&self) -> bool {
        self.panel_visible.get()
    }
    fn panel_state(&self) -> PanelState {
        self.panel_state.get()
    }
    fn toggle_tray(&self, do_refresh: bool, is_overlay: bool) {
        self.tray_toggles
            .borrow_mut()
            .push((do_refresh, is_overlay));
    }

    fn event_listeners_added(&self) {
        self.listeners_added.set(self.listeners_added.get() + 1);
    }
    fn send_accent_colors(&self) {
        self.accent_sends.set(self.accent_sends.get() + 1);
    }
    fn check_for_updates(&self, force: bool) {
        if force {
            self.update_checks.set(self.update_checks.get() + 1);
        } else {
            self.background_update_checks
                .set(self.background_update_checks.get() + 1);
        }
    }
    fn hide_update_notice(&self) {
        self.update_notices_hidden
            .set(self.update_notices_hidden.get() + 1);
    }
}
