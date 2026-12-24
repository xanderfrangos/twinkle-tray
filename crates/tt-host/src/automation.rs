//! Automation: time of day, idle detection, the light sensor, hotkeys and
//! app profiles (phase 4, step 6). The ports themselves are in
//! [`crate::time_of_day`], [`crate::idle`], [`crate::light_sensor`],
//! [`crate::hotkeys`] and [`crate::profiles`]; this module holds their state,
//! `tempSettings`, and what they need from Windows ([`AutomationPlatform`]).

use crate::app::App;
use futures::future::LocalBoxFuture;
use tt_core::accelerator::Accelerator;
use tt_jsval::Js;

/// The automation part of `electron.js`'s module-level variables.
#[derive(Default)]
pub struct AutomationState {
    /// `tempSettings`: the tray menu's pause toggles, not saved.
    pub temp_settings: TempSettings,
    pub hotkeys: crate::hotkeys::HotkeyState,
    pub profiles: crate::profiles::ProfileState,
    pub idle: crate::idle::IdleState,
    pub time_of_day: crate::time_of_day::TimeOfDayState,
    pub light_sensor: crate::light_sensor::LightSensorState,
}

/// `tempSettings` (`electron.js` 1080).
#[derive(Debug, Default, Clone, Copy)]
pub struct TempSettings {
    pub pause_time_adjustments: bool,
    pub pause_idle_detection: bool,
}

/// What `fetch("https://geo.twinkletray.com/")` gave `getUserCoordinates`.
#[derive(Debug, Clone, Default)]
pub struct GeoResponse {
    /// `response.status`.
    pub status: u16,
    /// The `X-Geo-Lat` header, if present.
    pub lat: Option<String>,
    /// The `X-Geo-Long` header, if present.
    pub long: Option<String>,
}

/// What automation needs from Windows and the windows: idle time, the
/// foreground window, media status, sensors, hotkey registration, the
/// overlay, HTTP. Implemented by tt-app (Windows services) and tt-shell
/// (windows, phase 5); absent on a headless host. (`panelState` is
/// `EventsPlatform::panel_state`.) Every method has a body
/// that behaves as if the service were unavailable, which is also what the
/// core does when there's no platform at all.
///
/// Methods are called on the core thread and must not block: anything slow
/// returns a future (`'static`, so it can't borrow the platform) or answers
/// from a cache the implementation keeps up to date.
pub trait AutomationPlatform {
    // --- Clock ---

    /// The local time zone's offset from UTC at `epoch_ms`, in minutes east
    /// of UTC (`-new Date(epoch_ms).getTimezoneOffset()`: +60 for UTC+1,
    /// including daylight saving time at that instant). Time-of-day
    /// adjustments and sun times use it to get local hours and dates.
    fn utc_offset_minutes(&self, _epoch_ms: f64) -> i64 {
        0
    }

    // --- Idle detection (electron.js 5798-5937) ---

    /// `powerMonitor.getSystemIdleTime()`: whole seconds since the last
    /// keyboard or mouse input (`GetLastInputInfo`).
    fn system_idle_seconds(&self) -> f64 {
        0.0
    }

    /// `WindowUtils.getWindowFullscreen(WindowUtils.getForegroundWindow())`:
    /// whether the foreground window covers its monitor. `Err` where the
    /// native call throws (logged, counts as not fullscreen).
    fn foreground_window_fullscreen(&self) -> Result<bool, String> {
        Err("Not available".into())
    }

    /// `MediaStatus.getPlaybackStatus()`: the current media session's
    /// playback status (`"playing"`, `"paused"`, `"stopped"`, ...). Called
    /// every second while idle, so answer from a cached status.
    fn media_playback_status(&self) -> Result<String, String> {
        Err("Not available".into())
    }

    // --- App profiles (electron.js 4433-4530) ---

    /// `ActiveWindow.subscribe(callback)`: start reporting foreground-window
    /// changes, now and on every change, by calling
    /// `App::active_window_changed(window)` on the core thread with
    /// `{ title, application, path, pid }` (the `@paymoapp/active-window`
    /// object; `path` is the executable's full path) or `null`. Returns the
    /// subscription id, which is never 0; 0 if it couldn't subscribe.
    fn start_focus_tracking(&self) -> u64 {
        0
    }

    /// `ActiveWindow.unsubscribe(id)`: stop the reports.
    fn stop_focus_tracking(&self, _id: u64) {}

    // --- Hotkeys (electron.js 1908-1937) ---

    /// `globalShortcut.unregisterAll()`.
    fn unregister_all_hotkeys(&self) {}

    /// `globalShortcut.register(accelerator, callback)`: register a global
    /// hotkey (`RegisterHotKey`). When it's pressed, call
    /// `App::hotkey_pressed(token)` on the core thread. Returns false if it
    /// couldn't be registered, including when another app or an earlier
    /// call already holds it (as Electron does).
    fn register_hotkey(&self, _accelerator: &Accelerator, _token: usize) -> bool {
        false
    }

    // --- Native brightness keys (electron.js 726-821) ---

    /// `!!mainWindow`: the panel window exists. Raw input is registered
    /// against it, and the overlay is that window.
    fn has_panel_window(&self) -> bool {
        false
    }

    /// Whether the window raw input is registered against exists. In
    /// Electron that was the panel window (`!!mainWindow`); the Rust shell
    /// uses its helper window, which is always there once the shell runs.
    fn has_raw_input_window(&self) -> bool {
        self.has_panel_window()
    }

    /// `BrightnessKeys.register(getMainWindowHandle())`: start raw input for
    /// the keyboard's brightness keys (Consumer Control) on the raw input
    /// window. Each report goes to `App::handle_native_brightness_key(key)`
    /// with `BrightnessKeys.getKey`'s answer: `"up"`, `"down"` or
    /// `"release"`. `Ok(false)` if raw input isn't available.
    fn register_brightness_keys(&self) -> Result<bool, String> {
        Ok(false)
    }

    /// `BrightnessKeys.unregister()`. Safe to call when not registered.
    fn unregister_brightness_keys(&self) -> Result<(), String> {
        Ok(())
    }

    /// `settingsWindow?.isFocused()`.
    fn settings_window_focused(&self) -> bool {
        false
    }

    /// `settingsWindow.webContents.send(channel, data)`: to the settings
    /// window only.
    fn send_to_settings_window(&self, _channel: &str, _data: &Js) {}

    // --- The hotkey overlay (electron.js 2123-2236) ---

    /// The window half of `hotkeyOverlayShow`: clear `startHideTimeout`,
    /// `showInactive`, always on top (`"screen-saver"` level when
    /// `overlay_type` is `"aggressive"`, minimizing the settings window,
    /// else `"modal-panel"`), send `display-mode` `"overlay"`, set
    /// `panelState = "overlay"`, acrylic, `toggleTray(true, true)`, size and
    /// place it for `monitor_count` sliders (Windows 11 and 10 layouts, the
    /// taskbar gap), then the delayed `display-mode` and opacity. Returns
    /// false, doing nothing, if there's no panel window.
    fn hotkey_overlay_show(&self, _monitor_count: usize, _overlay_type: &str) -> bool {
        false
    }

    /// `mainWindow.isFocused()`.
    fn panel_window_focused(&self) -> bool {
        false
    }

    /// The window half of `hotkeyOverlayHide`: not always on top; unless
    /// dev tools are open, send `panelBlur`, `showPanel(false)` and
    /// `display-mode` `"normal"`; `setSize(0, 0)`; remove the blur unless
    /// acrylic with native animation is on.
    fn hotkey_overlay_hide(&self) {}

    /// `mouseEvents.pauseMouseEvents()` or `resumeMouseEvents()`: pause or
    /// resume the global mouse hook (scroll-to-adjust and click-outside
    /// detection) that `ShellPlatform::enable_mouse_events` started. The
    /// core keeps whether it's paused (`App::pause_mouse_events`) and calls
    /// this only on a change.
    fn pause_mouse_events(&self, _paused: bool) {}

    // --- Background updates (electron.js 6133) ---

    /// `sendMicaWallpaper()`: refresh the panel's Mica wallpaper copy.
    fn send_mica_wallpaper(&self) {}

    // --- Coordinates (electron.js 6157-6189) ---

    /// `isAppX`: the Microsoft Store build, which never asks for its
    /// location.
    fn is_appx(&self) -> bool {
        false
    }

    /// `fetch("https://geo.twinkletray.com/")`: a GET, returning the status
    /// and the `X-Geo-Lat` and `X-Geo-Long` headers. `Err` on a network
    /// error.
    fn fetch_geolocation(&self) -> LocalBoxFuture<'static, Result<GeoResponse, String>> {
        Box::pin(async { Err("Not available".to_owned()) })
    }

    // --- Light sensors (src/light-sensor/sensors) ---

    /// `getAmbientLightSensors()` (`windows-ambient-sensor`): an array of
    /// `{ id, name, state, currentLux }` (`currentLux` null when unknown),
    /// empty when there's none. Called every poll (default 10 s).
    fn ambient_light_sensors(&self) -> Result<Js, String> {
        Ok(tt_jsval::arr(Vec::new()))
    }

    /// `getLuxValue()`: the default ambient light sensor's reading in lux,
    /// or `Js::Null` when it has none.
    fn ambient_light_lux(&self) -> Result<Js, String> {
        Ok(Js::Null)
    }

    /// The Yoctopuce sensor's `connect`: `YAPI.LogUnhandledPromiseRejections`,
    /// `YAPI.DisableExceptions`, then `YAPI.RegisterHub(hub_url)`. On
    /// `YAPI.SUCCESS`, `Ok` with whether `YLightSensor.FirstLightSensor()`
    /// found a sensor (keep it for [`Self::yocto_update`]); otherwise `Err`.
    fn yocto_connect(&self, _hub_url: &str) -> LocalBoxFuture<'static, Result<bool, String>> {
        Box::pin(async { Err("Yoctopuce is not available".to_owned()) })
    }

    /// The Yoctopuce sensor's `_update`: `YAPI.UpdateDeviceList()` (`Err` if
    /// it isn't `YAPI.SUCCESS`: the connection is lost), `YAPI.HandleEvents()`,
    /// then the kept sensor or `YLightSensor.FirstLightSensor()`: if it's
    /// online, `Ok(Some(get_currentRawValue()))`, else `Ok(None)`. `Err` for
    /// any exception too.
    fn yocto_update(&self) -> LocalBoxFuture<'static, Result<Option<f64>, String>> {
        Box::pin(async { Err("Yoctopuce is not available".to_owned()) })
    }

    /// `YAPI.FreeAPI()`, forgetting the kept sensor.
    fn yocto_free(&self) -> LocalBoxFuture<'static, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

impl App {
    /// The platform's automation services, if it has them.
    pub fn automation_platform(&self) -> Option<&dyn AutomationPlatform> {
        self.platform.automation()
    }

    /// `tempSettings`.
    pub fn temp_settings(&self) -> TempSettings {
        self.st().automation.temp_settings
    }

    /// The tray's "Pause time adjustments" toggle
    /// (`tempSettings.pauseTimeAdjustments = e.checked`).
    pub fn set_pause_time_adjustments(&self, paused: bool) {
        self.st().automation.temp_settings.pause_time_adjustments = paused;
    }

    /// The tray's "Pause idle detection" toggle
    /// (`tempSettings.pauseIdleDetection = e.checked`).
    pub fn set_pause_idle_detection(&self, paused: bool) {
        self.st().automation.temp_settings.pause_idle_detection = paused;
    }
}
