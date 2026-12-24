//! Display order and remaps, the bad-display rules, and the known-displays
//! file with the profiles that re-apply it. Port of `src/electron.js` lines
//! 1088–1108, 1757–1905 and 2237–2268.

use crate::app::App;
use crate::rt;
use log::info;
use tt_jsval::Js;

/// `normalizeMonitorOrder(order)`: the current format is a list of monitor
/// ids; settings before 1.18 used `{ id, order }` entries.
pub fn normalize_monitor_order(order: &Js) -> Vec<String> {
    if !order.is_array() {
        return Vec::new();
    }
    let items = order.items();
    if items.iter().all(Js::is_string) {
        return items.iter().map(Js::to_js_string).collect();
    }
    let mut legacy: Vec<Js> = items
        .into_iter()
        .filter(|e| e.truthy() && e.get("id").is_string())
        .collect();
    // Port: Array.prototype.sort treats a NaN comparison as equal, which isn't
    // a consistent order (and can make Rust's sort panic). Entries without a
    // numeric order go last instead; the sort is stable, like the JavaScript.
    legacy.sort_by(|a, b| {
        let key = |e: &Js| {
            let n = e.get("order").to_number();
            if n.is_nan() { f64::INFINITY } else { n }
        };
        key(a).total_cmp(&key(b))
    });
    let mut seen = std::collections::HashSet::new();
    legacy
        .iter()
        .map(|e| e.get("id").to_js_string())
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

/// A block on re-applying brightness to the displays on the bad-display list
/// (`blockBadDisplays`).
pub struct BadDisplayBlock {
    pub uuid: String,
    tag: String,
}

impl App {
    /// `applyOrder(monitorList)`.
    pub fn apply_order(&self, monitor_list: &Js) {
        let order = normalize_monitor_order(&self.settings().get("order"));
        for key in monitor_list.keys() {
            let monitor = monitor_list.get(&key);
            let id = monitor.get("id").to_js_string();
            if let Some(index) = order.iter().position(|o| *o == id) {
                // Map keeps the last index for a repeated id
                let index = order.iter().rposition(|o| *o == id).unwrap_or(index);
                monitor.put("order", index as f64);
            }
        }
    }

    /// `applyRemaps(monitorList)`.
    pub fn apply_remaps(&self, monitor_list: &Js) {
        for key in monitor_list.keys() {
            self.apply_remap(&monitor_list.get(&key));
        }
    }

    /// `applyRemap(monitor)`: a display's min, max and calibration, by name
    /// (old scheme) or id.
    pub fn apply_remap(&self, monitor: &Js) {
        let remaps = self.settings().get("remaps");
        if !remaps.truthy() {
            return;
        }
        let name = monitor.get("name");
        let id = monitor.get("id");
        for remap_name in remaps.keys() {
            let key = Js::from(remap_name.as_str());
            if key.loose_eq(&name) || key.loose_eq(&id) {
                let remap = remaps.get(&remap_name);
                monitor.put("min", remap.get("min"));
                monitor.put("max", remap.get("max"));
                monitor.put("calibration", remap.get("calibration"));
                // Stop if using new scheme
                if key.loose_eq(&id) {
                    return;
                }
            }
        }
    }

    /// `blockBadDisplays(tag)`: until released, `shouldSkipDisplay` skips the
    /// displays on the bad-display list.
    pub fn block_bad_displays(&self, tag: &str) -> BadDisplayBlock {
        let uuid = format!("block-{}", rt::next_id());
        self.st().displays_may_be_idle_blocks.push(uuid.clone());
        info!("Started block: {uuid} {tag}");
        BadDisplayBlock {
            uuid,
            tag: tag.to_owned(),
        }
    }

    /// `block.release()`: 800 ms later, so the last delayed write is covered.
    pub async fn release_bad_display_block(&self, block: &BadDisplayBlock) -> bool {
        rt::wait(800.0).await;
        let mut s = self.st();
        match s
            .displays_may_be_idle_blocks
            .iter()
            .position(|u| *u == block.uuid)
        {
            Some(index) => {
                s.displays_may_be_idle_blocks.remove(index);
                info!(
                    "Released block: {} {} [{} left]",
                    block.uuid,
                    block.tag,
                    s.displays_may_be_idle_blocks.len()
                );
                true
            }
            None => {
                info!("Failed to release block: {} {}", block.uuid, block.tag);
                false
            }
        }
    }

    /// `shouldSkipDisplay(monitorOrHwid1, skipEventCheck)`.
    pub fn should_skip_display(&self, monitor_or_hwid1: &Js, skip_event_check: bool) -> bool {
        if self.st().displays_may_be_idle_blocks.is_empty() && !skip_event_check {
            return false;
        }
        let hwid1 = if monitor_or_hwid1.is_string() {
            monitor_or_hwid1.clone()
        } else {
            monitor_or_hwid1.get("hwid").at(1)
        };
        let mut rules: Vec<Js> = Vec::new();
        let mut concat = |value: Js| {
            if value.is_array() {
                rules.extend(value.items());
            } else {
                rules.push(value);
            }
        };
        // A missing list concatenates as `undefined`
        concat(
            self.opts
                .monitor_rules
                .get("skipReapply")
                .map_or(Js::Undefined, Js::from_json),
        );
        concat(self.settings().get("userSkipReapply"));
        rules.iter().any(|r| r.strict_eq(&hwid1))
    }

    /// `updateKnownDisplays(force, immediate)`: save all known displays,
    /// 3 s after the last change.
    pub fn update_known_displays(&self, force: bool, immediate: bool) -> bool {
        // Skip when idle
        if !force && self.st().is_user_idle {
            return false;
        }
        if let Some(timer) = self.st().update_known_displays_timeout.take() {
            timer.clear();
        }
        if immediate {
            self.save_known_displays();
        } else {
            let timer = self.set_timeout(3000.0, |app| app.save_known_displays());
            self.st().update_known_displays_timeout = Some(timer);
        }
        true
    }

    /// `updateKnownDisplays`'s `doFunc`.
    fn save_known_displays(&self) {
        let known = self.get_known_displays(true);
        self.st().last_known_displays = Some(known.clone());
        match std::fs::write(self.opts.known_displays_path(), known.stringify()) {
            Ok(()) => info!("Saved known displays!"),
            Err(_) => log::error!("Couldn't update known displays file."),
        }
    }

    /// `getKnownDisplays(useCurrentMonitors)`: the file's displays, with the
    /// current ones over them.
    pub fn get_known_displays(&self, use_current_monitors: bool) -> Js {
        let cached = self.st().last_known_displays.clone();
        let known = match cached {
            Some(known) => known,
            None => {
                let read = std::fs::read_to_string(self.opts.known_displays_path())
                    .ok()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
                match read {
                    Some(value) => {
                        let known = Js::from_json(&value);
                        self.st().last_known_displays = Some(known.clone());
                        known
                    }
                    None => Js::obj(),
                }
            }
        };
        if use_current_monitors {
            known.assign(&self.monitors().deep_copy());
        }
        known
    }

    /// `setKnownBrightness(useCurrentMonitors, useTransition, transitionSpeed)`.
    pub fn set_known_brightness(
        &self,
        use_current_monitors: bool,
        use_transition: bool,
        transition_speed: f64,
    ) {
        info!(
            "Setting brightness for known displays {use_current_monitors} {use_transition} {transition_speed}"
        );
        let known = self.get_known_displays(use_current_monitors);
        self.apply_profile(&known, use_transition, transition_speed);
        // Brightness alone won't restore a ramp that an event cleared, since
        // the tracked level still matches what we last set.
        self.reapply_gamma_ramps();
    }

    /// `applyProfile(profile, useTransition, transitionSpeed)`.
    pub fn apply_profile(&self, profile: &Js, use_transition: bool, transition_speed: f64) {
        self.apply_order(profile);
        self.apply_remaps(profile);

        if use_transition {
            let transition_monitors = Js::obj();
            for hwid in profile.keys() {
                let monitor = profile.get(&hwid);
                if self.should_skip_display(&monitor, false) {
                    continue;
                }
                transition_monitors
                    .put(&monitor.get("id").to_js_string(), monitor.get("brightness"));
            }
            self.transition_brightness(50.0, transition_monitors, transition_speed);
        } else {
            for hwid in profile.keys() {
                let monitor = profile.get(&hwid);
                if self.should_skip_display(&monitor, false) {
                    continue;
                }
                let kind = monitor.get("type");
                // Apply brightness to valid display types
                if matches!(kind.as_str(), Some("wmi" | "studio-display" | "software"))
                    || (kind.as_str() == Some("ddcci") && monitor.get("brightnessType").truthy())
                    || self.uses_gamma_slider(&monitor)
                {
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
                    self.update_brightness(
                        &monitor.get("id"),
                        &monitor.get("brightness"),
                        true,
                        &Js::from("brightness"),
                        true,
                        false,
                    );
                }
            }
        }
        self.send_to_all_windows("monitors-updated", &self.monitors());
    }
}
