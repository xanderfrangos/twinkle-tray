//! Brightness and VCP writes: the gamma helpers, the per-control throttles,
//! `updateBrightness` with its redirects, linked features, transitions and
//! turning displays off. Port of `src/electron.js` lines 1580–1760 and
//! 3255–3840, plus `setTrayPercent`.

use crate::app::{App, ThrottleState, ThrottledUpdate};
use crate::worker::join_hwid;
use log::info;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use tt_core::brightness::{
    GAMMA_BRIGHTNESS_MIN, calibration_points, extended_minimum_breakpoint, normalize_brightness,
    slider_level_to_gamma_level,
};
use tt_jsval::{Js, obj, vcp_str};
use tt_settings::js::{number_to_string, round};

/// `normalizeBrightness(brightness, normalize, min, max, calibrationPoints)`
/// with a display's own fields, which may be missing (`undefined` takes the
/// default, as JavaScript's default parameters do).
pub fn normalize_js(brightness: f64, normalize: bool, min: &Js, max: &Js, calibration: &Js) -> f64 {
    let min = if min.is_undefined() {
        0.0
    } else {
        min.to_number()
    };
    let max = if max.is_undefined() {
        100.0
    } else {
        max.to_number()
    };
    let points = calibration_points(calibration.to_json().as_ref());
    normalize_brightness(brightness, normalize, min, max, &points)
}

/// `parseFloat(x)`: the longest number at the start of the text.
pub fn parse_float(value: &Js) -> f64 {
    if let Js::Num(n) = value {
        return *n;
    }
    let text = value.to_js_string();
    let text = text.trim_start();
    if text.starts_with("Infinity") || text.starts_with("+Infinity") {
        return f64::INFINITY;
    }
    if text.starts_with("-Infinity") {
        return f64::NEG_INFINITY;
    }
    let candidate = text
        .bytes()
        .take_while(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
        .count();
    (1..=candidate)
        .rev()
        .find_map(|i| text[..i].parse::<f64>().ok())
        .unwrap_or(f64::NAN)
}

/// `Number.isFinite(x)`: only numbers count, not numeric text.
pub fn is_finite_number(value: &Js) -> bool {
    matches!(value, Js::Num(n) if n.is_finite())
}

/// `` `0x${parseInt(x).toString(16)}` ``: lower-case hex, unlike `vcpStr`.
pub fn lower_hex(value: &Js) -> String {
    let n = value.parse_int();
    if n.is_nan() {
        return "0xNaN".into();
    }
    let sign = if n < 0.0 { "-" } else { "" };
    format!("0x{sign}{:x}", n.abs() as u64)
}

/// `minMax(value, min, max)`.
pub fn min_max(value: f64, min: f64, max: f64) -> f64 {
    tt_core::util::min_max(value, min, max)
}

impl App {
    fn display_setting(&self, setting: &str, monitor: &Js) -> Js {
        self.settings()
            .get(setting)
            .get(&monitor.get("key").to_js_string())
    }

    /// `canUseGammaRamp(monitor)`.
    pub fn can_use_gamma_ramp(monitor: &Js) -> bool {
        !monitor.get("hdr").strict_eq(&Js::from("active"))
    }

    /// `usesGammaSlider(monitor)`.
    pub fn uses_gamma_slider(&self, monitor: &Js) -> bool {
        if !self
            .display_setting("gammaAsMainSliderDisplays", monitor)
            .truthy()
        {
            return false;
        }
        if !Self::can_use_gamma_ramp(monitor) {
            return false;
        }
        monitor.get("gammaBrightness").to_number() >= 0.0
    }

    /// `usesExtendedMinimum(monitor)`.
    pub fn uses_extended_minimum(&self, monitor: &Js) -> bool {
        if !self
            .display_setting("extendMinimumDisplays", monitor)
            .truthy()
        {
            return false;
        }
        if !Self::can_use_gamma_ramp(monitor) || self.uses_gamma_slider(monitor) {
            return false;
        }
        if !(monitor.get("gammaBrightness").to_number() >= 0.0) {
            return false;
        }
        matches!(
            monitor.get("type").as_str(),
            Some("ddcci" | "wmi" | "studio-display")
        )
    }

    /// `getExtendedMinimumBreakpoint(monitor)`.
    pub fn get_extended_minimum_breakpoint(&self, monitor: &Js) -> f64 {
        let setting = self.display_setting("extendMinimumBreakpoints", monitor);
        extended_minimum_breakpoint(setting.to_json().as_ref())
    }

    /// `isAtExtendedMinimumFloor(monitor, hardwareLevel)`.
    pub fn is_at_extended_minimum_floor(&self, monitor: &Js, hardware_level: f64) -> bool {
        let pinned = self
            .st()
            .extended_minimum_pinned
            .has(&monitor.get("id").to_js_string());
        tt_core::brightness::is_at_extended_minimum_floor(
            hardware_level,
            pinned,
            monitor.get("gammaBrightness").to_number(),
        )
    }

    /// `getExtendedMinimumLevel(monitor, hardwareLevel)`.
    pub fn get_extended_minimum_level(&self, monitor: &Js, hardware_level: f64) -> f64 {
        let pinned = self
            .st()
            .extended_minimum_pinned
            .has(&monitor.get("id").to_js_string());
        tt_core::brightness::extended_minimum_level(
            self.get_extended_minimum_breakpoint(monitor),
            hardware_level,
            pinned,
            monitor.get("gammaBrightness").to_number(),
        )
    }

    /// `releaseExtendedMinimumRamp(monitor, hardwareLevel)`.
    pub fn release_extended_minimum_ramp(&self, monitor: &Js, hardware_level: f64) -> bool {
        if !self.uses_extended_minimum(monitor)
            || self.is_at_extended_minimum_floor(monitor, hardware_level)
        {
            return false;
        }
        self.st()
            .extended_minimum_pinned
            .delete(&monitor.get("id").to_js_string());
        self.set_tracked_gamma_level(monitor, 100.0)
    }

    /// `setTrackedGammaLevel(monitor, level)`.
    pub fn set_tracked_gamma_level(&self, monitor: &Js, level: f64) -> bool {
        let gamma_level = tt_core::brightness::tracked_gamma_level(level);
        if monitor
            .get("gammaBrightness")
            .strict_eq(&Js::Num(gamma_level))
        {
            return false;
        }
        monitor.put("gammaBrightness", gamma_level);
        self.set_gamma_brightness_throttle(&monitor.get("id").to_js_string(), gamma_level);
        true
    }

    /// `usesGammaRamp(monitor)`.
    pub fn uses_gamma_ramp(&self, monitor: &Js) -> bool {
        self.uses_extended_minimum(monitor)
            || self.uses_gamma_slider(monitor)
            || monitor.get("type").strict_eq(&Js::from("software"))
    }

    /// `restoreGammaAfterReset(monitor, previous)`: Windows resets gamma
    /// ramps on most display events. Only an exact return to the default
    /// ramp reads as a reset.
    pub fn restore_gamma_after_reset(&self, monitor: &Js, previous: &Js) -> bool {
        let previous_gamma = previous.get("gammaBrightness").to_number();
        if !(previous_gamma >= 0.0) || previous_gamma >= 100.0 {
            return false;
        }
        if !(monitor.get("gammaBrightness").to_number() >= 100.0) || !self.uses_gamma_ramp(monitor)
        {
            return false;
        }
        info!(
            "Gamma ramp was reset for {}. Restoring {}.",
            monitor.get("id").to_js_string(),
            number_to_string(previous_gamma)
        );
        let previous_value = previous.get("gammaBrightness");
        monitor.put("gammaBrightness", previous_value.clone());
        // Displays driven entirely by gamma report it as their brightness
        if monitor.get("type").strict_eq(&Js::from("software")) {
            monitor.put("brightness", previous_value.clone());
            monitor.put("brightnessRaw", previous_value);
        }
        self.set_gamma_brightness_throttle(&monitor.get("id").to_js_string(), previous_gamma);
        true
    }

    /// `reapplyGammaRamps()`.
    pub fn reapply_gamma_ramps(&self) {
        for monitor in self.monitors().values() {
            let gamma = monitor.get("gammaBrightness").to_number();
            if !(gamma >= 0.0) || gamma >= 100.0 || !self.uses_gamma_ramp(&monitor) {
                continue;
            }
            self.set_gamma_brightness_throttle(&monitor.get("id").to_js_string(), gamma);
        }
    }

    /// `getGammaOptIns()`.
    pub fn get_gamma_opt_ins(&self) -> Js {
        let settings = self.settings();
        obj([
            (
                "gammaAsMainSliderDisplays",
                settings.get("gammaAsMainSliderDisplays").shallow_copy(),
            ),
            (
                "extendMinimumDisplays",
                settings.get("extendMinimumDisplays").shallow_copy(),
            ),
        ])
    }

    /// `hasGammaOptIn(monitor, optIns)`.
    pub fn has_gamma_opt_in(monitor: &Js, opt_ins: &Js) -> bool {
        let key = monitor.get("key").to_js_string();
        opt_ins.get("gammaAsMainSliderDisplays").get(&key).truthy()
            || opt_ins.get("extendMinimumDisplays").get(&key).truthy()
    }

    /// `restoreUnusedGammaRamps(previousOptIns)`: undo the dimming on
    /// displays that just lost their gamma opt-in.
    pub fn restore_unused_gamma_ramps(&self, previous_opt_ins: &Js) {
        let settings = self.settings();
        for monitor in self.monitors().values() {
            if !Self::has_gamma_opt_in(&monitor, previous_opt_ins)
                || Self::has_gamma_opt_in(&monitor, &settings)
            {
                continue;
            }
            if self.uses_gamma_ramp(&monitor) || !Self::can_use_gamma_ramp(&monitor) {
                continue;
            }
            let gamma = monitor.get("gammaBrightness").to_number();
            if !(gamma >= 0.0) || gamma >= 100.0 {
                continue;
            }
            self.set_tracked_gamma_level(&monitor, 100.0);
        }
    }

    /// `restoreGammaRampsOnQuit()`: the ramps the app dimmed are handed back
    /// on quit. Stops the worker first, so a queued write can't land after.
    pub fn restore_gamma_ramps_on_quit(&self) {
        let thread = {
            let mut s = self.st();
            if let Some(timer) = s.gamma_brightness_timeout.take() {
                timer.clear();
            }
            s.gamma_brightness_queue.clear();
            s.monitors_thread_real.clone()
        };
        if let Some(thread) = thread
            && thread.process.exit_code().is_none()
        {
            thread.process.kill();
        }
        let mut restored = HashSet::new();
        for monitor in self.monitors().values() {
            if !self.uses_gamma_ramp(&monitor)
                || !(monitor.get("gammaBrightness").to_number() < 100.0)
            {
                continue;
            }
            let software_path = monitor.get("softwarePath");
            let path = if software_path.truthy() {
                software_path
            } else {
                monitor.get("path")
            };
            let Some(path) = path.as_str().filter(|p| !p.is_empty()).map(str::to_owned) else {
                continue;
            };
            if !restored.insert(path.clone()) {
                continue; // Displays can share a ramp
            }
            let ok = self.platform.set_gamma_ramp(&path, 100.0);
            info!(
                "Restoring gamma ramp for {}: {}",
                monitor.get("id").to_js_string(),
                if ok { "ok" } else { "failed" }
            );
        }
    }

    /// `setGammaBrightnessThrottle(id, level)`: gamma writes are coalesced.
    pub fn set_gamma_brightness_throttle(&self, id: &str, level: f64) -> bool {
        {
            let mut s = self.st();
            match s.gamma_brightness_queue.iter_mut().find(|(k, _)| k == id) {
                Some(entry) => entry.1 = level,
                None => s.gamma_brightness_queue.push((id.to_owned(), level)),
            }
            if s.gamma_brightness_timeout.is_some() {
                return false;
            }
        }
        self.flush_gamma_brightness();
        true
    }

    /// `flushGammaBrightness()`.
    pub fn flush_gamma_brightness(&self) {
        let queue = std::mem::take(&mut self.st().gamma_brightness_queue);
        for (id, level) in queue {
            self.monitors_thread_send(obj([
                ("type", "gamma".into()),
                ("brightness", level.into()),
                ("id", id.into()),
            ]));
        }
        let interval = self.settings().get("updateInterval");
        let interval = if interval.truthy() {
            interval.to_number()
        } else {
            100.0
        };
        let timer = self.set_timeout(interval, |app| {
            let more = {
                let mut s = app.st();
                s.gamma_brightness_timeout = None;
                !s.gamma_brightness_queue.is_empty()
            };
            if more {
                app.flush_gamma_brightness();
            }
        });
        self.st().gamma_brightness_timeout = Some(timer);
    }

    /// `updateBrightnessThrottle(id, level, useCap, sendUpdate, vcp, raw)`:
    /// each monitor control has its own throttle and timer.
    pub fn update_brightness_throttle(
        &self,
        id: &Js,
        level: &Js,
        use_cap: bool,
        send_update: bool,
        vcp: &Js,
        raw: bool,
    ) -> bool {
        self.throttled_update(id, level, use_cap, send_update, vcp, raw, true)
    }

    /// [`Self::update_brightness_throttle`], choosing whether the write
    /// cancels a running transition.
    #[allow(clippy::too_many_arguments)]
    fn throttled_update(
        &self,
        id: &Js,
        level: &Js,
        use_cap: bool,
        send_update: bool,
        vcp: &Js,
        raw: bool,
        clear_transition: bool,
    ) -> bool {
        let vcp_key = match vcp.as_str() {
            Some("brightness") => "brightness".to_owned(),
            Some("sdr") => "sdr".to_owned(),
            Some("volume-raw") => "0x62".to_owned(),
            _ => lower_hex(vcp),
        };
        let target = format!("{}::{vcp_key}", id.to_js_string());
        let state = self
            .st()
            .brightness_throttle_targets
            .entry(target)
            .or_insert_with(|| Rc::new(RefCell::new(ThrottleState::default())))
            .clone();

        // While a write is pending, always go through it so updates stay in order
        let now = self.now();
        let interval = self.settings().get("updateInterval").to_number();
        let can_write_now = {
            let st = state.borrow();
            st.timeout.is_none() && now >= st.last_time + interval
        };
        if can_write_now {
            state.borrow_mut().last_time = now;
            self.update_brightness(id, level, use_cap, vcp, clear_transition, raw);
            if send_update {
                self.send_to_all_windows("monitors-updated", &self.monitors());
            }
            return true;
        }

        // A held write is already the newest value, even before it's sent
        self.record_monitor_write(id, &Js::from(vcp_key.as_str()));

        let needs_timer = {
            let mut st = state.borrow_mut();
            let send_update = send_update || st.pending.as_ref().is_some_and(|p| p.send_update);
            let clear_transition =
                clear_transition || st.pending.as_ref().is_some_and(|p| p.clear_transition);
            st.pending = Some(ThrottledUpdate {
                id: id.clone(),
                level: level.clone(),
                use_cap,
                vcp: vcp.clone(),
                raw,
                send_update,
                clear_transition,
            });
            st.timeout.is_none()
        };
        if needs_timer {
            // Never written sooner than updateInterval after its own last write
            let delay = (state.borrow().last_time + interval - now).max(0.0);
            let s = state.clone();
            let timer = self.set_timeout(delay, move |app| app.flush_brightness_throttle(&s));
            state.borrow_mut().timeout = Some(timer);
        }
        false
    }

    /// `flushBrightnessThrottle(state)`.
    pub fn flush_brightness_throttle(&self, state: &Rc<RefCell<ThrottleState>>) {
        let update = {
            let mut st = state.borrow_mut();
            st.timeout = None;
            st.pending.take()
        };
        let Some(update) = update else { return };
        state.borrow_mut().last_time = self.now();
        self.update_brightness(
            &update.id,
            &update.level,
            update.use_cap,
            &update.vcp,
            update.clear_transition,
            update.raw,
        );
        if update.send_update {
            self.send_to_all_windows("monitors-updated", &self.monitors());
        }
    }

    /// `hasEnabledLinkedFeaturesForMonitor(monitor)`.
    pub fn has_enabled_linked_features_for_monitor(&self, monitor: &Js) -> bool {
        let monitor_id = monitor.get("hwid").at(1);
        if !monitor_id.truthy() {
            return false;
        }
        let monitor_id = monitor_id.to_js_string();
        let settings = self.settings();
        let features = settings.get("monitorFeaturesSettings").get(&monitor_id);
        let enabled = settings.get("monitorFeatures").get(&monitor_id);
        features
            .keys()
            .iter()
            .any(|vcp| features.get(vcp).get("linked").truthy() && enabled.get(vcp).truthy())
    }

    /// `applyLinkedFeatures(monitor, newLevel, useCap)`: features that follow
    /// the brightness slider.
    pub fn apply_linked_features(&self, monitor: &Js, new_level: &Js, use_cap: bool) {
        let hwid1 = monitor.get("hwid").at(1).to_js_string();
        let settings = self.settings();
        let features_settings = settings.get("monitorFeaturesSettings").get(&hwid1);
        if !features_settings.truthy() {
            return;
        }
        let features = monitor.get("features");
        for vcp in features.keys() {
            let feature_settings = features_settings.get(&vcp);
            if !(feature_settings.get("linked").truthy()
                && settings
                    .get("monitorFeatures")
                    .get(&hwid1)
                    .get(&vcp)
                    .truthy())
            {
                continue;
            }
            let max_visual = feature_settings.get("maxVisual");
            let max_brightness = if max_visual.is_nullish() {
                100.0
            } else {
                max_visual.to_number()
            };
            let mut processed = new_level.to_number();
            if processed > max_brightness {
                processed = max_brightness;
            }
            let capped = tt_settings::js::parse_int_number(normalize_brightness(
                processed,
                true,
                0.0,
                max_brightness,
                &[],
            ));
            let feature = features.get(&vcp).to_json().unwrap_or(Value::Null);
            let fs = feature_settings.to_json().unwrap_or(Value::Null);
            if vcp == tt_core::features::VOLUME {
                // Scale volume the same way the volume sliders do
                let raw = tt_core::features::scale_volume(capped, &feature, &fs);
                // Fix (plan section 11): a linked feature follows a
                // transition's steps; the JavaScript's write cancelled it
                self.throttled_update(
                    &monitor.get("id"),
                    &Js::Num(raw),
                    use_cap,
                    false,
                    &Js::from("volume-raw"),
                    false,
                    false,
                );
            } else {
                // Scale the same way the feature sliders do, so Min/Max are respected
                let raw = tt_core::features::scale_feature(capped, &feature, &fs);
                self.throttled_update(
                    &monitor.get("id"),
                    &Js::Num(raw),
                    use_cap,
                    false,
                    &Js::from(vcp.as_str()),
                    true,
                    false,
                );
            }
        }
    }

    /// The display `updateBrightness` means by `index`: an id prefix, or a
    /// position (which only works if the monitors object has such a key).
    fn find_update_target(&self, index: &Js) -> Result<Js, &'static str> {
        let monitors = self.monitors();
        let is_id = index.is_string() && !Js::Num(index.to_number()).loose_eq(index);
        if is_id {
            let prefix = index.to_js_string();
            return monitors
                .values()
                .into_iter()
                .find(|m| {
                    m.get("id")
                        .as_str()
                        .is_some_and(|id| id.starts_with(&prefix))
                })
                .ok_or("missing");
        }
        if index.to_number() >= monitors.keys().len() as f64 {
            return Err("invalid");
        }
        let monitor = monitors.get(&index.to_js_string());
        if monitor.truthy() {
            Ok(monitor)
        } else {
            Err("missing")
        }
    }

    /// `updateBrightness(index, newLevel, useCap, vcpValue, clearTransition,
    /// raw)`. Returns true where the JavaScript did (a deferred feature write).
    pub fn update_brightness(
        &self,
        index: &Js,
        new_level: &Js,
        use_cap: bool,
        vcp_value: &Js,
        clear_transition: bool,
        raw: bool,
    ) -> bool {
        if self.st().is_windows_user_idle {
            return false; // Skip if displays are off
        }
        // NaN reaches the worker as null, which the VCP path writes as 0
        if !parse_float(new_level).is_finite() {
            info!(
                "updateBrightness: Ignoring invalid level for {}: {}",
                index.to_js_string(),
                new_level.to_js_string()
            );
            return false;
        }
        let mut use_cap = use_cap;
        let mut level = new_level.clone();
        // Volume sliders have already converted percentages to raw DDC units.
        let raw_volume = vcp_value.as_str() == Some("volume-raw");
        let mut vcp = match vcp_value.as_str() {
            Some("volume-raw") => "0x62".to_owned(),
            Some("brightness") => "brightness".to_owned(),
            Some("sdr") => "sdr".to_owned(),
            _ => lower_hex(vcp_value),
        };

        let monitor = match self.find_update_target(index) {
            Ok(monitor) => monitor,
            Err("invalid") => {
                info!("updateBrightness: Invalid monitor");
                return false;
            }
            Err(_) => {
                info!("Monitor does not exist: {}", index.to_js_string());
                return false;
            }
        };

        if self
            .display_setting("hideDisplays", &monitor)
            .strict_eq(&Js::Bool(true))
        {
            return false;
        }

        let sdr_as_main = self
            .display_setting("sdrAsMainSliderDisplays", &monitor)
            .truthy();
        let hdr_active = monitor.get("hdr").strict_eq(&Js::from("active"));
        if vcp == "brightness" && hdr_active && sdr_as_main {
            vcp = "sdr".into();
            use_cap = false;
        }
        if vcp == "brightness" && self.uses_gamma_slider(&monitor) {
            vcp = "gamma".into();
        }

        // Feature VCPs need the enriched monitor map. A Fast-only result can
        // be used for brightness, but queue feature work until it is safe.
        let monitor_type = monitor.get("type");
        if (monitor.get("featuresPending").truthy() || monitor.get("featuresRefreshing").truthy())
            && vcp != "gamma"
            && ((vcp != "brightness" && vcp != "sdr") || monitor_type.strict_eq(&Js::from("none")))
        {
            self.defer_feature_update(
                &monitor,
                new_level,
                use_cap,
                vcp_value,
                clear_transition,
                raw,
            );
            return true;
        }

        if clear_transition && let Some(transition) = self.st().current_transition.take() {
            transition.clear();
        }

        if self.should_skip_display(&monitor, false) {
            info!(
                "Skipping monitor {} due to rules list",
                monitor.get("id").to_js_string()
            );
            return false;
        }

        // From here the app's value is the newest one for this control
        let id = monitor.get("id");
        self.record_monitor_write(
            &id,
            &Js::from(if raw_volume {
                "volume-raw"
            } else {
                vcp.as_str()
            }),
        );

        // Split the slider range: above the breakpoint drives hardware
        // brightness, below it pins hardware at its minimum and dims with
        // the gamma ramp.
        let extended_minimum = vcp == "brightness" && self.uses_extended_minimum(&monitor);
        let mut hardware_level = level.to_number();
        if extended_minimum {
            let breakpoint = self.get_extended_minimum_breakpoint(&monitor);
            let l = level.to_number();
            hardware_level = if l >= breakpoint {
                (l - breakpoint) * 100.0 / (100.0 - breakpoint)
            } else {
                0.0
            };
            self.set_tracked_gamma_level(
                &monitor,
                if l >= breakpoint {
                    100.0
                } else {
                    GAMMA_BRIGHTNESS_MIN + (l * (100.0 - GAMMA_BRIGHTNESS_MIN) / breakpoint)
                },
            );
        }

        let normalized = if use_cap {
            normalize_js(
                hardware_level,
                false,
                &monitor.get("min"),
                &monitor.get("max"),
                &monitor.get("calibration"),
            )
        } else {
            normalize_brightness(hardware_level, false, 0.0, 100.0, &[])
        };

        // Moving within the extended range leaves hardware where it already
        // is. A pinned floor may read back above the value written, so it's
        // tracked separately instead of compared.
        let id_text = id.to_js_string();
        let skip_hardware = extended_minimum
            && (monitor.get("brightnessRaw").strict_eq(&Js::Num(normalized))
                || (hardware_level <= 0.0 && self.st().extended_minimum_pinned.has(&id_text)));
        if extended_minimum {
            let mut s = self.st();
            if hardware_level <= 0.0 {
                s.extended_minimum_pinned.add(id_text.clone());
            } else {
                s.extended_minimum_pinned.delete(&id_text);
            }
        }

        let brightness_max = {
            let m = monitor.get("brightnessMax");
            if m.truthy() { m.to_number() } else { 100.0 }
        };
        let linked = |app: &App| {
            // Apply linked DDC/CI features now, or replay them after enrichment.
            if monitor.get("featuresPending").truthy()
                && app.has_enabled_linked_features_for_monitor(&monitor)
            {
                app.defer_linked_feature_update(&monitor, new_level, use_cap);
            } else {
                app.apply_linked_features(&monitor, new_level, use_cap);
            }
        };

        if vcp == "sdr" {
            self.monitors_thread_send(obj([
                ("type", "sdr".into()),
                ("brightness", level.clone()),
                ("id", id.clone()),
            ]));
            monitor.put("sdrLevel", level.clone());
            if sdr_as_main {
                monitor.put("brightness", level.clone());
                monitor.put("brightnessRaw", normalized);
            }
        } else if vcp == "gamma" {
            let gamma_level = slider_level_to_gamma_level(normalized);
            monitor.put("brightness", level.clone());
            monitor.put("brightnessRaw", gamma_level);
            monitor.put("gammaBrightness", gamma_level);
            self.monitors_thread_send(obj([
                ("type", "gamma".into()),
                ("brightness", gamma_level.into()),
                ("id", id.clone()),
            ]));
            // The ramp replaced this display's brightness control, but its
            // other DDC/CI features still follow the slider.
            linked(self);
        } else if monitor_type.loose_eq(&Js::from("ddcci")) {
            if vcp == "brightness" {
                monitor.put("brightness", level.clone());
                monitor.put("brightnessRaw", normalized);
                if !skip_hardware {
                    self.monitors_thread_send(obj([
                        ("type", "brightness".into()),
                        ("brightness", (normalized * (brightness_max / 100.0)).into()),
                        ("id", id.clone()),
                    ]));
                }
                // Replace DDC/CI brightness with SDR
                if sdr_as_main && monitor.get("hdr").strict_eq(&Js::from("active")) {
                    monitor.put("brightness", monitor.get("sdrLevel"));
                }
                linked(self);
            } else if let Some(hwid) = join_hwid(&monitor.get("hwid")) {
                let code = Js::from(vcp.as_str()).parse_int();
                let vcp_string = vcp_str(&Js::Num(code));
                // Normalize VCP value, if applicable. Sliders send raw values.
                let feature_settings = self
                    .settings()
                    .get("monitorFeaturesSettings")
                    .get(&monitor.get("hwid").at(1).to_js_string())
                    .get(&vcp);
                if !raw_volume
                    && !raw
                    && feature_settings.truthy()
                    && feature_settings.get("min").to_number() >= 0.0
                    && feature_settings.get("max").to_number() <= 100.0
                {
                    level = Js::Num(normalize_brightness(
                        level.to_number(),
                        false,
                        feature_settings.get("min").to_number(),
                        feature_settings.get("max").to_number(),
                        &[],
                    ));
                }
                let value = level.parse_int();
                let feature = monitor.get("features").get(&vcp_string);
                if feature.truthy() {
                    feature.put("0", value);
                }
                self.monitors_thread_send(obj([
                    ("type", "vcp".into()),
                    ("monitor", hwid.into()),
                    ("code", code.into()),
                    ("value", value.into()),
                ]));
            } else {
                // The JavaScript throws reading `monitor.hwid[1]` and logs
                // this in its catch, so nothing is sent for a display with no
                // hwid (it would have gone out with an empty monitor).
                info!(
                    "Couldn't set VCP code {} for monitor {}",
                    vcp_str(&Js::from(vcp.as_str())),
                    id.to_js_string()
                );
            }
        } else if monitor_type.strict_eq(&Js::from("studio-display")) {
            monitor.put("brightness", level.clone());
            monitor.put("brightnessRaw", normalized);
            if !skip_hardware {
                self.monitors_thread_send(obj([
                    ("type", "brightness".into()),
                    ("brightness", (normalized * (brightness_max / 100.0)).into()),
                    ("id", id.clone()),
                ]));
            }
        } else if monitor_type.strict_eq(&Js::from("software")) {
            monitor.put("brightness", level.clone());
            monitor.put("brightnessRaw", normalized);
            self.monitors_thread_send(obj([
                ("type", "brightness".into()),
                ("brightness", normalized.into()),
                ("id", id.clone()),
            ]));
        } else if monitor_type.loose_eq(&Js::from("wmi")) {
            self.st().ignore_brightness_event = true; // Don't listen for Windows brightness events
            monitor.put("brightness", level.clone());
            monitor.put("brightnessRaw", normalized);
            if !skip_hardware {
                self.monitors_thread_send(obj([
                    ("type", "brightness".into()),
                    ("brightness", normalized.into()),
                ]));
            }
            if let Some(timer) = self.st().ignore_brightness_event_timeout.take() {
                timer.clear();
            }
            let timer = self.set_timeout(500.0, |app| {
                let mut s = app.st();
                s.ignore_brightness_event = false;
                s.ignore_brightness_event_timeout = None;
            });
            self.st().ignore_brightness_event_timeout = Some(timer);
        }

        self.set_tray_percent();
        self.update_known_displays(false, false);
        false
    }

    /// `updateAllBrightness(brightness, mode)`.
    pub fn update_all_brightness(&self, brightness: f64, mode: &str) {
        let settings = self.settings();
        let monitors = self.monitors();
        let mut linked_level_val: Option<f64> = None;
        for key in monitors.keys() {
            let monitor = monitors.get(&key);
            if !monitor.get("type").strict_eq(&Js::from("none")) || self.uses_gamma_slider(&monitor)
            {
                let sdr_as_main = self
                    .display_setting("sdrAsMainSliderDisplays", &monitor)
                    .truthy();
                // Replace DDC/CI brightness with SDR
                if sdr_as_main && monitor.get("hdr").strict_eq(&Js::from("active")) {
                    monitor.put("brightness", monitor.get("sdrLevel"));
                }
                let mut adjusted = min_max(
                    if mode == "set" {
                        brightness
                    } else {
                        brightness + monitor.get("brightness").to_number()
                    },
                    0.0,
                    100.0,
                );
                // Use linked levels, if applicable
                if settings.get("linkedLevelsActive").truthy() {
                    match linked_level_val {
                        // `if (linkedLevelVal)`: a shared 0 doesn't count
                        Some(v) if v != 0.0 && !v.is_nan() => adjusted = v,
                        _ => linked_level_val = Some(adjusted),
                    }
                }
                monitor.put("brightness", adjusted);
                if sdr_as_main {
                    monitor.put("sdrLevel", adjusted);
                }
            }
        }
        self.send_to_all_windows("monitors-updated", &monitors);
        for key in monitors.keys() {
            let monitor = monitors.get(&key);
            self.update_brightness_throttle(
                &monitor.get("id"),
                &monitor.get("brightness"),
                true,
                false,
                &Js::from("brightness"),
                false,
            );
        }
    }

    /// `transitionBrightness(level, eventMonitors, stepSpeed)`: step every
    /// display toward its target. `event_monitors` maps monitor ids to levels.
    pub fn transition_brightness(&self, level: f64, event_monitors: Js, step_speed: f64) {
        if let Some(transition) = self.st().current_transition.take() {
            transition.clear();
        }
        let speed = self.settings().get("adjustmentTimeSpeed").to_js_string();
        // Slow down transition
        let interval_mult = match speed.as_str() {
            "slow" => 4.0,
            "slowest" => 10.0,
            _ => 1.0,
        };
        // Speed up transition
        let step_mult = match speed.as_str() {
            // Fix (plan section 11): the settings window saves "faster" for
            // Fast, but the JavaScript only checked "fast", so Fast ran at
            // normal speed. Both count now.
            "fast" | "faster" => 3.0,
            "fastest" => 6.0,
            _ => 1.0,
        };
        let step = step_speed * step_mult;
        let interval = self.settings().get("updateInterval").to_number() * interval_mult;

        let timer = self.set_interval(interval, move |app| {
            {
                let s = app.st();
                if (s.recently_woke_up || s.is_windows_user_idle)
                    && let Some(t) = &s.current_transition
                {
                    t.clear();
                }
            }
            let individual = app
                .settings()
                .get("adjustmentTimeIndividualDisplays")
                .truthy();
            let monitors = app.monitors();
            let keys = monitors.keys();
            let mut num_done = 0;
            for key in &keys {
                let monitor = monitors.get(key);
                let mut normalized = Js::Num(level);
                if individual {
                    let own = event_monitors.get(&monitor.get("id").to_js_string());
                    if own.to_number() >= 0.0 {
                        normalized = own;
                    }
                }
                let brightness = monitor.get("brightness");
                if !is_finite_number(&brightness) || !parse_float(&normalized).is_finite() {
                    // Nothing to step from or to, so don't hold the transition open
                    num_done += 1;
                } else {
                    let current = brightness.to_number();
                    let target = normalized.to_number();
                    if current < target + (step + 1.0) && current > target - (step + 1.0) {
                        app.update_brightness(
                            &monitor.get("id"),
                            &normalized,
                            true,
                            &Js::from("brightness"),
                            false,
                            false,
                        );
                        num_done += 1;
                    } else {
                        let next = if current < target {
                            current + step
                        } else {
                            current - step
                        };
                        app.update_brightness(
                            &monitor.get("id"),
                            &Js::Num(next),
                            true,
                            &Js::from("brightness"),
                            false,
                            false,
                        );
                    }
                }
                app.send_to_all_windows("monitors-updated", &app.monitors());
                if num_done == keys.len()
                    && let Some(t) = app.st().current_transition.take()
                {
                    t.clear();
                }
            }
        });
        self.st().current_transition = Some(timer);
    }

    /// `transitionlessBrightness(level, eventMonitors)`.
    pub fn transitionless_brightness(&self, level: f64, event_monitors: &Js) {
        let individual = self
            .settings()
            .get("adjustmentTimeIndividualDisplays")
            .truthy();
        let monitors = self.monitors();
        for key in monitors.keys() {
            let monitor = monitors.get(&key);
            let mut normalized = Js::Num(level);
            if individual {
                let own = event_monitors.get(&monitor.get("id").to_js_string());
                if own.to_number() >= 0.0 {
                    normalized = own;
                }
            }
            self.update_brightness(
                &monitor.get("id"),
                &normalized,
                true,
                &Js::from("brightness"),
                true,
                false,
            );
            self.send_to_all_windows("monitors-updated", &self.monitors());
        }
    }

    /// `applyAnimatedBrightness(level, eventMonitors, readableMonitorIds)`.
    pub fn apply_animated_brightness(
        &self,
        level: f64,
        event_monitors: &Js,
        readable_monitor_ids: Option<&HashSet<String>>,
    ) {
        let individual = self
            .settings()
            .get("adjustmentTimeIndividualDisplays")
            .truthy();
        let monitors = self.monitors();
        let mut did_update = false;
        for key in monitors.keys() {
            let monitor = monitors.get(&key);
            let id = monitor.get("id").to_js_string();
            if readable_monitor_ids.is_some_and(|ids| !ids.contains(&id)) {
                continue;
            }
            let mut normalized = Js::Num(level);
            if individual {
                let own = event_monitors.get(&id);
                if own.to_number() >= 0.0 {
                    normalized = own;
                }
            }
            // A dedicated brightness read provides an accurate starting
            // point. Apply the target directly, and avoid a redundant DDC/CI
            // write when it already matches.
            if round(monitor.get("brightness").to_number()) != round(normalized.to_number()) {
                self.update_brightness(
                    &monitor.get("id"),
                    &normalized,
                    true,
                    &Js::from("brightness"),
                    true,
                    false,
                );
                did_update = true;
            }
        }
        if did_update {
            self.send_to_all_windows("monitors-updated", &self.monitors());
        }
    }

    /// `setRecentlyInteracted(hasInteracted)`: no automatic re-apply within
    /// 5 s of user input.
    pub fn set_recently_interacted(&self, has_interacted: bool) {
        if let Some(timer) = self.st().has_recently_interacted.take() {
            timer.clear();
        }
        if has_interacted {
            let timer = self.set_timeout(5000.0, |app| {
                app.st().has_recently_interacted = None;
            });
            self.st().has_recently_interacted = Some(timer);
        }
    }

    /// `sleepDisplays(mode, delayMS)`.
    pub fn sleep_displays(&self, mode: &str, delay_ms: f64) {
        if let Some(timer) = self.st().sleep_timeout.take() {
            timer.clear();
        }
        let mode = mode.to_owned();
        let timer = self.set_timeout(delay_ms, move |app| {
            app.spawn(|app| async move {
                if mode == "ddcci" || mode == "ps_ddcci" {
                    for monitor in app.monitors().values() {
                        let hwid = join_hwid(&monitor.get("hwid")).unwrap_or_default();
                        app.turn_off_display_ddc(&hwid, false).await;
                    }
                }
                if mode == "ps" || mode == "ps_ddcci" {
                    app.platform.turn_off_displays();
                }
                app.st().sleep_timeout = None;
            });
        });
        self.st().sleep_timeout = Some(timer);
    }

    /// `turnOffDisplayDDC(hwid, toggle)`.
    pub async fn turn_off_display_ddc(&self, hwid: &str, toggle: bool) -> bool {
        self.wait_for_monitor_worker_idle().await;
        let off_value = self.settings().get("ddcPowerOffValue").parse_int();
        let power = |value: f64| {
            obj([
                ("type", "vcp".into()),
                ("monitor", hwid.into()),
                ("code", Js::Num(f64::from(0xD6))),
                ("value", value.into()),
            ])
        };
        if toggle {
            let current = self
                .get_vcp(&Js::from(hwid), &Js::Num(f64::from(0xD6)))
                .await;
            if current.to_number() > 1.0 {
                self.monitors_thread_send(power(1.0));
                return true;
            }
        }
        if off_value == 4.0 || off_value == 6.0 {
            self.monitors_thread_send(power(4.0));
        }
        if off_value == 5.0 || off_value == 6.0 {
            self.monitors_thread_send(power(5.0));
        }
        false
    }

    /// `setTrayPercent()`: the average brightness in the tray tooltip.
    pub fn set_tray_percent(&self) {
        if !self.platform.has_tray() {
            return;
        }
        let mut total = 0.0;
        let mut count = 0;
        for monitor in self.monitors().values() {
            let kind = monitor.get("type");
            // Fix (plan section 11): a Studio Display wasn't counted
            if matches!(
                kind.as_str(),
                Some("ddcci" | "wmi" | "software" | "studio-display")
            ) || self.uses_gamma_slider(&monitor)
            {
                count += 1;
                total += monitor.get("brightness").to_number();
            }
        }
        if count > 0 {
            let average = round(total / f64::from(count));
            let dev = if self.opts.is_dev { " (Dev)" } else { "" };
            self.platform.set_tray_tooltip(&format!(
                "Twinkle Tray{dev} ({}%)",
                number_to_string(average)
            ));
        }
    }
}
