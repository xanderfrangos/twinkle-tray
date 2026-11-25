//! Messages between the pages (flyout, settings, intro) and the host
//! (plan section 13.4). Channel names stay as Electron has them so the React
//! code changes as little as possible.
//!
//! On the wire each message is `{"channel": "...", "data": ...}`, with
//! `data` left out when the channel carries nothing. In Electron the pages
//! call `window.ipc.send(channel, data)` and listen with
//! `window.ipc.on(channel, (event, data) => …)`; the WebView2 bridge script
//! will keep those two functions and carry this object over
//! `chrome.webview.postMessage`.

use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::monitor::Monitor;
use crate::value::{Maybe, Num, ObjectMap, OrFalse};

/// Brightness target for `update-brightness`: a display id (the pages send
/// this) or an index into the monitors map (the host also accepts this).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MonitorRef {
    Id(String),
    Index(Num),
}

/// `send-settings` (`src/electron.js:2399`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendSettings {
    /// The changed settings only, merged into the current ones.
    pub new_settings: Map<String, Value>,
    /// Whether to send `settings-updated` back to every page.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub send_update: Maybe<bool>,
}

/// `update-brightness` (`src/electron.js:3784`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateBrightness {
    pub index: MonitorRef,
    /// Slider level, 0–100.
    pub level: Num,
}

/// A slider value for one display, by display id
/// (`set-volume`, `set-sdr-brightness`, `set-gamma-brightness`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorValue {
    pub monitor: String,
    pub value: Num,
}

/// `set-vcp` (`src/electron.js:3890`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetVcp {
    /// Display id.
    pub monitor: String,
    pub code: Num,
    pub value: Num,
    /// True when `value` is already raw, with the feature's Min/Max applied.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub raw: Maybe<bool>,
}

/// A release found by the update check (`src/electron.js:5278`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    #[serde(
        default,
        rename = "releaseURL",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub release_url: Maybe<String>,
    /// Tag name, for example `v1.18.0`.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub version: Maybe<String>,
    #[serde(
        default,
        rename = "downloadURL",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub download_url: Maybe<String>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub filesize: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub changelog: Maybe<String>,
    /// Whether the flyout shows the update banner.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub show: Maybe<bool>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub error: Maybe<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Page → host. One variant per `ipcMain.on` channel in `src/electron.js`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "channel", content = "data")]
pub enum PageToHost {
    /// Send `localization-updated` (`src/electron.js:2357`).
    #[serde(rename = "request-localization")]
    RequestLocalization,
    /// Merge and save settings (`:2399`).
    #[serde(rename = "send-settings")]
    SendSettings(SendSettings),
    /// Send `ddc-safety-status` to the asking page (`:2408`).
    #[serde(rename = "request-ddc-safety-status")]
    RequestDdcSafetyStatus,
    /// Clear the DDC/CI crash downgrade and try Accurate again (`:2412`).
    #[serde(rename = "retry-ddc-validation")]
    RetryDdcValidation,
    /// Send `settings-updated` and re-read the theme (`:2416`).
    #[serde(rename = "request-settings")]
    RequestSettings,
    /// Reset settings to defaults (`:2421`).
    #[serde(rename = "reset-settings")]
    ResetSettings,
    /// Open settings.json in Notepad (`:2429`).
    #[serde(rename = "open-settings-file")]
    OpenSettingsFile,
    /// Send `update-colors` and re-read the theme (`:3779`).
    #[serde(rename = "request-colors")]
    RequestColors,
    /// Set a display's brightness from its slider (`:3784`).
    #[serde(rename = "update-brightness")]
    UpdateBrightness(UpdateBrightness),
    /// Send `monitors-updated` (`:3794`).
    #[serde(rename = "request-monitors")]
    RequestMonitors,
    /// Detect displays again. `true` also sends `monitors-updated` after
    /// (`:3799`); the settings page sends nothing.
    #[serde(rename = "full-refresh")]
    FullRefresh(#[serde(default)] Option<bool>),
    /// Clear the worker's VCP cache (`:3807`).
    #[serde(rename = "flush-vcp-cache")]
    FlushVcpCache,
    /// Send `sliders-locked` (`:3813`).
    #[serde(rename = "get-sliders-locked")]
    GetSlidersLocked,
    /// Open the settings window (`:3817`).
    #[serde(rename = "open-settings")]
    OpenSettings,
    /// A console line from the page, written to the session log (`:3828`).
    #[serde(rename = "log")]
    Log(Value),
    /// Pause background refreshes after user input (`:3830`).
    #[serde(rename = "pause-updates")]
    PauseUpdates,
    /// Open one of a few known links: `ms-store`, `privacy-policy`,
    /// `troubleshooting-features` (`:3832`).
    #[serde(rename = "open-url")]
    OpenUrl(String),
    /// Download and run this update (`:3842`).
    #[serde(rename = "get-update")]
    GetUpdate(UpdateInfo),
    /// The flyout's content height in pixels (`:3847`).
    #[serde(rename = "panel-height")]
    PanelHeight(Num),
    /// The flyout finished hiding (`:3856`).
    #[serde(rename = "panel-hidden")]
    PanelHidden,
    /// Take focus away from the flyout (`:3862`).
    #[serde(rename = "blur-panel")]
    BlurPanel,
    /// The flyout is ready for its acrylic backdrop (`:3866`).
    #[serde(rename = "show-acrylic")]
    ShowAcrylic,
    /// Apply last known brightness. No page sends it (`:3880`; plan
    /// section 11, do not port).
    #[serde(rename = "apply-last-known-monitors")]
    ApplyLastKnownMonitors,
    /// Turn displays off with the user's sleep action (`:3882`).
    #[serde(rename = "sleep-displays")]
    SleepDisplays,
    /// Toggle one display's power over DDC/CI; the hwid joined by `#` (`:3883`).
    #[serde(rename = "sleep-display")]
    SleepDisplay(String),
    /// Set volume in raw units, 0–65535 (`:3884`).
    #[serde(rename = "set-volume")]
    SetVolume(MonitorValue),
    /// Write a VCP code from a feature slider or button (`:3890`).
    #[serde(rename = "set-vcp")]
    SetVcp(SetVcp),
    /// Set the SDR white level of an HDR display (`:3896`).
    #[serde(rename = "set-sdr-brightness")]
    SetSdrBrightness(MonitorValue),
    /// Set a gamma ramp level directly; a debug control (`:3900`).
    #[serde(rename = "set-gamma-brightness")]
    SetGammaBrightness(MonitorValue),
    /// Send `window-history` (`:3905`).
    #[serde(rename = "get-window-history")]
    GetWindowHistory,
    /// Ask the worker for a report and save it to a file (`:3907`).
    #[serde(rename = "save-report")]
    SaveReport,
    /// Close the first-run window (`:5084`).
    #[serde(rename = "close-intro")]
    CloseIntro,
    /// The settings page is recording a hotkey, so brightness keys must
    /// reach it (`:5104`).
    #[serde(rename = "set-native-hotkey-recording")]
    SetNativeHotkeyRecording(bool),
    /// Send `settingsWindowMove` (`:5228`).
    #[serde(rename = "sendSettingsWindowPos")]
    SendSettingsWindowPos,
    /// Window buttons of the settings window (`:5229`, `:5233`, `:5242`).
    #[serde(rename = "windowMinimize")]
    WindowMinimize,
    #[serde(rename = "windowToggleMaximize")]
    WindowToggleMaximize,
    #[serde(rename = "windowClose")]
    WindowClose,
    /// Check for updates now (`:5422`).
    #[serde(rename = "check-for-updates")]
    CheckForUpdates,
    /// Dismiss this version (`:5428`).
    #[serde(rename = "ignore-update")]
    IgnoreUpdate(String),
    /// Hide the update banner; the version is sent but not used (`:5434`).
    #[serde(rename = "clear-update")]
    ClearUpdate(String),
    /// Look up the location for sunrise and sunset times (`:6116`).
    #[serde(rename = "get-coordinates")]
    GetCoordinates,
    /// The blurred wallpaper the page rendered, as a JPEG data URL (`:6333`).
    #[serde(rename = "mica-wallpaper-data")]
    MicaWallpaperData(String),
    /// The wallpaper has not changed; send the current one (`:6346`).
    #[serde(rename = "mica-wallpaper-same")]
    MicaWallpaperSame,
    /// Send the blurred wallpaper (`:6355`).
    #[serde(rename = "get-mica-wallpaper")]
    GetMicaWallpaper,
}

impl Serialize for PageToHost {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            // The settings page sends `full-refresh` with nothing at all
            PageToHost::FullRefresh(None) => {
                let mut map = s.serialize_map(Some(1))?;
                map.serialize_entry("channel", "full-refresh")?;
                map.end()
            }
            _ => PageToHost::serialize(self, s),
        }
    }
}

impl<'de> Deserialize<'de> for PageToHost {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        PageToHost::deserialize(d)
    }
}

/// Every page → host channel, in `src/electron.js` order.
pub const PAGE_TO_HOST_CHANNELS: [&str; 44] = [
    "request-localization",
    "send-settings",
    "request-ddc-safety-status",
    "retry-ddc-validation",
    "request-settings",
    "reset-settings",
    "open-settings-file",
    "request-colors",
    "update-brightness",
    "request-monitors",
    "full-refresh",
    "flush-vcp-cache",
    "get-sliders-locked",
    "open-settings",
    "log",
    "pause-updates",
    "open-url",
    "get-update",
    "panel-height",
    "panel-hidden",
    "blur-panel",
    "show-acrylic",
    "apply-last-known-monitors",
    "sleep-displays",
    "sleep-display",
    "set-volume",
    "set-vcp",
    "set-sdr-brightness",
    "set-gamma-brightness",
    "get-window-history",
    "save-report",
    "close-intro",
    "set-native-hotkey-recording",
    "sendSettingsWindowPos",
    "windowMinimize",
    "windowToggleMaximize",
    "windowClose",
    "check-for-updates",
    "ignore-update",
    "clear-update",
    "get-coordinates",
    "mica-wallpaper-data",
    "mica-wallpaper-same",
    "get-mica-wallpaper",
];

/// `{ position, gap }` for the flyout's placement (`src/electron.js:4292`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Taskbar {
    /// `BOTTOM`, `TOP`, `LEFT` or `RIGHT`.
    pub position: String,
    /// Taskbar thickness in pixels.
    pub gap: Num,
}

/// Windows theme settings from the registry (`getThemeRegistry`,
/// `src/electron.js:2435`). Registry values are DWORDs; a missing one is
/// left out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ThemeSettings {
    #[serde(
        default,
        rename = "AppsUseLightTheme",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub apps_use_light_theme: Maybe<Num>,
    #[serde(
        default,
        rename = "EnableTransparency",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub enable_transparency: Maybe<Num>,
    #[serde(
        default,
        rename = "SystemUsesLightTheme",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub system_uses_light_theme: Maybe<Num>,
    /// A DWORD, or `false` when the app's own theme overrides the accent.
    #[serde(
        default,
        rename = "ColorPrevalence",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub color_prevalence: Maybe<Value>,
    #[serde(
        default,
        rename = "UseAcrylic",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub use_acrylic: Maybe<bool>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A language file found in `src/localization` (`getAllLanguages`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Language {
    /// File name without `.json`.
    pub id: String,
    /// The file's `LANGUAGE` string.
    pub name: String,
}

/// Translations for the pages (`src/electron.js:2266`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Localization {
    /// The language in use (`en`, `zh_Hans`, `pt-BR`, …).
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub detected: Maybe<String>,
    /// English strings, used for anything the chosen language lacks.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub default: Maybe<Map<String, Value>>,
    /// The chosen language's strings.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub desired: Maybe<Map<String, Value>>,
    /// Declared but never filled.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub all: Maybe<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub languages: Maybe<Vec<Language>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Size of the primary display's work area.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScreenSize {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub width: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub height: Maybe<Num>,
    /// Only in the initial value.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub scale: Maybe<Num>,
}

/// The wallpaper image for the Mica imitation (`src/electron.js:6307`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicaWallpaper {
    /// A `file://` URL with a cache-busting query, or a blank data URL
    /// before the first one was made.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub path: Maybe<String>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub size: Maybe<ScreenSize>,
}

/// The DDC/CI crash downgrade: when and where the last session died
/// (`src/Monitors.js:360`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DdcDowngrade {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub time: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub stage: Maybe<String>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub monitor: Maybe<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// An app that had focus, for app profiles (`src/electron.js:4380`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowHistoryEntry {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub app: Maybe<String>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub path: Maybe<String>,
}

/// Windows light sensor status (`src/light-sensor/sensors/windows-ambient-light-sensor.js:57`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsLightSensorStatus {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub sensors_available: Maybe<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub sensor_count: Maybe<Num>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub current_lux: Maybe<Num>,
}

/// Yoctopuce light sensor status (`src/light-sensor/sensors/yocto-light-sensor.js:169`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoctoLightSensorStatus {
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub hub_connected: Maybe<bool>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub sensor_connected: Maybe<bool>,
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub lux: Maybe<Num>,
}

/// Flyout display mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayMode {
    Normal,
    /// The brightness overlay shown by hotkeys.
    Overlay,
}

/// Host → page. One variant per channel the host sends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "channel", content = "data")]
pub enum HostToPage {
    /// Every display, keyed by `Monitor::key`.
    #[serde(rename = "monitors-updated")]
    MonitorsUpdated(ObjectMap<Monitor>),
    /// The whole settings object.
    #[serde(rename = "settings-updated")]
    SettingsUpdated(Value),
    #[serde(rename = "localization-updated")]
    LocalizationUpdated(Localization),
    /// Theme from the registry, or `false` before it was first read.
    #[serde(rename = "theme-settings")]
    ThemeSettings(OrFalse<ThemeSettings>),
    /// Accent colours: hex strings by name, plus `windows-accent-colors`'
    /// own entries.
    #[serde(rename = "update-colors")]
    UpdateColors(Map<String, Value>),
    /// A newer release, or `false`.
    #[serde(rename = "latest-version")]
    LatestVersion(OrFalse<UpdateInfo>),
    /// Update download progress, 0–100.
    #[serde(rename = "updateProgress")]
    UpdateProgress(Num),
    /// True while a refresh holds the sliders.
    #[serde(rename = "sliders-locked")]
    SlidersLocked(bool),
    /// The DDC/CI crash downgrade, or `false`.
    #[serde(rename = "ddc-safety-status")]
    DdcSafetyStatus(OrFalse<DdcDowngrade>),
    #[serde(rename = "display-mode")]
    DisplayMode(DisplayMode),
    /// Flyout window position `[x, y]`.
    #[serde(rename = "panel-position")]
    PanelPosition([Num; 2]),
    #[serde(rename = "taskbar")]
    Taskbar(Taskbar),
    /// The flyout should report its height with `panel-height`.
    #[serde(rename = "request-height")]
    RequestHeight,
    /// Tray icon clicked; the flyout opens.
    #[serde(rename = "tray-clicked")]
    TrayClicked,
    /// The flyout lost focus.
    #[serde(rename = "panelBlur")]
    PanelBlur,
    /// Re-enable the flyout after the displays woke.
    #[serde(rename = "panel-unsleep")]
    PanelUnsleep,
    #[serde(rename = "playPanelAnimation")]
    PlayPanelAnimation,
    #[serde(rename = "closePanelAnimation")]
    ClosePanelAnimation,
    /// Acrylic is on; fade the page's own background out.
    #[serde(rename = "set-acrylic-show")]
    SetAcrylicShow,
    #[serde(rename = "mica-wallpaper")]
    MicaWallpaper(MicaWallpaper),
    /// The page should blur this image and send it back with
    /// `mica-wallpaper-data`, or answer `mica-wallpaper-same`.
    #[serde(rename = "mica-wallpaper-create")]
    MicaWallpaperCreate(MicaWallpaper),
    /// Recently focused apps, newest first, at most 8.
    #[serde(rename = "window-history")]
    WindowHistory(Vec<WindowHistoryEntry>),
    /// A brightness key was pressed while recording a hotkey: the accelerator
    /// (`BrightnessUp` or `BrightnessDown`).
    #[serde(rename = "native-brightness-key")]
    NativeBrightnessKey(String),
    /// Settings window position `[x, y]`.
    #[serde(rename = "settingsWindowMove")]
    SettingsWindowMove([Num; 2]),
    #[serde(rename = "light-sensor--windows")]
    LightSensorWindows(WindowsLightSensorStatus),
    #[serde(rename = "light-sensor--yocto")]
    LightSensorYocto(YoctoLightSensorStatus),
    /// The flyout listens for it but nothing sends it (plan section 11).
    #[serde(rename = "force-refresh-monitors")]
    ForceRefreshMonitors,
}

/// Every host → page channel.
pub const HOST_TO_PAGE_CHANNELS: [&str; 27] = [
    "monitors-updated",
    "settings-updated",
    "localization-updated",
    "theme-settings",
    "update-colors",
    "latest-version",
    "updateProgress",
    "sliders-locked",
    "ddc-safety-status",
    "display-mode",
    "panel-position",
    "taskbar",
    "request-height",
    "tray-clicked",
    "panelBlur",
    "panel-unsleep",
    "playPanelAnimation",
    "closePanelAnimation",
    "set-acrylic-show",
    "mica-wallpaper",
    "mica-wallpaper-create",
    "window-history",
    "native-brightness-key",
    "settingsWindowMove",
    "light-sensor--windows",
    "light-sensor--yocto",
    "force-refresh-monitors",
];

/// The channel name of a message, read from its wire form.
pub fn channel_of<T: Serialize>(message: &T) -> Option<String> {
    serde_json::to_value(message)
        .ok()?
        .get("channel")?
        .as_str()
        .map(str::to_owned)
}
