//! Settings: loading, `writeSettings` with its 333 ms save debounce, and the
//! core half of `processSettings`. Port of `src/electron.js` lines 1110–1578
//! and 2434–2437.
//!
//! Loading and the upgrades from older files are `tt-settings`. The parts of
//! `processSettings` that touch windows go to the platform
//! (`Platform::settings_processed`); the theme, tray, start-up entry,
//! updates and analytics are here, through `crate::shell`.

use crate::app::App;
use log::info;
use serde_json::Value;
use std::path::Path;
use tt_jsval::{Js, obj};
use tt_settings::{Env, LoadReport, SettingsFile};

/// `readSettings(false)`: defaults, the file, the upgrades, as a live object.
/// The report says what loading found; [`App::apply_load_report`] acts on it.
pub fn load_settings(path: &Path, env: &mut Env) -> (Js, LoadReport) {
    let (file, report) = SettingsFile::load(path, env);
    if let Some(error) = &report.read_error {
        log::error!("Couldn't load settings {error}");
        if let Some(aside) = &report.kept_aside {
            log::error!(
                "The unreadable settings file was kept as {}",
                aside.display()
            );
        }
        if report.from_backup {
            log::error!("Using the settings from the last good save instead.");
        }
    }
    (Js::from_json(&Value::Object(file.doc().clone())), report)
}

impl App {
    /// The parts of loading that reach past the settings themselves.
    pub fn apply_load_report(&self, report: &LoadReport) {
        // `lastKnownDisplays = {}`: settings from before 1.16 drop the old
        // known displays, which earlier versions recorded wrongly
        if report.reset_known_displays {
            self.st().last_known_displays = Some(Js::obj());
        }
    }
}

impl App {
    /// `writeSettings(newSettings, processAfter, sendUpdate)`.
    pub fn write_settings(&self, new_settings: &Js, process_after: bool, send_update: bool) {
        self.settings().assign(new_settings);
        if self.st().write_settings_timeout.is_none() {
            let timer = self.set_timeout(333.0, |app| {
                app.st().write_settings_timeout = None;
                app.save_settings_now();
            });
            self.st().write_settings_timeout = Some(timer);
        }
        if process_after {
            self.process_settings(new_settings, send_update);
        }
    }

    /// The debounced save itself. Also called at quit, so a pending change
    /// isn't lost (fix, plan section 11).
    pub fn save_settings_now(&self) {
        if let Some(timer) = self.st().write_settings_timeout.take() {
            timer.clear();
        }
        let Some(Value::Object(doc)) = self.settings().to_json() else {
            return;
        };
        let path = self.opts.settings_path();
        if let Err(e) = SettingsFile::from_doc(doc).save(&path) {
            log::error!("Couldn't save settings. {} {e}", path.display());
        }
    }

    /// `getSettings()`.
    pub fn get_settings(&self) {
        self.process_settings(&Js::obj(), true);
        self.send_to_all_windows("settings-updated", &self.settings());
    }

    /// `processSettings(newSettings, sendUpdate)`: react to changed settings.
    pub fn process_settings(&self, new_settings: &Js, send_update: bool) {
        let settings = self.settings();
        let mut rebuild_tray = false;
        let mut should_refresh_monitors = false;
        let mut should_read_brightness = false;
        let changed = |key: &str| !new_settings.get(key).is_undefined();
        let is_bool = |key: &str| matches!(new_settings.get(key), Js::Bool(_));

        settings.put("settingsVer", format!("v{}", self.opts.app_version));
        settings.put(
            "settingsBuild",
            self.opts.app_build.clone().map_or(Js::Undefined, Js::from),
        );

        if settings.get("theme").truthy() {
            self.apply_native_theme();
            self.send_to_all_windows("theme-settings", &self.last_theme());
        }

        self.handle_accent_change();

        self.update_startup_option(settings.get("openAtLogin").truthy());

        let monitors = self.monitors();
        self.apply_order(&monitors);
        self.apply_remaps(&monitors);

        if changed("adjustmentTimes") {
            self.st().last_time_event = None;
            self.restart_background_update();
            rebuild_tray = true;
        }

        if changed("hotkeys") {
            self.apply_hotkeys(&self.monitors());
        }

        if changed("language") {
            self.get_localization();
            rebuild_tray = true;
        }

        if changed("monitorFeatures") {
            should_refresh_monitors = true;
            let new_features = new_settings.get("monitorFeatures");
            for monitor_id in new_features.keys() {
                for vcp in new_features.get(&monitor_id).keys() {
                    // Add settings for VCP code if it doesn't exist
                    let new_feature_settings = new_settings
                        .get("monitorFeaturesSettings")
                        .get(&monitor_id)
                        .get(&vcp);
                    let feature_settings = settings.get("monitorFeaturesSettings");
                    if !new_feature_settings.truthy()
                        && !feature_settings.get(&monitor_id).get(&vcp).truthy()
                    {
                        if !feature_settings.get(&monitor_id).truthy() {
                            feature_settings.put(&monitor_id, Js::obj());
                        }
                        feature_settings.get(&monitor_id).put(
                            &vcp,
                            obj([
                                ("icon", "e897".into()),
                                ("iconType", "windows".into()),
                                ("iconText", "".into()),
                                ("iconPath", "".into()),
                                ("min", 0.into()),
                                ("max", 100.into()),
                                ("maxVisual", 100.into()),
                                ("linked", false.into()),
                            ]),
                        );
                    }
                }
            }
        }

        if changed("userDDCBrightnessVCPs") || changed("disableDDCDisplays") {
            should_refresh_monitors = true;
        }

        if self.st().app_ready && new_settings.get("preferredDDCCIMethod").truthy() {
            self.monitors_thread_send(obj([("type", "flushvcp".into())]));
            self.set_timeout(500.0, |app| {
                let refresh = app.refresh_monitors(true, false, false, false, false, None);
                crate::rt::spawn(async move {
                    refresh.await;
                });
            });
        }

        self.apply_udp_setting(changed("udpRemote") || changed("udpPortStart"));

        if changed("logging") {
            self.platform
                .set_logging_enabled(settings.get("logging").truthy());
        }

        if is_bool("detectIdleTimeEnabled") {
            rebuild_tray = true;
        }

        if changed("windowsStyle") {
            let style = new_settings.get("windowsStyle");
            let is_win11 = match style.as_str() {
                Some("win11") => true,
                Some("win10") => false,
                _ => self.opts.is_really_win11,
            };
            settings.put("isWin11", is_win11);
            new_settings.put("useAcrylic", settings.get("useAcrylic"));
            self.send_to_all_windows("theme-settings", &self.last_theme());
        }

        if changed("useAcrylic") {
            let last_theme = self.last_theme();
            last_theme.put("UseAcrylic", new_settings.get("useAcrylic"));
            self.send_to_all_windows("theme-settings", &last_theme);
        }

        if changed("icon") {
            self.update_tray_icon();
        }

        if changed("checkForUpdates") {
            if new_settings
                .get("checkForUpdates")
                .strict_eq(&Js::Bool(false))
            {
                self.st().shell.latest_version = Js::Bool(false);
                self.send_latest_version();
            } else {
                self.st().shell.last_check = None;
            }
        }

        if is_bool("isDev") {
            rebuild_tray = true;
        }

        if changed("useSoftwareBrightnessFallback") {
            should_refresh_monitors = true;
        }

        // Detection method overrides only apply to the next scan
        if changed("disableWMI")
            || changed("disableWMIC")
            || changed("disableWin32")
            || changed("disableAppleStudio")
        {
            should_refresh_monitors = true;
        }

        if changed("gammaAsMainSliderDisplays") || changed("extendMinimumDisplays") {
            let previous = self.st().last_gamma_opt_ins.clone().unwrap_or_default();
            self.restore_unused_gamma_ramps(&previous);
            self.st().extended_minimum_pinned.clear(); // The next slider move writes hardware again
            should_refresh_monitors = true;
        } else if changed("extendMinimumBreakpoints") {
            // Only the slider mapping changed, so reading brightness is
            // enough to remap the slider.
            should_read_brightness = true;
        }
        let opt_ins = self.get_gamma_opt_ins();
        self.st().last_gamma_opt_ins = Some(opt_ins);

        if settings.get("profiles").truthy() {
            rebuild_tray = true;
            if settings.get("profiles").get("length").to_number() > 0.0 {
                if !self.focus_tracking_active() {
                    self.start_focus_tracking();
                }
            } else if self.focus_tracking_active() {
                self.stop_focus_tracking();
            }
        }

        if new_settings.get("branch").truthy() {
            self.st().shell.last_check = None;
            settings.put("dismissedUpdate", false);
            self.check_for_updates(false);
        }

        let light_sensor = new_settings.get("lightSensor");
        if light_sensor.truthy() {
            self.light_sensor_change_settings(&light_sensor);
        }

        self.apply_analytics_setting();

        if rebuild_tray {
            self.set_tray_menu();
        }

        // The windows: panel restart, materials, Mica, killWhenIdle
        self.platform.settings_processed(new_settings, &settings);

        if self.st().monitors_thread_ready {
            self.monitors_thread_send(obj([
                ("type", "settings".into()),
                ("settings", settings.clone()),
            ]));
            self.monitors_thread_send(obj([
                ("type", "ddcBrightnessVCPs".into()),
                ("ddcBrightnessVCPs", self.get_ddc_brightness_vcps()),
            ]));
        }

        if send_update {
            self.send_to_all_windows("settings-updated", &settings);
        }
        if should_refresh_monitors {
            info!("Settings changed what the worker detects. Refreshing.");
            let refresh = self.refresh_monitors(true, true, false, false, false, None);
            crate::rt::spawn(async move {
                refresh.await;
            });
        } else if should_read_brightness {
            let refresh = self.refresh_monitors(false, true, false, false, false, None);
            crate::rt::spawn(async move {
                refresh.await;
            });
        }
    }
}
