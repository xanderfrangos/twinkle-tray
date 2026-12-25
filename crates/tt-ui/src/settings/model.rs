//! The settings window's state and behaviour, with no window: what
//! `settings-preload.js` keeps on `window` and what `SettingsWindow.jsx`
//! keeps in its React state, and the messages both send.
//!
//! Pages add their own behaviour in `impl SettingsModel` blocks in their own
//! files (see `pages/monitors.rs`), so they don't share this file.

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::i18n::Translations;
use crate::json::{path, str_field, to_number, truthy};
use crate::model::Message;
use crate::theme::{Fonts, Theme};

use super::look::Look;

/// How long `sendSettings` (settings-preload.js) gathers changes after
/// sending one at once.
pub const SEND_THROTTLE: Duration = Duration::from_millis(500);
/// How long `sendSettingsThrottle` (SettingsWindow.jsx, used by the time of
/// day adjustments) waits for changes to stop.
pub const SEND_DEBOUNCE: Duration = Duration::from_millis(2000);

/// A message to send at once.
pub fn message(channel: &str, data: Value) -> Message {
    Message {
        channel: channel.to_owned(),
        data,
        delay: Duration::ZERO,
    }
}

/// What Electron passed the page in `jsVars`, and what the app knows about
/// the system.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AppInfo {
    /// `appVersion`, without the `v` (`1.17.0`).
    pub version: String,
    /// `appVersionTag` (`beta`, or empty).
    pub version_tag: String,
    /// `appBuild`, shown after the version when there is a tag.
    pub build: String,
    /// The Microsoft Store build (`appName == "twinkle-tray-appx"`): no
    /// update checks, and the Updates page links to the Store.
    pub store: bool,
    /// `settingsPath`, shown on the Debug page.
    pub settings_path: String,
    /// Windows 11 22H2 or later (`useNativeMica`): DWM draws Mica behind the
    /// window.
    pub native_mica: bool,
    /// The user's time format uses a 12-hour clock, with these AM and PM
    /// designators (empty: "AM" and "PM"), as Chromium's time inputs and
    /// `toLocaleTimeString` showed times.
    pub twelve_hour: bool,
    pub am: String,
    pub pm: String,
}

impl AppInfo {
    /// `window.version`: `v` and the version.
    pub fn version_label(&self) -> String {
        format!("v{}", self.version)
    }

    /// The version as the Updates page shows it: with the build in brackets
    /// when there is a tag.
    pub fn version_with_build(&self) -> String {
        if self.version.is_empty() {
            return "not available".to_owned();
        }
        let mut text = self.version_label();
        if !self.version_tag.is_empty() && !self.build.is_empty() {
            text.push_str(&format!(" ({})", self.build));
        }
        text
    }
}

/// The settings window's pages, in the order of the navigation (`getSidebar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Page {
    #[default]
    General,
    Monitors,
    Features,
    Time,
    Hotkeys,
    LightSensor,
    Updates,
    /// Shown at the bottom of the navigation as a faint icon with no label,
    /// as today: there is no other way in.
    Debug,
}

impl Page {
    /// Every page, in navigation order.
    pub const ALL: [Page; 8] = [
        Page::General,
        Page::Monitors,
        Page::Features,
        Page::Time,
        Page::Hotkeys,
        Page::LightSensor,
        Page::Updates,
        Page::Debug,
    ];

    /// The id React used (`activePage`, `window.currentSettingsPage`).
    pub fn id(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Monitors => "monitors",
            Page::Features => "features",
            Page::Time => "time",
            Page::Hotkeys => "hotkeys",
            Page::LightSensor => "light-sensor",
            Page::Updates => "updates",
            Page::Debug => "debug",
        }
    }

    /// The page with this id.
    pub fn from_id(id: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.id() == id)
    }

    /// The translation key of its navigation label; `None` for Debug, which
    /// is labelled "Debug" in every language.
    pub fn label_key(self) -> Option<&'static str> {
        Some(match self {
            Page::General => "SETTINGS_SIDEBAR_GENERAL",
            Page::Monitors => "SETTINGS_SIDEBAR_MONITORS",
            Page::Features => "SETTINGS_SIDEBAR_FEATURES",
            Page::Time => "SETTINGS_SIDEBAR_TIME",
            Page::Hotkeys => "SETTINGS_SIDEBAR_HOTKEYS",
            Page::LightSensor => "SETTINGS_SIDEBAR_LIGHT_SENSOR",
            Page::Updates => "SETTINGS_SIDEBAR_UPDATES",
            Page::Debug => return None,
        })
    }

    /// Its navigation icon (Segoe MDL2 Assets / Fluent Icons).
    pub fn glyph(self) -> &'static str {
        match self {
            Page::General => "\u{E713}",
            Page::Monitors => "\u{E7F4}",
            Page::Features => "\u{E9E9}",
            Page::Time => "\u{E823}",
            Page::Hotkeys => "\u{F210}",
            Page::LightSensor => "\u{E957}",
            Page::Updates => "\u{E895}",
            Page::Debug => "\u{EBE8}",
        }
    }
}

/// What `latest-version` last said (the `updateUpdated` handler).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpdateInfo {
    /// `version.version`, such as `v1.17.0`.
    pub latest: Option<String>,
    pub release_url: Option<String>,
    pub download_url: Option<String>,
    /// Markdown.
    pub changelog: String,
    /// The last download failed.
    pub error: bool,
    /// The whole payload (`window.latestVersion`), sent back with
    /// `get-update`.
    pub raw: Value,
}

/// The state behind the settings window.
pub struct SettingsModel {
    app: AppInfo,
    settings: Value,
    monitors: Map<String, Value>,
    translations: Translations,
    languages: Vec<(String, String)>,
    registry: Value,
    colors: Value,
    fonts: Fonts,
    ddc_safety: Value,
    window_history: Value,
    light_sensor_windows: Value,
    light_sensor_yocto: Value,
    update: UpdateInfo,
    downloading_update: bool,
    update_progress: f64,
    page: Page,
    /// `sendSettings`'s gathered changes, and when its 500 ms ends.
    throttled: Map<String, Value>,
    throttle_until: Option<Instant>,
    /// `sendSettingsThrottle`'s gathered changes, and when they go.
    debounced: Map<String, Value>,
    debounce_until: Option<Instant>,
    /// The hotkey being recorded (`recordingHotkeyId`), and the keys held.
    pub(crate) recording: Option<String>,
    pub(crate) recorder: super::controls::hotkey::HotkeyRecorder,
    /// Free per-page state that has to survive host events, by name.
    scratch: Map<String, Value>,
    close_hooks: Vec<CloseHook>,
}

/// A page's work for when the window closes ([`SettingsModel::add_close_hook`]).
pub type CloseHook = fn(&mut SettingsModel, Instant) -> Vec<Message>;

impl SettingsModel {
    /// A window with the settings Electron passed it (`jsVars.settings`, or
    /// `null`), English labels and no displays.
    pub fn new(app: AppInfo, settings: Value, theme_registry: Value) -> Self {
        Self {
            app,
            settings: if settings.is_object() {
                settings
            } else {
                json!({})
            },
            monitors: Map::new(),
            translations: Translations::default(),
            languages: Vec::new(),
            registry: theme_registry,
            colors: Value::Null,
            fonts: Fonts {
                fluent_icons: true,
                variable: true,
            },
            ddc_safety: Value::Bool(false),
            window_history: json!([]),
            light_sensor_windows: Value::Null,
            light_sensor_yocto: Value::Null,
            update: UpdateInfo::default(),
            downloading_update: false,
            update_progress: 0.0,
            page: Page::General,
            throttled: Map::new(),
            throttle_until: None,
            debounced: Map::new(),
            debounce_until: None,
            recording: None,
            recorder: Default::default(),
            scratch: Map::new(),
            close_hooks: Vec::new(),
        }
    }

    /// What the page asks for as it loads: the preload's
    /// `DOMContentLoaded` (settings, displays, colours), then
    /// `componentDidMount` (an update check outside the Store build, the
    /// window history, translations, the DDC/CI safety status).
    ///
    /// Dropped: `sendSettingsWindowPos` (only the fake Mica used it) and the
    /// second `request-settings` 33 ms later (settings.js).
    pub fn startup_messages(&self) -> Vec<Message> {
        let mut out = vec![
            message("request-settings", Value::Null),
            message("request-monitors", Value::Null),
            message("request-colors", Value::Null),
        ];
        if !self.app.store {
            out.push(message("check-for-updates", Value::Null));
        }
        out.push(message("get-window-history", Value::Null));
        out.push(message("request-localization", Value::Null));
        out.push(message("request-ddc-safety-status", Value::Null));
        out
    }

    /// What the page sends as it closes: the close hooks' messages, every
    /// change still waiting in the throttle or the 2 s debounce, then
    /// `set-native-hotkey-recording false` (`componentWillUnmount`), which
    /// lets the brightness keys back in.
    ///
    /// Fix (checklist ST10): React dropped changes still waiting in the 2 s
    /// debounce (time adjustments) when the window closed; they are sent
    /// here.
    pub fn close_messages(&mut self, now: Instant) -> Vec<Message> {
        let mut out = Vec::new();
        for hook in self.close_hooks.clone() {
            out.extend(hook(self, now));
        }
        let mut pending = std::mem::take(&mut self.debounced);
        pending.extend(std::mem::take(&mut self.throttled));
        self.debounce_until = None;
        self.throttle_until = None;
        if !pending.is_empty() {
            out.push(send_settings_message(pending, true));
        }
        self.recording = None;
        self.recorder.clear();
        out.push(message("set-native-hotkey-recording", Value::Bool(false)));
        out
    }

    /// Runs `hook` when the window closes, before the pending changes are
    /// sent, so a page can turn a draft into a change (`set_setting`,
    /// `send_settings`) or send something of its own. Adding the same hook
    /// twice keeps one.
    pub fn add_close_hook(&mut self, hook: CloseHook) {
        if !self
            .close_hooks
            .iter()
            .any(|h| std::ptr::fn_addr_eq(*h, hook))
        {
            self.close_hooks.push(hook);
        }
    }

    /// A host-to-page event (`ipc.on` in settings-preload.js and the light
    /// sensor pages). Unknown and dropped channels (`mica-wallpaper`,
    /// `settingsWindowMove`: DWM draws Mica now) are ignored. Returns the
    /// messages the event causes (a brightness key recorded into a hotkey).
    pub fn host_event(&mut self, channel: &str, data: &Value, now: Instant) -> Vec<Message> {
        match channel {
            "settings-updated" => {
                // `recievedSettings` keeps the last settings when sent `{}`
                if data.as_object().is_some_and(|o| !o.is_empty()) {
                    self.settings = data.clone();
                }
            }
            "monitors-updated" => {
                if let Value::Object(map) = data {
                    self.monitors = map.clone();
                }
            }
            "localization-updated" => {
                self.translations.set(data);
                self.languages = data
                    .get("languages")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|l| {
                                Some((
                                    str_field(l, "id")?.to_owned(),
                                    str_field(l, "name").unwrap_or_default().to_owned(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            "theme-settings" => self.registry = data.clone(),
            "update-colors" => self.colors = data.clone(),
            "latest-version" if !self.app.store => self.on_latest_version(data),
            "updateProgress" if !self.app.store => {
                self.update_progress = to_number(data);
            }
            "ddc-safety-status" => {
                self.ddc_safety = if truthy(Some(data)) {
                    data.clone()
                } else {
                    Value::Bool(false)
                };
            }
            "window-history" => self.window_history = data.clone(),
            "light-sensor--windows" => self.light_sensor_windows = data.clone(),
            "light-sensor--yocto" => self.light_sensor_yocto = data.clone(),
            "native-brightness-key" => {
                if let Some(accelerator) = data.as_str() {
                    return self.native_brightness_key(accelerator, now);
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_latest_version(&mut self, version: &Value) {
        let text = |key: &str| str_field(version, key).map(str::to_owned);
        self.update = UpdateInfo {
            latest: text("version"),
            release_url: text("releaseURL"),
            download_url: text("downloadURL"),
            changelog: text("changelog").unwrap_or_default(),
            error: version.get("error") == Some(&Value::Bool(true)),
            raw: version.clone(),
        };
        // Fix (checklist SU7): a failed download comes back as
        // `downloading: false` with no error; React kept "Downloading…" up
        // until the window was reopened
        if self.update.error || version.get("downloading") == Some(&Value::Bool(false)) {
            self.downloading_update = false;
        }
    }

    // MARK: Reading settings

    /// Every setting, as the host last sent them (plus this window's own
    /// changes since).
    pub fn settings(&self) -> &Value {
        &self.settings
    }

    /// One setting; `None` when the host didn't send it.
    pub fn setting(&self, key: &str) -> Option<&Value> {
        self.settings.get(key)
    }

    /// A setting at a path, such as `["lightSensor", "active"]`.
    pub fn setting_at(&self, keys: &[&str]) -> Option<&Value> {
        path(&self.settings, keys)
    }

    /// A setting, or `default` when missing or `null` (React's `?? default`).
    pub fn setting_or(&self, key: &str, default: Value) -> Value {
        match self.setting(key) {
            None | Some(Value::Null) => default,
            Some(v) => v.clone(),
        }
    }

    /// A setting read as JavaScript truthiness, as `renderToggle` does.
    pub fn setting_bool(&self, key: &str) -> bool {
        truthy(self.setting(key))
    }

    /// A string setting; `None` when missing or not a string.
    pub fn setting_str(&self, key: &str) -> Option<&str> {
        self.setting(key).and_then(Value::as_str)
    }

    /// A setting as text, the way a `<select value=…>` or `<input value=…>`
    /// shows it: strings as they are, numbers and booleans written out,
    /// missing as empty.
    pub fn setting_text(&self, key: &str) -> String {
        value_text(self.setting(key))
    }

    /// A setting as `Number(value)`; NaN when missing.
    pub fn setting_number(&self, key: &str) -> f64 {
        crate::json::number(self.setting(key))
    }

    /// `rawSettings[setting][key]`, as the per-display toggles read it.
    pub fn per_display(&self, setting: &str, key: &str) -> Option<&Value> {
        self.settings.get(setting).and_then(|m| m.get(key))
    }

    // MARK: Changing settings

    /// `setSetting(key, value)`: shows the change at once, then sends it
    /// through [`Self::send_settings`]. `"on"` and `"off"` become booleans.
    pub fn set_setting(&mut self, key: &str, value: Value, now: Instant) -> Vec<Message> {
        let value = match value.as_str() {
            Some("on") => Value::Bool(true),
            Some("off") => Value::Bool(false),
            _ => value,
        };
        self.apply_local(key, value.clone());
        let mut changes = Map::new();
        changes.insert(key.to_owned(), value);
        self.send_settings(changes, now)
    }

    /// A toggle flipped (`renderToggle`'s checkbox).
    pub fn set_toggle(&mut self, key: &str, on: bool, now: Instant) -> Vec<Message> {
        self.set_setting(key, Value::Bool(on), now)
    }

    /// `window.sendSettings(changes)`: the first change goes at once, then
    /// changes are gathered for 500 ms and sent together (MS5, SW23). Unlike
    /// `window.sendSettings` this doesn't show the change in this window
    /// until the host sends the settings back; call [`Self::apply_local`] for
    /// that, or use [`Self::set_setting`].
    pub fn send_settings(&mut self, changes: Map<String, Value>, now: Instant) -> Vec<Message> {
        for (k, v) in changes {
            self.throttled.insert(k, v);
        }
        if self.throttle_until.is_some() {
            return Vec::new();
        }
        self.throttle_until = Some(now + SEND_THROTTLE);
        let changes = std::mem::take(&mut self.throttled);
        vec![send_settings_message(changes, true)]
    }

    /// `sendSettingsImmediate`: sent at once with `sendUpdate: false`, so the
    /// host doesn't send the settings back.
    pub fn send_settings_immediate(&mut self, changes: Map<String, Value>) -> Vec<Message> {
        vec![send_settings_message(changes, false)]
    }

    /// `this.sendSettingsThrottle`: gathered until no change has come for
    /// 2 s, then sent through [`Self::send_settings`].
    pub fn send_settings_debounced(&mut self, changes: Map<String, Value>, now: Instant) {
        for (k, v) in changes {
            self.debounced.insert(k, v);
        }
        self.debounce_until = Some(now + SEND_DEBOUNCE);
    }

    /// Forgets a change of `key` still waiting in the 2 s debounce, when a
    /// newer value of it is sent another way.
    pub fn drop_debounced(&mut self, key: &str) {
        self.debounced.remove(key);
        if self.debounced.is_empty() {
            self.debounce_until = None;
        }
    }

    /// Shows a change in this window without sending it.
    pub fn apply_local(&mut self, key: &str, value: Value) {
        if let Value::Object(map) = &mut self.settings {
            map.insert(key.to_owned(), value);
        }
    }

    /// The gathered settings that are due. Call when [`Self::next_flush`]
    /// says.
    ///
    /// Fix (checklist SW23): when the 500 ms end with nothing gathered,
    /// nothing is sent. The preload sent `newSettings: {}`, which made the
    /// host process the settings and send them to every window again.
    pub fn flush(&mut self, now: Instant) -> Vec<Message> {
        let mut out = Vec::new();
        if self.debounce_until.is_some_and(|due| now >= due) {
            self.debounce_until = None;
            let changes = std::mem::take(&mut self.debounced);
            out.extend(self.send_settings(changes, now));
        }
        if self.throttle_until.is_some_and(|due| now >= due) {
            self.throttle_until = None;
            if !self.throttled.is_empty() {
                let changes = std::mem::take(&mut self.throttled);
                out.push(send_settings_message(changes, true));
                // The preload's timer is not set again here; the next change
                // goes at once
            }
        }
        out
    }

    /// How long until [`Self::flush`] has something to do.
    pub fn next_flush(&self, now: Instant) -> Option<Duration> {
        [self.throttle_until, self.debounce_until]
            .into_iter()
            .flatten()
            .min()
            .map(|due| due.saturating_duration_since(now))
    }

    // MARK: Pages

    /// The page shown.
    pub fn page(&self) -> Page {
        self.page
    }

    /// A navigation item clicked: show the page and ask for the displays
    /// again (`reloadReactMonitors(); requestMonitors()`). The view scrolls
    /// to the top.
    pub fn set_page(&mut self, page: Page) -> Vec<Message> {
        self.page = page;
        vec![message("request-monitors", Value::Null)]
    }

    // MARK: Translations and look

    /// `T.t(key)`.
    pub fn t(&self, key: &str) -> String {
        self.translations.t(key)
    }

    /// `T.t(key, ...args)`.
    pub fn t_args(&self, key: &str, args: &[&str]) -> String {
        self.translations.t_args(key, args)
    }

    /// The languages from `localization-updated` (`id`, `name`), for the
    /// language select.
    pub fn languages(&self) -> &[(String, String)] {
        &self.languages
    }

    /// Which newer fonts are installed.
    pub fn set_fonts(&mut self, fonts: Fonts) {
        self.fonts = fonts;
    }

    /// The system's look, as the panel reads it.
    pub fn theme(&self) -> Theme {
        Theme::from_inputs(&self.registry, &self.colors, &self.settings, self.fonts)
    }

    /// The colours and sizes the window draws with.
    pub fn look(&self) -> Look {
        Look::new(&self.theme(), &self.colors, self.app.native_mica)
    }

    /// The app's version and build.
    pub fn app(&self) -> &AppInfo {
        &self.app
    }

    // MARK: Displays

    /// The displays, as `monitors-updated` last sent them, keyed by their
    /// `key`, in the order received.
    pub fn monitors(&self) -> &Map<String, Value> {
        &self.monitors
    }

    /// The displays in the order received (`Object.values(monitors)`).
    pub fn monitor_list(&self) -> Vec<&Value> {
        self.monitors.values().filter(|m| m.is_object()).collect()
    }

    /// `usesGammaSlider`.
    pub fn uses_gamma_slider(&self, monitor: &Value) -> bool {
        let key = str_field(monitor, "key").unwrap_or_default();
        if !truthy(self.per_display("gammaAsMainSliderDisplays", key)) {
            return false;
        }
        if str_field(monitor, "hdr") == Some("active") {
            return false;
        }
        monitor
            .get("gammaBrightness")
            .is_some_and(|g| to_number(g) >= 0.0)
    }

    /// `isAdjustableDisplay`.
    pub fn is_adjustable(&self, monitor: &Value) -> bool {
        str_field(monitor, "type") != Some("none") || self.uses_gamma_slider(monitor)
    }

    /// The adjustable displays in the order received.
    pub fn adjustable_monitors(&self) -> Vec<&Value> {
        self.monitor_list()
            .into_iter()
            .filter(|m| self.is_adjustable(m))
            .collect()
    }

    /// The adjustable displays by `order` (`monitorSort`: missing last), as
    /// the reorder list shows them.
    pub fn sorted_adjustable_monitors(&self) -> Vec<&Value> {
        let order = |m: &Value| {
            let o = m.get("order").map_or(999.0, to_number);
            if o.is_nan() { 999.0 } else { o }
        };
        let mut list = self.adjustable_monitors();
        list.sort_by(|a, b| order(a).total_cmp(&order(b)));
        list
    }

    /// `getMonitorName(monitor, names)`: the user's name and the display's
    /// own in brackets, or the display's name.
    pub fn monitor_name(&self, monitor: &Value) -> String {
        let name = str_field(monitor, "name").unwrap_or_default();
        let id = str_field(monitor, "id").unwrap_or_default();
        match self.per_display("names", id).and_then(Value::as_str) {
            Some(rename) if !rename.is_empty() => format!("{rename} ({name})"),
            _ => name.to_owned(),
        }
    }

    /// Mutable access for page code that changes a display locally (as
    /// `onDragEnd` sets each display's `order`).
    pub fn monitors_mut(&mut self) -> &mut Map<String, Value> {
        &mut self.monitors
    }

    // MARK: Other host state

    /// The DDC/CI safety status, when safety mode is on (`ddcSafetyStatus`).
    pub fn ddc_safety(&self) -> Option<&Value> {
        truthy(Some(&self.ddc_safety)).then_some(&self.ddc_safety)
    }

    /// Recently focused apps (`window-history`), for the profiles.
    pub fn window_history(&self) -> &Value {
        &self.window_history
    }

    /// The last `light-sensor--windows` status (`Null` before any).
    pub fn light_sensor_windows(&self) -> &Value {
        &self.light_sensor_windows
    }

    /// The last `light-sensor--yocto` status (`Null` before any).
    pub fn light_sensor_yocto(&self) -> &Value {
        &self.light_sensor_yocto
    }

    /// What `latest-version` last said.
    pub fn update(&self) -> &UpdateInfo {
        &self.update
    }

    /// A download is running (`downloadingUpdate`).
    pub fn downloading_update(&self) -> bool {
        self.downloading_update
    }

    /// Marks the download as started or stopped.
    pub fn set_downloading_update(&mut self, downloading: bool) {
        self.downloading_update = downloading;
    }

    /// The download's progress, 0 to 100.
    pub fn update_progress(&self) -> f64 {
        self.update_progress
    }

    /// Free state a page keeps between frames and host events (drafts and
    /// the like), by name. Prefer typed state in the view
    /// (`Ui::page_state`); this is for state the model's own functions need.
    pub fn scratch(&mut self) -> &mut Map<String, Value> {
        &mut self.scratch
    }

    // MARK: Common messages

    /// `open-url`: the app opens `ms-store`, `privacy-policy` and
    /// `troubleshooting-features`, and any http or https address (as
    /// Electron's `openExternalHttpUrl`), and nothing else.
    pub fn open_url(&self, url: &str) -> Vec<Message> {
        vec![message("open-url", Value::String(url.to_owned()))]
    }

    /// A message with no state change, such as `save-report`.
    pub fn send(&self, channel: &str, data: Value) -> Vec<Message> {
        vec![message(channel, data)]
    }
}

/// `send-settings` with `{ newSettings, sendUpdate }`.
pub fn send_settings_message(changes: Map<String, Value>, send_update: bool) -> Message {
    message(
        "send-settings",
        json!({ "newSettings": Value::Object(changes), "sendUpdate": send_update }),
    )
}

/// A value as an HTML control shows it: strings as they are, numbers in
/// JavaScript's form (`5`, not `5.0`), missing as empty.
pub fn value_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        Some(other) => other.to_string(),
    }
}

/// `displayLevel`: whole numbers for numbers, anything else as it is.
pub fn display_level(value: &Value) -> String {
    let number = to_number(value);
    match value {
        Value::String(s) if s.is_empty() => String::new(),
        Value::Null => "null".to_owned(),
        _ if number.is_finite() => format!("{}", crate::json::js_round(number)),
        other => value_text(Some(other)),
    }
}

/// A new random id in the form of `crypto.randomUUID()` (version 4), for
/// new hotkeys, actions and profiles.
pub fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        h.finish()
    };
    let (a, b) = (half(1), half(2));
    let b = (b & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0x0fff,
        b >> 48,
        b & 0xffff_ffff_ffff
    )
}

/// A one-entry change map, for [`SettingsModel::send_settings`].
pub fn change(key: &str, value: Value) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert(key.to_owned(), value);
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> SettingsModel {
        SettingsModel::new(AppInfo::default(), json!({ "theme": "dark" }), Value::Null)
    }

    #[test]
    fn throttle_sends_the_first_change_then_gathers() {
        let mut m = model();
        let t0 = Instant::now();
        let first = m.set_setting("openAtLogin", json!(true), t0);
        assert_eq!(first.len(), 1);
        assert_eq!(
            first[0].data,
            json!({ "newSettings": { "openAtLogin": true }, "sendUpdate": true })
        );
        assert!(
            m.set_setting("analytics", json!("off"), t0 + Duration::from_millis(100))
                .is_empty()
        );
        assert!(
            m.set_setting("theme", json!("light"), t0 + Duration::from_millis(200))
                .is_empty()
        );
        assert_eq!(m.next_flush(t0), Some(SEND_THROTTLE));
        let later = m.flush(t0 + SEND_THROTTLE);
        assert_eq!(
            later[0].data["newSettings"],
            json!({ "analytics": false, "theme": "light" })
        );
        // Shown at once
        assert_eq!(m.setting_str("theme"), Some("light"));
        // An empty gather sends nothing
        m.set_setting("x", json!(1), t0 + Duration::from_secs(2));
        assert!(m.flush(t0 + Duration::from_secs(3)).is_empty());
        assert_eq!(m.next_flush(t0 + Duration::from_secs(3)), None);
    }

    #[test]
    fn debounce_waits_for_quiet() {
        let mut m = model();
        let t0 = Instant::now();
        m.send_settings_debounced(change("adjustmentTimes", json!([1])), t0);
        m.send_settings_debounced(
            change("adjustmentTimes", json!([1, 2])),
            t0 + Duration::from_secs(1),
        );
        assert!(m.flush(t0 + Duration::from_secs(2)).is_empty());
        let sent = m.flush(t0 + Duration::from_secs(3));
        assert_eq!(
            sent[0].data["newSettings"]["adjustmentTimes"],
            json!([1, 2])
        );
    }

    #[test]
    fn immediate_skips_the_echo() {
        let mut m = model();
        let sent = m.send_settings_immediate(change("profiles", json!([])));
        assert_eq!(sent[0].data["sendUpdate"], json!(false));
    }

    #[test]
    fn empty_settings_keep_the_last() {
        let mut m = model();
        m.host_event("settings-updated", &json!({}), Instant::now());
        assert_eq!(m.setting_str("theme"), Some("dark"));
        m.host_event(
            "settings-updated",
            &json!({ "theme": "light" }),
            Instant::now(),
        );
        assert_eq!(m.setting_str("theme"), Some("light"));
    }

    #[test]
    fn ids_look_like_uuids() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
    }

    #[test]
    fn text_of_values() {
        assert_eq!(value_text(Some(&json!(500))), "500");
        assert_eq!(value_text(Some(&json!(2.5))), "2.5");
        assert_eq!(value_text(None), "");
        assert_eq!(display_level(&json!(41.6)), "42");
        assert_eq!(display_level(&json!("???")), "???");
    }
}
