//! `defaultSettings` from `src/electron.js:909`, in the same key order, which
//! is the order the old app writes the file in.

use serde_json::{Map, Value, json};

/// What the defaults depend on. The old app read these from Electron and the
/// OS at startup.
pub struct Env {
    /// Running with `--dev`: settings are `settings-dev.json`.
    pub is_dev: bool,
    /// The app version without the build suffix, e.g. "1.18.0-beta2".
    pub app_version: String,
    /// The build id after "+" in the full version, or "dev". `None` removes
    /// `settingsBuild` from the file, as `undefined` did.
    pub app_build: Option<String>,
    /// Windows build 22000 or later.
    pub is_really_win11: bool,
    /// Makes a new random UUID. Called in the same order as the old app:
    /// `udpKey`, `uuid`, then one per migrated hotkey and per profile without one.
    pub new_uuid: Box<dyn FnMut() -> String>,
}

impl Env {
    /// The tag after "-" in the version ("beta2"), as `appVersionTag`.
    pub fn version_tag(&self) -> Option<&str> {
        self.app_version.split('-').nth(1)
    }
}

/// `defaultLightSensorSettings` from `src/light-sensor/light-sensor.js:5`.
pub fn light_sensor() -> Value {
    json!({
        "enabled": false,
        "active": "fake",
        "sensorPollingInterval": 10,
        "sensors": {
            "yocto": { "hubUrl": "user:password@localhost" },
            "fake": { "overriddenLux": 50 },
            "windows": {}
        },
        "monitorSettings": {}
    })
}

/// A fresh copy of the defaults. Calls `env.new_uuid` twice.
pub fn defaults(env: &mut Env) -> Map<String, Value> {
    let is_dev = env.is_dev;
    let branch = if env.version_tag().is_some_and(|t| t.starts_with("beta")) {
        "beta"
    } else {
        "master"
    };
    let udp_key = (env.new_uuid)();
    let uuid = (env.new_uuid)();
    let mut m = Map::new();
    let mut put = |k: &str, v: Value| {
        m.insert(k.to_owned(), v);
    };
    put("isDev", json!(is_dev));
    put("settingsVer", json!(format!("v{}", env.app_version)));
    // `undefined` in JS when there is no build id, which the file leaves out
    if let Some(build) = &env.app_build {
        put("settingsBuild", json!(build));
    }
    put("userClosedIntro", json!(false));
    put("theme", json!("default"));
    put("icon", json!("icon"));
    put("updateInterval", json!(500));
    put("openAtLogin", json!(true));
    put("brightnessAtStartup", json!(true));
    put("killWhenIdle", json!(false));
    put("remaps", json!({}));
    put("hotkeys", json!([]));
    put("hotkeyPercent", json!(10));
    put("adjustmentTimes", json!([]));
    put("adjustmentTimeIndividualDisplays", json!(false));
    put("adjustmentTimeSpeed", json!("normal"));
    put("adjustmentTimeAnimate", json!(false));
    put("adjustmentTimeLongitude", json!(0));
    put("adjustmentTimeLatitude", json!(0));
    put("checkTimeAtStartup", json!(true));
    put("order", json!([]));
    put("monitorFeatures", json!({}));
    put("monitorFeaturesSettings", json!({}));
    put("hideDisplays", json!({}));
    put("disableDDCDisplays", json!({}));
    put("hdrDisplays", json!({}));
    put("gammaAsMainSliderDisplays", json!({}));
    put("extendMinimumDisplays", json!({}));
    put("extendMinimumBreakpoints", json!({}));
    put("sdrAsMainSliderDisplays", json!({}));
    put("sdrAsMainSlider", json!(false));
    put("checkForUpdates", json!(!is_dev));
    put("dismissedUpdate", json!(""));
    put("language", json!("system"));
    put("names", json!({}));
    put("analytics", json!(!is_dev));
    put("scrollShortcut", json!(true));
    put("scrollShortcutAmount", json!(2));
    put("scrollFlyoutAmount", json!(2));
    put("invertScroll", json!(false));
    put("useAcrylic", json!(false));
    put("useNativeAnimation", json!(false));
    put("sleepAction", json!("ps"));
    put("hotkeysBreakLinkedLevels", json!(true));
    put("enableSunValley", json!(true));
    put("isWin11", json!(env.is_really_win11));
    put("windowsStyle", json!("system"));
    put("hideClosedLid", json!(false));
    put("getDDCBrightnessUpdates", json!(false));
    put("detectIdleTimeEnabled", json!(false));
    put("detectIdleTimeSeconds", json!(0));
    put("detectIdleTimeMinutes", json!(5));
    put("detectIdleCheckFullscreen", json!(false));
    put("detectIdleMedia", json!(false));
    put("idleRestoreSeconds", json!(0));
    put("wakeRestoreSeconds", json!(0));
    put("hardwareRestoreSeconds", json!(0));
    put("restartOnWake", json!(false));
    put("checkVCPWaitMS", json!(20));
    put("overrideTaskbarPosition", json!(false));
    put("overrideTaskbarGap", json!(false));
    put("disableAppleStudio", json!(false));
    put("disableHighLevel", json!(false));
    put("disableWMIC", json!(false));
    put("disableWMI", json!(false));
    put("disableWin32", json!(false));
    put("disableHDR", json!(false));
    put("useSoftwareBrightnessFallback", json!(false));
    put("useWin32Event", json!(true));
    put("useElectronEvents", json!(true));
    put("useWmDisplayChangeEvent", json!(true));
    put("useScMonitorPowerEvent", json!(true));
    put("useGuidPresenceEvent", json!(true));
    put("useGuidBrightnessEvent", json!(true));
    put("recreateTray", json!(false));
    put("recreateFlyout", json!(false));
    put("defaultOverlayType", json!("safe"));
    put("disableMouseEvents", json!(false));
    put("disableThrottling", json!(false));
    put("userDDCBrightnessVCPs", json!({}));
    put("userSkipReapply", json!([]));
    put("preferredDDCCIMethod", json!("accurate"));
    put("lastDetectedDDCCIMethod", json!("none"));
    put("useRustDDCCI", json!(false));
    put("useRustMonitorWorker", json!(false));
    put("forceLowPowerGPU", json!(false));
    put("ddcPowerOffValue", json!(5));
    put("disableAutoRefresh", json!(false));
    put("disableAutoApply", json!(false));
    put("disableOnLockScreen", json!(false));
    put("udpEnabled", json!(false));
    put("udpRemote", json!(false));
    put("udpPortStart", json!(14715));
    put("udpPortActive", json!(14715));
    put("udpKey", json!(udp_key));
    put("showConsole", json!(false));
    put("logging", json!(true));
    put("profiles", json!([]));
    put("uuid", json!(uuid));
    put("branch", json!(branch));
    put("lightSensor", light_sensor());
    m
}

/// Keys the old app reads or writes but never declares in `defaultSettings`.
/// They stay out of the file until something sets them.
pub const UNDECLARED_KEYS: [&str; 7] = [
    "linkedLevelsActive",
    "reloadFlyout",
    "disablePowerNotifications",
    "disableThemeChanges",
    "useTaskbarRegistry",
    "idleTransitionSpeed",
    "udpPort",
];
