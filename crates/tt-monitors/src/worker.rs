//! `src/Monitors.js`, ported function by function. Names, order and checks
//! follow the JavaScript; comments give its line numbers. Deliberate
//! differences are marked "Port:".

use crate::hardware::{Clock, Hardware, HwError};
use crate::jsval::{Js, JsSet, JsThrow, arr, obj, vcp_str};
use serde_json::Value;
use std::path::PathBuf;

type Throws<T> = Result<T, JsThrow>;

const SOFTWARE_BRIGHTNESS_MIN: f64 = 20.0;
const DDCCI: &str = "@hensm/ddcci";
const STUDIO_DISPLAY_VENDOR_ID: f64 = 0x05ac as f64;
const STUDIO_DISPLAY_PRODUCT_IDS: [f64; 1] = [0x1118 as f64];
const STUDIO_DISPLAY_BRIGHTNESS_INTERFACE: f64 = 7.0;
const STUDIO_DISPLAY_REPORT_ID: f64 = 1.0;
const INTERNAL_CONNECTORS: [&str; 5] = [
    "internal",
    "displayport_embedded",
    "udi_embedded",
    "ldvs",
    "lvds",
];
const BRIDGE_FAILURE_LIMIT: u32 = 3;

/// Start-up options: the worker's command line.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub is_dev: bool,
    pub skip_test: bool,
    /// Where `ddc-probe.lock` and `ddc-unstable.json` live (`--datapath`).
    pub data_path: Option<PathBuf>,
}

impl Options {
    /// Reads `--isdev=true`, `--skiptest=true` and `--datapath=…`.
    pub fn from_args<S: AsRef<str>>(args: &[S]) -> Self {
        let mut o = Options::default();
        for a in args {
            let a = a.as_ref();
            if a == "--isdev=true" {
                o.is_dev = true;
            }
            if a == "--skiptest=true" {
                o.skip_test = true;
            }
            if let Some(p) = a.strip_prefix("--datapath=") {
                o.data_path = Some(PathBuf::from(p));
            }
        }
        o
    }
}

/// The monitor worker's state (Monitors.js's globals).
pub struct Worker<H: Hardware, C: Clock> {
    hw: H,
    clock: C,
    send: Box<dyn FnMut(Value)>,
    log: Box<dyn FnMut(&str)>,
    is_dev: bool,

    sentinel_path: PathBuf,
    unstable_path: PathBuf,
    unstable_ddc: Js,

    monitors: Js,
    monitors_apple_studio: Js,
    monitors_win32: Js,
    monitor_reports: Js,
    monitor_reports_raw: Js,
    monitor_feature_snapshots: Js,
    invalidated_snapshot_ids: JsSet,

    settings: Js,
    localization: Js,
    can_use_wmi_bridge: Js,
    ddc_brightness_vcps: Js,
    user_disabled_methods: JsSet,

    busy_level: i32,
    last_ddcci_list: Js,
    last_refresh: Js,
    last_win32: Js,
    last_wmi: Js,
    last_hdr: Js,
    vcp_cache: Js,

    software_api_loaded: bool,
    software_unavailable: bool,
    apple_studio_unavailable: bool,
    /// Port: always true. The WMIC fallback is dropped (plan 5.3); it is
    /// also absent from current Windows 11.
    wmic_unavailable: bool,
    wmi_failed: bool,
    win32_failed: bool,
    bridge_listing_failures: u32,
    bridge_brightness_failures: u32,
    ddcci_loaded: bool,
    is_fast_fine: bool,
}

/// `x || y`.
fn or(x: Js, y: impl Into<Js>) -> Js {
    if x.truthy() { x } else { y.into() }
}

fn num(n: f64) -> Js {
    Js::Num(n)
}

/// `str.split(sep)` as a JS array of strings.
fn split(s: &Js, sep: &str) -> Throws<Js> {
    match s {
        Js::Str(s) => Ok(arr(s.split(sep).map(Js::from).collect())),
        _ => Err(JsThrow::new("split is not a function")),
    }
}

/// `array.join(sep)`.
fn join(a: &Js, sep: &str) -> Throws<String> {
    match a {
        Js::Arr(_) => Ok(a
            .items()
            .iter()
            .map(|v| {
                if v.is_nullish() {
                    String::new()
                } else {
                    v.to_js_string()
                }
            })
            .collect::<Vec<_>>()
            .join(sep)),
        _ => Err(JsThrow::new("join is not a function")),
    }
}

/// `a.indexOf(b) >= 0` for strings.
fn contains(haystack: &Js, needle: &Js) -> bool {
    match haystack {
        Js::Str(h) => h.contains(needle.to_js_string().as_str()),
        _ => false,
    }
}

impl<H: Hardware, C: Clock> Worker<H, C> {
    /// Starts a worker. `send` receives each outgoing message (process.send),
    /// `log` each log line (console.log). Like Monitors.js on load, it reads
    /// the crash evidence and sends `ready`.
    pub fn new(
        hw: H,
        clock: C,
        options: &Options,
        send: Box<dyn FnMut(Value)>,
        log: Box<dyn FnMut(&str)>,
    ) -> Self {
        let dir = options.data_path.clone().unwrap_or_else(std::env::temp_dir);
        let mut w = Worker {
            hw,
            clock,
            send,
            log,
            is_dev: options.is_dev,
            sentinel_path: dir.join("ddc-probe.lock"),
            unstable_path: dir.join("ddc-unstable.json"),
            unstable_ddc: Js::obj(),
            monitors: Js::Bool(false),
            monitors_apple_studio: Js::obj(),
            monitors_win32: Js::obj(),
            monitor_reports: Js::obj(),
            monitor_reports_raw: Js::obj(),
            monitor_feature_snapshots: Js::obj(),
            invalidated_snapshot_ids: JsSet::default(),
            settings: obj([("order", arr(vec![]))]),
            localization: Js::obj(),
            can_use_wmi_bridge: Js::Bool(false),
            ddc_brightness_vcps: Js::obj(),
            user_disabled_methods: JsSet::default(),
            busy_level: 0,
            last_ddcci_list: arr(vec![]),
            last_refresh: Js::obj(),
            last_win32: Js::obj(),
            last_wmi: Js::obj(),
            last_hdr: Js::obj(),
            vcp_cache: Js::obj(),
            software_api_loaded: false,
            software_unavailable: false,
            apple_studio_unavailable: false,
            wmic_unavailable: true,
            wmi_failed: false,
            win32_failed: false,
            bridge_listing_failures: 0,
            bridge_brightness_failures: 0,
            ddcci_loaded: false,
            is_fast_fine: true,
        };
        w.log("Monitors.js starting. If you see this again, something bad happened!");
        w.check_for_ddc_crash_evidence();
        w.send_message(obj([("type", "ready".into())]));
        w
    }

    /// Gives back the hardware, e.g. to check a replay used every call.
    pub fn into_hardware(self) -> H {
        self.hw
    }

    fn log(&mut self, line: &str) {
        (self.log)(line);
    }

    fn send_message(&mut self, message: Js) {
        if let Some(v) = message.to_json() {
            (self.send)(v);
        }
    }

    fn wait(&mut self, ms: f64) {
        self.clock.sleep_ms(ms);
    }

    // ---- Hardware calls ---------------------------------------------------

    fn hw(&mut self, module: &str, function: &str, args: &[Js]) -> Throws<Js> {
        let args: Vec<Option<Value>> = args.iter().map(Js::to_json).collect();
        match self.hw.call(module, function, &args) {
            Ok(v) => Ok(v.as_ref().map_or(Js::Undefined, Js::from_json)),
            Err(HwError {
                message,
                win32_code,
            }) => Err(JsThrow {
                message,
                win32_code,
            }),
        }
    }

    /// A call on `ddcci`, which is `false` until `getDDCCI()` loads it.
    fn ddc(&mut self, function: &str, args: &[Js]) -> Throws<Js> {
        if !self.ddcci_loaded {
            return Err(JsThrow::new(format!("ddcci.{function} is not a function")));
        }
        self.hw(DDCCI, function, args)
    }

    /// `getDDCCI` (:2024). True only when it loaded the module just now.
    fn get_ddcci(&mut self) -> bool {
        if self.ddcci_loaded {
            return false;
        }
        self.ddcci_loaded = true;
        self.log("DDC/CI module: Rust (tt-ddcci)");
        let level = if self.is_dev { 2.0 } else { 1.0 };
        let _ = self.hw(DDCCI, "_setLogLevel", &[num(level)]);
        true
    }

    // ---- Software brightness (gamma ramps), :20 ---------------------------

    fn software_api(&mut self) -> bool {
        if self.software_api_loaded {
            return true;
        }
        if self.software_unavailable {
            return false;
        }
        if self.hw.module_available("tt-windows-utils") {
            self.software_api_loaded = true;
            true
        } else {
            self.software_unavailable = true;
            self.log("Software display brightness is unavailable.");
            false
        }
    }

    fn software_path(monitor: &Js) -> Js {
        or(monitor.get("softwarePath"), monitor.get("path"))
    }

    fn get_software_brightness(&mut self, monitor: &Js) -> Js {
        let path = Self::software_path(monitor);
        if !self.software_api() || !path.is_string() || path.get("length").to_number() == 0.0 {
            return Js::Bool(false);
        }
        match self.hw(
            "tt-windows-utils",
            "DisplayBrightness.getBrightness",
            std::slice::from_ref(&path),
        ) {
            Ok(Js::Num(b)) if b.is_finite() && b >= 0.0 => {
                num(crate::util::js_round(b).clamp(SOFTWARE_BRIGHTNESS_MIN, 100.0))
            }
            Ok(_) => Js::Bool(false),
            Err(e) => {
                self.log(&format!(
                    "Couldn't read software brightness for {}: {e}",
                    path.to_js_string()
                ));
                Js::Bool(false)
            }
        }
    }

    fn gamma_features_active(&self) -> bool {
        let s = &self.settings;
        s.get("useSoftwareBrightnessFallback").truthy()
            || or(s.get("gammaAsMainSliderDisplays"), Js::obj())
                .values()
                .iter()
                .any(Js::truthy)
            || or(s.get("extendMinimumDisplays"), Js::obj())
                .values()
                .iter()
                .any(Js::truthy)
    }

    fn read_gamma_brightness(&mut self, monitors: &Js) {
        if !self.gamma_features_active() || !self.software_api() {
            return;
        }
        let read_paths = Js::obj();
        for hwid2 in monitors.keys() {
            let monitor = monitors.get(&hwid2);
            let path = Self::software_path(&monitor);
            if !path.is_string() || path.get("length").to_number() == 0.0 {
                continue;
            }
            let key = path.to_js_string();
            let known = read_paths.get(&key);
            let brightness = if known.is_undefined() {
                self.get_software_brightness(&monitor)
            } else {
                known
            };
            read_paths.put(&key, brightness.clone());
            if brightness.strict_eq(&Js::Bool(false)) {
                continue;
            }
            update_display(
                monitors,
                &hwid2,
                &obj([("softwarePath", path), ("gammaBrightness", brightness)]),
            );
        }
    }

    fn apply_software_brightness(&mut self, monitors: &Js) {
        if !self.settings.get("useSoftwareBrightnessFallback").truthy() {
            return;
        }
        let mut used = JsSet::default();
        for hwid2 in monitors.keys() {
            let monitor = monitors.get(&hwid2);
            let path = Self::software_path(&monitor);
            if !monitor.get("type").strict_eq(&"none".into())
                || monitor.get("hdr").strict_eq(&"active".into())
                || !path.is_string()
                || path.get("length").to_number() == 0.0
                || used.has(&path.to_js_string())
            {
                continue;
            }
            // `monitor.gammaBrightness >= 0`
            let gamma = monitor.get("gammaBrightness");
            let brightness = if gamma.to_number() >= 0.0 {
                gamma
            } else {
                self.get_software_brightness(&monitor)
            };
            if brightness.strict_eq(&Js::Bool(false)) {
                continue;
            }
            used.add(path.to_js_string());
            update_display(
                monitors,
                &hwid2,
                &obj([
                    ("type", "software".into()),
                    ("softwarePath", path),
                    ("brightness", brightness.clone()),
                    ("brightnessRaw", brightness.clone()),
                    ("brightnessMax", num(100.0)),
                    ("brightnessValues", arr(vec![brightness, num(100.0)])),
                    ("brightnessType", Js::Bool(false)),
                    ("min", num(SOFTWARE_BRIGHTNESS_MIN)),
                    ("max", num(100.0)),
                ]),
            );
        }
    }

    /// :114. The level applied, or `false`.
    fn set_software_brightness(&mut self, monitor: &Js, brightness: &Js) -> Js {
        let path = Self::software_path(monitor);
        // NaN stays NaN through clamp, and then fails the finite check
        let requested =
            crate::util::js_round(brightness.to_number()).clamp(SOFTWARE_BRIGHTNESS_MIN, 100.0);
        if !self.software_api()
            || !path.is_string()
            || path.get("length").to_number() == 0.0
            || !requested.is_finite()
        {
            return Js::Bool(false);
        }
        match self.hw(
            "tt-windows-utils",
            "DisplayBrightness.setBrightness",
            &[path.clone(), num(requested)],
        ) {
            Ok(ok) if ok.truthy() => {}
            Ok(_) => return Js::Bool(false),
            Err(e) => {
                self.log(&format!(
                    "Couldn't set software brightness for {}: {e}",
                    path.to_js_string()
                ));
                return Js::Bool(false);
            }
        }
        let monitors = self.monitors.clone();
        for hwid2 in monitors.keys() {
            let other = monitors.get(&hwid2);
            if Self::software_path(&other).strict_eq(&path) {
                other.put("gammaBrightness", requested);
            }
        }
        num(requested)
    }

    fn set_gamma_brightness(&mut self, brightness: &Js, id: &Js) -> Js {
        if !self.monitors.truthy() || !id.truthy() {
            return Js::Bool(false);
        }
        let Some(monitor) = self
            .monitors
            .values()
            .into_iter()
            .find(|m| contains(&m.get("id"), id))
        else {
            return Js::Bool(false);
        };
        let applied = self.set_software_brightness(&monitor, brightness);
        if applied.strict_eq(&Js::Bool(false)) {
            let id = monitor.get("id").to_js_string();
            self.log(&format!("Couldn't set gamma brightness for monitor {id}"));
        }
        applied
    }

    fn restore_software_brightness(&mut self) {
        if !self.software_api_loaded || !self.monitors.truthy() {
            return;
        }
        let mut used = JsSet::default();
        let monitors = self.monitors.clone();
        for hwid2 in monitors.keys() {
            let monitor = monitors.get(&hwid2);
            if !monitor.get("type").strict_eq(&"software".into()) {
                continue;
            }
            let path = Self::software_path(&monitor);
            if !path.is_string()
                || path.get("length").to_number() == 0.0
                || used.has(&path.to_js_string())
            {
                continue;
            }
            used.add(path.to_js_string());
            self.set_software_brightness(&monitor, &num(100.0));
        }
    }

    // ---- Messages, :175 ---------------------------------------------------

    /// Handles one message from the host, as `handleMonitorMessage`.
    pub fn handle_message(&mut self, data: &Value) {
        let data = Js::from_json(data);
        if let Err(e) = self.handle(&data) {
            self.log(&format!("{e}"));
        }
    }

    fn reset_caches(&mut self) {
        self.vcp_cache = Js::obj();
        self.monitor_reports = Js::obj();
        self.monitor_reports_raw = Js::obj();
        self.monitor_feature_snapshots = Js::obj();
        self.invalidated_snapshot_ids.clear();
    }

    fn handle(&mut self, data: &Js) -> Throws<()> {
        let kind = data.get("type").to_js_string();
        match kind.as_str() {
            "refreshMonitors" => {
                if data.get("clearCache").truthy() {
                    self.reset_caches();
                }
                let results = self.refresh_monitors(data.get("fullRefresh").truthy());
                self.last_refresh = results.deep_copy();
                let can_enrich =
                    data.get("fullRefresh").truthy() && self.should_enrich_capabilities();
                self.send_message(obj([
                    ("type", "refreshMonitors".into()),
                    ("monitors", results),
                    ("generation", data.get("generation")),
                    ("canEnrichCapabilities", can_enrich.into()),
                ]));
            }
            "readKnownBrightness" => {
                let read_ddc = match data.get("readDDC") {
                    Js::Undefined => Js::Bool(true),
                    v => v,
                };
                let include = match data.get("includeFeatures") {
                    Js::Undefined => Js::Bool(false),
                    v => v,
                };
                let (brightness, unreadable) = self.read_known_brightness(&read_ddc, &include);
                self.send_message(obj([
                    ("type", "knownBrightness".into()),
                    ("brightness", brightness),
                    ("unreadable", unreadable),
                    ("requestId", data.get("requestId")),
                ]));
            }
            "enrichMonitorCapabilities" => {
                let results = self.enrich_monitor_capabilities();
                if results.truthy() {
                    self.last_refresh = results.deep_copy();
                }
                self.send_message(obj([
                    ("type", "monitorsEnriched".into()),
                    ("monitors", or(results.clone(), false)),
                    ("generation", data.get("generation")),
                    ("failed", (!results.truthy()).into()),
                ]));
            }
            "brightness" => self.set_brightness(&data.get("brightness"), &data.get("id")),
            "sdr" => {
                self.set_sdr_brightness(&data.get("brightness"), &data.get("id"));
            }
            "gamma" => {
                self.set_gamma_brightness(&data.get("brightness"), &data.get("id"));
            }
            "settings" => {
                let next = or(data.get("settings"), Js::obj());
                let changed = changed_feature_monitor_ids(&self.settings, &next);
                let had_software = self.settings.get("useSoftwareBrightnessFallback").truthy();
                self.settings = data.get("settings");
                self.invalidate_feature_snapshots(&changed);
                if had_software && !self.settings.get("useSoftwareBrightnessFallback").truthy() {
                    self.restore_software_brightness();
                }
                // Overrides
                if let Some(v) = self.method_override("disableAppleStudio") {
                    self.apple_studio_unavailable = v;
                }
                let _ = self.method_override("disableWMIC"); // Port: WMIC is always unavailable
                if let Some(v) = self.method_override("disableWMI") {
                    self.wmi_failed = v;
                }
                if let Some(v) = self.method_override("disableWin32") {
                    self.win32_failed = v;
                }
            }
            "ddcBrightnessVCPs" => {
                let previous = obj([("userDDCBrightnessVCPs", self.ddc_brightness_vcps.clone())]);
                let next = obj([(
                    "userDDCBrightnessVCPs",
                    or(data.get("ddcBrightnessVCPs"), Js::obj()),
                )]);
                let changed = changed_feature_monitor_ids(&previous, &next);
                self.ddc_brightness_vcps = data.get("ddcBrightnessVCPs");
                self.invalidate_feature_snapshots(&changed);
                if self.monitors.truthy() && !changed.is_empty() {
                    for hwid2 in self.monitors.keys() {
                        let monitor = self.monitors.get(&hwid2);
                        if !monitor.get("type").strict_eq(&"ddcci".into()) {
                            continue;
                        }
                        let hwid = monitor.get("hwid");
                        if !hwid.truthy() || !changed.has(&hwid.at(1).to_js_string()) {
                            continue;
                        }
                        let code = self.ddc_brightness_vcps.get(&hwid.at(1).to_js_string());
                        if self.ddc_brightness_vcps.is_nullish() {
                            return Err(JsThrow::new("Cannot read properties of undefined"));
                        }
                        if code.truthy() {
                            let n = code.to_number();
                            let valid = (0.0..=255.0).contains(&n);
                            monitor.put("brightnessType", if valid { code } else { num(16.0) });
                        } else {
                            monitor.put("brightnessType", num(16.0));
                        }
                    }
                }
            }
            "localization" => self.localization = data.get("localization"),
            "vcp" => {
                self.set_vcp(&data.get("monitor"), &data.get("code"), &data.get("value"));
            }
            "flushvcp" => {
                self.reset_caches();
                self.ddc("_clearDisplayCache", &[])?;
            }
            "wmi-bridge-ok" => self.can_use_wmi_bridge = data.get("value"),
            "getVCP" => {
                self.get_ddcci();
                let monitor = data.get("monitor");
                let code = data.get("code");
                let vcp = self.check_vcp(&monitor, &code, false, true);
                let reply = format!(
                    "getVCP::{}::{}",
                    monitor.to_js_string(),
                    code.to_js_string()
                );
                // Port: a requestId is echoed when the host sends one (plan 13.2)
                self.send_message(obj([
                    ("type", reply.into()),
                    ("monitor", monitor),
                    ("code", code),
                    ("value", vcp),
                    ("requestId", data.get("requestId")),
                ]));
            }
            "getReport" => {
                let report = obj([
                    (
                        "ddcciBackend",
                        if self.ddcci_loaded {
                            "rust".into()
                        } else {
                            "not loaded".into()
                        },
                    ),
                    ("ddcciBackendFallbackReason", Js::Null),
                    ("lastDDCCIList", self.last_ddcci_list.clone()),
                    ("lastWMI", self.last_wmi.clone()),
                    ("lastWin32", self.last_win32.clone()),
                    ("lastHDR", self.last_hdr.clone()),
                    ("monitorsAppleStudio", self.monitors_apple_studio.clone()),
                    ("monitorReports", self.monitor_reports.clone()),
                    ("monitorReportsRaw", self.monitor_reports_raw.clone()),
                    ("lastRefresh", self.last_refresh.clone()),
                    ("settings", self.settings.clone()),
                    ("unstableDDC", self.unstable_ddc.clone()),
                    ("ddcSafetyFallback", self.ddc_safety_report()),
                ]);
                self.send_message(obj([("type", "getReport".into()), ("report", report)]));
            }
            _ => {}
        }
        Ok(())
    }

    /// `applyMethodOverride` (:508). `Some(value)` when the flag changes.
    fn method_override(&mut self, setting: &str) -> Option<bool> {
        if self.settings.get(setting).truthy() {
            self.user_disabled_methods.add(setting);
            Some(true)
        } else if self.user_disabled_methods.delete(setting) {
            Some(false)
        } else {
            None
        }
    }

    // ---- Crash evidence, :326 ---------------------------------------------

    fn write_unstable_ddc(&mut self) {
        if let Err(e) = std::fs::write(&self.unstable_path, self.unstable_ddc.stringify()) {
            self.log(&format!("Couldn't save unstable DDC list {e}"));
        }
    }

    fn check_for_ddc_crash_evidence(&mut self) {
        if self.unstable_path.exists() {
            self.unstable_ddc = std::fs::read_to_string(&self.unstable_path)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| or(Js::from_json(&v), Js::obj()))
                .unwrap_or_else(Js::obj);
        }
        if !self.sentinel_path.exists() {
            return;
        }
        let evidence = std::fs::read_to_string(&self.sentinel_path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|v| or(Js::from_json(&v), Js::obj()))
            .unwrap_or_else(Js::obj);
        let _ = std::fs::remove_file(&self.sentinel_path);
        self.log(&format!(
            "A previous session died during a DDC/CI operation. Downgrading DDC/CI validation to \"fast\". {}",
            evidence.stringify()
        ));
        let now = self.clock.epoch_ms();
        self.unstable_ddc.put(
            "downgraded",
            obj([
                ("time", num(now)),
                ("stage", evidence.get("stage")),
                ("monitor", evidence.get("monitor")),
            ]),
        );
        if evidence.get("monitor").truthy() {
            let key = evidence.get("monitor").to_js_string();
            self.unstable_ddc.put(
                &key,
                obj([("time", num(now)), ("stage", evidence.get("stage"))]),
            );
        }
        self.write_unstable_ddc();
    }

    fn ddc_safety_report(&mut self) -> Js {
        let fallback = or(self.unstable_ddc.get("downgraded"), false);
        let effective = self.determine_ddcci_method();
        let affected = arr(self
            .unstable_ddc
            .keys()
            .into_iter()
            .filter(|id| id != "downgraded")
            .map(|id| {
                let evidence = self.unstable_ddc.get(&id);
                obj([
                    ("id", id.into()),
                    ("stage", or(evidence.get("stage"), false)),
                    ("time", or(evidence.get("time"), false)),
                ])
            })
            .collect());
        obj([
            ("active", fallback.truthy().into()),
            (
                "fallbackInEffect",
                (fallback.truthy() && effective == "fast").into(),
            ),
            ("effectiveValidationMethod", effective.into()),
            (
                "fallbackValidationMethod",
                if fallback.truthy() {
                    "fast".into()
                } else {
                    Js::Bool(false)
                },
            ),
            ("detectedAt", or(fallback.get("time"), false)),
            ("stage", or(fallback.get("stage"), false)),
            ("affectedDisplays", affected),
        ])
    }

    fn sentinel_start(&mut self, stage: &str, monitor: &Js) {
        let now = self.clock.epoch_ms();
        let body = obj([
            ("stage", stage.into()),
            ("monitor", monitor.clone()),
            ("time", num(now)),
        ]);
        let _ = std::fs::write(&self.sentinel_path, body.stringify());
    }

    /// Removes the crash-evidence file. Also called when the worker exits.
    pub fn sentinel_end(&mut self) {
        let _ = std::fs::remove_file(&self.sentinel_path);
    }

    // ---- Blocked displays and feature snapshots, :442 ---------------------

    fn ddc_blocked_keys(&self) -> Vec<String> {
        let d = or(self.settings.get("disableDDCDisplays"), Js::obj());
        d.keys().into_iter().filter(|k| d.get(k).truthy()).collect()
    }

    fn blocked_keys_js(&self) -> Js {
        arr(self.ddc_blocked_keys().into_iter().map(Js::from).collect())
    }

    fn is_ddc_blocked(&self, monitor: &Js) -> bool {
        if !monitor.truthy() {
            return false;
        }
        let s = match monitor {
            Js::Str(s) => s.to_string(),
            _ => {
                let id = monitor.get("id");
                if id.truthy() {
                    id.to_js_string()
                } else if monitor.get("hwid").is_array() {
                    join(&monitor.get("hwid"), "#").unwrap_or_default()
                } else {
                    String::new()
                }
            }
        };
        if s.is_empty() {
            return false;
        }
        self.ddc_blocked_keys()
            .iter()
            .any(|k| s.contains(k.as_str()))
    }

    fn snapshot_key(monitor: &Js) -> Option<String> {
        let hwid = monitor.get("hwid");
        hwid.is_array()
            .then(|| join(&hwid, "#").unwrap_or_default())
    }

    fn save_feature_snapshot(&mut self, monitor: &Js, accept_invalidated: bool) -> bool {
        if !monitor.get("ddcciSupported").truthy()
            || monitor.get("featuresPending").truthy()
            || monitor.get("featuresRefreshing").truthy()
        {
            return false;
        }
        let id = monitor.get("hwid").at(1).to_js_string();
        if self.invalidated_snapshot_ids.has(&id) && !accept_invalidated {
            return false;
        }
        let snapshot = obj([
            ("features", or(monitor.get("features"), Js::obj())),
            ("vcpCodes", or(monitor.get("vcpCodes"), Js::obj())),
        ])
        .deep_copy();
        let Some(key) = Self::snapshot_key(monitor) else {
            return false;
        };
        if !snapshot.truthy() {
            return false;
        }
        self.monitor_feature_snapshots.put(&key, snapshot);
        if accept_invalidated {
            self.invalidated_snapshot_ids.delete(&id);
        }
        true
    }

    fn save_feature_snapshots(&mut self, source: &Js, accept_invalidated: bool) {
        for monitor in or(source.clone(), Js::obj()).values() {
            self.save_feature_snapshot(&monitor, accept_invalidated);
        }
    }

    fn apply_feature_snapshots(&mut self, found: &Js) {
        for monitor in or(found.clone(), Js::obj()).values() {
            if !monitor.get("ddcciSupported").truthy()
                || !monitor.get("type").strict_eq(&"ddcci".into())
                || !monitor.get("featuresPending").truthy()
            {
                continue;
            }
            let key = Self::snapshot_key(&monitor).unwrap_or_else(|| "false".into());
            let snapshot = self.monitor_feature_snapshots.get(&key);
            if !snapshot.truthy() {
                continue;
            }
            let features = or(snapshot.get("features"), Js::obj()).deep_copy();
            let codes = or(snapshot.get("vcpCodes"), Js::obj()).deep_copy();
            if !features.truthy() || !codes.truthy() {
                continue;
            }
            let merged = Js::obj();
            merged.assign(&features);
            merged.assign(&or(monitor.get("features"), Js::obj()));
            monitor.put("features", merged);
            let merged = Js::obj();
            merged.assign(&codes);
            merged.assign(&or(monitor.get("vcpCodes"), Js::obj()));
            monitor.put("vcpCodes", merged);
            monitor.put("featuresPending", false);
            monitor.put("featuresRefreshing", true);
        }
    }

    fn invalidate_feature_snapshots(&mut self, ids: &JsSet) {
        if ids.is_empty() {
            return;
        }
        for id in ids.iter() {
            self.invalidated_snapshot_ids.add(id.clone());
        }
        for key in self.monitor_feature_snapshots.keys() {
            let second = key.split('#').nth(1).unwrap_or("undefined");
            if ids.has(second) {
                self.monitor_feature_snapshots.delete(&key);
            }
        }
    }

    // ---- Refresh, :551 ----------------------------------------------------

    fn refresh_monitors(&mut self, full_refresh: bool) -> Js {
        if self.busy_level > 0 {
            self.log("Thread busy. Cancelling refresh.");
            return Js::Bool(false);
        }
        self.busy_level = if full_refresh { 2 } else { 1 };
        if let Err(e) = self.refresh_inner(full_refresh) {
            self.log(&format!("{e}"));
        }
        self.busy_level = 0;
        self.monitors.clone()
    }

    fn refresh_inner(&mut self, full_refresh: bool) -> Throws<()> {
        if !self.monitors.truthy() || full_refresh {
            if full_refresh {
                let monitors = self.monitors.clone();
                self.save_feature_snapshots(&monitors, false);
            }
            let enrich = self.should_enrich_capabilities();
            let method = if enrich {
                "fast".to_owned()
            } else {
                self.determine_ddcci_method()
            };
            let found = self.get_all_monitors(&method, enrich);
            if enrich {
                self.apply_feature_snapshots(&found);
            }
            self.monitors = found;
            return Ok(());
        }

        // DDC/CI
        let ddc: Throws<()> = (|| {
            if self.settings.get("getDDCBrightnessUpdates").truthy() {
                if !self.get_ddcci() {
                    let method = if self.should_enrich_capabilities() {
                        "fast".to_owned()
                    } else {
                        self.determine_ddcci_method()
                    };
                    let hl = !self.settings.get("disableHighLevel").truthy();
                    let blocked = self.blocked_keys_js();
                    self.ddc(
                        "_refresh",
                        &[method.into(), true.into(), hl.into(), blocked],
                    )?;
                }
                let monitors = self.monitors.clone();
                for hwid2 in monitors.keys() {
                    let m = monitors.get(&hwid2);
                    if m.get("type").strict_eq(&"ddcci".into()) && m.get("brightnessType").truthy()
                    {
                        let updated = self.get_brightness_ddc(&m, &Js::Bool(true), false);
                        monitors.put(&hwid2, updated);
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = ddc {
            self.log(&format!("getBrightnessDDC() failed! {e}"));
        }

        let monitors = self.monitors.clone();
        self.apply_internal_brightness(&monitors);

        if !self.apple_studio_unavailable {
            self.monitors_apple_studio = self.get_studio_display(&monitors);
        }
        if !self.settings.get("disableHDR").truthy() {
            self.get_hdr_displays(&monitors);
        }
        self.hide_closed_lid(&monitors);
        Ok(())
    }

    /// The internal-panel step of both refresh paths (:599, :935).
    fn apply_internal_brightness(&mut self, monitors: &Js) {
        if !self.can_use_internal_brightness() {
            return;
        }
        let wmi = self.get_brightness_internal();
        if wmi.truthy() {
            let key = wmi.get("hwid").at(2).to_js_string();
            update_display(monitors, &key, &wmi);
            if self.settings.get("hideClosedLid").truthy()
                && !self.monitors_win32.keys().contains(&key)
            {
                update_display(monitors, &key, &obj([("type", "none".into())]));
            }
        }
    }

    fn hide_closed_lid(&mut self, monitors: &Js) {
        if !self.settings.get("hideClosedLid").truthy() {
            return;
        }
        if let Some(wmi) = monitors
            .values()
            .into_iter()
            .find(|m| m.get("type").strict_eq(&"wmi".into()))
        {
            let key = wmi.get("hwid").at(2).to_js_string();
            if !self.monitors_win32.get(&key).truthy() {
                update_display(monitors, &key, &obj([("type", "none".into())]));
            }
        }
    }

    // ---- readKnownBrightness, :662 ----------------------------------------

    fn read_known_brightness(&mut self, read_ddc: &Js, include_features: &Js) -> (Js, Js) {
        if !self.monitors.truthy() {
            return (Js::obj(), arr(vec![]));
        }
        let result = Js::obj();
        let mut unreadable = JsSet::default();
        let mut with_features = JsSet::default();
        let monitors = self.monitors.clone();
        for hwid2 in monitors.keys() {
            let monitor = monitors.get(&hwid2);
            if !read_ddc.truthy()
                || !monitor.get("type").strict_eq(&"ddcci".into())
                || !monitor.get("brightnessType").truthy()
            {
                continue;
            }
            let refreshed = self.get_brightness_ddc(&monitor, include_features, true);
            if !refreshed.get("brightnessReadFailed").truthy() {
                monitors.put(&hwid2, refreshed.clone());
                if include_features.truthy() {
                    with_features.add(refreshed.get("id").to_js_string());
                }
            } else {
                unreadable.add(monitor.get("id").to_js_string());
            }
        }

        if self.can_use_internal_brightness() {
            let wmi = self.get_brightness_internal();
            if wmi.truthy() {
                update_display(&monitors, &wmi.get("hwid").at(2).to_js_string(), &wmi);
            }
        }
        if !self.apple_studio_unavailable {
            for key in monitors.keys() {
                let m = monitors.get(&key);
                if !m.get("type").strict_eq(&"studio-display".into()) {
                    continue;
                }
                let read: Throws<()> = (|| {
                    let display = self.monitors_apple_studio.get(&key);
                    if !display.truthy() {
                        return Err(JsThrow::new(
                            "Studio Display is not in the known display cache.",
                        ));
                    }
                    let brightness = self.studio_display_get_brightness(&display)?;
                    m.put("brightness", brightness.clone());
                    m.put("brightnessRaw", brightness);
                    m.put("brightnessMax", num(100.0));
                    Ok(())
                })();
                if let Err(e) = read {
                    unreadable.add(m.get("id").to_js_string());
                    self.log(&format!("getKnownBrightnessStudioDisplay() failed! {e}"));
                }
            }
        }
        if !self.settings.get("disableHDR").truthy() {
            self.get_hdr_displays(&monitors);
        }
        self.read_gamma_brightness(&monitors);
        self.apply_software_brightness(&monitors);

        for hwid2 in monitors.keys() {
            let m = monitors.get(&hwid2);
            if !m.get("id").truthy()
                || (m.get("type").strict_eq(&"none".into())
                    && !self
                        .settings
                        .get("gammaAsMainSliderDisplays")
                        .get(&hwid2)
                        .truthy())
            {
                continue;
            }
            let id = m.get("id").to_js_string();
            if unreadable.has(&id) {
                continue;
            }
            let entry = obj([
                ("brightness", m.get("brightness")),
                ("brightnessRaw", m.get("brightnessRaw")),
                ("brightnessMax", m.get("brightnessMax")),
                ("gammaBrightness", m.get("gammaBrightness")),
                ("sdrLevel", m.get("sdrLevel")),
                ("hdr", m.get("hdr")),
            ]);
            if with_features.has(&id) && m.get("features").truthy() {
                entry.put("features", m.get("features"));
            }
            result.put(&id, entry);
        }
        let unreadable = arr(unreadable.iter().map(|s| Js::from(s.as_str())).collect());
        (result, unreadable)
    }

    // ---- Capabilities enrichment, :751 ------------------------------------

    fn enrich_monitor_capabilities(&mut self) -> Js {
        if self.busy_level > 0 || !self.monitors.truthy() || !self.should_enrich_capabilities() {
            self.log("Skipping capabilities enrichment.");
            return Js::Bool(false);
        }
        self.busy_level = 2;
        self.get_ddcci();
        let list = if self.last_ddcci_list.is_array() {
            arr(self.last_ddcci_list.items())
        } else {
            arr(vec![])
        };
        for monitor in list.items() {
            let id = monitor.get("deviceKey");
            let key = id.to_js_string();
            if !id.truthy()
                || self.monitor_reports.get(&key).truthy()
                || self.unstable_ddc.get(&key).truthy()
                || self.is_ddc_blocked(&id)
            {
                continue;
            }
            self.sentinel_start("capabilities", &id);
            let raw = self.ddc("getCapabilitiesRaw", std::slice::from_ref(&id));
            self.sentinel_end();
            match raw {
                Ok(raw) => {
                    if raw.truthy() {
                        self.monitor_reports_raw.put(&key, raw.clone());
                        let report = parse_capabilities(&raw);
                        if report.truthy() && !report.keys().is_empty() {
                            self.monitor_reports.put(&key, report);
                        }
                    }
                }
                Err(_) => self.log(&format!(
                    "Couldn't get capabilities report for monitor {key}"
                )),
            }
        }
        let monitors = self.get_all_monitors("fast", false);
        self.monitors = monitors.clone();
        self.save_feature_snapshots(&monitors, true);
        self.busy_level = 0;
        monitors
    }

    // ---- getAllMonitors, :797 ---------------------------------------------

    fn get_all_monitors(&mut self, method: &str, core_only: bool) -> Js {
        let found = Js::obj();

        if self.can_use_internal_brightness() {
            let wmi = self.get_monitors_internal();
            for hwid2 in wmi.keys() {
                update_display(&found, &hwid2, &wmi.get(&hwid2));
            }
        } else {
            self.log("getMonitorsInternal() skipped. No WMI method available.");
        }

        if !self.win32_failed {
            self.monitors_win32 = self.get_monitors_win32();
            let win32 = self.monitors_win32.clone();
            for hwid2 in win32.keys() {
                update_display(&found, &hwid2, &win32.get(&hwid2));
            }
        } else {
            self.log("getMonitorsWin32() skipped due to previous failure.");
        }

        if !self.apple_studio_unavailable {
            self.monitors_apple_studio = self.get_studio_display(&found);
        } else {
            self.log("getStudioDisplay() skipped due to previous failure.");
        }

        if let Err(e) = self.add_ddc_monitors(&found, method, core_only) {
            self.log(&format!("getFeaturesDDC() failed! {e}"));
        }

        if !self.apple_studio_unavailable {
            self.monitors_apple_studio = self.get_studio_display(&found);
        }

        if self.can_use_internal_brightness() {
            self.apply_internal_brightness(&found);
        } else {
            self.log("getBrightnessInternal() skipped. No WMI method available.");
        }

        if !self.settings.get("disableHDR").truthy() {
            self.get_hdr_displays(&found);
        }
        if self.gamma_features_active() {
            self.read_gamma_brightness(&found);
        }
        self.apply_software_brightness(&found);
        self.hide_closed_lid(&found);

        let name = format!(
            "{} ",
            self.localization
                .get("GENERIC_DISPLAY_SINGLE")
                .to_js_string()
        );
        for (idx, hwid2) in found.keys().into_iter().enumerate() {
            let m = found.get(&hwid2);
            if !m.get("name").truthy() {
                m.put("name", format!("{name}{}", idx + 1));
            }
            m.put("num", idx as f64);
        }
        let keys = found.keys().join(",");
        self.log(&format!("Monitors found: {keys}"));
        found
    }

    /// The DDC/CI part of getAllMonitors (:851).
    fn add_ddc_monitors(&mut self, found: &Js, method: &str, core_only: bool) -> Throws<()> {
        let features_list = self.get_features_ddc(method, core_only);
        for hwid2 in features_list.keys() {
            let monitor = features_list.get(&hwid2);
            let (features, id, hwid) = (
                monitor.get("features"),
                monitor.get("id"),
                monitor.get("hwid"),
            );
            let (vcp_codes, path, ddcci_supported) = (
                monitor.get("vcpCodes"),
                monitor.get("path"),
                monitor.get("ddcciSupported"),
            );
            let high_level = monitor.get("highLevelSupported");
            let timed_out = monitor.get("featureScanTimedOut");
            let can_hl = if self.settings.get("disableHighLevel").truthy() {
                Js::Bool(false)
            } else {
                high_level.get("brightness")
            };

            let brightness_type = if self.is_ddc_blocked(&id) {
                Js::Bool(false)
            } else if timed_out.truthy() {
                if can_hl.truthy() {
                    num(16.0)
                } else {
                    Js::Bool(false)
                }
            } else if ddcci_supported.truthy()
                || self
                    .ddc_brightness_vcps
                    .get(&hwid.at(1).to_js_string())
                    .truthy()
            {
                self.determine_brightness_vcp_code(&id)?
            } else if can_hl.truthy() {
                num(16.0)
            } else {
                Js::Bool(false)
            };

            let ddc_type = if (ddcci_supported.truthy() || high_level.get("brightness").truthy())
                && brightness_type.truthy()
            {
                "ddcci"
            } else {
                "none"
            };
            let existing = features.get(&brightness_type.to_js_string());
            let info = obj([
                ("id", id.clone()),
                ("key", hwid2.as_str().into()),
                ("hwid", hwid),
                ("path", path),
                ("ddcciSupported", ddcci_supported),
                ("highLevelSupported", high_level),
                ("features", features.clone()),
                ("vcpCodes", vcp_codes),
                ("featuresPending", core_only.into()),
                ("type", ddc_type.into()),
                ("min", num(0.0)),
                ("max", num(100.0)),
                ("brightnessType", brightness_type.clone()),
                (
                    "brightnessValues",
                    if existing.truthy() {
                        existing
                    } else {
                        arr(vec![num(50.0), num(100.0)])
                    },
                ),
            ]);

            // `!(brightnessType > 0x10)`: false and NaN both count as not above
            let above = brightness_type.to_number() > 16.0;
            let brightness = if can_hl.truthy() && !above {
                self.get_high_level_brightness(&id)
            } else {
                self.check_vcp(&id, &num(brightness_type.parse_int()), false, true)
            };
            if brightness.get("1").truthy() {
                let force = self.settings.get("debugForceBrightnessMax");
                if force.truthy() {
                    brightness.put("1", force);
                }
            }
            if brightness.truthy() {
                info.put("brightnessValues", brightness.clone());
                features.set(&vcp_str(&brightness_type), brightness)?;
            }
            let values = info.get("brightnessValues");
            info.put("brightnessRaw", values.at(0));
            info.put("brightnessMax", values.at(1));
            let info = self.apply_remap(&info)?;
            info.put("brightness", info.get("brightnessRaw"));
            update_display(found, &hwid2, &info);
        }
        Ok(())
    }

    fn determine_ddcci_method(&mut self) -> String {
        let mut method = if self.is_fast_fine {
            "fast"
        } else {
            "accurate"
        }
        .to_owned();
        let saved = self.settings.get("preferredDDCCIMethod");
        if saved.truthy()
            && ["fast", "accurate", "no-validation", "legacy"]
                .contains(&saved.to_js_string().as_str())
            && saved.is_string()
        {
            method = saved.to_js_string();
        } else if self.unstable_ddc.get("downgraded").truthy() && method == "accurate" {
            self.log(
                "Using \"fast\" DDC/CI validation due to crash evidence from a previous session.",
            );
            method = "fast".into();
        }
        method
    }

    fn should_enrich_capabilities(&self) -> bool {
        let saved = self.settings.get("preferredDDCCIMethod");
        if saved.strict_eq(&"accurate".into()) {
            return true;
        }
        if saved.strict_eq(&"auto".into()) {
            return !self.unstable_ddc.get("downgraded").truthy();
        }
        false
    }

    // ---- Apple Studio Display, :1031 ---------------------------------------
    //
    // The JavaScript holds the modules' objects: the module's `Display`s and
    // the fallback's wrappers around `usb` devices. Here a display is what
    // its list gave (see hardware.rs): a module display is
    // `{ serialNumber, productId, modelName }`, a fallback one
    // `{ deviceDescriptor, serialNumber }`, and its methods are calls that
    // name it by serial number. `monitorsAppleStudio` keeps these.
    //
    // Port: `getSerialNumber()` was a hardware call (twice per display in
    // getStudioDisplay); the serial number now comes with the list, read
    // once.

    /// `getFallbackStudioDisplays` (:1054): the 2026 Studio Displays the
    /// module doesn't know, from the usb device list. A serial number the
    /// module already listed reads as `undefined`, as the fallback's
    /// `getSerialNumber` returned it.
    fn get_fallback_studio_displays(&mut self, existing_serials: &[Js]) -> Vec<Js> {
        let found: Throws<Vec<Js>> = (|| {
            let devices = self.hw("usb", "getDeviceList", &[])?;
            if !devices.is_array() {
                return Err(JsThrow::new(
                    "usb.getDeviceList(...).filter is not a function",
                ));
            }
            let mut displays = Vec::new();
            for dev in devices.items() {
                let desc = read_prop(&dev, "deviceDescriptor")?;
                let vendor = read_prop(&desc, "idVendor")?;
                let product = desc.get("idProduct");
                if !vendor.strict_eq(&num(STUDIO_DISPLAY_VENDOR_ID))
                    || !STUDIO_DISPLAY_PRODUCT_IDS
                        .iter()
                        .any(|&id| product.strict_eq(&num(id)))
                {
                    continue;
                }
                let serial = dev.get("serialNumber");
                let serial = if existing_serials.iter().any(|s| s.strict_eq(&serial)) {
                    Js::Undefined
                } else {
                    serial
                };
                displays.push(obj([("deviceDescriptor", desc), ("serialNumber", serial)]));
            }
            Ok(displays)
        })();
        found.unwrap_or_else(|e| {
            self.log(&format!("Fallback Studio Display detection failed {e}"));
            Vec::new()
        })
    }

    /// `sdctl.getDisplays()` plus the fallback's, as getStudioDisplay (:1135)
    /// and setStudioDisplayBrightness (:1190) both build the list.
    fn list_studio_displays(&mut self) -> Throws<Vec<Js>> {
        let studio_displays = self.hw("studio-display-control", "getDisplays", &[])?;
        if !studio_displays.is_array() {
            return Err(JsThrow::new("studioDisplays is not iterable"));
        }
        let mut list = studio_displays.items();
        let existing_serials: Vec<Js> = list.iter().map(|d| d.get("serialNumber")).collect();
        list.extend(self.get_fallback_studio_displays(&existing_serials));
        Ok(list)
    }

    /// `display.getBrightness()`: the module's (module line 41) or the
    /// fallback's (:1094).
    fn studio_display_get_brightness(&mut self, display: &Js) -> Throws<Js> {
        let serial = display.get("serialNumber");
        if !is_fallback_studio_display(display) {
            return self.hw("studio-display-control", "Display.getBrightness", &[serial]);
        }
        let response = self.hw(
            "usb",
            "Device.controlTransfer",
            &[
                serial,
                num(f64::from(0x80 | 0x20 | 0x01)),
                num(1.0),
                num(f64::from(0x0300) + STUDIO_DISPLAY_REPORT_ID),
                num(STUDIO_DISPLAY_BRIGHTNESS_INTERFACE),
                num(7.0),
            ],
        )?;
        Ok(num(tt_studio_display::nits_to_percent(read_uint16_le(
            &response, 1,
        )?)))
    }

    /// `display.setBrightness(percent)`: the module's (module line 45) or
    /// the fallback's (:1100).
    fn studio_display_set_brightness(&mut self, display: &Js, percent: &Js) -> Throws<()> {
        let serial = display.get("serialNumber");
        if !is_fallback_studio_display(display) {
            // The module compares and divides the level, so it uses it as a
            // number; NaN goes as null (see real.rs)
            self.hw(
                "studio-display-control",
                "Display.setBrightness",
                &[serial, num(percent.to_number())],
            )?;
            return Ok(());
        }
        let data = make_studio_display_request_data(percent)?;
        self.hw(
            "usb",
            "Device.controlTransfer",
            &[
                serial,
                num(f64::from(0x20 | 0x01)),
                num(9.0),
                num(f64::from(0x0300) + STUDIO_DISPLAY_REPORT_ID),
                num(STUDIO_DISPLAY_BRIGHTNESS_INTERFACE),
                data,
            ],
        )?;
        Ok(())
    }

    /// `getStudioDisplay` (:1129): adds each Studio Display to `monitors`,
    /// taking over the Win32 entry that is the same display. The displays
    /// found, by monitor key.
    fn get_studio_display(&mut self, monitors: &Js) -> Js {
        let found: Throws<Js> = (|| {
            let displays = Js::obj();
            let mut count = 0;
            let mut used_keys: Vec<String> = Vec::new();
            for display in self.list_studio_displays()? {
                let serial = display.get("serialNumber");
                if !serial.truthy() {
                    continue;
                }
                let brightness = self.studio_display_get_brightness(&display)?;
                let hwid = arr(vec![
                    r"\\?\DISPLAY".into(),
                    "APPAE3A".into(),
                    format!("APLSTD-{}-NUM{count}", serial.to_js_string()).into(),
                ]);
                let existing_key = get_studio_display_alias_key(monitors, &used_keys, &serial)?;
                let monitor_key = existing_key
                    .filter(|k| !k.is_empty())
                    .unwrap_or_else(|| hwid.at(2).to_js_string());
                let existing_monitor = or(monitors.get(&monitor_key), Js::obj());
                let monitor_hwid = if existing_monitor.get("hwid").get("length").truthy() {
                    existing_monitor.get("hwid")
                } else {
                    hwid.clone()
                };
                // Port: the fallback's displays have no getModelName, so the
                // JavaScript throws here for a 2026 Studio Display and finds
                // no Studio Display at all. Theirs reads as undefined, and the
                // name falls back to "Apple Studio Display".
                let model_name = display.get("modelName");
                used_keys.push(monitor_key.clone());
                let id = format!(
                    r"\\?\{}#{}#{}",
                    hwid.at(0).to_js_string(),
                    hwid.at(1).to_js_string(),
                    hwid.at(2).to_js_string()
                );
                update_display(
                    monitors,
                    &monitor_key,
                    &obj([
                        (
                            "name",
                            or(
                                or(existing_monitor.get("name"), model_name),
                                "Apple Studio Display",
                            ),
                        ),
                        ("type", "studio-display".into()),
                        ("key", monitor_key.as_str().into()),
                        ("id", or(existing_monitor.get("id"), id)),
                        ("hwid", monitor_hwid),
                        ("serial", serial),
                        ("brightness", brightness.clone()),
                        ("brightnessRaw", brightness.clone()),
                        ("brightnessMax", num(100.0)),
                        ("brightnessValues", arr(vec![brightness, num(100.0)])),
                        ("min", num(0.0)),
                        ("max", num(100.0)),
                    ]),
                );
                displays.put(&monitor_key, display);
                count += 1;
            }
            Ok(displays)
        })();
        found.unwrap_or_else(|e| {
            self.log(&format!(
                "getStudioDisplay(): failed to access Studio Display {e}"
            ));
            Js::obj()
        })
    }

    // ---- HDR, :1210 -------------------------------------------------------

    fn get_hdr_displays(&mut self, monitors: &Js) {
        let displays = match self.hw("windows-hdr", "getDisplays", &[]) {
            Ok(d) => d,
            Err(e) => {
                self.log(&format!("getHDRDisplays(): failed to access displays {e}"));
                return;
            }
        };
        self.last_hdr = displays.clone();
        for display in displays.items() {
            let Ok(hwid) = split(&display.get("path"), "#") else {
                self.log("getHDRDisplays(): failed to access displays");
                return;
            };
            let nits = display.get("nits");
            let hdr = if display.get("hdrActive").truthy() {
                "active"
            } else if display.get("hdrEnabled").truthy() {
                "supported"
            } else {
                "unsupported"
            };
            let new = obj([
                ("key", hwid.at(2)),
                ("id", display.get("path")),
                ("hwid", hwid.clone()),
                ("sdrNits", nits.clone()),
                (
                    "sdrLevel",
                    num(Js::Num((nits.to_number() - 80.0) / 4.0).parse_int()),
                ),
                ("hdr", hdr.into()),
            ]);
            if display.get("name").truthy() {
                new.put("name", display.get("name"));
            }
            update_display(monitors, &hwid.at(2).to_js_string(), &new);
        }
    }

    // ---- WMI, :1243 -------------------------------------------------------

    fn can_use_wmi_bridge_now(&self) -> bool {
        self.can_use_wmi_bridge.truthy() && !self.wmi_failed
    }

    fn can_use_internal_brightness(&self) -> bool {
        self.can_use_wmi_bridge_now() || !self.wmic_unavailable
    }

    fn has_internal_panel(&self) -> bool {
        self.monitors_win32.values().iter().any(|m| {
            INTERNAL_CONNECTORS.contains(&m.get("connector").to_js_string().as_str())
                && m.get("connector").is_string()
        })
    }

    fn note_bridge_failure(&mut self, what: &str, failures: u32) {
        if failures >= BRIDGE_FAILURE_LIMIT && !self.wmic_unavailable && !self.wmi_failed {
            self.wmi_failed = true;
            self.log(&format!(
                "{what} failed {failures} times. Falling back to WMIC."
            ));
        }
    }

    fn get_monitors_internal(&mut self) -> Js {
        if self.can_use_wmi_bridge_now() {
            let monitors = self.get_monitors_wmi();
            if monitors.truthy() {
                self.bridge_listing_failures = 0;
                return monitors;
            }
            self.bridge_listing_failures += 1;
            let n = self.bridge_listing_failures;
            self.note_bridge_failure("getMonitorsWMI()", n);
        }
        Js::Bool(false)
    }

    fn get_brightness_internal(&mut self) -> Js {
        if self.can_use_wmi_bridge_now() {
            let brightness = self.get_brightness_wmi();
            if brightness.truthy() {
                self.bridge_brightness_failures = 0;
                return brightness;
            }
            if matches!(brightness, Js::Null) {
                self.bridge_brightness_failures = 0;
                return Js::Bool(false);
            }
            if !self.has_internal_panel() {
                return brightness;
            }
            self.bridge_brightness_failures += 1;
            let n = self.bridge_brightness_failures;
            self.note_bridge_failure("getBrightnessWMI() for an internal panel", n);
        }
        Js::Bool(false)
    }

    /// wmi-bridge's index.js turns a throw into `{ failed: true }`.
    fn wmi(&mut self, function: &str, args: &[Js]) -> Js {
        self.hw("wmi-bridge", function, args)
            .unwrap_or_else(|_| obj([("failed", true.into())]))
    }

    fn get_monitors_wmi(&mut self) -> Js {
        let found = Js::obj();
        let wmi = self.wmi("getMonitors", &[]);
        if wmi.get("failed").truthy() {
            self.log("Recieved FAILED response from getMonitors()");
            return Js::Bool(false);
        }
        let result: Throws<()> = (|| {
            for key in wmi.keys() {
                let monitor = wmi.get(&key);
                if !monitor.get("InstanceName").truthy() {
                    continue;
                }
                let hwid = read_instance_name(&monitor.get("InstanceName"))?;
                hwid.put("2", split(&hwid.at(2), "_")?.at(0));
                let info = obj([
                    (
                        "id",
                        format!(
                            "\\\\?\\{}#{}#{}",
                            hwid.at(0).to_js_string(),
                            hwid.at(1).to_js_string(),
                            hwid.at(2).to_js_string()
                        )
                        .into(),
                    ),
                    ("key", hwid.at(2)),
                    ("hwid", hwid.clone()),
                    ("serial", monitor.get("SerialNumberID")),
                ]);
                let name = monitor.get("UserFriendlyName");
                if !matches!(name, Js::Null) && !name.strict_eq(&"".into()) {
                    info.put("name", name);
                }
                found.put(&hwid.at(2).to_js_string(), info);
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.log(&format!("getMonitorsWMI: Failed to get all monitors. {e}"));
        }
        self.last_wmi = found.deep_copy();
        found
    }

    fn get_monitors_win32(&mut self) -> Js {
        let found = Js::obj();
        let result: Throws<()> = (|| {
            let config = self.hw("win32-displayconfig", "extractDisplayConfig", &[])?;
            let displays: Vec<Js> = config
                .items()
                .into_iter()
                .filter(|d| d.get("inUse").truthy())
                .collect();
            for monitor in displays {
                let hwid = split(&monitor.get("devicePath"), "#")?;
                hwid.put("2", split(&hwid.at(2), "_")?.at(0));
                let info = obj([
                    (
                        "id",
                        format!(
                            "{}#{}#{}",
                            hwid.at(0).to_js_string(),
                            hwid.at(1).to_js_string(),
                            hwid.at(2).to_js_string()
                        )
                        .into(),
                    ),
                    ("key", hwid.at(2)),
                    ("connector", monitor.get("outputTechnology")),
                    ("hwid", hwid.clone()),
                    ("sourceID", monitor.get("sourceConfigId").get("id")),
                    ("scaling", monitor.get("scaling")),
                    ("bounds", monitor.get("sourceMode")),
                ]);
                if monitor.get("displayName").get("length").to_number() > 0.0 {
                    info.put("name", monitor.get("displayName"));
                }
                found.put(&hwid.at(2).to_js_string(), info);
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.log(&format!(
                "getMonitorsWin32: Failed to get all monitors. (L2) {e}"
            ));
        }
        self.last_win32 = found.deep_copy();
        found
    }

    /// :1622. `false` when the read failed, `null` when nothing reports
    /// brightness through WMI.
    fn get_brightness_wmi(&mut self) -> Js {
        let monitor = self.wmi("getBrightness", &[]);
        if monitor.get("failed").truthy() {
            return if monitor.get("unsupported").truthy() {
                Js::Null
            } else {
                Js::Bool(false)
            };
        }
        let result: Throws<Js> = (|| {
            let hwid = read_instance_name(&monitor.get("InstanceName"))?;
            hwid.put("2", split(&hwid.at(2), "_")?.at(0));
            let info = obj([
                (
                    "id",
                    format!(
                        "\\\\?\\{}#{}#{}",
                        hwid.at(0).to_js_string(),
                        hwid.at(1).to_js_string(),
                        hwid.at(2).to_js_string()
                    )
                    .into(),
                ),
                ("brightness", monitor.get("Brightness")),
                ("hwid", hwid),
                ("min", num(0.0)),
                ("max", num(100.0)),
                ("type", "wmi".into()),
            ]);
            let info = self.apply_remap(&info)?;
            info.put("brightnessRaw", monitor.get("Brightness"));
            Ok(info)
        })();
        result.unwrap_or_else(|e| {
            self.log(&format!("{e}"));
            Js::Bool(false)
        })
    }

    // ---- DDC/CI features, :1420 --------------------------------------------

    fn get_features_ddc(&mut self, method: &str, core_only: bool) -> Js {
        let features = Js::obj();
        let start = self.clock.now_ms();
        let result: Throws<Option<Js>> = (|| {
            self.get_ddcci();
            self.wait(10.0);
            let hl = !self.settings.get("disableHighLevel").truthy();
            let mut list = self.ddc_get_all_monitors(method, hl)?;
            if list.truthy() {
                let invalid = list
                    .items()
                    .into_iter()
                    .find(|m| m.get("handleIsValid").strict_eq(&Js::Bool(false)));
                if let Some(invalid) = invalid {
                    let key = invalid.get("deviceKey").to_js_string();
                    self.log(&format!(
                        "DDC/CI results contain a null handle ({key}). Trying again."
                    ));
                    self.wait(200.0);
                    list = self.ddc_get_all_monitors(method, hl)?;
                    if list
                        .items()
                        .iter()
                        .any(|m| m.get("handleIsValid").strict_eq(&Js::Bool(false)))
                    {
                        self.log(&format!(
                            "DDC/CI results still contain a null handle ({key}). Continuing anyway."
                        ));
                    }
                }
            }
            self.last_ddcci_list = list.clone();
            for monitor in list.items() {
                if self.clock.now_ms() - start >= 80_000.0 {
                    self.log("getFeaturesDDC Timed out. Returning partial results.");
                    return Ok(Some(features.deep_copy()));
                }
                let id = monitor.get("deviceKey");
                let feature_start = self.clock.now_ms();
                let hwid = split(&id, "#")?;
                let mut monitor_features = Js::obj();
                let key = id.to_js_string();
                if monitor.get("capabilities").truthy() && !self.monitor_reports.get(&key).truthy()
                {
                    self.monitor_reports.put(&key, monitor.get("capabilities"));
                }
                let deadline = (start + 80_000.0).min(feature_start + 15_000.0);
                if monitor.get("ddcciSupported").truthy()
                    && !core_only
                    && self.clock.now_ms() < deadline
                {
                    self.wait(10.0);
                    monitor_features = self.check_monitor_features(&id, false, method, deadline);
                }
                if self.clock.now_ms() - start >= 80_000.0 {
                    self.log("getFeaturesDDC Timed out. Returning partial results.");
                    return Ok(Some(features.deep_copy()));
                }
                let feature_timed_out = self.clock.now_ms() - feature_start >= 15_000.0;
                if feature_timed_out {
                    self.log(&format!("getFeaturesDDC Timed out on monitor: {key}"));
                }
                let report = self.monitor_reports.get(&key);
                features.put(
                    &hwid.at(2).to_js_string(),
                    obj([
                        (
                            "id",
                            format!(
                                "{}#{}#{}",
                                hwid.at(0).to_js_string(),
                                hwid.at(1).to_js_string(),
                                hwid.at(2).to_js_string()
                            )
                            .into(),
                        ),
                        ("hwid", hwid),
                        ("features", monitor_features),
                        ("featureScanTimedOut", feature_timed_out.into()),
                        ("ddcciSupported", monitor.get("ddcciSupported")),
                        (
                            "highLevelSupported",
                            obj([
                                ("brightness", monitor.get("hlBrightnessSupported")),
                                ("contrast", monitor.get("hlContrastSupported")),
                            ]),
                        ),
                        ("path", monitor.get("fullName")),
                        ("vcpCodes", if report.truthy() { report } else { Js::obj() }),
                    ]),
                );
            }
            Ok(None)
        })();
        match result {
            Ok(Some(snapshot)) => or(snapshot, features),
            Ok(None) => features,
            Err(e) => {
                self.log(&format!("getFeaturesDDC: Failed to get features. {e}"));
                features
            }
        }
    }

    /// `ddcci.getAllMonitors(method, true, !disableHighLevel, blocked)` inside the sentinel.
    fn ddc_get_all_monitors(&mut self, method: &str, high_level: bool) -> Throws<Js> {
        self.sentinel_start("refresh", &Js::Bool(false));
        let blocked = self.blocked_keys_js();
        let r = self.ddc(
            "getAllMonitors",
            &[method.into(), true.into(), high_level.into(), blocked],
        );
        self.sentinel_end();
        r
    }

    /// :1524. `deadline` stands in for the scan's abort check.
    fn check_monitor_features(
        &mut self,
        monitor: &Js,
        skip_cache: bool,
        method: &str,
        deadline: f64,
    ) -> Js {
        let features = Js::obj();
        if self.is_ddc_blocked(monitor) {
            return features;
        }
        let abort = |w: &Self| w.clock.now_ms() >= deadline;
        let key = monitor.to_js_string();
        let result: Throws<Option<Js>> = (|| {
            let hwid = split(monitor, "#")?;
            if abort(self) {
                return Ok(Some(Js::obj()));
            }
            if self.unstable_ddc.get(&key).truthy() {
                self.log(&format!("Skipping capabilities report for {key} due to crash evidence from a previous session."));
            } else if method == "accurate" && !self.monitor_reports.get(&key).truthy() {
                self.sentinel_start("capabilities", monitor);
                let raw = self.ddc("getCapabilitiesRaw", std::slice::from_ref(monitor));
                self.sentinel_end();
                match raw {
                    Ok(raw) => {
                        if abort(self) {
                            return Ok(Some(Js::obj()));
                        }
                        if raw.truthy() {
                            self.monitor_reports_raw.put(&key, raw.clone());
                            let report = parse_capabilities(&raw);
                            if report.truthy() && !report.keys().is_empty() {
                                self.monitor_reports.put(&key, report);
                            }
                        }
                    }
                    Err(_) => self.log(&format!(
                        "Couldn't get capabilities report for monitor {key}"
                    )),
                }
            }
            if abort(self) {
                return Ok(Some(Js::obj()));
            }
            let id1 = hwid.at(1).to_js_string();
            let settings_features = self.settings.get("monitorFeatures").get(&id1);
            if settings_features.truthy() {
                for vcp in settings_features.keys() {
                    if abort(self) {
                        return Ok(Some(Js::obj()));
                    }
                    let custom = self.ddc_brightness_vcps.get(&id1);
                    if custom.truthy() && Js::from(vcp.as_str()).loose_eq(&custom) {
                        continue;
                    }
                    if settings_features.get(&vcp).truthy() {
                        let code = num(Js::from(vcp.as_str()).parse_int());
                        let value = self.check_vcp_if_enabled(monitor, &code, skip_cache);
                        features.put(&vcp_str(&Js::from(vcp.as_str())), value);
                        if abort(self) {
                            return Ok(Some(Js::obj()));
                        }
                    }
                }
            }
            for code in [0x10, 0x13, 0x12, 0xD6, 0x60, 0x62] {
                if abort(self) {
                    return Ok(Some(Js::obj()));
                }
                let code = num(f64::from(code));
                let value = self.check_vcp_if_enabled(monitor, &code, skip_cache);
                features.put(&vcp_str(&code), value);
                if abort(self) {
                    return Ok(Some(Js::obj()));
                }
            }
            Ok(None)
        })();
        match result {
            Ok(Some(empty)) => empty,
            Ok(None) => {
                if abort(self) {
                    Js::obj()
                } else {
                    features
                }
            }
            Err(e) => {
                self.log(&format!("{e}"));
                if abort(self) { Js::obj() } else { features }
            }
        }
    }

    /// :1599.
    fn determine_brightness_vcp_code(&mut self, monitor: &Js) -> Throws<Js> {
        if self.is_ddc_blocked(monitor) {
            return Ok(Js::Bool(false));
        }
        let hwid = split(monitor, "#")?;
        let custom = self.ddc_brightness_vcps.get(&hwid.at(1).to_js_string());
        if custom.truthy() {
            return Ok(num(custom.parse_int()));
        }
        for code in [0x10, 0x13, 0x6B, 0x12] {
            if self.check_if_vcp_supported(monitor, &num(f64::from(code))) {
                return Ok(num(f64::from(code)));
            }
        }
        Ok(Js::Bool(false))
    }

    // ---- getBrightnessDDC, :1663 -------------------------------------------

    fn get_brightness_ddc(
        &mut self,
        original: &Js,
        include_features: &Js,
        report_read_failure: bool,
    ) -> Js {
        let monitor = original.shallow_copy();
        let result: Throws<Js> = (|| {
            let path = join(&monitor.get("hwid"), "#")?;
            let path = Js::from(path);
            if !monitor.get("brightnessType").truthy() || self.is_ddc_blocked(&path) {
                return Ok(monitor.clone());
            }
            let mut values = self.check_vcp(
                &path,
                &monitor.get("brightnessType"),
                false,
                !report_read_failure,
            );
            let read_failed = !values.truthy();
            if !values.truthy() {
                let id1 = original.get("hwid").at(1).to_js_string();
                self.log(&format!("NO BRIGHTNESS VALUES AVAILABLE FOR {id1}"));
                if !monitor.get("brightnessRaw").is_undefined()
                    && !monitor.get("brightnessMax").is_undefined()
                {
                    self.log("USING PREVIOUS VALUES");
                    values = arr(vec![
                        monitor.get("brightnessRaw"),
                        monitor.get("brightnessMax"),
                    ]);
                } else {
                    // `vcpCache[monitor]` with the object as key, and "vcp_16":
                    // never set, so this always falls through (as in the JS)
                    let cached = self.vcp_cache.get("[object Object]");
                    if cached.truthy() && cached.get("vcp_16").truthy() {
                        values = cached.get("vcp_16");
                    } else {
                        self.log("CATASTROPHIC FAILURE");
                        values = arr(vec![num(50.0), num(100.0)]);
                    }
                }
            }
            let max = or(values.at(1), 100.0);
            monitor.put(
                "brightness",
                values.at(0).to_number() * (100.0 / max.to_number()),
            );
            monitor.put("brightnessMax", or(values.at(1), 100.0));
            monitor.put("brightnessRaw", values.at(0));
            let monitor = self.apply_remap(&monitor)?;

            let id1 = monitor.get("hwid").at(1).to_js_string();
            let settings_features = self.settings.get("monitorFeatures").get(&id1);
            let features_settings = self.settings.get("monitorFeaturesSettings").get(&id1);
            if include_features.truthy() && settings_features.truthy() {
                for vcp in settings_features.keys() {
                    let vcp_js = Js::from(vcp.as_str());
                    if vcp_js.loose_eq(&monitor.get("brightnessType")) {
                        continue;
                    }
                    if include_features.strict_eq(&"shown".into())
                        && features_settings.get(&vcp).get("linked").truthy()
                    {
                        continue;
                    }
                    if settings_features.get(&vcp).truthy() {
                        let value = self.check_vcp(
                            &monitor.get("id"),
                            &num(vcp_js.parse_int()),
                            false,
                            true,
                        );
                        monitor.get("features").set(&vcp_str(&vcp_js), value)?;
                    }
                }
            }
            if report_read_failure {
                monitor.put("brightnessReadFailed", read_failed);
            }
            Ok(monitor)
        })();
        result.unwrap_or_else(|e| {
            self.log(&format!(
                "updateBrightnessDDC: Couldn't get DDC/CI brightness. {e}"
            ));
            if report_read_failure {
                let m = original.shallow_copy();
                m.put("brightnessReadFailed", true);
                m
            } else {
                original.clone()
            }
        })
    }

    // ---- Writes, :1759 ----------------------------------------------------

    fn set_sdr_brightness(&mut self, brightness: &Js, id: &Js) -> Js {
        if self.settings.get("disableHDR").truthy() {
            return Js::Bool(false);
        }
        self.log(&format!(
            "sdr {} {}",
            brightness.to_js_string(),
            id.to_js_string()
        ));
        let nits = brightness.to_number() * 0.01 * 400.0 + 80.0;
        match self.hw("windows-hdr", "setSDRBrightness", &[id.clone(), num(nits)]) {
            Ok(v) => v,
            Err(e) => {
                self.log(&format!(
                    "Couldn't update SDR brightness! [{}] {e}",
                    id.to_js_string()
                ));
                Js::Bool(false)
            }
        }
    }

    fn set_brightness(&mut self, brightness: &Js, id: &Js) {
        let result: Throws<()> = (|| {
            if id.truthy() {
                let found = self
                    .monitors
                    .values()
                    .into_iter()
                    .find(|m| contains(&m.get("id"), id));
                let Some(monitor) = found else { return Ok(()) };
                let hwid = monitor.get("hwid");
                let custom = hwid.truthy()
                    && self
                        .ddc_brightness_vcps
                        .get(&hwid.at(1).to_js_string())
                        .truthy();
                let kind = monitor.get("type");
                if kind.loose_eq(&"studio-display".into()) {
                    self.set_studio_display_brightness(&monitor.get("serial"), brightness);
                } else if kind.strict_eq(&"software".into()) {
                    if self
                        .set_software_brightness(&monitor, brightness)
                        .strict_eq(&Js::Bool(false))
                    {
                        let mid = monitor.get("id").to_js_string();
                        self.log(&format!(
                            "Couldn't set software brightness for monitor {mid}"
                        ));
                        return Ok(());
                    }
                } else if !self.settings.get("disableHighLevel").truthy()
                    && monitor.get("highLevelSupported").get("brightness").truthy()
                    && !custom
                {
                    let path = Js::from(join(&hwid, "#")?);
                    self.set_high_level_brightness(&path, brightness);
                } else {
                    let path = Js::from(join(&hwid, "#")?);
                    self.set_vcp(&path, &monitor.get("brightnessType"), brightness);
                }
                let raw = if kind.strict_eq(&"software".into()) {
                    let p = brightness.parse_int();
                    if p.is_nan() {
                        f64::NAN
                    } else {
                        p.max(SOFTWARE_BRIGHTNESS_MIN)
                    }
                } else {
                    brightness.parse_int()
                };
                let max = or(monitor.get("brightnessMax"), 100.0).to_number();
                monitor.put("brightness", raw * (100.0 / max));
                monitor.put("brightnessRaw", raw);
                if monitor.get("brightnessValues").truthy() {
                    monitor.get("brightnessValues").put("0", raw);
                }
            } else {
                let monitor = self
                    .monitors
                    .values()
                    .into_iter()
                    .find(|m| m.get("type").loose_eq(&"wmi".into()))
                    .unwrap_or_default();
                let n = brightness.to_number();
                let level = if n.is_nan() {
                    f64::NAN
                } else {
                    crate::util::js_round(n.clamp(0.0, 100.0))
                };
                monitor.set("brightness", level)?;
                monitor.set("brightnessRaw", level)?;
                if self.can_use_wmi_bridge_now() {
                    let _ = self.hw("wmi-bridge", "setBrightness", &[num(level)]);
                } else {
                    self.hw.powershell_set_wmi_brightness(level);
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.log(&format!(
                "Couldn't update brightness! [{}] {e}",
                id.to_js_string()
            ));
        }
    }

    /// `setStudioDisplayBrightness` (:1181). True when a display took it.
    ///
    /// Port: setBrightness doesn't wait for it, so in the JavaScript a
    /// message that arrives meanwhile can run between its calls. Here it
    /// finishes first; nothing else in setBrightness touches hardware.
    fn set_studio_display_brightness(&mut self, serial: &Js, brightness: &Js) -> bool {
        let done: Throws<bool> = (|| {
            let monitors = self.monitors.clone();
            let monitor_key = monitors
                .keys()
                .into_iter()
                .find(|key| monitors.get(key).get("serial").strict_eq(serial))
                .filter(|key| !key.is_empty());
            if let Some(key) = monitor_key {
                let display = self.monitors_apple_studio.get(&key);
                if display.truthy() {
                    self.studio_display_set_brightness(&display, brightness)?;
                    return Ok(true);
                }
            }
            for display in self.list_studio_displays()? {
                if display.get("serialNumber").strict_eq(serial) {
                    self.studio_display_set_brightness(&display, brightness)?;
                    return Ok(true);
                }
            }
            Ok(false)
        })();
        done.unwrap_or_else(|e| {
            self.log(&format!(
                "setStudioDisplayBrightness(): failed to set brightness {e}"
            ));
            false
        })
    }

    // ---- VCP reads and writes, :1819 ---------------------------------------

    fn cache_entry(&self, monitor: &Js, vcp: &str) -> Js {
        self.vcp_cache
            .get(&monitor.to_js_string())
            .get(&format!("vcp_{vcp}"))
    }

    fn check_vcp_if_enabled(&mut self, monitor: &Js, code: &Js, skip_cache: bool) -> Js {
        let vcp = vcp_str(code);
        if !code.truthy() || code.loose_eq(&"0x0".into()) {
            return Js::Bool(false);
        }
        let result: Throws<Js> = (|| {
            let hwid = split(monitor, "#")?;
            let user_enabled = self
                .settings
                .get("monitorFeatures")
                .get(&hwid.at(1).to_js_string())
                .get(&vcp);
            let report = self.monitor_reports.get(&monitor.to_js_string());
            let in_report = report.get(&vcp).truthy();
            let has_report = report.truthy() && !report.keys().is_empty();
            if has_report && !in_report {
                return Ok(Js::Bool(false));
            }
            let cached = self.cache_entry(monitor, &vcp);
            if (!skip_cache || !user_enabled.truthy()) && cached.truthy() {
                return Ok(cached);
            }
            Ok(self.check_vcp(monitor, code, false, true))
        })();
        result.unwrap_or_else(|e| {
            self.log(&format!(
                "Error reading VCP code (if enabled) {vcp} for {}: {e}",
                monitor.to_js_string()
            ));
            let cached = self.cache_entry(monitor, &vcp);
            if cached.truthy() {
                cached
            } else {
                Js::Bool(false)
            }
        })
    }

    fn check_if_vcp_supported(&mut self, monitor: &Js, code: &Js) -> bool {
        let vcp = vcp_str(code);
        if !code.truthy() || code.loose_eq(&"0x0".into()) {
            return false;
        }
        let report = self.monitor_reports.get(&monitor.to_js_string());
        let in_report = report.get(&vcp).truthy();
        let has_report = report.truthy() && !report.keys().is_empty();
        if has_report && !in_report {
            return false;
        }
        if self.cache_entry(monitor, &vcp).truthy() {
            return true;
        }
        self.check_vcp_if_enabled(monitor, code, false).truthy()
    }

    /// :1869.
    fn check_vcp(
        &mut self,
        monitor: &Js,
        code: &Js,
        skip_cache_write: bool,
        use_cached_on_error: bool,
    ) -> Js {
        let vcp = vcp_str(code);
        if !code.truthy() || code.loose_eq(&"0x0".into()) {
            return Js::Bool(false);
        }
        if self.is_ddc_blocked(monitor) {
            return Js::Bool(false);
        }
        let result: Throws<Js> = (|| {
            let value = self.ddc(
                "_getVCP",
                &[monitor.clone(), num(Js::from(vcp.as_str()).parse_int())],
            )?;
            if code.strict_eq(&num(96.0)) {
                return self.get_monitor_inputs(monitor, &value.at(0));
            }
            if !skip_cache_write {
                let key = monitor.to_js_string();
                if !self.vcp_cache.get(&key).truthy() {
                    self.vcp_cache.put(&key, Js::obj());
                }
                self.vcp_cache
                    .get(&key)
                    .put(&format!("vcp_{vcp}"), value.clone());
            }
            let force = self.settings.get("debugForceBrightnessMax");
            if force.truthy() && vcp == "0x10" {
                value.set("1", force)?;
            }
            let wait = or(self.settings.get("checkVCPWaitMS"), 20.0).parse_int();
            self.wait(wait);
            Ok(value)
        })();
        result.unwrap_or_else(|e| {
            let reason = classify_ddc_error(&e);
            self.log(&format!(
                "Error reading VCP code {vcp} for {}. Reason: {reason}",
                monitor.to_js_string()
            ));
            let cached = self.cache_entry(monitor, &vcp);
            if use_cached_on_error && cached.truthy() {
                cached
            } else {
                Js::Bool(false)
            }
        })
    }

    /// :1899.
    fn get_monitor_inputs(&mut self, monitor: &Js, current: &Js) -> Throws<Js> {
        match self.ddc("getMonitorInputs", &[monitor.clone(), current.clone()]) {
            Ok(v) => return Ok(v),
            Err(e) if !e.message.starts_with("Monitor not found") => return Err(e),
            Err(_) => {}
        }
        let method = if self.should_enrich_capabilities() {
            "accurate".to_owned()
        } else {
            self.determine_ddcci_method()
        };
        let hl = !self.settings.get("disableHighLevel").truthy();
        let blocked = self.blocked_keys_js();
        self.sentinel_start("refresh", &Js::Bool(false));
        let r = self.ddc(
            "_refresh",
            &[method.into(), true.into(), hl.into(), blocked],
        );
        self.sentinel_end();
        r?;
        self.ddc("getMonitorInputs", &[monitor.clone(), current.clone()])
    }

    /// :1916.
    fn set_vcp(&mut self, monitor: &Js, code: &Js, value: &Js) -> Js {
        if self.is_ddc_blocked(monitor) {
            return Js::Bool(false);
        }
        let result: Throws<Js> = (|| {
            let vcp = vcp_str(code);
            let r = self.ddc(
                "_setVCP",
                &[monitor.clone(), code.clone(), num(value.to_number())],
            )?;
            let cached = self.cache_entry(monitor, &vcp);
            if cached.truthy() {
                cached.put("0", value.to_number());
            }
            let hwid = split(monitor, "#")?;
            let updated = self.monitors.get(&hwid.at(2).to_js_string());
            if updated.get("features").get(&vcp).truthy() {
                updated
                    .get("features")
                    .get(&vcp)
                    .put("0", value.parse_int());
                self.save_feature_snapshot(&updated, false);
            }
            Ok(r)
        })();
        result.unwrap_or_else(|e| {
            let reason = classify_ddc_error(&e);
            self.log(&format!(
                "Error setting VCP code {} for {}. Reason: {reason}",
                vcp_str(code),
                monitor.to_js_string()
            ));
            Js::Bool(false)
        })
    }

    fn get_high_level_brightness(&mut self, monitor: &Js) -> Js {
        if self.is_ddc_blocked(monitor) {
            return Js::Bool(false);
        }
        self.ddc("_getHighLevelBrightness", std::slice::from_ref(monitor))
            .unwrap_or_else(|e| {
                self.log(&format!("{e}"));
                Js::Bool(false)
            })
    }

    fn set_high_level_brightness(&mut self, monitor: &Js, value: &Js) -> Js {
        if self.is_ddc_blocked(monitor) {
            return Js::Bool(false);
        }
        self.ddc("_setHighLevelBrightness", &[monitor.clone(), value.clone()])
            .unwrap_or_else(|e| {
                self.log(&format!("{e}"));
                Js::Bool(false)
            })
    }

    /// :1990.
    fn apply_remap(&mut self, monitor: &Js) -> Throws<Js> {
        if self.settings.is_nullish() {
            return Err(JsThrow::new(
                "Cannot read properties of undefined (reading 'remaps')",
            ));
        }
        let remaps = self.settings.get("remaps");
        if remaps.truthy() {
            for name in remaps.keys() {
                let name_js = Js::from(name.as_str());
                if name_js.loose_eq(&monitor.get("name")) || name_js.loose_eq(&monitor.get("id")) {
                    let remap = remaps.get(&name);
                    monitor.put("min", remap.get("min"));
                    monitor.put("max", remap.get("max"));
                    if name_js.loose_eq(&monitor.get("id")) {
                        return Ok(monitor.clone());
                    }
                }
            }
        }
        if monitor.get("min").is_undefined() {
            monitor.put("min", 0.0);
        }
        if monitor.get("max").is_undefined() {
            monitor.put("max", 100.0);
        }
        Ok(monitor.clone())
    }
}

/// `updateDisplay` (:1737): a new display starts from the template, then
/// the given fields are assigned over it.
pub fn update_display(monitors: &Js, hwid2: &str, info: &Js) {
    if !monitors.get(hwid2).truthy() {
        monitors.put(
            hwid2,
            obj([
                ("id", Js::Null),
                ("key", Js::Null),
                ("num", Js::Null),
                ("brightness", num(50.0)),
                ("brightnessMax", num(100.0)),
                ("brightnessRaw", num(50.0)),
                ("type", "none".into()),
                ("connector", "unknown".into()),
                ("min", num(0.0)),
                ("max", num(100.0)),
                ("hwid", arr(vec![])),
                ("name", Js::Null),
                ("serial", Js::Null),
            ]),
        );
    }
    monitors.get(hwid2).assign(info);
}

/// `x.key` where it throws on undefined and null.
fn read_prop(value: &Js, key: &str) -> Throws<Js> {
    if value.is_nullish() {
        return Err(JsThrow::new(format!(
            "Cannot read properties of {} (reading '{key}')",
            value.to_js_string()
        )));
    }
    Ok(value.get(key))
}

/// Whether a listed Studio Display is one of the fallback's (:1069) rather
/// than the module's. See the Studio Display section of the worker.
fn is_fallback_studio_display(display: &Js) -> bool {
    display.has("deviceDescriptor")
}

/// `buffer.readUInt16LE(offset)` on the bytes a call returned.
fn read_uint16_le(buffer: &Js, offset: usize) -> Throws<f64> {
    if !buffer.is_array() {
        return Err(JsThrow::new(if buffer.is_nullish() {
            format!(
                "Cannot read properties of {} (reading 'readUInt16LE')",
                buffer.to_js_string()
            )
        } else {
            "response.readUInt16LE is not a function".to_owned()
        }));
    }
    let (first, last) = (buffer.at(offset), buffer.at(offset + 1));
    if first.is_undefined() || last.is_undefined() {
        // Node's boundsError
        let length = buffer.len() as f64 - 2.0;
        return Err(JsThrow::new(if length < 0.0 {
            "Attempt to access memory outside buffer bounds".to_owned()
        } else {
            format!(
                "The value of \"offset\" is out of range. It must be >= 0 and <= {length}. Received {offset}"
            )
        }));
    }
    Ok(first.to_number() + last.to_number() * 256.0)
}

/// `makeStudioDisplayRequestData` (:1047): the report bytes for a level,
/// with the nits rounded. `writeUInt16LE` throws outside 0 to 65535 and
/// writes NaN as 0 (which tt-studio-display then refuses to send).
fn make_studio_display_request_data(percent: &Js) -> Throws<Js> {
    let nits = crate::util::js_round(tt_studio_display::percent_to_nits(percent.to_number()));
    if nits < 0.0 || nits > 65535.0 {
        return Err(JsThrow::new(format!(
            "The value of \"value\" is out of range. It must be >= 0 and <= 65535. Received {}",
            num(nits).to_js_string()
        )));
    }
    let nits = if nits.is_nan() { 0 } else { nits as u16 };
    Ok(arr(tt_studio_display::brightness_report(nits)
        .iter()
        .map(|&b| num(f64::from(b)))
        .collect()))
}

/// `isStudioDisplayAlias` (:1112): a display Windows lists that is a
/// Studio Display (its EDID ID, or its name).
fn is_studio_display_alias(monitor: &Js) -> Throws<bool> {
    // `monitor?.hwid?.[1]?.startsWith("APPAE")`
    match monitor.get("hwid").get("1") {
        Js::Str(id) if id.starts_with("APPAE") => return Ok(true),
        Js::Str(_) | Js::Undefined | Js::Null => {}
        _ => return Err(JsThrow::new("startsWith is not a function")),
    }
    // `monitor?.name?.replace(/\s/g, "").toLowerCase().includes("studiodisplay")`
    match monitor.get("name") {
        Js::Str(name) => Ok(name
            .chars()
            .filter(|&c| !is_js_space(c))
            .collect::<String>()
            .to_lowercase()
            .contains("studiodisplay")),
        Js::Undefined | Js::Null => Ok(false),
        _ => Err(JsThrow::new("replace is not a function")),
    }
}

/// What a regular expression's `\s` matches.
fn is_js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `getStudioDisplayAliasKey` (:1116): the monitor a Studio Display already
/// is, by serial number, or else the first Windows display that is one.
fn get_studio_display_alias_key(
    monitors: &Js,
    used_keys: &[String],
    serial: &Js,
) -> Throws<Option<String>> {
    let unused = |key: &String| !used_keys.contains(key);
    let studio = "studio-display".into();
    let existing = monitors.keys().into_iter().find(|key| {
        let monitor = monitors.get(key);
        unused(key)
            && monitor.get("type").strict_eq(&studio)
            && monitor.get("serial").strict_eq(serial)
    });
    // `if (existingStudioKey)`: an empty key goes on to the second search
    if let Some(key) = existing.filter(|key| !key.is_empty()) {
        return Ok(Some(key));
    }
    for key in monitors.keys() {
        let monitor = monitors.get(&key);
        if unused(&key)
            && is_studio_display_alias(&monitor)?
            && !monitor.get("type").strict_eq(&studio)
        {
            return Ok(Some(key));
        }
    }
    Ok(None)
}

/// `changedFeatureMonitorIds` (:517).
fn changed_feature_monitor_ids(previous: &Js, next: &Js) -> JsSet {
    let mut ids = JsSet::default();
    let previous = if previous.is_undefined() {
        Js::obj()
    } else {
        previous.clone()
    };
    for group in [
        "monitorFeatures",
        "monitorFeaturesSettings",
        "userDDCBrightnessVCPs",
    ] {
        let a = or(previous.get(group), Js::obj());
        let b = or(next.get(group), Js::obj());
        let mut keys = JsSet::default();
        for k in a.keys().into_iter().chain(b.keys()) {
            keys.add(k);
        }
        for id in keys.iter() {
            if previous.get(group).get(id).stringify() != next.get(group).get(id).stringify() {
                ids.add(id.clone());
            }
        }
    }
    ids
}

/// `readInstanceName` (:2008).
fn read_instance_name(name: &Js) -> Throws<Js> {
    if !name.truthy() {
        return Err(JsThrow::new("Cannot read properties of undefined"));
    }
    let s = name.to_js_string().replace("&amp;", "&");
    Ok(arr(s.split('\\').map(Js::from).collect()))
}

/// `ddcci._parseCapabilitiesString(raw)` as JavaScript returns it: an
/// object of code → values (NaN for unreadable pairs), or `false`.
fn parse_capabilities(raw: &Js) -> Js {
    let Js::Str(s) = raw else {
        return Js::Bool(false);
    };
    match tt_ddcci::parse_capabilities(s) {
        None => Js::Bool(false),
        Some(caps) => {
            let out = Js::obj();
            for (code, values) in caps.iter() {
                out.put(
                    code,
                    arr(values
                        .iter()
                        .map(|v| v.map_or(Js::Num(f64::NAN), |b| Js::Num(f64::from(b))))
                        .collect()),
                );
            }
            out
        }
    }
}

/// `classifyDDCError` (:2216).
fn classify_ddc_error(e: &JsThrow) -> String {
    let reason = e.win32_code.and_then(|code| {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let c = code as i64 as u32;
        let text = match c {
            0xC026_2580 => "I2C not supported",
            0xC026_2581 => "I2C device does not exist",
            0xC026_2582 => "I2C bus error (transmit)",
            0xC026_2583 => "I2C bus error (receive)",
            0xC026_2584 => "VCP code unsupported",
            0xC026_2585 => "invalid DDC/CI data",
            0xC026_2586 => "invalid timing status byte",
            0xC026_2587 => "invalid capabilities string",
            0xC026_2589 => "invalid DDC/CI message command",
            0xC026_258A => "invalid DDC/CI message length",
            0xC026_258B => "invalid DDC/CI message checksum",
            0xC026_258C => "invalid physical monitor handle",
            0xC026_258D => "monitor no longer exists",
            _ => return None,
        };
        Some(format!("{text} (0x{c:X})"))
    });
    reason.unwrap_or_else(|| {
        if e.message.contains("the I2C bus") {
            "I2C bus error".into()
        } else if e.message.contains("does not support") {
            "VCP code unsupported".into()
        } else {
            e.message.clone()
        }
    })
}
