//! A fake `AutomationPlatform`: the idle time, foreground window, sensor
//! readings and windows the tests set, and the hotkey, raw-input and overlay
//! calls the core makes.

use futures::future::LocalBoxFuture;
use std::cell::{Cell, RefCell};
use tt_core::accelerator::Accelerator;
use tt_host::automation::{AutomationPlatform, GeoResponse};
use tt_jsval::Js;

#[derive(Default)]
pub struct FakeAutomation {
    /// Minutes east of UTC.
    pub utc_offset: Cell<i64>,
    pub idle_seconds: Cell<f64>,
    pub fullscreen: Cell<bool>,
    pub media_playing: Cell<bool>,
    /// Focus subscriptions started, and stopped (by id).
    pub focus_starts: Cell<u64>,
    pub focus_stops: RefCell<Vec<u64>>,
    /// Hotkeys registered since the last `unregister_all_hotkeys`.
    pub hotkeys: RefCell<Vec<(Accelerator, usize)>>,
    pub has_panel_window: Cell<bool>,
    /// The shell's helper window, for raw input (else the panel window, as
    /// the trait's default).
    pub has_raw_input_window: Cell<bool>,
    /// Whether raw input for the brightness keys is registered now, and the
    /// calls made.
    pub brightness_keys: Cell<bool>,
    pub brightness_key_registrations: Cell<usize>,
    pub settings_focused: Cell<bool>,
    pub settings_messages: RefCell<Vec<(String, Js)>>,
    /// `(monitor_count, overlay_type)` of each overlay show.
    pub overlay_shows: RefCell<Vec<(usize, String)>>,
    pub overlay_hides: Cell<usize>,
    pub panel_focused: Cell<bool>,
    pub mouse_paused: RefCell<Vec<bool>>,
    /// The Store build (`isAppX`).
    pub appx: Cell<bool>,
    /// `sendMicaWallpaper` calls.
    pub mica_sends: Cell<usize>,
    pub geo: RefCell<Option<GeoResponse>>,
    /// The Windows sensors and their next lux readings (the last repeats).
    pub ambient_sensors: RefCell<Js>,
    pub lux_readings: RefCell<Vec<f64>>,
}

impl AutomationPlatform for FakeAutomation {
    fn utc_offset_minutes(&self, _epoch_ms: f64) -> i64 {
        self.utc_offset.get()
    }
    fn system_idle_seconds(&self) -> f64 {
        self.idle_seconds.get()
    }
    fn foreground_window_fullscreen(&self) -> Result<bool, String> {
        Ok(self.fullscreen.get())
    }
    fn media_playback_status(&self) -> Result<String, String> {
        Ok(if self.media_playing.get() {
            "playing"
        } else {
            "paused"
        }
        .into())
    }
    fn start_focus_tracking(&self) -> u64 {
        self.focus_starts.set(self.focus_starts.get() + 1);
        self.focus_starts.get()
    }
    fn stop_focus_tracking(&self, id: u64) {
        self.focus_stops.borrow_mut().push(id);
    }
    fn unregister_all_hotkeys(&self) {
        self.hotkeys.borrow_mut().clear();
    }
    fn register_hotkey(&self, accelerator: &Accelerator, token: usize) -> bool {
        let mut hotkeys = self.hotkeys.borrow_mut();
        if hotkeys.iter().any(|(a, _)| a == accelerator) {
            return false;
        }
        hotkeys.push((*accelerator, token));
        true
    }
    fn has_panel_window(&self) -> bool {
        self.has_panel_window.get()
    }
    fn has_raw_input_window(&self) -> bool {
        self.has_raw_input_window.get() || self.has_panel_window.get()
    }
    fn register_brightness_keys(&self) -> Result<bool, String> {
        self.brightness_key_registrations
            .set(self.brightness_key_registrations.get() + 1);
        self.brightness_keys.set(true);
        Ok(true)
    }
    fn unregister_brightness_keys(&self) -> Result<(), String> {
        self.brightness_keys.set(false);
        Ok(())
    }
    fn settings_window_focused(&self) -> bool {
        self.settings_focused.get()
    }
    fn send_to_settings_window(&self, channel: &str, data: &Js) {
        self.settings_messages
            .borrow_mut()
            .push((channel.to_owned(), data.clone()));
    }
    fn hotkey_overlay_show(&self, monitor_count: usize, overlay_type: &str) -> bool {
        if !self.has_panel_window.get() {
            return false;
        }
        self.overlay_shows
            .borrow_mut()
            .push((monitor_count, overlay_type.to_owned()));
        true
    }
    fn panel_window_focused(&self) -> bool {
        self.panel_focused.get()
    }
    fn hotkey_overlay_hide(&self) {
        self.overlay_hides.set(self.overlay_hides.get() + 1);
    }
    fn pause_mouse_events(&self, paused: bool) {
        self.mouse_paused.borrow_mut().push(paused);
    }
    fn send_mica_wallpaper(&self) {
        self.mica_sends.set(self.mica_sends.get() + 1);
    }
    fn is_appx(&self) -> bool {
        self.appx.get()
    }
    fn fetch_geolocation(&self) -> LocalBoxFuture<'static, Result<GeoResponse, String>> {
        let geo = self.geo.borrow().clone();
        Box::pin(async move { geo.ok_or_else(|| "offline".to_owned()) })
    }
    fn ambient_light_sensors(&self) -> Result<Js, String> {
        let sensors = self.ambient_sensors.borrow().clone();
        Ok(if sensors.is_array() {
            sensors
        } else {
            tt_jsval::arr(Vec::new())
        })
    }
    fn ambient_light_lux(&self) -> Result<Js, String> {
        let mut readings = self.lux_readings.borrow_mut();
        let lux = if readings.len() > 1 {
            readings.remove(0)
        } else {
            readings.first().copied().unwrap_or(f64::NAN)
        };
        Ok(if lux.is_nan() { Js::Null } else { Js::Num(lux) })
    }
}
