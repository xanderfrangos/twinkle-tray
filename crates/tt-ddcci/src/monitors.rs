//! The module's state and its refresh: `ddcci.cc` from `populateHandlesMap`
//! down, ported in its order and with its checks. Where the C++ kept global
//! maps, [`Ddcci`] owns them.

use crate::win::{self, DisplayConfigTarget, DisplayDevice, HighLevel, PhysicalHandle};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A DDC/CI failure. `win32_code` is set when Windows gave one, as the JS
/// error's `win32Code` property is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DdcError {
    pub message: String,
    pub win32_code: Option<u32>,
}

impl std::fmt::Display for DdcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DdcError {}

impl DdcError {
    fn plain(message: &str) -> Self {
        Self {
            message: message.to_owned(),
            win32_code: None,
        }
    }

    /// `throwDdcCiError`: the message, a line break, the system's text.
    fn win32(message: &str, code: u32) -> Self {
        Self {
            message: format!("{message}\n{}", win::error_text(code)),
            win32_code: Some(code),
        }
    }

    fn not_found() -> Self {
        Self::plain("Monitor not found")
    }
}

/// How a refresh checks that a display answers DDC/CI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Read the capabilities string (after trying `Fast`).
    Accurate,
    /// Read one of three common VCP codes.
    Fast,
    /// Don't check.
    NoValidation,
    /// The old matching by `DISPLAY_DEVICE` name only.
    Legacy,
}

impl Method {
    /// The JS names. Anything else is `fast`, as in `populateHandlesMap`.
    pub fn from_name(name: &str) -> Self {
        match name {
            "accurate" => Self::Accurate,
            "no-validation" => Self::NoValidation,
            "legacy" => Self::Legacy,
            _ => Self::Fast,
        }
    }
}

/// One physical monitor (`PhysicalMonitor`).
#[derive(Debug, Clone, Default)]
struct Physical {
    handle: Option<Arc<PhysicalHandle>>,
    handle_is_valid: bool,
    ddcci_supported: bool,
    name: String,
    full_name: String,
    physical_name: String,
    /// "ok", "invalid", "blocked", or the capabilities string.
    result: String,
    device_key: String,
    device_id: String,
    high_level: HighLevel,
}

/// A monitor as `getAllMonitors` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub ddcci_supported: bool,
    pub hl_brightness_supported: bool,
    pub hl_contrast_supported: bool,
    pub handle_is_valid: bool,
    /// The display's GDI name, e.g. `\\.\DISPLAY1`.
    pub name: String,
    /// The matched `DISPLAY_DEVICE` name, e.g. `\\.\DISPLAY1\Monitor1`.
    pub full_name: String,
    /// The physical monitor's own position, e.g. `\\.\DISPLAY1\Monitor0`.
    pub physical_name: String,
    /// "ok", "invalid", "blocked", or the capabilities string.
    pub result: String,
    pub device_key: String,
    pub device_id: String,
}

/// Where log lines go. Level 1 is info, 2 is debug, as `setLogLevel`.
pub type Logger = Box<dyn Fn(&str) + Send + Sync>;

/// The DDC/CI module: the monitors found by the last refresh and the
/// capabilities strings read so far.
pub struct Ddcci {
    /// Device key to handle. Ordered as the C++ `std::map`.
    handles: BTreeMap<String, Arc<PhysicalHandle>>,
    /// Full name to monitor.
    physical: BTreeMap<String, Physical>,
    /// Device key to capabilities string.
    capabilities: BTreeMap<String, String>,
    log_level: i32,
    logger: Logger,
}

impl Default for Ddcci {
    fn default() -> Self {
        Self::new()
    }
}

impl Ddcci {
    /// Starts empty. Like the module's `Init`, enumerates the physical
    /// monitors once and lets them go, which wakes some drivers up.
    pub fn new() -> Self {
        let ddcci = Self {
            handles: BTreeMap::new(),
            physical: BTreeMap::new(),
            capabilities: BTreeMap::new(),
            log_level: 0,
            logger: Box::new(|line| eprintln!("[node-ddcci] {line}")),
        };
        drop(win::all_handles(&|_| {}));
        ddcci
    }

    /// Replaces where log lines go. The default is standard error, because
    /// the Rust worker's standard output carries its messages.
    pub fn set_logger(&mut self, logger: Logger) {
        self.logger = logger;
    }

    /// `setLogLevel`: 0 quiet, 1 info, 2 debug.
    pub fn set_log_level(&mut self, level: i32) {
        self.log_level = level;
    }

    fn info(&self, line: &str) {
        if self.log_level >= 1 {
            (self.logger)(line);
        }
    }

    fn debug(&self, line: &str) {
        if self.log_level >= 2 {
            (self.logger)(line);
        }
    }

    /// `refresh`: finds the displays again. `excluded` lists device keys,
    /// or parts of them, that must not be probed at all. A failed refresh
    /// keeps the previous results.
    pub fn refresh(
        &mut self,
        method: Method,
        use_previous_results: bool,
        check_high_level: bool,
        excluded: &[String],
    ) {
        match method {
            Method::Legacy => self.populate_legacy(),
            _ => self.populate(method, use_previous_results, check_high_level, excluded),
        }
    }

    /// `populateHandlesMapLegacy`.
    fn populate_legacy(&mut self) {
        self.clear_monitor_data();
        let mut monitors = win::all_handles(&|l| self.info(l));
        let devices = win::display_devices();
        for display in &devices {
            if !display.attached() || display.mirroring() {
                continue;
            }
            for monitor in &mut monitors {
                for (i, slot) in monitor.handles.iter_mut().enumerate() {
                    if format!("{}\\Monitor{i}", monitor.name) == display.device_name {
                        if !self.handles.contains_key(&display.device_key)
                            && let Some(handle) = slot.take()
                        {
                            self.handles.insert(display.device_key.clone(), handle);
                        }
                        break;
                    }
                }
            }
        }
        // Handles left in `monitors` couldn't be matched and are dropped here
        drop(monitors);

        // getAllDisplays("key") lists only displays attached to the desktop
        let attached: Vec<DisplayDevice> =
            devices.iter().filter(|d| d.attached()).cloned().collect();
        let by_key = displays_by(&attached, |d| d.device_key.clone());
        for (key, handle) in &self.handles {
            let mut m = Physical {
                handle: Some(handle.clone()),
                ddcci_supported: true,
                ..Default::default()
            };
            if let Some(d) = by_key.get(key) {
                m.name = d
                    .device_name
                    .find("Monitor")
                    .map_or(d.device_name.as_str(), |i| &d.device_name[..i])
                    .to_owned();
                m.full_name = d.device_name.clone();
                m.device_key = d.device_key.clone();
                m.device_id = d.device_id.clone();
            }
            self.physical.entry(key.clone()).or_insert(m);
        }
    }

    /// `clearMonitorData`.
    fn clear_monitor_data(&mut self) {
        self.handles.clear();
        self.physical.clear();
        self.capabilities.clear();
    }

    /// `getPhysicalHandleResults`: "ok", "invalid", or a capabilities string.
    fn handle_results(&self, handle: &PhysicalHandle, method: Method) -> String {
        match method {
            Method::NoValidation => "ok".into(),
            Method::Accurate => {
                let s = win::capabilities_string(handle, &|l| self.debug(l));
                if s.is_empty() { "invalid".into() } else { s }
            }
            // 0x02 new control value, 0xDF VCP version, 0x10 brightness
            _ => {
                if [0x02, 0xDF, 0x10]
                    .iter()
                    .any(|&code| win::get_vcp_once(handle, code).is_some())
                {
                    "ok".into()
                } else {
                    "invalid".into()
                }
            }
        }
    }

    /// `populateHandlesMapNormal`.
    fn populate(
        &mut self,
        method: Method,
        use_previous_results: bool,
        check_high_level: bool,
        excluded: &[String],
    ) {
        self.debug("Getting all display devices...");
        let in_order: Vec<DisplayDevice> = win::display_devices()
            .into_iter()
            .filter(DisplayDevice::attached)
            .collect();
        let displays = displays_by(&in_order, |d| d.device_name.clone());
        for (name, d) in &displays {
            self.debug(&format!("-- Display: {name}"));
            self.debug(&format!("-- -- deviceName: {}", d.device_name));
            self.debug(&format!("-- -- deviceID: {}", d.device_id));
            self.debug(&format!("-- -- deviceKey: {}", d.device_key));
        }
        let targets = win::display_config_targets();
        for t in &targets {
            self.debug(&format!("-- Target: {}", t.gdi_device_name));
            self.debug(&format!("-- -- devicePath: {}", t.device_path));
            self.debug(&format!("-- -- friendlyName: {}", t.friendly_name));
        }
        let mut claimed: BTreeSet<String> = BTreeSet::new();
        let mut new_handles: BTreeMap<String, Arc<PhysicalHandle>> = BTreeMap::new();
        let mut new_physical: BTreeMap<String, Physical> = BTreeMap::new();

        self.info("Testing all physicalMonitors...");
        let mut monitors = win::all_handles(&|l| self.info(l));
        for monitor in &mut monitors {
            for i in 0..monitor.handles.len() {
                let full_monitor_name = format!("{}\\Monitor{i}", monitor.name);
                self.info(&format!("-- {full_monitor_name}"));
                let acquired = monitor.handles[i].clone();
                let mut m = Physical {
                    handle_is_valid: acquired.as_ref().is_some_and(|h| !h.is_null()),
                    handle: acquired.clone(),
                    name: monitor.name.clone(),
                    physical_name: full_monitor_name,
                    ..Default::default()
                };

                let description = monitor.descriptions[i].clone();
                if !description.is_empty() {
                    self.info(&format!("-- -- Physical description: {description}"));
                }

                let mut matched = false;
                let use_target = |m: &mut Physical,
                                  claimed: &mut BTreeSet<String>,
                                  target: &DisplayConfigTarget| {
                    m.device_key = target.device_key.clone();
                    m.device_id = target.device_path.clone();
                    m.full_name = format!("{}\\Monitor{i}", monitor.name);
                    // Keep the DISPLAY_DEVICE identifiers when there are any, so
                    // settings keys and cached results stay the same
                    if let Some(d) = displays
                        .values()
                        .find(|d| d.device_key == target.device_key)
                    {
                        m.full_name = d.device_name.clone();
                        m.device_id = d.device_id.clone();
                    }
                    claimed.insert(target.device_key.clone());
                };

                // 1. An unambiguous description match
                let same_description = monitor
                    .descriptions
                    .iter()
                    .filter(|d| **d == description)
                    .count();
                if !description.is_empty() && same_description == 1 {
                    let candidates: Vec<&DisplayConfigTarget> = targets
                        .iter()
                        .filter(|t| {
                            t.gdi_device_name == monitor.name && t.friendly_name == description
                        })
                        .collect();
                    if candidates.len() == 1 && !claimed.contains(&candidates[0].device_key) {
                        use_target(&mut m, &mut claimed, candidates[0]);
                        matched = true;
                        self.info(&format!(
                            "-- -- Matched with (description): {}",
                            candidates[0].device_key
                        ));
                    } else if candidates.len() > 1 {
                        self.info("-- -- Description match is ambiguous. Using fallback.");
                    }
                }

                // 2. The i-th DISPLAY_DEVICE on this display, in enumeration order
                if !matched
                    && let Some(display) = in_order
                        .iter()
                        .filter(|d| d.adapter_name == monitor.name)
                        .nth(i)
                {
                    if claimed.contains(&display.device_key) {
                        self.info("-- -- DISPLAY_DEVICE is already claimed. Using fallback.");
                    } else {
                        m.device_key = display.device_key.clone();
                        m.device_id = display.device_id.clone();
                        m.full_name = display.device_name.clone();
                        claimed.insert(display.device_key.clone());
                        matched = true;
                        self.info(&format!(
                            "-- -- Matched with (fallback): {}",
                            display.device_key
                        ));
                    }
                }

                // 3. The i-th display-config target on this display
                if !matched
                    && let Some(target) = targets
                        .iter()
                        .filter(|t| t.gdi_device_name == monitor.name)
                        .nth(i)
                {
                    if claimed.contains(&target.device_key) {
                        self.info("-- -- QDC target is already claimed.");
                    } else {
                        use_target(&mut m, &mut claimed, target);
                        matched = true;
                        self.info(&format!(
                            "-- -- Matched with (QDC index fallback): {}",
                            target.device_key
                        ));
                    }
                }

                if !matched {
                    self.info("-- -- Couldn't find match. Skipping.");
                    continue;
                }

                // Blocked displays get no DDC/CI or high-level probe at all
                let blocked = is_excluded(&m.device_key, excluded);
                if blocked {
                    m.ddcci_supported = false;
                    m.result = "blocked".into();
                    self.info("-- -- DDC/CI: blocked (excluded by caller)");
                }

                if use_previous_results && !blocked {
                    let previous = self.physical.values().find(|p| {
                        p.full_name == m.full_name
                            && p.device_id == m.device_id
                            && p.ddcci_supported
                            && p.result != "invalid"
                    });
                    if let Some(previous) = previous {
                        m.result = previous.result.clone();
                        m.ddcci_supported = previous.ddcci_supported;
                        if let Some(old) = previous
                            .handle
                            .as_ref()
                            .filter(|h| !h.is_null() && previous.handle_is_valid)
                        {
                            self.info("-- -- Testing old handle.");
                            if self.handle_results(old, Method::Fast) == "ok" {
                                self.info("-- -- Using old handle.");
                                // The new handle is dropped with `monitor` below
                                monitor.handles[i] = None;
                                m.handle = Some(old.clone());
                                m.handle_is_valid = previous.handle_is_valid;
                                m.high_level = previous.high_level;
                            }
                        }
                    }
                }

                if !blocked && !m.high_level.brightness_ok && !m.high_level.contrast_ok {
                    if check_high_level {
                        self.info("-- -- High Level: Checking...");
                        m.high_level = match &m.handle {
                            Some(h) => win::high_level(h, &|l| self.debug(l)),
                            None => HighLevel::default(),
                        };
                    } else {
                        self.info("-- -- High Level: Skipped");
                    }
                }
                if m.high_level.brightness_ok || m.high_level.contrast_ok {
                    self.info("-- -- High Level: Supported");
                }

                let mut save_capabilities = false;
                if blocked {
                    // The display must not be talked to
                } else if !m.ddcci_supported {
                    let mut result = "invalid".to_owned();
                    if let Some(cached) = self.capabilities.get(&m.device_key) {
                        result = cached.clone();
                        self.info("-- -- Using previous capabilities string.");
                    } else if let Some(handle) = &m.handle {
                        if method == Method::Accurate {
                            result = self.handle_results(handle, Method::Fast);
                        }
                        let checked = self.handle_results(handle, method);
                        if checked != "invalid" {
                            result = checked;
                        }
                        save_capabilities = true;
                    }
                    self.info(&format!("-- -- DDC/CI: {result}"));
                    m.ddcci_supported = result != "invalid";
                    m.result = result;
                } else {
                    self.info("-- -- DDC/CI: previously OK");
                }

                let Some(handle) = m.handle.clone() else {
                    continue;
                };
                if new_handles.contains_key(&m.device_key) {
                    // A second monitor with the same key; its new handle is dropped
                    continue;
                }
                new_handles.insert(m.device_key.clone(), handle);
                if save_capabilities
                    && method == Method::Accurate
                    && m.result != "ok"
                    && m.result != "invalid"
                {
                    self.capabilities
                        .entry(m.device_key.clone())
                        .or_insert_with(|| m.result.clone());
                }
                new_physical.entry(m.full_name.clone()).or_insert(m);
            }
        }
        // Handles not kept above are released as `monitors` and the old maps drop
        drop(monitors);
        self.handles = new_handles;
        self.physical = new_physical;
    }

    /// `getMonitorList`: device keys, sorted.
    pub fn monitor_list(&self) -> Vec<String> {
        self.handles.keys().cloned().collect()
    }

    /// `getAllMonitors` (the native call, before index.js parses capabilities).
    pub fn all_monitors(&self) -> Vec<MonitorInfo> {
        self.physical
            .values()
            .map(|p| MonitorInfo {
                ddcci_supported: p.ddcci_supported,
                hl_brightness_supported: p.high_level.brightness_ok,
                hl_contrast_supported: p.high_level.contrast_ok,
                handle_is_valid: p.handle_is_valid,
                name: p.name.clone(),
                full_name: p.full_name.clone(),
                physical_name: p.physical_name.clone(),
                result: p.result.clone(),
                device_key: p.device_key.clone(),
                device_id: p.device_id.clone(),
            })
            .collect()
    }

    /// `clearDisplayCache`: forgets monitors and capabilities strings, but
    /// keeps the handles, as the C++ does.
    pub fn clear_display_cache(&mut self) {
        self.physical.clear();
        self.capabilities.clear();
    }

    fn handle(&self, monitor: &str) -> Result<&Arc<PhysicalHandle>, DdcError> {
        self.handles.get(monitor).ok_or_else(DdcError::not_found)
    }

    /// `getVCP`: `(current, maximum)`.
    pub fn get_vcp(&self, monitor: &str, code: u8) -> Result<(u32, u32), DdcError> {
        let h = self.handle(monitor)?;
        win::get_vcp(h, code, &|l| self.debug(l))
            .map_err(|c| DdcError::win32("Failed to get VCP code value", c))
    }

    /// `setVCP`.
    pub fn set_vcp(&self, monitor: &str, code: u8, value: u32) -> Result<(), DdcError> {
        let h = self.handle(monitor)?;
        win::set_vcp(h, code, value, &|l| self.debug(l))
            .map_err(|c| DdcError::win32("Failed to set VCP code value", c))
    }

    /// `saveCurrentSettings`.
    pub fn save_current_settings(&self, monitor: &str) -> Result<bool, DdcError> {
        Ok(win::save_current_settings(self.handle(monitor)?))
    }

    /// `getHighLevelBrightness`: `(current, maximum, minimum)`.
    pub fn high_level_brightness(&self, monitor: &str) -> Result<(u32, u32, u32), DdcError> {
        let h = self.handle(monitor)?;
        win::get_brightness(h, &|l| self.debug(l))
            .map_err(|c| DdcError::win32("Failed to get high level brightness", c))
    }

    pub fn set_high_level_brightness(&self, monitor: &str, value: u32) -> Result<(), DdcError> {
        let h = self.handle(monitor)?;
        win::set_brightness(h, value, &|l| self.debug(l))
            .map_err(|c| DdcError::win32("Failed to set high level brightness", c))
    }

    /// `getHighLevelContrast`: `(current, maximum, minimum)`.
    pub fn high_level_contrast(&self, monitor: &str) -> Result<(u32, u32, u32), DdcError> {
        let h = self.handle(monitor)?;
        win::get_contrast(h, &|l| self.debug(l))
            .map_err(|c| DdcError::win32("Failed to get high level contrast", c))
    }

    pub fn set_high_level_contrast(&self, monitor: &str, value: u32) -> Result<(), DdcError> {
        let h = self.handle(monitor)?;
        win::set_contrast(h, value, &|l| self.debug(l))
            .map_err(|c| DdcError::win32("Failed to set high level contrast", c))
    }

    /// The monitor a name refers to: its full name, GDI name, physical name,
    /// device key or device ID (`findPhysicalMonitor`).
    fn find(&self, name: &str) -> Option<&Physical> {
        self.physical.iter().find_map(|(key, m)| {
            (key == name
                || m.name == name
                || m.full_name == name
                || m.physical_name == name
                || m.device_key == name
                || m.device_id == name)
                .then_some(m)
        })
    }

    /// `getCapabilitiesString`: from the cache, or read from the monitor and
    /// remembered.
    pub fn capabilities_string(&mut self, monitor: &str) -> Result<String, DdcError> {
        let found_key = self.physical.iter().find_map(|(key, m)| {
            (key == monitor
                || m.name == monitor
                || m.full_name == monitor
                || m.physical_name == monitor
                || m.device_key == monitor
                || m.device_id == monitor)
                .then(|| key.clone())
        });
        let cache_key = found_key
            .as_ref()
            .and_then(|k| self.physical.get(k))
            .map(|m| m.device_key.clone())
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| monitor.to_owned());

        if let Some(cached) = self.capabilities.get(&cache_key).cloned() {
            self.apply_capabilities(found_key.as_deref(), &cached);
            return Ok(cached);
        }
        let handle = self
            .handles
            .get(&cache_key)
            .or_else(|| self.handles.get(monitor))
            .ok_or_else(DdcError::not_found)?;
        let s = win::capabilities_string(handle, &|l| self.debug(l));
        if s.is_empty() {
            return Err(DdcError::plain("Monitor not responding."));
        }
        self.apply_capabilities(found_key.as_deref(), &s);
        if found_key.is_none() {
            self.capabilities.insert(cache_key, s.clone());
        }
        Ok(s)
    }

    /// `applyCapabilitiesResult`.
    fn apply_capabilities(&mut self, key: Option<&str>, result: &str) {
        let Some(m) = key.and_then(|k| self.physical.get_mut(k)) else {
            return;
        };
        if result.is_empty() {
            return;
        }
        m.result = result.to_owned();
        m.ddcci_supported = true;
        if !m.device_key.is_empty() {
            self.capabilities
                .insert(m.device_key.clone(), result.to_owned());
        }
    }

    /// `getMonitorInputs`: `(current input, available inputs)` from the
    /// capabilities string's `60(` list, or `None` when there's no list.
    /// `current` skips the read when the caller just made it.
    pub fn monitor_inputs(
        &self,
        key: &str,
        current: Option<u32>,
    ) -> Result<Option<(u32, Vec<u32>)>, DdcError> {
        let m = self
            .find(key)
            .ok_or_else(|| DdcError::plain(&format!("Monitor not found. Search key: {key}")))?;
        let Some(codes) = crate::inputs::input_codes(&m.result) else {
            return Ok(None);
        };
        let current = current.or_else(|| {
            m.handle
                .as_ref()
                .and_then(|h| win::get_vcp_once(h, 0x60))
                .map(|v| v.0)
        });
        Ok(Some((current.unwrap_or(0), codes)))
    }
}

/// `std::map` built by inserting in order: the first entry for a key wins.
fn displays_by(
    devices: &[DisplayDevice],
    key: impl Fn(&DisplayDevice) -> String,
) -> BTreeMap<String, DisplayDevice> {
    let mut out = BTreeMap::new();
    for d in devices {
        out.entry(key(d)).or_insert_with(|| d.clone());
    }
    out
}

/// `isExcludedDeviceKey`: entries match as substrings, so the whole device
/// key or just its instance part both work.
pub fn is_excluded(device_key: &str, excluded: &[String]) -> bool {
    !device_key.is_empty()
        && excluded
            .iter()
            .any(|k| !k.is_empty() && device_key.contains(k.as_str()))
}
