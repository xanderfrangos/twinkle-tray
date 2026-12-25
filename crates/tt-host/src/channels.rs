//! The windows' messages to the host: the `ipcMain.on` handlers of
//! `src/electron.js` that do more than manage a window (2432–2502,
//! 3854–3978, 5497–5512, 6191). The shell (phase 5) hands every message
//! from a window to [`App::handle_ui_message`] and handles the ones it
//! declines itself.
//!
//! Port: left to the shell, being window work: `open-settings-file`,
//! `open-settings`, `log`, `open-url`, `panel-height`, `panel-hidden`,
//! `blur-panel`, `show-acrylic`, `close-intro`, the window buttons and the
//! Mica wallpaper messages. The update messages are in
//! [`crate::updates`], `save-report` in [`crate::shell`].
//! `get-window-history` and `set-native-hotkey-recording` come from the
//! settings window and are answered from automation's state.
//! `apply-last-known-monitors` is dead code (plan section 11) and isn't
//! ported.

use crate::app::App;
use crate::brightness::is_finite_number;
use log::info;
use tt_jsval::{Js, arr, obj};

/// `Number.isInteger(value) && value >= 0 && value <= 0xFFFF`.
fn is_raw_vcp_value(value: &Js) -> bool {
    is_finite_number(value)
        && value.to_number().fract() == 0.0
        && (0.0..=65535.0).contains(&value.to_number())
}

impl App {
    /// A message from a window, by channel. Returns false for a channel the
    /// core doesn't handle.
    pub fn handle_ui_message(&self, channel: &str, data: &Js) -> bool {
        match channel {
            "request-localization" => self.on_request_localization(),
            "send-settings" => self.on_send_settings(data),
            "request-ddc-safety-status" => self.on_request_ddc_safety_status(),
            "retry-ddc-validation" => self.on_retry_ddc_validation(),
            "request-settings" => self.on_request_settings(),
            "reset-settings" => self.on_reset_settings(),
            "request-colors" => self.on_request_colors(),
            "update-brightness" => self.on_update_brightness(data),
            "request-monitors" => self.on_request_monitors(),
            "full-refresh" => self.on_full_refresh(data),
            "flush-vcp-cache" => self.on_flush_vcp_cache(),
            "get-sliders-locked" => self.on_get_sliders_locked(),
            "pause-updates" => self.pause_monitor_updates(),
            "sleep-displays" => self.on_sleep_displays(),
            "sleep-display" => self.on_sleep_display(data),
            "set-volume" => self.on_set_volume(data),
            "set-vcp" => self.on_set_vcp(data),
            "set-sdr-brightness" => self.on_set_sdr_brightness(data),
            "set-gamma-brightness" => self.on_set_gamma_brightness(data),
            "get-coordinates" => {
                self.spawn(|app| async move { app.get_and_apply_user_coordinates().await })
            }
            "check-for-updates" => self.on_check_for_updates(),
            "ignore-update" => self.on_ignore_update(data),
            "clear-update" => self.on_clear_update(),
            "get-update" => self.on_get_update(data),
            "save-report" => self.on_save_report(),
            "get-window-history" => {
                let history = self.window_history();
                self.send_to_all_windows("window-history", &history);
            }
            "set-native-hotkey-recording" => self.set_native_hotkey_recording(data.truthy()),
            _ => return false,
        }
        true
    }

    /// The core's part of `createSettings`, as the window opens: sort the
    /// time-of-day adjustments by time, "least obtrusive to the UI", so the
    /// window shows them in order.
    ///
    /// Port: a time that doesn't parse made the JavaScript comparator return
    /// `NaN`, which leaves the order up to the engine. Those go last here,
    /// in the order they had.
    pub fn settings_window_opened(&self) {
        let settings = self.settings();
        let times = settings.get("adjustmentTimes");
        if !times.get("length").truthy() {
            return;
        }
        let mut items = times.items();
        let minutes = |item: &Js| {
            item.get("time")
                .to_json()
                .and_then(|time| tt_core::util::parse_time(&time).ok())
                .filter(|m| !m.is_nan())
                .unwrap_or(f64::INFINITY)
        };
        items.sort_by(|a, b| minutes(a).total_cmp(&minutes(b)));
        let _ = settings.set("adjustmentTimes", arr(items));
    }

    /// The settings window's `closed` event: stop recording hotkeys, which
    /// lets the brightness keys back in.
    pub fn settings_window_closed(&self) {
        self.set_native_hotkey_recording(false);
    }

    /// `request-localization`.
    pub fn on_request_localization(&self) {
        let localization = self.st().localization.clone();
        self.send_to_all_windows("localization-updated", &localization);
    }

    /// `send-settings`: `{ newSettings, sendUpdate }` from the settings window.
    pub fn on_send_settings(&self, data: &Js) {
        let new_settings = data.get("newSettings");
        info!("Recieved new settings {}", new_settings.stringify());
        if new_settings
            .get("preferredDDCCIMethod")
            .strict_eq(&Js::from("accurate"))
            && self.get_ddc_safety_status().truthy()
        {
            self.retry_ddcci_validation(new_settings);
            return;
        }
        let new_settings = if new_settings.is_undefined() {
            Js::obj()
        } else {
            new_settings
        };
        // `undefined` takes writeSettings' default
        let send_update = data.get("sendUpdate");
        let send_update = send_update.is_undefined() || send_update.truthy();
        self.write_settings(&new_settings, true, send_update);
    }

    /// `request-ddc-safety-status`.
    ///
    /// Port: the JavaScript answered only the window that asked; the core
    /// doesn't know which one did, so every window gets the status.
    pub fn on_request_ddc_safety_status(&self) {
        self.send_ddc_safety_status();
    }

    /// `retry-ddc-validation`.
    pub fn on_retry_ddc_validation(&self) {
        self.retry_ddcci_validation(obj([("preferredDDCCIMethod", "auto".into())]));
    }

    /// `request-settings`, and the theme with it.
    pub fn on_request_settings(&self) {
        self.get_settings();
        self.get_theme_registry();
    }

    /// `reset-settings`: back to the defaults, and forget the known displays.
    pub fn on_reset_settings(&self) {
        // Port: the JavaScript restored the defaults made at start-up, with
        // that session's random `udpKey` and `uuid`. Fresh ones are made
        // here; without the platform, the current ones are kept. The
        // defaults ask for `udpKey`, then `uuid`.
        let current = self.settings();
        let mut uuids = ["udpKey", "uuid"]
            .map(|key| {
                self.events_platform()
                    .and_then(|p| p.new_uuid())
                    .unwrap_or_else(|| current.get(key).to_js_string())
            })
            .into_iter();
        let mut env = tt_settings::Env {
            is_dev: self.opts.is_dev,
            app_version: self.opts.app_version.clone(),
            app_build: self.opts.app_build.clone(),
            is_really_win11: self.opts.is_really_win11,
            new_uuid: Box::new(move || uuids.next().unwrap_or_default()),
        };
        let defaults = tt_settings::defaults::defaults(&mut env);
        let defaults = Js::from_json(&serde_json::Value::Object(defaults));
        self.st().settings = defaults.clone();
        info!("Resetting settings");
        let known = Js::obj();
        self.st().last_known_displays = Some(known.clone());
        if std::fs::write(self.opts.known_displays_path(), known.stringify()).is_err() {
            log::error!("Couldn't update known displays file.");
        }
        // Fix (checklist SG23): only `userClosedIntro` was processed as new,
        // so hotkeys, the light sensor, the DDC/CI method and everything else
        // applied on a change kept their old values until a restart. Every
        // setting is processed now.
        let all = defaults.shallow_copy();
        all.put("userClosedIntro", true);
        self.write_settings(&all, true, true);
    }

    /// `request-colors`: the accent colours, then the theme.
    pub fn on_request_colors(&self) {
        self.send_to_all_windows("update-colors", &self.get_accent_colors());
        self.get_theme_registry();
    }

    /// `update-brightness`: `{ index, level }` from a flyout slider.
    pub fn on_update_brightness(&self, data: &Js) {
        self.set_recently_interacted(true);
        self.update_brightness(
            &data.get("index"),
            &data.get("level"),
            true,
            &Js::from("brightness"),
            true,
            false,
        );

        // If overlay is visible, keep it open
        if self.hotkey_overlay_active() {
            self.hotkey_overlay_start(3000.0, true);
        }
    }

    /// `request-monitors`.
    pub fn on_request_monitors(&self) {
        self.send_to_all_windows("monitors-updated", &self.monitors());
    }

    /// `full-refresh`: `forceUpdate` (default false) also sends the
    /// monitors when the refresh ends.
    pub fn on_full_refresh(&self, force_update: &Js) {
        let force_update = force_update.truthy();
        let refresh = self.refresh_monitors(true, false, false, false, false, None);
        self.spawn(|app| async move {
            refresh.await;
            if force_update {
                app.send_to_all_windows("monitors-updated", &app.monitors());
            }
        });
    }

    /// `flush-vcp-cache`.
    pub fn on_flush_vcp_cache(&self) {
        self.monitors_thread_send(obj([("type", "flushvcp".into())]));
    }

    /// `get-sliders-locked`.
    pub fn on_get_sliders_locked(&self) {
        let locked = self.st().sliders_locked;
        self.send_to_all_windows("sliders-locked", &Js::Bool(locked));
    }

    /// `sleep-displays`: turn the displays off the way `sleepAction` says.
    pub fn on_sleep_displays(&self) {
        let action = self.settings().get("sleepAction");
        // `undefined` takes sleepDisplays' default
        let mode = if action.is_undefined() {
            "ps".to_owned()
        } else {
            action.to_js_string()
        };
        self.sleep_displays(&mode, 1000.0);
    }

    /// `sleep-display`: toggle one display's power over DDC/CI.
    pub fn on_sleep_display(&self, hwid: &Js) {
        let hwid = hwid.to_js_string();
        self.spawn(|app| async move {
            app.turn_off_display_ddc(&hwid, true).await;
        });
    }

    /// `set-volume`: `{ monitor, value }`, the value in the display's raw
    /// units.
    pub fn on_set_volume(&self, values: &Js) {
        let value = values.get("value");
        if !is_raw_vcp_value(&value) {
            return;
        }
        self.set_recently_interacted(true);
        self.update_brightness_throttle(
            &values.get("monitor"),
            &value,
            false,
            true,
            &Js::from("volume-raw"),
            false,
        );
    }

    /// `set-vcp`: `{ monitor, code, value, raw }`.
    ///
    /// The panel's `setVCP` handler (`panel-preload.js:426`) threw after
    /// sending, on names that don't exist (plan section 11). Nothing here
    /// depends on what it did after the send: `updateBrightness` records the
    /// feature's new value on the host's monitor, and the next
    /// `monitors-updated` carries it to the panel. The fix is in the panel.
    pub fn on_set_vcp(&self, values: &Js) {
        let raw = values.get("raw").strict_eq(&Js::Bool(true));
        if raw && !is_raw_vcp_value(&values.get("value")) {
            return;
        }
        self.set_recently_interacted(true);
        self.update_brightness_throttle(
            &values.get("monitor"),
            &values.get("value"),
            false,
            true,
            &values.get("code"),
            raw,
        );
    }

    /// `set-sdr-brightness`: `{ monitor, value }`.
    pub fn on_set_sdr_brightness(&self, values: &Js) {
        self.set_recently_interacted(true);
        self.update_brightness_throttle(
            &values.get("monitor"),
            &values.get("value"),
            false,
            true,
            &Js::from("sdr"),
            false,
        );
    }

    /// `set-gamma-brightness`: `{ monitor, value }`.
    pub fn on_set_gamma_brightness(&self, values: &Js) {
        self.set_recently_interacted(true);
        self.set_gamma_brightness_throttle(
            &values.get("monitor").to_js_string(),
            values.get("value").to_number(),
        );
    }
}
