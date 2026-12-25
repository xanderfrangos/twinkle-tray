//! Hotkeys, the keyboard's brightness keys and the hotkey overlay. Port of
//! `src/electron.js` lines 726–821 (native brightness keys), 1908–2236
//! (`applyHotkeys`, `doHotkey`, the overlay) and 4232 (`currentOverlayType`).
//!
//! Registering hotkeys and raw input, and the overlay window itself, go
//! through [`crate::automation::AutomationPlatform`]. Presses come back
//! through [`App::hotkey_pressed`] and [`App::handle_native_brightness_key`].

use crate::app::App;
use crate::events::PanelState;
use crate::rt::Timeout;
use log::info;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use tt_jsval::{Js, obj};

/// `nativeBrightnessAccelerators`: the accelerators raw input stands for.
pub const NATIVE_BRIGHTNESS_ACCELERATORS: [(&str, &str); 2] =
    [("up", "BrightnessUp"), ("down", "BrightnessDown")];

/// `NATIVE_BRIGHTNESS_KEY_REPEAT_LIMIT`: holding the key longer than this
/// needs a fresh press.
pub const NATIVE_BRIGHTNESS_KEY_REPEAT_LIMIT: f64 = 10000.0;

/// `NATIVE_BRIGHTNESS_KEY_REPEAT_INTERVAL`. Kept clear of `doHotkey`'s
/// 100 ms throttle. At exactly 100 ms, timer jitter decides whether a repeat
/// is dropped, so the rate wobbles between 100-200 ms.
pub const NATIVE_BRIGHTNESS_KEY_REPEAT_INTERVAL: f64 = 120.0;

/// How long a brightness key is held before it repeats.
pub const NATIVE_BRIGHTNESS_KEY_REPEAT_DELAY: f64 = 400.0;

/// The hotkeys' part of `electron.js`'s module-level variables.
pub struct HotkeyState {
    /// `nativeBrightnessKeysRegistered`.
    pub native_brightness_keys_registered: bool,
    /// `nativeHotkeyRecording`: a hotkey field in the settings window is
    /// recording.
    pub native_hotkey_recording: bool,
    /// `nativeBrightnessKey`: the brightness key held, `"up"` or `"down"`.
    pub native_brightness_key: Option<String>,
    /// `nativeBrightnessKeyRepeatDelay`.
    pub native_brightness_key_repeat_delay: Option<Timeout>,
    /// `nativeBrightnessKeyRepeat`.
    pub native_brightness_key_repeat: Option<Timeout>,
    /// `nativeBrightnessKeysWanted`.
    pub native_brightness_keys_wanted: bool,
    /// The hotkey object each registration's callback holds, by token.
    pub registered: Vec<Js>,
    /// `hotkeyOverlayTimeout`: set while the overlay is up.
    pub hotkey_overlay_timeout: Option<Timeout>,
    /// `hotkeyThrottle`: when each hotkey last ran, by its id.
    pub hotkey_throttle: HashMap<String, f64>,
    /// `doingHotkey`.
    pub doing_hotkey: bool,
    /// `hotkeyCycleIndexes`, by hotkey id.
    pub hotkey_cycle_indexes: HashMap<String, f64>,
    /// `canReposition`: false while the overlay is shown. The shell reads
    /// it too.
    pub can_reposition: bool,
}

impl Default for HotkeyState {
    fn default() -> Self {
        Self {
            native_brightness_keys_registered: false,
            native_hotkey_recording: false,
            native_brightness_key: None,
            native_brightness_key_repeat_delay: None,
            native_brightness_key_repeat: None,
            native_brightness_keys_wanted: false,
            registered: Vec::new(),
            hotkey_overlay_timeout: None,
            hotkey_throttle: HashMap::new(),
            doing_hotkey: false,
            hotkey_cycle_indexes: HashMap::new(),
            can_reposition: true,
        }
    }
}

fn is_native_brightness_accelerator(accelerator: &Js) -> bool {
    accelerator
        .as_str()
        .is_some_and(|a| NATIVE_BRIGHTNESS_ACCELERATORS.iter().any(|(_, n)| *n == a))
}

/// `minMax(value)` for a hotkey's brightness.
///
/// Port: cycle values are saved as text by the settings window, and
/// `minMax` passed text through, so the monitor's brightness became text.
/// The number is stored instead, as `set` and `offset` do.
fn hotkey_brightness(value: &Js) -> f64 {
    tt_core::util::min_max(value.to_number(), 0.0, 100.0)
}

impl App {
    /// `stopNativeBrightnessKeyRepeat()`.
    pub fn stop_native_brightness_key_repeat(&self) {
        let (delay, repeat) = {
            let mut s = self.st();
            let h = &mut s.automation.hotkeys;
            h.native_brightness_key = None;
            (
                h.native_brightness_key_repeat_delay.take(),
                h.native_brightness_key_repeat.take(),
            )
        };
        if let Some(t) = delay {
            t.clear();
        }
        if let Some(t) = repeat {
            t.clear();
        }
    }

    /// `triggerNativeBrightnessHotkey(direction)`: run the hotkey set to this
    /// brightness key, or hand the key to a recording hotkey field.
    pub fn trigger_native_brightness_hotkey(&self, direction: &str) -> bool {
        let Some(accelerator) = NATIVE_BRIGHTNESS_ACCELERATORS
            .iter()
            .find(|(d, _)| *d == direction)
            .map(|(_, a)| *a)
        else {
            return false;
        };

        let recording = self.st().automation.hotkeys.native_hotkey_recording;
        if let Some(p) = self.automation_platform()
            && recording
            && p.settings_window_focused()
        {
            p.send_to_settings_window("native-brightness-key", &Js::from(accelerator));
            return false;
        }

        let hotkey = self
            .settings()
            .get("hotkeys")
            .items()
            .into_iter()
            .find(|item| item.get("accelerator").strict_eq(&Js::from(accelerator)));
        let Some(hotkey) = hotkey else {
            return false;
        };
        // Windows already applies dedicated brightness keys to the built-in
        // panel. Avoid applying a configured offset to that panel a second time.
        self.spawn(|app| async move { app.do_hotkey(hotkey, true).await });
        true
    }

    /// `handleNativeBrightnessKey(key)`: a raw-input report from a
    /// brightness key: `"up"`, `"down"` or `"release"`. A held key repeats
    /// every 120 ms after 400 ms, for at most 10 s.
    pub fn handle_native_brightness_key(&self, key: &str) {
        if key == "release" {
            self.stop_native_brightness_key_repeat();
            return;
        }
        if key != "up" && key != "down" {
            return;
        }
        if self
            .st()
            .automation
            .hotkeys
            .native_brightness_key
            .as_deref()
            == Some(key)
        {
            return;
        }

        self.stop_native_brightness_key_repeat();
        self.st().automation.hotkeys.native_brightness_key = Some(key.to_owned());
        if !self.trigger_native_brightness_hotkey(key) {
            self.st().automation.hotkeys.native_brightness_key = None;
            return;
        }
        // The release report can go missing (a Bluetooth keyboard sleeping
        // or disconnecting while the key is held), so a repeat stops on its own.
        let repeat_until = self.now() + NATIVE_BRIGHTNESS_KEY_REPEAT_LIMIT;
        let delay = self.set_timeout(NATIVE_BRIGHTNESS_KEY_REPEAT_DELAY, move |app| {
            let repeat = app.set_interval(NATIVE_BRIGHTNESS_KEY_REPEAT_INTERVAL, move |app| {
                if app.now() > repeat_until {
                    app.stop_native_brightness_key_repeat();
                    return;
                }
                let key = app.st().automation.hotkeys.native_brightness_key.clone();
                if let Some(key) = key {
                    app.trigger_native_brightness_hotkey(&key);
                }
            });
            app.st().automation.hotkeys.native_brightness_key_repeat = Some(repeat);
        });
        self.st()
            .automation
            .hotkeys
            .native_brightness_key_repeat_delay = Some(delay);
    }

    /// `syncNativeBrightnessKeys(force)`: registering sends every Consumer
    /// Control report (media keys, some mice's horizontal scrolling) through
    /// the main thread, so only listen while a BrightnessUp/Down hotkey
    /// exists or a hotkey field is recording.
    ///
    /// Port: the JavaScript needed the panel window (`!!mainWindow`), which
    /// raw input was registered against. The Rust shell registers it on its
    /// helper window, so this asks for that window instead
    /// (`has_raw_input_window`).
    pub fn sync_native_brightness_keys(&self, force: bool) -> bool {
        let platform = self.automation_platform();
        let has_window = platform.is_some_and(|p| p.has_raw_input_window());
        let recording = self.st().automation.hotkeys.native_hotkey_recording;
        let wanted =
            has_window
                && (recording
                    || self.settings().get("hotkeys").items().iter().any(|hotkey| {
                        is_native_brightness_accelerator(&hotkey.get("accelerator"))
                    }));
        {
            let mut s = self.st();
            let h = &mut s.automation.hotkeys;
            if !force && wanted == h.native_brightness_keys_wanted {
                return h.native_brightness_keys_registered;
            }
            h.native_brightness_keys_wanted = wanted;
        }

        self.stop_native_brightness_key_repeat();
        let result = (|| -> Result<(), String> {
            if let Some(p) = platform {
                p.unregister_brightness_keys()?;
            }
            self.st()
                .automation
                .hotkeys
                .native_brightness_keys_registered = false;
            if wanted {
                let registered = match platform {
                    Some(p) => p.register_brightness_keys()?,
                    None => false,
                };
                self.st()
                    .automation
                    .hotkeys
                    .native_brightness_keys_registered = registered;
                info!(
                    "Native brightness keys: {}",
                    if registered { "enabled" } else { "unavailable" }
                );
            }
            Ok(())
        })();
        if let Err(e) = result {
            info!("Couldn't apply native brightness keys: {e}");
        }
        self.st()
            .automation
            .hotkeys
            .native_brightness_keys_registered
    }

    /// `applyNativeBrightnessKeys()`: the panel window was (re)created, so
    /// register against its new handle.
    pub fn apply_native_brightness_keys(&self) -> bool {
        self.sync_native_brightness_keys(true);
        self.apply_hotkeys(&self.monitors());
        self.st()
            .automation
            .hotkeys
            .native_brightness_keys_registered
    }

    /// The `set-native-hotkey-recording` message from the settings window,
    /// and its `closed` event (with false).
    pub fn set_native_hotkey_recording(&self, recording: bool) {
        let was = std::mem::replace(
            &mut self.st().automation.hotkeys.native_hotkey_recording,
            recording,
        );
        self.sync_native_brightness_keys(false);
        // Fix (checklist SH6, SH7): global hotkeys stayed registered while a
        // recorder had focus, so an existing hotkey's keys ran it instead of
        // being recorded, and each half-typed combination ("A" alone) was
        // briefly a hotkey for the whole system. They are now let go while
        // recording and registered again, as finally typed, when it ends.
        if was != recording {
            self.apply_hotkeys(&self.monitors());
        }
    }

    /// `applyHotkeys(monitorList)`: register every hotkey in the settings and
    /// mark which are active.
    pub fn apply_hotkeys(&self, _monitor_list: &Js) {
        self.sync_native_brightness_keys(false);
        let platform = self.automation_platform();
        if let Some(p) = platform {
            p.unregister_all_hotkeys();
        }
        self.st().automation.hotkeys.registered.clear();
        let settings = self.settings();
        // Fix (checklist SH6, SH7): none while a recorder has focus. Each
        // hotkey keeps its `active` mark from before, so the status icons
        // don't flicker as keys are typed.
        if self.st().automation.hotkeys.native_hotkey_recording {
            self.send_to_all_windows("settings-updated", &settings);
            return;
        }
        let mut claimed_native_accelerators = HashSet::new();
        let hotkeys = settings.get("hotkeys");
        if !hotkeys.is_undefined() && hotkeys.get("length").truthy() {
            for hotkey in hotkeys.items() {
                // `hotkey.active = false` on null throws, out of the loop
                if hotkey.set("active", false).is_err() {
                    info!("Couldn't apply hotkeys: invalid hotkey");
                    break;
                }
                // Only apply if found/valid
                let accelerator = hotkey.get("accelerator");
                if !accelerator.truthy() {
                    continue;
                }
                let active = if is_native_brightness_accelerator(&accelerator) {
                    let name = accelerator.to_js_string();
                    let registered = self
                        .st()
                        .automation
                        .hotkeys
                        .native_brightness_keys_registered;
                    let active = registered && !claimed_native_accelerators.contains(&name);
                    claimed_native_accelerators.insert(name);
                    active
                } else {
                    // An accelerator Electron can't parse throws: not active.
                    // Port: the core parses it (`tt_core::accelerator`) and
                    // the platform registers the result; the press comes
                    // back as `hotkey_pressed(token)`, the token standing
                    // for the hotkey object the JavaScript callback held.
                    match (
                        platform,
                        accelerator
                            .as_str()
                            .and_then(tt_core::accelerator::parse_electron),
                    ) {
                        (Some(p), Some(parsed)) => {
                            let token = {
                                let mut s = self.st();
                                s.automation.hotkeys.registered.push(hotkey.clone());
                                s.automation.hotkeys.registered.len() - 1
                            };
                            p.register_hotkey(&parsed, token)
                        }
                        _ => false,
                    }
                };
                hotkey.put("active", active);
            }
        }
        self.send_to_all_windows("settings-updated", &settings);
    }

    /// A registered hotkey was pressed (`globalShortcut`'s callback).
    pub fn hotkey_pressed(&self, token: usize) {
        let hotkey = self.st().automation.hotkeys.registered.get(token).cloned();
        if let Some(hotkey) = hotkey {
            self.spawn(|app| async move { app.do_hotkey(hotkey, false).await });
        }
    }

    /// The value a hotkey action's target has now, for offsets and cycles.
    async fn hotkey_target_value(&self, monitor: &Js, target: &Js) -> Js {
        match target.as_str() {
            Some("brightness") => monitor.get("brightness"),
            Some("sdr") => {
                let level = monitor.get("sdrLevel");
                if level.is_nullish() {
                    Js::Num(0.0)
                } else {
                    level
                }
            }
            Some("contrast") => self.get_vcp(monitor, &Js::Num(f64::from(0x12))).await,
            Some("volume") => self.get_vcp(monitor, &Js::Num(f64::from(0x62))).await,
            Some("powerState") => self.get_vcp(monitor, &Js::Num(f64::from(0xD6))).await,
            // Get VCP
            _ => self.get_vcp(monitor, &Js::Num(target.parse_int())).await,
        }
    }

    /// `doHotkey(hotkey, options)`: run a hotkey's actions. Each hotkey runs
    /// at most every 100 ms, and one at a time.
    /// `skip_internal_brightness_offset` is `options.skipInternalBrightnessOffset`.
    pub async fn do_hotkey(&self, hotkey: Js, skip_internal_brightness_offset: bool) {
        let now = self.now();
        let id = hotkey.get("id").to_js_string();
        {
            let s = self.st();
            let h = &s.automation.hotkeys;
            let throttled = h
                .hotkey_throttle
                .get(&id)
                .is_some_and(|last| !(now > last + 100.0));
            if h.doing_hotkey || throttled {
                return;
            }
        }
        let actions = hotkey.get("actions");
        if !actions.get("length").truthy() {
            return;
        }

        {
            let mut s = self.st();
            s.automation.hotkeys.hotkey_throttle.insert(id.clone(), now);
            s.automation.hotkeys.doing_hotkey = true;
        }
        let mut show_overlay = false;
        self.set_recently_interacted(true);

        // First let's figure out where we're at in the cycle, if applicable
        let mut has_checked_first_cycle_action = false;

        'actions: for action in actions.items() {
            let kind = action.get("type");
            let kind = kind.as_str().unwrap_or_default();
            let target = action.get("target");

            // Read current brightness first if that hasn't happened recently
            if kind != "refresh" && self.st().last_refresh_monitors < self.now() - 10000.0 {
                self.refresh_known_brightness().wait().await;
            }

            match kind {
                "off" => {
                    show_overlay = false;
                    let mode = self.settings().get("sleepAction");
                    let mode = if mode.is_undefined() {
                        "ps".to_owned()
                    } else {
                        mode.to_js_string()
                    };
                    self.sleep_displays(&mode, 500.0);
                }
                "refresh" => {
                    show_overlay = false;
                    self.refresh_monitors(true, true, false, false, false, None)
                        .await;
                }
                "set" | "offset" | "cycle" => {
                    let settings = self.settings();
                    // Build list of all applicable monitors
                    let mut hotkey_monitors: Vec<(Js, Js)> = Vec::new();

                    // Determine applicable monitors and new values
                    for monitor in self.monitors().values() {
                        let mut applicable = false;
                        if action.get("allMonitors").truthy()
                            || (settings.get("linkedLevelsActive").truthy()
                                && !settings.get("hotkeysBreakLinkedLevels").truthy())
                        {
                            // Target all monitors
                            applicable = true;
                        } else {
                            let chosen = action.get("monitors");
                            if chosen.is_nullish() {
                                // `Object.keys(undefined)` throws: the action stops
                                info!("HOTKEY ERROR: no monitors for action");
                                continue 'actions;
                            }
                            if !chosen.keys().is_empty()
                                && chosen.get(&monitor.get("id").to_js_string()).truthy()
                            {
                                // Target specified monitors
                                applicable = true;
                            }
                        }

                        if skip_internal_brightness_offset
                            && kind == "offset"
                            && target.strict_eq(&Js::from("brightness"))
                            && monitor.get("type").strict_eq(&Js::from("wmi"))
                        {
                            applicable = false;
                        }

                        if !applicable {
                            continue;
                        }
                        // Determine new value
                        let new_value = match kind {
                            "offset" => {
                                let current = self.hotkey_target_value(&monitor, &target).await;
                                Js::Num(current.to_number() + action.get("value").parse_int())
                            }
                            "cycle" => {
                                let values = action.get("values");
                                // Nothing to cycle through. Returning here would
                                // leave doingHotkey set, which blocks every
                                // hotkey until restart.
                                if !values.get("length").truthy() {
                                    continue;
                                }
                                // The JavaScript reads the current value to
                                // compare with the cycle, but the comparison
                                // is disabled (`if (true || ...)`).
                                let _current = self.hotkey_target_value(&monitor, &target).await;
                                let len = values.get("length").to_number();
                                let index = {
                                    let mut s = self.st();
                                    let indexes = &mut s.automation.hotkeys.hotkey_cycle_indexes;
                                    let index = indexes.entry(id.clone()).or_insert(0.0);
                                    // Update cycle if it's the first "cycle" action
                                    if !has_checked_first_cycle_action {
                                        has_checked_first_cycle_action = true;
                                        if *index >= len - 1.0 {
                                            // End of list, reset
                                            *index = 0.0;
                                        } else {
                                            // Next value
                                            *index += 1.0;
                                        }
                                    }
                                    *index
                                };
                                values.get(&tt_settings::js::number_to_string(index))
                            }
                            _ => Js::Num(action.get("value").parse_int()),
                        };
                        hotkey_monitors.push((monitor, new_value));
                    }

                    // Apply change
                    let monitors = self.monitors();
                    for (monitor, value) in hotkey_monitors {
                        match target.as_str() {
                            Some("brightness") => {
                                let target_monitor =
                                    monitors.get(&monitor.get("key").to_js_string());
                                if !target_monitor.truthy() {
                                    // `monitors[monitor.key].brightness = ...` throws
                                    info!(
                                        "HOTKEY ERROR: monitor {} is gone",
                                        monitor.get("key").to_js_string()
                                    );
                                    continue 'actions;
                                }
                                target_monitor.put("brightness", hotkey_brightness(&value));
                                self.send_to_all_windows("monitors-updated", &monitors);
                                self.update_brightness_throttle(
                                    &monitor.get("id"),
                                    &target_monitor.get("brightness"),
                                    true,
                                    false,
                                    &Js::from("brightness"),
                                    false,
                                );
                                self.pause_monitor_updates(); // Stop incoming updates for a moment to prevent judder

                                // Break linked levels
                                let settings = self.settings();
                                if settings.get("hotkeysBreakLinkedLevels").truthy()
                                    && settings.get("linkedLevelsActive").truthy()
                                {
                                    info!("Breaking linked levels due to hotkey.");
                                    self.write_settings(
                                        &obj([("linkedLevelsActive", false.into())]),
                                        true,
                                        true,
                                    );
                                }
                                show_overlay = true;
                            }
                            Some("sdr") => {
                                self.update_brightness_throttle(
                                    &monitor.get("id"),
                                    &Js::Num(value.parse_int()),
                                    false,
                                    true,
                                    &Js::from("sdr"),
                                    false,
                                );
                            }
                            Some("volume") => {
                                // Port: volume goes to the display as a whole
                                // number from 0 to its maximum (plan section 10:
                                // a reported 65535 with a current value of 100
                                // or less means 100), sent raw like the volume
                                // sliders. The JavaScript sent any integer
                                // through the 0-100 feature mapping, so an
                                // offset below 0 wrapped to full volume.
                                let maximum = self.volume_maximum_for(&monitor);
                                let level = tt_core::util::min_max(value.parse_int(), 0.0, maximum);
                                self.update_brightness_throttle(
                                    &monitor.get("id"),
                                    &Js::Num(level),
                                    false,
                                    true,
                                    &Js::from("volume-raw"),
                                    false,
                                );
                                self.send_to_all_windows("monitors-updated", &monitors);
                            }
                            _ => {
                                let vcp_code = match target.as_str() {
                                    Some("contrast") => Js::from("0x12"),
                                    // Fix (plan section 11): the JavaScript read
                                    // power state from 0xD6 but wrote 0xD2.
                                    Some("powerState") => Js::from("0xD6"),
                                    _ => target.clone(),
                                };
                                self.update_brightness_throttle(
                                    &monitor.get("id"),
                                    &Js::Num(value.parse_int()),
                                    false,
                                    true,
                                    &Js::Num(vcp_code.parse_int()),
                                    false,
                                );
                                self.send_to_all_windows("monitors-updated", &monitors);
                            }
                        }
                    }
                }
                _ => {}
            }

            // Show brightness overlay, if applicable
            // If panel isn't open, use the overlay
            let panel_visible = self
                .events_platform()
                .is_some_and(|p| p.panel_state() == PanelState::Visible);
            if show_overlay && !panel_visible {
                self.hotkey_overlay_start(3000.0, true);
            }
        }

        self.st().automation.hotkeys.doing_hotkey = false;
    }

    /// The volume maximum of a display, by `getVolumeMaximum`: the user's
    /// override, else the reported maximum (65535 with a current value of
    /// 100 or less counts as 100).
    pub fn volume_maximum_for(&self, monitor: &Js) -> f64 {
        let feature = monitor
            .get("features")
            .get(tt_core::features::VOLUME)
            .to_json()
            .unwrap_or(Value::Null);
        let settings = self
            .settings()
            .get("monitorFeaturesSettings")
            .get(&monitor.get("hwid").at(1).to_js_string())
            .get(tt_core::features::VOLUME)
            .to_json()
            .unwrap_or(Value::Null);
        tt_core::features::volume_maximum(&feature, &settings)
    }

    /// `currentOverlayType()`: the profile's overlay type, or the default.
    pub fn current_overlay_type(&self) -> String {
        let mut overlay_type = self
            .st()
            .automation
            .profiles
            .current_profile
            .get("overlayType");
        if !overlay_type.truthy() || overlay_type.loose_eq(&Js::from("normal")) {
            overlay_type = self.settings().get("defaultOverlayType");
        }
        let overlay_type = overlay_type.to_js_string();
        info!("overlayType: {overlay_type}");
        overlay_type
    }

    /// `hotkeyOverlayTimeout` is set: the overlay is up.
    pub fn hotkey_overlay_active(&self) -> bool {
        self.st()
            .automation
            .hotkeys
            .hotkey_overlay_timeout
            .is_some()
    }

    /// `hotkeyOverlayStart(timeout, force)`: show the overlay (if it isn't
    /// already) and hide it `timeout` ms from now. Defaults are 3000, true.
    pub fn hotkey_overlay_start(&self, timeout: f64, force: bool) -> bool {
        if self.current_overlay_type() == "disabled" {
            return false;
        }
        // Port: without windows there's no overlay. The JavaScript always
        // had a window here, or retried every 333 ms until it did; without
        // one that retry would run for good.
        let Some(platform) = self.automation_platform() else {
            return false;
        };
        if !platform.has_panel_window() {
            return false;
        }
        if self.st().automation.hotkeys.can_reposition {
            self.hotkey_overlay_show();
        }
        // Resume mouse events if disabled
        self.pause_mouse_events(false);

        if let Some(old) = self.st().automation.hotkeys.hotkey_overlay_timeout.take() {
            old.clear();
        }
        let timer = self.set_timeout(timeout, move |app| {
            app.hotkey_overlay_hide(force);
        });
        self.st().automation.hotkeys.hotkey_overlay_timeout = Some(timer);
        true
    }

    /// `hotkeyOverlayShow()`: the window part is the platform's; this counts
    /// the sliders it shows and records that the panel can't be
    /// repositioned while it's up.
    pub fn hotkey_overlay_show(&self) -> bool {
        let overlay_type = self.current_overlay_type();
        if overlay_type == "disabled" {
            return false;
        }
        let Some(platform) = self.automation_platform() else {
            return false;
        };
        let settings = self.settings();
        let mut monitor_count = 0;
        for monitor in self.monitors().values() {
            // Fix (checklist O12): the panel's rule for a slider (C5). The
            // JavaScript counted every `ddcci` display, even one without a
            // brightness control, and no display with only HDR, so the
            // overlay could be the wrong height for its rows.
            let shown_type = match monitor.get("type").as_str() {
                Some("studio-display" | "wmi" | "software") => true,
                Some("ddcci") if monitor.get("brightnessType").truthy() => true,
                _ => {
                    monitor.get("hdr").strict_eq(&Js::from("active"))
                        || self.uses_gamma_slider(&monitor)
                }
            };
            let hidden = settings
                .get("hideDisplays")
                .get(&monitor.get("key").to_js_string())
                .strict_eq(&Js::Bool(true));
            if shown_type && !hidden {
                monitor_count += 1;
            }
        }
        if monitor_count > 0 && settings.get("linkedLevelsActive").truthy() {
            monitor_count = 1;
        }
        if !platform.hotkey_overlay_show(monitor_count, &overlay_type) {
            return false;
        }
        self.st().automation.hotkeys.can_reposition = false;
        true
    }

    /// `hotkeyOverlayHide(force)`: hide the overlay, unless it has focus
    /// and isn't forced, in which case look again in 333 ms.
    pub fn hotkey_overlay_hide(&self, force: bool) -> bool {
        let Some(platform) = self.automation_platform() else {
            return false;
        };
        if !platform.has_panel_window() {
            // The window went away: nothing is showing, so stop here
            if let Some(timer) = self.st().automation.hotkeys.hotkey_overlay_timeout.take() {
                timer.clear();
            }
            return false;
        }
        if !force && platform.panel_window_focused() {
            self.hotkey_overlay_start(333.0, true);
            return false;
        }

        if let Some(timer) = self.st().automation.hotkeys.hotkey_overlay_timeout.take() {
            timer.clear();
        }
        self.st().automation.hotkeys.can_reposition = true;
        platform.hotkey_overlay_hide();

        // Pause mouse events if scroll shortcut is not enabled
        self.pause_mouse_events(true);
        true
    }
}
