//! The ambient light sensor: brightness from lux, per display. Port of
//! `src/light-sensor/light-sensor.js`, `light-sensor.utilts.js` and the three
//! sensors in `src/light-sensor/sensors`.
//!
//! The fake sensor is all core. The Windows and Yoctopuce sensors keep their
//! polling, state and status messages here; only the readings come from the
//! platform ([`crate::automation::AutomationPlatform`]).

use crate::app::App;
use crate::rt::Timeout;
use futures::future::LocalBoxFuture;
use log::{error, info, warn};
use tt_jsval::{Js, arr, obj};

/// The sensors, by their name in `settings.lightSensor.active`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorKind {
    Yocto,
    Fake,
    Windows,
}

impl SensorKind {
    /// `this.sensors[name]`.
    pub fn from_name(name: &Js) -> Option<Self> {
        match name.as_str()? {
            "yocto" => Some(Self::Yocto),
            "fake" => Some(Self::Fake),
            "windows" => Some(Self::Windows),
            _ => None,
        }
    }

    /// `sensor.name`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Yocto => "yocto",
            Self::Fake => "fake",
            Self::Windows => "windows",
        }
    }
}

/// What a sensor last applied: each display's key and level, so the next
/// reading is applied only when one of them changes.
pub type AppliedLevels = Vec<(String, f64)>;

/// `WindowsAmbientLightSensor`'s fields.
#[derive(Default)]
pub struct WindowsSensorState {
    pub settings: Js,
    pub interval: Option<Timeout>,
    pub sensors_available: Js,
    pub current_lux: Option<f64>,
    pub last_applied_brightness: Option<AppliedLevels>,
}

/// `YoctoLightSensor`'s fields.
#[derive(Default)]
pub struct YoctoSensorState {
    pub settings: Js,
    pub hub_connected: bool,
    pub sensor_connected: bool,
    pub current_lux: Option<f64>,
    pub reconnect_timer: Option<Timeout>,
    pub update_interval: Option<Timeout>,
    pub last_applied_brightness: Option<AppliedLevels>,
}

/// The `LightSensor` object and its three sensors.
#[derive(Default)]
pub struct LightSensorState {
    /// `this.active`.
    pub active: Option<SensorKind>,
    /// The sensors were given `sendToAllWindows` and
    /// `updateBrightnessThrottle` (`initialize`, from `start`). Before that
    /// they read and report nothing.
    pub initialized: bool,
    /// Every sensor's `this.monitors` (`setMonitors` sets them all).
    pub monitors: Js,
    /// `FakeLightSensor`'s `this.settings`.
    pub fake_settings: Js,
    pub windows: WindowsSensorState,
    pub yocto: YoctoSensorState,
}

/// `defaultLightSensorSettings`.
pub fn default_light_sensor_settings() -> Js {
    obj([
        ("enabled", false.into()),
        ("active", "fake".into()),
        ("sensorPollingInterval", 10.into()),
        (
            "sensors",
            obj([
                ("yocto", obj([("hubUrl", "user:password@localhost".into())])),
                ("fake", obj([("overriddenLux", 50.into())])),
                ("windows", Js::obj()),
            ]),
        ),
        ("monitorSettings", Js::obj()),
    ])
}

/// `getBrightnessFromLux(lux, minLux, maxLux)`.
pub fn get_brightness_from_lux(lux: f64, min_lux: f64, max_lux: f64) -> f64 {
    let span = max_lux - min_lux;
    if span <= 0.0 {
        return 0.0;
    }
    let level = ((lux - min_lux) / span) * 100.0;
    // `Math.max(0, Math.min(100, x))` keeps NaN, where `f64::clamp` would too
    // but `min`/`max` wouldn't
    tt_settings::js::round(if level.is_nan() {
        level
    } else {
        level.clamp(0.0, 100.0)
    })
}

/// The displays `applyMonitorBrightnessFromLux` sets, with their keys and
/// the level each gets from its own lux range.
pub fn monitor_levels_from_lux(
    lux: f64,
    monitors: &Js,
    monitor_settings: &Js,
) -> Vec<(String, Js, f64)> {
    let mut levels = Vec::new();
    for key in monitors.keys() {
        let monitor = monitors.get(&key);
        let monitor_setting = monitor_settings.get(&key);
        if !monitor_setting.get("enabled").truthy() {
            continue;
        }
        let bound = |field: &str, default: f64| {
            let value = monitor_setting.get(field);
            if value.is_undefined() {
                default
            } else {
                value.to_number()
            }
        };
        let (min_lux, max_lux) = (bound("minLux", 5.0), bound("maxLux", 250.0));
        if max_lux - min_lux <= 0.0 {
            continue;
        }
        levels.push((
            key,
            monitor.get("id"),
            get_brightness_from_lux(lux, min_lux, max_lux),
        ));
    }
    levels
}

/// The `settings?.sensorPollingInterval || 5` seconds, in ms.
fn polling_interval(settings: &Js) -> f64 {
    let seconds = settings.get("sensorPollingInterval");
    1000.0
        * if seconds.truthy() {
            seconds.to_number()
        } else {
            5.0
        }
}

type Fut<T> = LocalBoxFuture<'static, T>;

impl App {
    /// `applyMonitorBrightnessFromLux(lux, monitors, monitorSettings,
    /// updateBrightnessThrottle)`.
    fn apply_monitor_brightness_from_lux(&self, levels: &[(String, Js, f64)]) {
        for (_, id, brightness) in levels {
            self.update_brightness_throttle(
                id,
                &Js::Num(*brightness),
                true,
                false,
                &Js::from("brightness"),
                false,
            );
        }
    }

    /// `lightSensor.setMonitors(monitors)`.
    pub fn light_sensor_set_monitors(&self, monitors: &Js) {
        self.st().automation.light_sensor.monitors = monitors.clone();
    }

    /// `lightSensor.start(settings.lightSensor, monitors, ...)`, from
    /// `addEventListeners`, which doesn't wait for it.
    pub fn light_sensor_start(&self) {
        self.spawn(|app| async move { app.light_sensor_start_async().await });
    }

    /// The body of `lightSensor.start`: fill in missing settings, hand every
    /// sensor its settings and the monitors, and connect the active one.
    pub async fn light_sensor_start_async(&self) {
        let settings = self.heal_light_sensor_settings(self.settings().get("lightSensor"));
        let monitors = self.monitors();
        {
            let mut s = self.st();
            let ls = &mut s.automation.light_sensor;
            ls.initialized = true;
            ls.monitors = monitors;
            ls.fake_settings = settings.clone();
            ls.windows.settings = settings.clone();
            ls.yocto.settings = settings.clone();
        }
        if settings.get("enabled").truthy() && settings.get("active").truthy() {
            let active = SensorKind::from_name(&settings.get("active"));
            self.st().automation.light_sensor.active = active;
            if let Some(sensor) = active {
                info!("Light Sensor: connecting {}", sensor.name());
                self.sensor_connect(sensor).await;
            }
        }
    }

    /// `_healSettings(settings, writeSettings)`: fill in what's missing from
    /// the defaults, and save if anything was.
    fn heal_light_sensor_settings(&self, settings: Js) -> Js {
        let defaults = default_light_sensor_settings();
        let mut healed = false;
        let settings = if settings.is_undefined() {
            healed = true;
            defaults.deep_copy()
        } else {
            settings
        };
        let mut fill = |target: &Js, key: &str, missing: bool, default: Js| {
            if missing {
                healed = true;
                target.put(key, default.deep_copy());
            }
        };
        fill(
            &settings,
            "enabled",
            settings.get("enabled").is_undefined(),
            defaults.get("enabled"),
        );
        fill(
            &settings,
            "active",
            settings.get("active").is_undefined(),
            defaults.get("active"),
        );
        fill(
            &settings,
            "sensors",
            settings.get("sensors").is_undefined(),
            defaults.get("sensors"),
        );
        let sensors = settings.get("sensors");
        let default_sensors = defaults.get("sensors");
        fill(
            &sensors,
            "yocto",
            sensors.get("yocto").is_undefined(),
            default_sensors.get("yocto"),
        );
        let yocto = sensors.get("yocto");
        fill(
            &yocto,
            "hubUrl",
            !yocto.get("hubUrl").is_string(),
            default_sensors.get("yocto").get("hubUrl"),
        );
        fill(
            &sensors,
            "fake",
            sensors.get("fake").is_undefined(),
            default_sensors.get("fake"),
        );
        let fake = sensors.get("fake");
        fill(
            &fake,
            "overriddenLux",
            !fake.get("overriddenLux").is_number(),
            default_sensors.get("fake").get("overriddenLux"),
        );
        fill(
            &sensors,
            "windows",
            sensors.get("windows").is_undefined(),
            default_sensors.get("windows"),
        );
        fill(
            &settings,
            "monitorSettings",
            settings.get("monitorSettings").is_undefined(),
            defaults.get("monitorSettings"),
        );
        if healed {
            info!("Light Sensor: healing settings");
            self.write_settings(&obj([("lightSensor", settings.clone())]), true, true);
        }
        settings
    }

    /// `lightSensor.changeSettings(newSettings)`, from `processSettings`.
    /// Runs on its own, as the JavaScript didn't wait for it.
    pub fn light_sensor_change_settings(&self, new_settings: &Js) {
        let new_settings = new_settings.clone();
        self.spawn(|app| async move { app.light_sensor_change_settings_async(new_settings).await });
    }

    /// The body of `lightSensor.changeSettings`: switch (or disconnect)
    /// sensors when the active one changes, then pass the settings on.
    pub async fn light_sensor_change_settings_async(&self, new_settings: Js) {
        // Handle undefined or empty settings
        if !new_settings.truthy() || !new_settings.get("active").truthy() {
            warn!("Light sensor changeSettings called with invalid newSettings");
            return;
        }

        // Desired sensor: none when the feature is disabled, so disabling
        // actually disconnects the hardware instead of polling forever.
        let desired = if new_settings.get("enabled").truthy() {
            SensorKind::from_name(&new_settings.get("active"))
        } else {
            None
        };

        // Switch sensors (or disconnect) when the active sensor changes
        let active = self.st().automation.light_sensor.active;
        if desired != active {
            // Disconnect old sensor if it exists
            if let Some(old) = active {
                info!("Light Sensor: disconnecting {}", old.name());
                self.sensor_disconnect(old).await;
            }
            // Connect new sensor
            self.st().automation.light_sensor.active = desired;
            if let Some(sensor) = desired {
                info!("Light Sensor: connecting {}", sensor.name());
                self.sensor_connect(sensor).await;
            }
        }

        // If active sensor exists, update its settings
        let active = self.st().automation.light_sensor.active;
        if let Some(sensor) = active {
            self.sensor_change_settings(sensor, new_settings).await;
        }
    }

    /// `lightSensor.resume()`: native sensor handles and hub connections may
    /// not survive sleep, so reconnect the active sensor.
    pub async fn light_sensor_resume(&self) {
        let active = self.st().automation.light_sensor.active;
        if let Some(sensor) = active {
            info!("Light Sensor: reconnecting {} after resume", sensor.name());
            self.sensor_reconnect(sensor).await;
        }
    }

    /// `sensor.connect()`.
    fn sensor_connect(&self, sensor: SensorKind) -> Fut<()> {
        let app = self.rc();
        Box::pin(async move {
            match sensor {
                SensorKind::Fake => {}
                SensorKind::Windows => app.windows_sensor_connect(),
                SensorKind::Yocto => app.yocto_connect().await,
            }
        })
    }

    /// `sensor.disconnect()`.
    fn sensor_disconnect(&self, sensor: SensorKind) -> Fut<()> {
        let app = self.rc();
        Box::pin(async move {
            match sensor {
                SensorKind::Fake => {}
                SensorKind::Windows => app.windows_sensor_disconnect(),
                SensorKind::Yocto => app.yocto_disconnect().await,
            }
        })
    }

    /// `sensor.reconnect()`.
    fn sensor_reconnect(&self, sensor: SensorKind) -> Fut<()> {
        let app = self.rc();
        Box::pin(async move {
            match sensor {
                SensorKind::Fake => {}
                SensorKind::Windows => {
                    app.windows_sensor_disconnect();
                    app.windows_sensor_connect();
                }
                SensorKind::Yocto => {
                    app.yocto_disconnect().await;
                    app.yocto_connect().await;
                }
            }
        })
    }

    /// `sensor.changeSettings(settings)`.
    async fn sensor_change_settings(&self, sensor: SensorKind, settings: Js) {
        match sensor {
            SensorKind::Fake => self.fake_sensor_change_settings(settings),
            SensorKind::Windows => {
                self.st().automation.light_sensor.windows.settings = settings;
                self.windows_sensor_disconnect();
                self.windows_sensor_connect();
            }
            SensorKind::Yocto => self.yocto_change_settings(settings),
        }
    }

    // --- FakeLightSensor ---

    /// `FakeLightSensor.changeSettings(settings)`: apply the lux typed in the
    /// settings.
    fn fake_sensor_change_settings(&self, settings: Js) {
        let (monitors, initialized) = {
            let mut s = self.st();
            let ls = &mut s.automation.light_sensor;
            ls.fake_settings = settings.clone();
            (ls.monitors.clone(), ls.initialized)
        };
        if !settings.get("enabled").truthy() {
            return;
        }
        let lux = settings
            .get("sensors")
            .get("fake")
            .get("overriddenLux")
            .to_number();
        let levels = monitor_levels_from_lux(lux, &monitors, &settings.get("monitorSettings"));
        // Before `start`, the sensor has no `updateBrightnessThrottle` to call
        if !initialized {
            if !levels.is_empty() {
                error!("Error updating sensor settings: the sensor isn't started");
            }
            return;
        }
        self.apply_monitor_brightness_from_lux(&levels);
    }

    // --- WindowsAmbientLightSensor ---

    /// `WindowsAmbientLightSensor.connect()`.
    fn windows_sensor_connect(&self) {
        info!("Windows Ambient Light Sensor: Starting...");
        self.windows_sensor_poll();
        let period = polling_interval(&self.st().automation.light_sensor.windows.settings);
        let interval = self.set_interval(period, |app| app.windows_sensor_poll());
        // Port: an interval left from an earlier connect is cleared. The
        // JavaScript overwrote it and polled twice from then on, which
        // happened when `start` healed the settings (the save's
        // `changeSettings` connects too).
        let old = self
            .st()
            .automation
            .light_sensor
            .windows
            .interval
            .replace(interval);
        if let Some(old) = old {
            old.clear();
        }
    }

    /// `WindowsAmbientLightSensor.disconnect()`.
    fn windows_sensor_disconnect(&self) {
        let interval = {
            let mut s = self.st();
            let w = &mut s.automation.light_sensor.windows;
            w.sensors_available = arr(Vec::new());
            w.current_lux = None;
            w.last_applied_brightness = None;
            w.interval.take()
        };
        if let Some(interval) = interval {
            interval.clear();
        }
        self.windows_sensor_send_status();
        info!("Windows Ambient Light Sensor: Stopped");
    }

    /// `WindowsAmbientLightSensor._sendStatus()`.
    fn windows_sensor_send_status(&self) {
        let status = {
            let s = self.st();
            if !s.automation.light_sensor.initialized {
                return;
            }
            let w = &s.automation.light_sensor.windows;
            let available = if w.sensors_available.is_array() {
                w.sensors_available.clone()
            } else {
                arr(Vec::new())
            };
            let count = available.len() as f64;
            obj([
                ("sensorsAvailable", available),
                ("sensorCount", Js::Num(count)),
                ("currentLux", w.current_lux.map_or(Js::Null, Js::Num)),
            ])
        };
        self.send_to_all_windows("light-sensor--windows", &status);
    }

    /// `WindowsAmbientLightSensor._pollSensors()`.
    fn windows_sensor_poll(&self) {
        let sensors = self
            .automation_platform()
            .map_or_else(|| Ok(arr(Vec::new())), |p| p.ambient_light_sensors());
        let sensors = match sensors {
            Ok(sensors) => sensors,
            Err(e) => {
                error!("Windows Ambient Light Sensor error: {e}");
                {
                    let mut s = self.st();
                    let w = &mut s.automation.light_sensor.windows;
                    w.sensors_available = arr(Vec::new());
                    w.current_lux = None;
                }
                self.windows_sensor_send_status();
                return;
            }
        };
        let none = sensors.items().is_empty();
        {
            let mut s = self.st();
            let w = &mut s.automation.light_sensor.windows;
            w.sensors_available = sensors;
            if none {
                w.current_lux = None;
            }
        }
        if none {
            self.windows_sensor_send_status();
            return;
        }

        let lux = self
            .automation_platform()
            .map_or(Ok(Js::Null), |p| p.ambient_light_lux());
        match lux {
            Ok(Js::Num(lux)) if lux.is_finite() && lux >= 0.0 => {
                self.st().automation.light_sensor.windows.current_lux = Some(lux);
                info!("Windows sensor - Current Lux: {lux}");
                self.windows_sensor_apply_brightness();
            }
            Ok(_) => self.st().automation.light_sensor.windows.current_lux = None,
            Err(e) => {
                error!("Windows Ambient Light Sensor error: {e}");
                {
                    let mut s = self.st();
                    let w = &mut s.automation.light_sensor.windows;
                    w.sensors_available = arr(Vec::new());
                    w.current_lux = None;
                }
            }
        }
        self.windows_sensor_send_status();
    }

    /// The levels a sensor would apply now, if they differ from what it last
    /// applied. Records them as applied.
    ///
    /// Fix (plan section 11): the JavaScript compared the level for the
    /// default 5-250 lux range, so a display with its own range missed
    /// changes outside it. Each display's own level is compared instead.
    fn changed_levels(
        &self,
        lux: f64,
        settings: &Js,
        last_applied: impl FnOnce(&mut LightSensorState) -> &mut Option<AppliedLevels>,
    ) -> Option<Vec<(String, Js, f64)>> {
        let monitors = self.st().automation.light_sensor.monitors.clone();
        let levels = monitor_levels_from_lux(lux, &monitors, &settings.get("monitorSettings"));
        let applied: AppliedLevels = levels
            .iter()
            .map(|(key, _, level)| (key.clone(), *level))
            .collect();
        let mut s = self.st();
        let last = last_applied(&mut s.automation.light_sensor);
        if last.as_ref() == Some(&applied) {
            return None;
        }
        *last = Some(applied);
        Some(levels)
    }

    /// `WindowsAmbientLightSensor._applyBrightness()`.
    fn windows_sensor_apply_brightness(&self) {
        let (lux, settings, ready) = {
            let s = self.st();
            let ls = &s.automation.light_sensor;
            (
                ls.windows.current_lux,
                ls.windows.settings.clone(),
                ls.initialized && ls.monitors.truthy(),
            )
        };
        let Some(lux) = lux else { return };
        if !ready || !settings.truthy() || !settings.get("enabled").truthy() {
            return;
        }
        if let Some(levels) =
            self.changed_levels(lux, &settings, |ls| &mut ls.windows.last_applied_brightness)
        {
            self.apply_monitor_brightness_from_lux(&levels);
        }
    }

    // --- YoctoLightSensor ---

    /// `YoctoLightSensor.changeSettings(settings)`.
    fn yocto_change_settings(&self, settings: Js) {
        let connection_url_changed = {
            let mut s = self.st();
            let y = &mut s.automation.light_sensor.yocto;
            let old = y.settings.get("sensors").get("yocto").get("hubUrl");
            let changed = !old.strict_eq(&settings.get("sensors").get("yocto").get("hubUrl"));
            y.settings = settings;
            changed
        };
        self.yocto_start_polling();
        if connection_url_changed {
            let app = self.rc();
            crate::rt::spawn(async move { app.sensor_reconnect(SensorKind::Yocto).await });
        }
    }

    /// `YoctoLightSensor.connect()`.
    fn yocto_connect(&self) -> Fut<()> {
        let app = self.rc();
        Box::pin(async move {
            let hub_url = app
                .st()
                .automation
                .light_sensor
                .yocto
                .settings
                .get("sensors")
                .get("yocto")
                .get("hubUrl");
            info!("Yoctohub url: {}", hub_url.to_js_string());
            let connect = match app.automation_platform() {
                Some(p) => p.yocto_connect(&hub_url.to_js_string()),
                None => Box::pin(async { Err("Yoctopuce is not available".to_owned()) }),
            };
            // Port: the hub's device arrival and removal callbacks only
            // reported what the next poll reports anyway, so they aren't kept.
            match connect.await {
                Ok(sensor_found) => {
                    {
                        let mut s = app.st();
                        let y = &mut s.automation.light_sensor.yocto;
                        y.hub_connected = true;
                        // Try to find sensor immediately
                        if sensor_found {
                            y.sensor_connected = true;
                        }
                    }
                    info!("Yocto VirtualHub connected");
                    app.yocto_send_status();
                    app.yocto_start_polling();
                }
                Err(e) => {
                    error!("Yocto connection error: {e}");
                    {
                        let mut s = app.st();
                        let y = &mut s.automation.light_sensor.yocto;
                        y.hub_connected = false;
                        y.sensor_connected = false;
                    }
                    app.yocto_send_status();
                    app.yocto_schedule_reconnect();
                }
            }
        })
    }

    /// `YoctoLightSensor.disconnect()`.
    fn yocto_disconnect(&self) -> Fut<()> {
        let app = self.rc();
        Box::pin(async move {
            app.yocto_stop_polling();
            if let Some(timer) = app
                .st()
                .automation
                .light_sensor
                .yocto
                .reconnect_timer
                .take()
            {
                timer.clear();
            }
            app.yocto_free_api().await;
            {
                let mut s = app.st();
                let y = &mut s.automation.light_sensor.yocto;
                y.hub_connected = false;
                y.sensor_connected = false;
                y.current_lux = None;
                y.last_applied_brightness = None;
            }
            app.yocto_send_status();
        })
    }

    /// `YAPI.FreeAPI()`, logging a failure.
    async fn yocto_free_api(&self) {
        let free = match self.automation_platform() {
            Some(p) => p.yocto_free(),
            None => Box::pin(async { Ok(()) }),
        };
        if let Err(e) = free.await {
            error!("Error freeing YAPI {e}");
        }
    }

    /// `YoctoLightSensor._scheduleReconnect()`.
    fn yocto_schedule_reconnect(&self) {
        if let Some(timer) = self
            .st()
            .automation
            .light_sensor
            .yocto
            .reconnect_timer
            .take()
        {
            timer.clear();
        }
        let timer = self.set_timeout(500.0, |app| {
            app.spawn(|app| async move {
                info!("Attempting Yocto reconnect...");
                app.yocto_free_api().await;
                app.yocto_connect().await;
            });
        });
        self.st().automation.light_sensor.yocto.reconnect_timer = Some(timer);
    }

    /// `YoctoLightSensor._startPolling()`.
    fn yocto_start_polling(&self) {
        self.yocto_stop_polling();
        let period = polling_interval(&self.st().automation.light_sensor.yocto.settings);
        let interval = self.set_interval(period, |app| {
            app.spawn(|app| async move { app.yocto_update().await });
        });
        self.st().automation.light_sensor.yocto.update_interval = Some(interval);
    }

    /// `YoctoLightSensor._stopPolling()`.
    fn yocto_stop_polling(&self) {
        if let Some(interval) = self
            .st()
            .automation
            .light_sensor
            .yocto
            .update_interval
            .take()
        {
            interval.clear();
        }
    }

    /// `YoctoLightSensor._update()`.
    async fn yocto_update(&self) {
        if !self.st().automation.light_sensor.yocto.hub_connected {
            return;
        }
        let update = match self.automation_platform() {
            Some(p) => p.yocto_update(),
            None => Box::pin(async { Err("Yoctopuce is not available".to_owned()) }),
        };
        match update.await {
            Ok(reading) => {
                {
                    let mut s = self.st();
                    let y = &mut s.automation.light_sensor.yocto;
                    y.hub_connected = true;
                    match reading {
                        Some(lux) => {
                            y.sensor_connected = true;
                            y.current_lux = Some(lux);
                        }
                        None => y.sensor_connected = false,
                    }
                }
                if reading.is_some() {
                    self.yocto_apply_brightness();
                }
                self.yocto_send_status();
            }
            Err(e) => {
                // Connection lost
                error!("Yocto polling error: {e}");
                self.st().automation.light_sensor.yocto.hub_connected = false;
                self.yocto_send_status();
                self.yocto_stop_polling();
                self.yocto_schedule_reconnect();
            }
        }
    }

    /// `YoctoLightSensor._sendStatus()`.
    fn yocto_send_status(&self) {
        let status = {
            let s = self.st();
            if !s.automation.light_sensor.initialized {
                return;
            }
            let y = &s.automation.light_sensor.yocto;
            obj([
                ("hubConnected", y.hub_connected.into()),
                ("sensorConnected", y.sensor_connected.into()),
                ("lux", y.current_lux.map_or(Js::Null, Js::Num)),
            ])
        };
        self.send_to_all_windows("light-sensor--yocto", &status);
    }

    /// `YoctoLightSensor._applyBrightness()`.
    fn yocto_apply_brightness(&self) {
        let (lux, settings, ready) = {
            let s = self.st();
            let ls = &s.automation.light_sensor;
            (
                ls.yocto.current_lux,
                ls.yocto.settings.clone(),
                ls.yocto.sensor_connected && ls.initialized && ls.monitors.truthy(),
            )
        };
        let Some(lux) = lux else { return };
        if !ready || !settings.get("enabled").truthy() {
            return;
        }
        if let Some(levels) =
            self.changed_levels(lux, &settings, |ls| &mut ls.yocto.last_applied_brightness)
        {
            self.apply_monitor_brightness_from_lux(&levels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lux_maps_onto_the_range() {
        assert_eq!(get_brightness_from_lux(5.0, 5.0, 250.0), 0.0);
        assert_eq!(get_brightness_from_lux(250.0, 5.0, 250.0), 100.0);
        assert_eq!(get_brightness_from_lux(127.5, 5.0, 250.0), 50.0);
        assert_eq!(get_brightness_from_lux(1000.0, 5.0, 250.0), 100.0);
        assert_eq!(get_brightness_from_lux(0.0, 5.0, 250.0), 0.0);
        assert_eq!(get_brightness_from_lux(50.0, 100.0, 100.0), 0.0);
    }
}
