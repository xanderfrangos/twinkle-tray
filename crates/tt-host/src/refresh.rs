//! Refreshes: asking the worker for the monitor list, the capabilities scan
//! that follows, the queued-refresh slot, and keeping an older reading from
//! replacing a newer change. Port of `src/electron.js` lines 2626–3250 and
//! 4977–5041.

use crate::app::{App, DeferredUpdate, QueuedRefreshRequest};
use crate::emitter::Cleanup;
use crate::platform::Thread;
use crate::rt::{self, Promise, wait};
use crate::worker::join_hwid;
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use log::info;
use std::rc::Rc;
use tt_jsval::{Js, obj, vcp_str};

/// `MAIN_BRIGHTNESS_CONTROLS`.
pub const MAIN_BRIGHTNESS_CONTROLS: [&str; 3] = ["brightness", "sdr", "gamma"];

/// Why a capabilities scan ended without a result.
#[derive(Clone)]
pub enum EnrichError {
    /// The worker exited or failed during the scan (`MONITOR_WORKER_STOPPED`).
    WorkerStopped(Rc<Thread>),
    Other(String),
}

impl std::fmt::Display for EnrichError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EnrichError::WorkerStopped(_) => {
                f.write_str("Monitor worker stopped during capabilities enrichment.")
            }
            EnrichError::Other(e) => f.write_str(e),
        }
    }
}

/// `x === n` for a generation number carried in a message.
fn same_generation(value: &Js, generation: u64) -> bool {
    value.strict_eq(&Js::Num(generation as f64))
}

/// A deferred update map's `set(key, value)`: replaces in place, keeping the
/// original position, as `Map.prototype.set` does.
fn map_set(map: &mut Vec<(String, DeferredUpdate)>, key: String, value: DeferredUpdate) {
    match map.iter_mut().find(|(k, _)| *k == key) {
        Some(entry) => entry.1 = value,
        None => map.push((key, value)),
    }
}

impl App {
    /// `setIsRefreshing(newValue, lockSliders)`.
    pub fn set_is_refreshing(&self, new_value: bool, lock_sliders: bool) {
        let locked = {
            let mut s = self.st();
            s.is_refreshing = new_value;
            s.sliders_locked = s.is_refreshing && lock_sliders;
            s.sliders_locked
        };
        self.send_to_all_windows("sliders-locked", &Js::Bool(locked));
    }

    /// `refreshMonitorsJob(fullRefresh, generation)`: the worker's reply to
    /// one `refreshMonitors` request.
    pub async fn refresh_monitors_job(
        &self,
        full_refresh: bool,
        generation: u64,
    ) -> Result<Js, String> {
        let (promise, resolver) = Promise::<Result<Js, String>>::new();
        let cleanup = Cleanup::default();
        let (r, c) = (resolver.clone(), cleanup.clone());
        cleanup.timer(rt::set_timeout(60000.0, move || {
            c.run();
            r.resolve(Err("Monitor thread timed out.".into()));
        }));
        let (r, c) = (resolver.clone(), cleanup.clone());
        let id = self
            .monitors_event_emitter
            .on("refreshMonitors", move |data| {
                if !same_generation(&data.get("generation"), generation) {
                    return;
                }
                c.run();
                r.resolve(Ok(data.clone()));
            });
        cleanup.listener(&self.monitors_event_emitter, id);

        let sent = self.monitors_thread_send(obj([
            ("type", "refreshMonitors".into()),
            ("fullRefresh", full_refresh.into()),
            ("generation", Js::Num(generation as f64)),
        ]));
        rt::spawn(async move {
            match sent.wait().await {
                Ok(Some(false)) | Err(_) => {
                    cleanup.run();
                    resolver.resolve(Err("Monitor thread failed to send.".into()));
                }
                _ => {}
            }
        });
        promise.wait().await
    }

    /// `readKnownBrightnessJob(requestId, options)`: the current brightness
    /// of the known monitors, and the ids of those that couldn't be read.
    pub async fn read_known_brightness_job(
        &self,
        request_id: String,
        read_ddc: bool,
        include_features: Js,
    ) -> Result<(Js, Js), String> {
        let worker = self.st().monitors_thread_real.clone();
        let Some(worker) = worker.filter(|w| w.alive()) else {
            return Err("Monitor worker is not available for brightness reads.".into());
        };
        let (promise, resolver) = Promise::<Result<(Js, Js), String>>::new();
        let cleanup = Cleanup::default();
        let (r, c, request) = (resolver.clone(), cleanup.clone(), request_id.clone());
        let id = self
            .monitors_event_emitter
            .on("knownBrightness", move |data| {
                if !data.get("requestId").strict_eq(&Js::from(request.as_str())) {
                    return;
                }
                c.run();
                let brightness = data.get("brightness");
                let unreadable = data.get("unreadable");
                r.resolve(Ok((
                    if brightness.truthy() {
                        brightness
                    } else {
                        Js::obj()
                    },
                    if unreadable.truthy() {
                        unreadable
                    } else {
                        tt_jsval::arr(vec![])
                    },
                )));
            });
        cleanup.listener(&self.monitors_event_emitter, id);
        for event in ["exit", "error"] {
            let (r, c) = (resolver.clone(), cleanup.clone());
            let id = worker.events.once(event, move |_| {
                c.run();
                r.resolve(Err("Monitor worker stopped during brightness read.".into()));
            });
            cleanup.listener(&worker.events, id);
        }
        let (r, c) = (resolver, cleanup.clone());
        cleanup.timer(rt::set_timeout(30000.0, move || {
            c.run();
            r.resolve(Err(
                "Monitor worker timed out reading current brightness.".into()
            ));
        }));
        worker.send(&obj([
            ("type", "readKnownBrightness".into()),
            ("requestId", request_id.into()),
            ("readDDC", read_ddc.into()),
            ("includeFeatures", include_features),
        ]));
        promise.wait().await
    }

    /// `enrichMonitorCapabilitiesJob(generation)`.
    pub async fn enrich_monitor_capabilities_job(
        &self,
        generation: u64,
    ) -> Result<Js, EnrichError> {
        let worker = self.st().monitors_thread_real.clone();
        let Some(worker) = worker.filter(|w| w.alive()) else {
            return Err(EnrichError::Other(
                "Monitor thread failed to start capabilities enrichment.".into(),
            ));
        };
        let (promise, resolver) = Promise::<Result<Js, EnrichError>>::new();
        let cleanup = Cleanup::default();
        let (r, c) = (resolver.clone(), cleanup.clone());
        let id = self
            .monitors_event_emitter
            .on("monitorsEnriched", move |data| {
                if !same_generation(&data.get("generation"), generation) {
                    return;
                }
                c.run();
                r.resolve(Ok(data.clone()));
            });
        cleanup.listener(&self.monitors_event_emitter, id);
        for event in ["exit", "error"] {
            let (r, c, w) = (resolver.clone(), cleanup.clone(), worker.clone());
            let id = worker.events.once(event, move |_| {
                c.run();
                r.resolve(Err(EnrichError::WorkerStopped(w.clone())));
            });
            cleanup.listener(&worker.events, id);
        }
        let (r, c) = (resolver, cleanup.clone());
        cleanup.timer(rt::set_timeout(60000.0, move || {
            c.run();
            r.resolve(Err(EnrichError::Other(
                "Monitor capabilities enrichment timed out.".into(),
            )));
        }));
        worker.send(&obj([
            ("type", "enrichMonitorCapabilities".into()),
            ("generation", Js::Num(generation as f64)),
        ]));
        promise.wait().await
    }

    /// `waitForActiveMonitorWork`.
    pub async fn wait_for_active_monitor_work(&self) {
        loop {
            let (refreshing, enrichment) = {
                let s = self.st();
                (
                    s.is_refreshing,
                    s.active_capabilities_enrichment_promise.clone(),
                )
            };
            if let Some(enrichment) = enrichment {
                enrichment.wait().await;
            } else if refreshing {
                wait(50.0).await;
            } else {
                return;
            }
        }
    }

    /// `queueRefreshAfterEnrichment(...)`: one refresh slot that runs after
    /// the current worker operation, merging every request made meanwhile.
    pub fn queue_refresh_after_enrichment(
        &self,
        full_refresh: bool,
        bypass_rate_limit: bool,
        bypass_windows_idle: bool,
        wait_for_feature_enrichment: bool,
    ) -> Promise<Js> {
        let mut s = self.st();
        s.monitor_refresh_generation += 1;
        let generation = s.monitor_refresh_generation;
        // Preserve explicit user feature changes across a superseding full
        // refresh. They are replayed only if the matching monitor is still
        // present later.
        for (_, update) in s.deferred_feature_updates.iter_mut() {
            update.generation = generation;
        }
        for (_, update) in s.deferred_linked_feature_updates.iter_mut() {
            update.generation = generation;
        }

        match &mut s.queued_refresh_request {
            None => {
                s.queued_refresh_request = Some(QueuedRefreshRequest {
                    full_refresh,
                    bypass_rate_limit,
                    bypass_windows_idle,
                    wait_for_feature_enrichment,
                    generation,
                });
                drop(s);
                let app = self.rc();
                let promise = Promise::spawn(async move {
                    // JavaScript's await always gives way, so the slot is
                    // taken before the refresh starts
                    rt::tick().await;
                    app.wait_for_active_monitor_work().await;
                    app.flush_queued_monitor_commands(true).await;
                    // Fix (plan section 11): a request merged in while the
                    // refresh ran makes that refresh's result stale, and the
                    // JavaScript then cleared the slot without running it.
                    // Run the merged request too.
                    let mut result = app.monitors();
                    let mut ran = None;
                    let not_yet_run = |app: &App, ran: Option<u64>| {
                        app.st()
                            .queued_refresh_request
                            .filter(|r| ran != Some(r.generation))
                    };
                    loop {
                        if let Some(r) = not_yet_run(&app, ran) {
                            if ran.is_some() {
                                // Like a new slot: after the work in progress
                                app.wait_for_active_monitor_work().await;
                            }
                            ran = Some(r.generation);
                            result = app
                                .refresh_monitors(
                                    r.full_refresh,
                                    r.bypass_rate_limit,
                                    r.bypass_windows_idle,
                                    r.wait_for_feature_enrichment,
                                    true,
                                    Some(r.generation),
                                )
                                .await;
                            continue;
                        }
                        rt::tick().await;
                        if not_yet_run(&app, ran).is_none() {
                            break;
                        }
                    }
                    {
                        let mut s = app.st();
                        s.queued_refresh_request = None;
                        s.queued_refresh_promise = None;
                    }
                    rt::spawn(app.flush_queued_monitor_commands(false));
                    result
                });
                self.st().queued_refresh_promise = Some(promise.clone());
                promise
            }
            Some(request) => {
                request.full_refresh |= full_refresh;
                request.bypass_rate_limit |= bypass_rate_limit;
                request.bypass_windows_idle |= bypass_windows_idle;
                request.wait_for_feature_enrichment |= wait_for_feature_enrichment;
                request.generation = generation;
                s.queued_refresh_promise
                    .clone()
                    .expect("a queued request has a promise")
            }
        }
    }

    /// `hasEnabledLinkedFeatures`.
    pub fn has_enabled_linked_features(&self) -> bool {
        let settings = self.settings();
        let feature_settings = settings.get("monitorFeaturesSettings");
        let enabled = settings.get("monitorFeatures");
        feature_settings.keys().iter().any(|monitor_id| {
            let features = feature_settings.get(monitor_id);
            features.keys().iter().any(|vcp| {
                features.get(vcp).get("linked").truthy()
                    && enabled.get(monitor_id).get(vcp).truthy()
            })
        })
    }

    /// `deferFeatureUpdate(...)`.
    pub fn defer_feature_update(
        &self,
        monitor: &Js,
        level: &Js,
        use_cap: bool,
        vcp_value: &Js,
        clear_transition: bool,
        raw: bool,
    ) -> bool {
        let id = monitor.get("id");
        if !id.truthy() {
            return false;
        }
        let id = id.to_js_string();
        let mut s = self.st();
        let update = DeferredUpdate {
            generation: s.monitor_refresh_generation,
            monitor_id: id.clone(),
            level: level.clone(),
            use_cap,
            vcp_value: vcp_value.clone(),
            clear_transition,
            raw,
        };
        map_set(
            &mut s.deferred_feature_updates,
            format!("{id}:{}", vcp_value.to_js_string()),
            update,
        );
        true
    }

    /// `deferLinkedFeatureUpdate(...)`.
    pub fn defer_linked_feature_update(&self, monitor: &Js, level: &Js, use_cap: bool) -> bool {
        let id = monitor.get("id");
        if !id.truthy() {
            return false;
        }
        let id = id.to_js_string();
        let mut s = self.st();
        let update = DeferredUpdate {
            generation: s.monitor_refresh_generation,
            monitor_id: id.clone(),
            level: level.clone(),
            use_cap,
            vcp_value: Js::Undefined,
            clear_transition: true,
            raw: false,
        };
        map_set(&mut s.deferred_linked_feature_updates, id, update);
        true
    }

    fn find_monitor_by_id(&self, id: &str) -> Option<Js> {
        self.monitors()
            .values()
            .into_iter()
            .find(|m| m.get("id").as_str() == Some(id))
    }

    /// `flushDeferredFeatureUpdates`.
    pub fn flush_deferred_feature_updates(&self) {
        if self
            .monitors()
            .values()
            .iter()
            .any(|m| m.get("featuresPending").truthy() || m.get("featuresRefreshing").truthy())
        {
            return;
        }
        let (feature_updates, linked_updates, generation) = {
            let mut s = self.st();
            (
                std::mem::take(&mut s.deferred_feature_updates),
                std::mem::take(&mut s.deferred_linked_feature_updates),
                s.monitor_refresh_generation,
            )
        };
        for (_, update) in feature_updates {
            if update.generation != generation {
                continue;
            }
            if self.find_monitor_by_id(&update.monitor_id).is_some() {
                self.update_brightness(
                    &Js::from(update.monitor_id.as_str()),
                    &update.level,
                    update.use_cap,
                    &update.vcp_value,
                    update.clear_transition,
                    update.raw,
                );
            }
        }
        for (_, update) in linked_updates {
            if update.generation != generation {
                continue;
            }
            if let Some(monitor) = self.find_monitor_by_id(&update.monitor_id) {
                self.apply_linked_features(&monitor, &update.level, update.use_cap);
            }
        }
    }

    /// `clearFeaturesPendingAfterEnrichmentFailure`.
    pub fn clear_features_pending_after_enrichment_failure(&self) {
        let monitors = self.monitors();
        let old = monitors.stringify();
        for monitor in monitors.values() {
            if monitor.get("featuresPending").truthy() {
                monitor.put("featuresPending", false);
            }
            if monitor.get("featuresRefreshing").truthy() {
                monitor.put("featuresRefreshing", false);
            }
        }
        self.flush_deferred_feature_updates();
        let monitors = self.monitors();
        if monitors.stringify() != old {
            self.send_to_all_windows("monitors-updated", &monitors);
        }
    }

    /// `monitorControlName(control)`: "brightness", "sdr", "gamma", or a VCP
    /// code such as "0x12".
    pub fn monitor_control_name(control: &Js) -> String {
        if let Some(name) = control.as_str()
            && MAIN_BRIGHTNESS_CONTROLS.contains(&name)
        {
            return name.to_owned();
        }
        if control.as_str() == Some("volume-raw") {
            return "0x62".into();
        }
        vcp_str(control)
    }

    /// `recordMonitorWrite(monitorId, control)`.
    pub fn record_monitor_write(&self, monitor_id: &Js, control: &Js) {
        if !monitor_id.truthy() {
            return;
        }
        let key = format!(
            "{}::{}",
            monitor_id.to_js_string(),
            Self::monitor_control_name(control)
        );
        let now = self.now();
        self.st().monitor_control_writes.insert(key, now);
    }

    /// `hasQueuedMonitorWrite(monitor, control)`: a write held back during
    /// exclusive monitor work hasn't reached the monitor yet.
    pub fn has_queued_monitor_write(&self, monitor: &Js, control: &str) -> bool {
        let hwid = join_hwid(&monitor.get("hwid"));
        let s = self.st();
        s.queued_monitor_commands.iter().any(|q| {
            let data = &q.data;
            let kind = data.get("type").to_js_string();
            if kind == "vcp" {
                return hwid
                    .as_ref()
                    .is_some_and(|h| data.get("monitor").strict_eq(&Js::from(h.as_str())))
                    && vcp_str(&data.get("code")) == control;
            }
            if !MAIN_BRIGHTNESS_CONTROLS.contains(&kind.as_str()) {
                return false;
            }
            // Internal display brightness is sent without an id
            let id = data.get("id");
            let same_monitor = if id.truthy() {
                id.strict_eq(&monitor.get("id"))
            } else {
                monitor.get("type").strict_eq(&Js::from("wmi"))
            };
            // The gamma ramp also carries brightness for extended minimum displays
            same_monitor && (kind == control || (kind == "gamma" && control == "brightness"))
        })
    }

    /// `wasWrittenSince(monitor, control, readStartedAt)`.
    pub fn was_written_since(&self, monitor: &Js, control: &Js, read_started_at: f64) -> bool {
        if !monitor.get("id").truthy() || read_started_at == 0.0 || read_started_at.is_nan() {
            return false;
        }
        let name = Self::monitor_control_name(control);
        let key = format!("{}::{name}", monitor.get("id").to_js_string());
        let written = self.st().monitor_control_writes.get(&key).copied();
        written.is_some_and(|t| t >= read_started_at)
            || self.has_queued_monitor_write(monitor, &name)
    }

    /// `wasBrightnessWrittenSince`.
    pub fn was_brightness_written_since(&self, monitor: &Js, read_started_at: f64) -> bool {
        MAIN_BRIGHTNESS_CONTROLS
            .iter()
            .any(|c| self.was_written_since(monitor, &Js::from(*c), read_started_at))
    }

    /// `settleBrightnessReading(monitor, current, readStartedAt)`: turn a
    /// reading's hardware brightness into the slider level. When the app
    /// wrote brightness since the read started, keep the app's values.
    pub fn settle_brightness_reading(
        &self,
        monitor: &Js,
        current: &Js,
        read_started_at: f64,
    ) -> bool {
        let keep_current = current.get("id").strict_eq(&monitor.get("id"))
            && !current.is_nullish()
            && self.was_brightness_written_since(current, read_started_at);

        let normalized = crate::brightness::normalize_js(
            monitor.get("brightness").to_number(),
            true,
            &monitor.get("min"),
            &monitor.get("max"),
            &monitor.get("calibration"),
        );
        monitor.put("brightness", normalized);

        // Replace DDC/CI brightness with SDR
        let key = monitor.get("key").to_js_string();
        if self
            .settings()
            .get("sdrAsMainSliderDisplays")
            .get(&key)
            .truthy()
            && monitor.get("hdr").strict_eq(&Js::from("active"))
        {
            monitor.put("brightness", monitor.get("sdrLevel"));
        }

        // Replace detected brightness with the gamma ramp level
        if self.uses_gamma_slider(monitor) {
            let level = tt_core::brightness::gamma_level_to_slider_level(
                monitor.get("gammaBrightness").to_number(),
            );
            let normalized = crate::brightness::normalize_js(
                level,
                true,
                &monitor.get("min"),
                &monitor.get("max"),
                &monitor.get("calibration"),
            );
            monitor.put("brightness", normalized);
            monitor.put("brightnessRaw", monitor.get("gammaBrightness"));
        }

        // Fold the gamma ramp into the bottom of the slider range. An
        // outdated reading must not release a ramp the app just set.
        if self.uses_extended_minimum(monitor) {
            let hardware = monitor.get("brightness").to_number();
            if !keep_current {
                self.release_extended_minimum_ramp(monitor, hardware);
            }
            let level =
                self.get_extended_minimum_level(monitor, monitor.get("brightness").to_number());
            monitor.put("brightness", level);
        }

        if keep_current {
            for field in ["brightness", "brightnessRaw", "gammaBrightness", "sdrLevel"] {
                let value = current.get(field);
                if !value.is_undefined() {
                    monitor.put(field, value);
                }
            }
        }
        keep_current
    }

    /// `settleFeatureReadings(monitor, current, readStartedAt)`: keep any
    /// feature values the app wrote since the read started.
    pub fn settle_feature_readings(&self, monitor: &Js, current: &Js, read_started_at: f64) {
        let features = monitor.get("features");
        for vcp in features.keys() {
            let feature = features.get(&vcp);
            if !feature.is_array() {
                continue;
            }
            let current_feature = current.get("features").get(&vcp);
            if !current.is_nullish()
                && current.get("id").strict_eq(&monitor.get("id"))
                && current_feature.is_array()
                && self.was_written_since(current, &Js::from(vcp.as_str()), read_started_at)
            {
                feature.put("0", current_feature.at(0));
            }
        }
    }

    /// `applyKnownBrightness(knownBrightness, readStartedAt)`: save a
    /// brightness-only read onto the known monitors, through the same
    /// conversion as a refresh.
    pub fn apply_known_brightness(&self, known_brightness: &Js, read_started_at: f64) {
        for monitor in self.monitors().values() {
            let known = known_brightness.get(&monitor.get("id").to_js_string());
            if !known.truthy() {
                continue;
            }
            let reading = monitor.shallow_copy();
            reading.assign(&known);
            self.settle_brightness_reading(&reading, &monitor, read_started_at);
            for field in [
                "brightness",
                "brightnessRaw",
                "brightnessMax",
                "gammaBrightness",
                "sdrLevel",
                "hdr",
            ] {
                let value = reading.get(field);
                if !value.is_undefined() {
                    monitor.put(field, value);
                }
            }
            // Feature values, when the read included them
            if known.get("features").truthy() && monitor.get("features").truthy() {
                self.settle_feature_readings(&reading, &monitor, read_started_at);
                let reading_features = reading.get("features");
                let monitor_features = monitor.get("features");
                for vcp in reading_features.keys() {
                    let value = reading_features.get(&vcp);
                    if !monitor_features.get(&vcp).is_undefined() && value.is_array() {
                        monitor_features.put(&vcp, value);
                    }
                }
            }
        }
    }

    /// `commitRefreshedMonitors(newMonitors, oldMonitors, readStartedAt)`.
    pub fn commit_refreshed_monitors(
        &self,
        new_monitors: &Js,
        old_monitors: &Js,
        read_started_at: f64,
    ) {
        self.apply_order(new_monitors);
        self.apply_remaps(new_monitors);
        self.apply_hotkeys(new_monitors);

        // Normalize values
        let current_monitors = self.monitors();
        for id in new_monitors.keys() {
            let monitor = new_monitors.get(&id);
            let current = current_monitors.get(&id);
            self.restore_gamma_after_reset(&monitor, &old_monitors.get(&id));
            self.settle_brightness_reading(&monitor, &current, read_started_at);
            self.settle_feature_readings(&monitor, &current, read_started_at);
        }

        let now = self.now();
        {
            let mut s = self.st();
            s.monitors = new_monitors.clone();
            s.last_completed_refresh = now;
        }
        self.light_sensor_set_monitors(new_monitors);
        self.flush_deferred_feature_updates();

        if new_monitors.stringify() != old_monitors.stringify() {
            self.set_tray_percent();
            self.send_to_all_windows("monitors-updated", &self.monitors());
        } else {
            info!("===--- NO CHANGE ---===");
        }
    }

    /// `recoverFromCapabilitiesTimeout(generation)`: restart the worker and
    /// keep the fast results.
    pub async fn recover_from_capabilities_timeout(&self, generation: u64) {
        info!(
            "Capabilities enrichment timed out. Restarting monitor worker while keeping the Fast results."
        );
        let result: Result<(), String> = async {
            {
                let mut s = self.st();
                if s.active_capabilities_enrichment == generation {
                    s.active_capabilities_enrichment = 0;
                    s.active_capabilities_enrichment_promise = None;
                }
            }
            self.stop_monitor_thread().wait().await?;
            let Some(thread) = self.start_monitor_thread(true) else {
                return Ok(());
            };
            self.wait_for_monitor_thread_ready(Some(thread)).await?;
            let refresh = {
                let s = self.st();
                generation == s.monitor_refresh_generation && s.queued_refresh_promise.is_none()
            };
            if refresh {
                let linked = self.has_enabled_linked_features();
                self.refresh_monitors(true, true, true, linked, true, None)
                    .await;
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            info!("Couldn't recover monitor worker after capabilities timeout {e}");
        }
    }

    /// `queueCapabilitiesEnrichment(generation)`.
    pub fn queue_capabilities_enrichment(&self, generation: u64) -> Promise<()> {
        if let Some(p) = self.st().active_capabilities_enrichment_promise.clone() {
            return p;
        }
        self.st().active_capabilities_enrichment = generation;

        // Enrichment reads brightness again, so it's a reading like any refresh
        let read_started_at = self.now();
        let app = self.rc();
        let promise = Promise::spawn_with_id(move |id| async move {
            let result = app.enrich_monitor_capabilities_job(generation).await;
            // The JavaScript handles the result in `.then`/`.catch`, which run
            // after `activeCapabilitiesEnrichmentPromise` is assigned below,
            // even when the job fails at once (no worker). Without this, a
            // timeout recovery would clear the slot before it was taken.
            rt::tick().await;
            match result {
                Ok(data) => {
                    let current = app.st().monitor_refresh_generation;
                    if !same_generation(&data.get("generation"), generation)
                        || generation != current
                    {
                        // Superseded
                    } else if !data.get("monitors").truthy() {
                        info!("Monitor capabilities enrichment completed without feature data.");
                        app.clear_features_pending_after_enrichment_failure();
                    } else {
                        let old_monitors = app.monitors().shallow_copy();
                        app.commit_refreshed_monitors(
                            &data.get("monitors"),
                            &old_monitors,
                            read_started_at,
                        );
                    }
                }
                Err(error) => {
                    info!("Couldn't enrich monitor capabilities {error}");
                    match &error {
                        EnrichError::WorkerStopped(worker) => {
                            // Keep a queued full refresh behind the replacement
                            // worker's ready signal, even when that refresh has
                            // already superseded this generation.
                            let recovered = app
                                .recover_monitor_thread(
                                    Some(worker.clone()),
                                    &error.to_string(),
                                    true,
                                )
                                .wait()
                                .await;
                            if generation == app.st().monitor_refresh_generation {
                                app.clear_features_pending_after_enrichment_failure();
                                if recovered && app.st().queued_refresh_promise.is_none() {
                                    // Wait for this promise's finally block to
                                    // release the exclusive slot, then rebuild
                                    // the replacement worker's monitor inventory.
                                    app.schedule_monitor_inventory_recovery(generation);
                                }
                            }
                        }
                        EnrichError::Other(_) => {
                            app.recover_from_capabilities_timeout(generation).await
                        }
                    }
                }
            }
            // A timeout recovery can start a new enrichment for the same
            // refresh generation. Only the promise that owns this slot may
            // clear it or end the panel's loading state.
            rt::tick().await;
            let owns_slot = app
                .st()
                .active_capabilities_enrichment_promise
                .as_ref()
                .is_some_and(|p| p.id() == id);
            if owns_slot {
                {
                    let mut s = app.st();
                    s.active_capabilities_enrichment = 0;
                    s.active_capabilities_enrichment_promise = None;
                }
                app.set_is_refreshing(false, false);
            }
            rt::spawn(app.flush_queued_monitor_commands(false));
        });
        self.st().active_capabilities_enrichment_promise = Some(promise.clone());
        promise
    }

    /// `refreshMonitors(fullRefresh, bypassRateLimit, bypassWindowsIdle,
    /// waitForFeatureEnrichment, skipEnrichmentQueue, reservedGeneration)`.
    /// Resolves to `monitors`.
    pub fn refresh_monitors(
        &self,
        full_refresh: bool,
        bypass_rate_limit: bool,
        bypass_windows_idle: bool,
        wait_for_feature_enrichment: bool,
        skip_enrichment_queue: bool,
        reserved_generation: Option<u64>,
    ) -> LocalBoxFuture<'static, Js> {
        let app = self.rc();
        async move {
            if app.st().is_windows_user_idle && !bypass_windows_idle {
                info!("Displays are off, no updates.");
                return app.monitors();
            }
            {
                let s = app.st();
                if !s.monitors_thread_ready || s.paused_monitor_updates.is_some() {
                    drop(s);
                    info!("Sorry, no updates right now!");
                    return app.monitors();
                }
            }

            let (enrichment, queued) = {
                let s = app.st();
                (
                    s.active_capabilities_enrichment_promise.clone(),
                    s.queued_refresh_promise.clone(),
                )
            };
            if !skip_enrichment_queue && (enrichment.is_some() || queued.is_some()) {
                info!("Waiting for capabilities enrichment before refreshing monitors.");
                if !full_refresh {
                    match (enrichment, queued) {
                        (Some(e), _) => e.wait().await,
                        (None, Some(q)) => {
                            q.wait().await;
                        }
                        (None, None) => {}
                    }
                    return app.monitors();
                }
                return app
                    .queue_refresh_after_enrichment(
                        full_refresh,
                        bypass_rate_limit,
                        bypass_windows_idle,
                        wait_for_feature_enrichment,
                    )
                    .wait()
                    .await;
            }

            // Don't do 2+ refreshes at once
            if app.st().is_refreshing {
                info!("Already refreshing.");
                if full_refresh {
                    info!("Queueing the full refresh after the current worker operation.");
                    return app
                        .queue_refresh_after_enrichment(
                            full_refresh,
                            bypass_rate_limit,
                            bypass_windows_idle,
                            wait_for_feature_enrichment,
                        )
                        .wait()
                        .await;
                }
                return app.monitors();
            }

            let now = app.now();
            app.st().last_refresh_monitors = now;
            info!("-------------- Refresh Monitors --------------");

            // Don't check too often for no reason
            let last_eager_update = app.st().last_eager_update;
            if !full_refresh && !bypass_rate_limit && now < last_eager_update + 5000.0 {
                info!(
                    "Requesting update too soon. {}ms left.",
                    5000.0 - (now - last_eager_update)
                );
                return app.monitors();
            }
            let refresh_token = rt::next_id();
            app.st().active_refresh = Some(refresh_token);
            let mut handed_to_enrichment = false;

            app.set_is_refreshing(true, full_refresh);
            if full_refresh {
                info!("Doing full refresh.");
            }

            // Save old monitors for comparison
            let old_monitors = app.monitors().shallow_copy();
            let generation = reserved_generation.unwrap_or_else(|| {
                let mut s = app.st();
                s.monitor_refresh_generation += 1;
                s.monitor_refresh_generation
            });

            let mut failed = false;
            let mut new_monitors = Js::Undefined;
            let mut can_enrich_capabilities = false;
            let read_started_at = app.now();
            match app.refresh_monitors_job(full_refresh, generation).await {
                Ok(result) => {
                    new_monitors = result.get("monitors");
                    can_enrich_capabilities = result.get("canEnrichCapabilities").truthy();
                    if !new_monitors.truthy() {
                        failed = true;
                        info!("Couldn't refresh monitors No monitors recieved!");
                    } else if generation != app.st().monitor_refresh_generation {
                        info!("Discarding a superseded monitor refresh.");
                        failed = true;
                    } else {
                        app.st().last_eager_update = app.now();
                    }
                }
                Err(e) => {
                    failed = true;
                    info!("Couldn't refresh monitors {e}");
                }
            }

            if !failed {
                app.commit_refreshed_monitors(&new_monitors, &old_monitors, read_started_at);
            }

            if !failed && can_enrich_capabilities {
                let enrichment = app.queue_capabilities_enrichment(generation);
                // The capabilities scan turns isRefreshing off when it ends
                handed_to_enrichment = true;
                if wait_for_feature_enrichment {
                    enrichment.wait().await;
                }
            }

            let owns_refresh = app.st().active_refresh == Some(refresh_token);
            if owns_refresh {
                app.st().active_refresh = None;
                if !handed_to_enrichment {
                    app.set_is_refreshing(false, false);
                }
            }
            rt::spawn(app.flush_queued_monitor_commands(false));
            app.monitors()
        }
        .boxed_local()
    }

    /// `pauseMonitorUpdates`: no refreshes for twice `updateInterval` after
    /// user input.
    pub fn pause_monitor_updates(&self) {
        if let Some(timer) = self.st().paused_monitor_updates.take() {
            timer.clear();
        }
        let interval = self.settings().get("updateInterval").to_number() * 2.0;
        let timer = self.set_timeout(interval, |app| {
            app.st().paused_monitor_updates = None;
        });
        self.st().paused_monitor_updates = Some(timer);
    }

    /// `tryEagerUpdate(forceRefresh)`.
    pub fn try_eager_update(&self, force_refresh: bool) {
        let now = self.now();
        if now > self.st().last_eager_update + 5000.0 {
            self.st().last_eager_update = now;
            if force_refresh {
                let refresh = self.refresh_monitors(true, true, false, false, false, None);
                rt::spawn(async move {
                    refresh.await;
                });
            } else {
                self.refresh_known_brightness();
            }
        }
    }

    /// `refreshKnownBrightness()`: a light read for flyout opens and
    /// hotkeys, falling back once to a quick refresh if a monitor can't be
    /// read.
    pub fn refresh_known_brightness(&self) -> Promise<Js> {
        // Only refreshes and the capabilities scans after them lock the
        // sliders. If none is running, the lock was left on by mistake.
        if self.st().sliders_locked && !self.monitor_worker_has_exclusive_work() {
            if self.st().last_completed_refresh == 0.0 {
                // The displays aren't known yet. A full refresh keeps
                // "Detecting displays..." on screen until it ends.
                info!("Sliders were locked before any refresh finished. Running a full refresh.");
                return Promise::spawn(self.refresh_monitors(true, true, true, false, false, None));
            }
            info!("Sliders were locked with no refresh running. Unlocking.");
            self.set_is_refreshing(false, false);
        }
        if let Some(p) = self.st().known_brightness_read_promise.clone() {
            return p;
        }
        // A running refresh or capabilities scan delivers fresh values itself
        let busy = {
            let s = self.st();
            s.is_windows_user_idle || !s.monitors_thread_ready || s.paused_monitor_updates.is_some()
        };
        if busy || self.monitor_worker_has_exclusive_work() {
            return Promise::resolved(self.monitors());
        }

        let now = self.now();
        self.st().last_refresh_monitors = now;
        let read_started_at = now;
        let request_id = format!("{now}-{}", rt::next_id());
        let read_ddc = self.settings().get("getDDCBrightnessUpdates").truthy();
        let app = self.rc();
        let promise = Promise::spawn(async move {
            let result = app
                .read_known_brightness_job(request_id, read_ddc, Js::from("shown"))
                .await;
            // `.then`/`.catch` run after `knownBrightnessReadPromise` is
            // assigned, even when the job fails at once (no worker)
            rt::tick().await;
            match result {
                Ok((brightness, unreadable)) => {
                    let before = app.monitors().stringify();
                    app.apply_known_brightness(&brightness, read_started_at);
                    if app.monitors().stringify() != before {
                        app.set_tray_percent();
                        app.send_to_all_windows("monitors-updated", &app.monitors());
                    }
                    // `if (unreadable.length)`
                    if unreadable.get("length").truthy() {
                        let ids: Vec<String> =
                            unreadable.items().iter().map(Js::to_js_string).collect();
                        info!(
                            "Couldn't read brightness for {}. Falling back to a quick refresh.",
                            ids.join(", ")
                        );
                        app.refresh_monitors(false, true, false, false, false, None)
                            .await;
                    }
                }
                Err(e) => {
                    info!("Couldn't read known brightness. Falling back to a quick refresh. {e}");
                    app.refresh_monitors(false, true, false, false, false, None)
                        .await;
                }
            }
            rt::tick().await;
            app.st().known_brightness_read_promise = None;
            app.monitors()
        });
        self.st().known_brightness_read_promise = Some(promise.clone());
        promise
    }
}
