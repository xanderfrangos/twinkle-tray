//! The shell without its windows (phase 5a): what the tray, the mouse hook,
//! the theme, start with Windows, updates, the diagnostics report and the
//! usage ping need from Windows and the network ([`ShellPlatform`]), the
//! state they keep, and the smaller ports: `updateStartupOption` (2316),
//! `quitApp` (5058), the `save-report` message (3997), `pingAnalytics`
//! (933) with its interval, and the core half of `toggleTray` (5062).
//!
//! The tray and the mouse hook are in [`crate::tray`], the theme and accent
//! in [`crate::theme`], updates in [`crate::updates`].

use crate::app::App;
use crate::rt::Timeout;
use crate::theme::DetectedTaskbar;
use futures::future::LocalBoxFuture;
use log::info;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tt_jsval::{Js, obj};

/// One entry of the tray's context menu (`Menu.buildFromTemplate`). Hidden
/// entries (`visible: false`) are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayMenuItem {
    /// A plain item. Clicking it is [`App::tray_menu_command`] with `id`.
    Item {
        id: u32,
        label: String,
    },
    /// A checkbox item, drawn with `checked`. Clicking it is
    /// [`App::tray_menu_command`] with `id`.
    Check {
        id: u32,
        label: String,
        checked: bool,
    },
    Separator,
    Submenu {
        label: String,
        items: Vec<TrayMenuItem>,
    },
}

/// The values under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes
/// \Personalize` (`reg.getValue`: the DWORD, `None` when it's missing).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ThemeRegistry {
    pub apps_use_light_theme: Option<f64>,
    pub enable_transparency: Option<f64>,
    pub system_uses_light_theme: Option<f64>,
    pub color_prevalence: Option<f64>,
}

/// What an HTTP GET gave: the status and the body as text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

/// Called as a download goes, with the bytes written so far.
pub type DownloadProgress = Rc<dyn Fn(u64)>;

/// The `Run` value that starts the app with Windows. Electron's name, kept
/// so the choice a user made in Task Manager carries over.
pub const RUN_VALUE_NAME: &str = "electron.app.Twinkle Tray";

/// `ga4-mp`'s endpoint for the app's measurement id and API secret.
pub const ANALYTICS_URL: &str = "https://www.google-analytics.com/mp/collect?measurement_id=G-BQ22ZK4BPY&api_secret=Y1YTliQdTL-moveI0z1TLA";

/// `analyticsFrequency`: the usage ping's interval (29 minutes).
pub const ANALYTICS_FREQUENCY: f64 = 29.0 * 60_000.0;

/// `pingAnalytics` skips a ping within this long of the last (28 minutes).
pub const ANALYTICS_MIN_GAP: f64 = 28.0 * 60_000.0;

/// What the shell needs from Windows and the network: the tray icon and its
/// menu, the mouse hook, the theme and accent, start with Windows, HTTP,
/// the installer, dialogs and quitting. Implemented by tt-app with the
/// Win32 crates; absent on a headless host. Every method has a body that
/// behaves as if the service were unavailable.
///
/// Methods are called on the core thread and must not block: anything slow
/// returns a future (`'static`, so it can't borrow the platform).
pub trait ShellPlatform {
    // --- Tray (electron.js 4858-4970) ---

    /// `tray.setImage(getTrayIconPath())`: the icon from
    /// `assets/tray-icons/<light|dark>/<icon>.ico`, where `icon` is
    /// `"icon"`, `"mdl2"` or `"fluent"`. The core calls it only while
    /// `Platform::has_tray`.
    fn set_tray_icon(&self, _light: bool, _icon: &str) {}

    /// `tray.setContextMenu(menu)`. Clicks go to `App::tray_menu_command`.
    /// The core calls it only while `Platform::has_tray`.
    fn set_tray_menu(&self, _items: &[TrayMenuItem]) {}

    // --- Mouse hook (electron.js 837-925) ---

    /// `require("global-mouse-events")` and its listeners: start the global
    /// mouse hook, running (not paused). Report wheel turns over the tray
    /// icon's rectangle to `App::tray_scroll(delta / 120)`; clicks outside
    /// the panel are the shell's. Pausing is
    /// `AutomationPlatform::pause_mouse_events`. Returns false if the hook
    /// couldn't be started.
    fn enable_mouse_events(&self) -> bool {
        false
    }

    // --- Theme and accent (electron.js 2525-2620) ---

    /// The `Personalize` values (`AppsUseLightTheme`, `EnableTransparency`,
    /// `SystemUsesLightTheme`, `ColorPrevalence`). `Err` if the key can't
    /// be opened.
    fn read_theme_registry(&self) -> Result<ThemeRegistry, String> {
        Err("The registry isn't available".into())
    }

    /// The `Settings` bytes under
    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3`.
    fn read_taskbar_registry(&self) -> Result<Vec<u8>, String> {
        Err("The registry isn't available".into())
    }

    /// `systemPreferences.getAccentColor()`: eight hex digits, `rrggbbaa`.
    /// `None` where it can't be read.
    fn accent_color(&self) -> Option<String> {
        None
    }

    /// `windows-accent-colors`' `getAccentColors()`: `UISettings
    /// .GetColorValue` for `accent`, `accentDark1` to `accentDark3`,
    /// `accentLight1` to `accentLight3`, `background` and `foreground`, in
    /// that order. Empty before Windows 10 (build 10240) or on an error.
    fn accent_palette(&self) -> Vec<(String, [u8; 3])> {
        Vec::new()
    }

    /// `nativeTheme.themeSource = theme` (`"light"` or `"dark"`): the theme
    /// the windows draw in.
    fn set_native_theme(&self, _theme: &str) {}

    // --- Start with Windows (electron.js 2302-2342) ---

    /// `enableStartup(name, exe)`: write `"<exe path>"` as `value_name`
    /// under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; or
    /// `disableStartup(name)`: delete it there and under
    /// `...\Explorer\StartupApproved\Run`.
    fn set_run_at_login(&self, _value_name: &str, _enabled: bool) -> Result<(), String> {
        Err("The registry isn't available".into())
    }

    /// `AppStartup.enable()` or `disable()`: the Store package's
    /// `StartupTask`.
    fn set_startup_task(&self, _enabled: bool) -> Result<(), String> {
        Err("Startup tasks aren't available".into())
    }

    /// `isPortable`: the portable build (`app.name` is
    /// `twinkle-tray-portable`).
    fn is_portable(&self) -> bool {
        false
    }

    // --- Network (updates, the usage ping) ---

    /// `fetch(url)` and the body as text, for the GitHub releases JSON.
    /// Any status is a response; `Err` on a network error.
    fn http_get(&self, _url: &str) -> LocalBoxFuture<'static, Result<HttpResponse, String>> {
        Box::pin(async { Err("The network isn't available".to_owned()) })
    }

    /// `axios.post(url, body)`: POST `body` as JSON. Resolves to the status.
    fn http_post_json(
        &self,
        _url: &str,
        _body: &Value,
    ) -> LocalBoxFuture<'static, Result<u16, String>> {
        Box::pin(async { Err("The network isn't available".to_owned()) })
    }

    /// Download `url` to `path` (replacing it), calling `progress` with the
    /// bytes written so far after each chunk. Resolves to the bytes
    /// written; `Err` on a network or file error or a status other than
    /// 2xx (`Update download failed with HTTP <status>`).
    fn download(
        &self,
        _url: &str,
        _path: &Path,
        _progress: DownloadProgress,
    ) -> LocalBoxFuture<'static, Result<u64, String>> {
        Box::pin(async { Err("The network isn't available".to_owned()) })
    }

    /// Start the downloaded installer, detached (`spawn(updatePath,
    /// { detached: true, stdio: 'ignore' })`), after checking its
    /// Authenticode signature matches the running app's publisher (plan
    /// section 9, item 18). `Err` if the check fails or it can't start.
    fn run_installer(&self, _path: &Path) -> Result<(), String> {
        Err("Can't start the installer".into())
    }

    // --- System ---

    /// `os.release()`, such as `10.0.26300`.
    fn os_release(&self) -> String {
        String::new()
    }

    /// `app.quit()`: end the host. The host then runs `App::before_quit`
    /// and `App::on_quit`, as Electron's quit events did.
    fn quit(&self) {}

    /// `dialog.showSaveDialog({ title, buttonLabel: "Save file",
    /// defaultPath, filters: [{ name: ".txt", extensions: ["txt"] }] })`.
    /// Resolves to the path chosen, or `None` if cancelled.
    fn save_file_dialog(
        &self,
        _title: &str,
        _default_path: &Path,
    ) -> LocalBoxFuture<'static, Option<PathBuf>> {
        Box::pin(async { None })
    }

    /// `app.getPath("desktop")`.
    fn desktop_dir(&self) -> Option<PathBuf> {
        None
    }
}

/// The shell's part of `electron.js`'s module-level variables.
pub struct ShellState {
    /// `lastMouseMove`: the tray's mouse-over throttle.
    pub last_mouse_move: f64,
    /// The profiles behind the tray menu's profile items, by position (the
    /// JavaScript's click handlers held the profile objects).
    pub tray_profiles: Vec<Js>,
    /// `mouseEventsActive`: `enableMouseEvents` has run.
    pub mouse_events_active: bool,
    /// `mouseEvents`: the hook started.
    pub mouse_hook: bool,
    /// `mouseEvents.getPaused()`.
    pub mouse_events_paused: bool,
    /// `willPauseMouseEventsTimeout`.
    pub will_pause_mouse_events_timeout: Option<Timeout>,
    /// `lastTheme`: `false`, then the last `theme-settings` object.
    pub last_theme: Js,
    /// `nativeTheme.themeSource`.
    pub native_theme_source: String,
    /// `detectedTaskbarPos`, `detectedTaskbarHeight`, `detectedTaskbarHide`.
    pub taskbar: DetectedTaskbar,
    /// `handleAccentChangeTimeout`.
    pub handle_accent_change_timeout: Option<Timeout>,
    /// `latestVersion`: `false`, or the newest release found.
    pub latest_version: Js,
    /// `lastCheck`: the day of the month of the last update check.
    pub last_check: Option<f64>,
    /// `analyticsInterval`.
    pub analytics_interval: Option<Timeout>,
    /// `lastAnalyticsPing`.
    pub last_analytics_ping: f64,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            last_mouse_move: 0.0,
            tray_profiles: Vec::new(),
            mouse_events_active: false,
            mouse_hook: false,
            mouse_events_paused: true,
            will_pause_mouse_events_timeout: None,
            last_theme: Js::Bool(false),
            native_theme_source: "system".into(),
            taskbar: DetectedTaskbar::default(),
            handle_accent_change_timeout: None,
            latest_version: Js::Bool(false),
            last_check: None,
            analytics_interval: None,
            last_analytics_ping: 0.0,
        }
    }
}

impl App {
    /// The platform's shell services, if it has them.
    pub fn shell_platform(&self) -> Option<&dyn ShellPlatform> {
        self.platform.shell()
    }

    /// `isAppX`: the Microsoft Store build.
    pub fn is_appx(&self) -> bool {
        self.automation_platform().is_some_and(|p| p.is_appx())
    }

    /// `isPortable`.
    pub fn is_portable(&self) -> bool {
        self.shell_platform().is_some_and(|p| p.is_portable())
    }

    /// `app.name` (`electron.js` 17-18).
    pub fn app_name(&self) -> &'static str {
        if self.is_appx() {
            "twinkle-tray-appx"
        } else if self.is_portable() {
            "twinkle-tray-portable"
        } else {
            "twinkle-tray"
        }
    }

    /// `quitApp()`.
    pub fn quit_app(&self) {
        if let Some(platform) = self.shell_platform() {
            platform.quit();
        }
    }

    /// The core half of `toggleTray(doRefresh, isOverlay)`, for the shell
    /// to call when it shows the flyout with `doRefresh` and not as the
    /// overlay: an eager update, the theme, the settings, the accent
    /// colours and the update notice.
    pub fn toggle_tray_refresh(&self) {
        self.try_eager_update(false);
        self.get_theme_registry();
        // Fix (plan section 11): this was `getSettings()`, which processed
        // every setting again on each click: the start-up registry entry,
        // the tray menu, the worker's settings and more. The flyout only
        // needs them sent.
        self.send_to_all_windows("settings-updated", &self.settings());
        self.send_to_all_windows("update-colors", &self.get_accent_colors());
        let latest = self.st().shell.latest_version.clone();
        if latest.truthy() {
            self.send_to_all_windows("latest-version", &latest);
        }
    }

    /// `updateStartupOption(openAtLogin)`: the `Run` value, or the Store
    /// package's startup task. Not in development (`--dev`).
    pub fn update_startup_option(&self, open_at_login: bool) {
        let appx = self.is_appx();
        if !self.opts.is_dev
            && !appx
            && let Some(platform) = self.shell_platform()
            && let Err(e) = platform.set_run_at_login(RUN_VALUE_NAME, open_at_login)
        {
            log::error!("Couldn't update the start-up entry. {e}");
        }

        // Set autolaunch for AppX
        if appx
            && let Some(platform) = self.shell_platform()
            && let Err(e) = platform.set_startup_task(open_at_login)
        {
            log::error!("{e}");
        }
    }

    /// `save-report`: ask the worker for its report, then save it where
    /// the user picks (the desktop by default), as tab-indented JSON.
    pub fn on_save_report(&self) {
        self.monitors_thread_send(obj([("type", "getReport".into())]));
        let me = Rc::downgrade(&self.rc());
        self.monitors_thread_once("getReport", move |data| {
            if let Some(app) = me.upgrade() {
                let data = data.clone();
                app.spawn(|app| async move { app.save_report(data).await });
            }
        });
    }

    /// The `getReport` reply's half of `save-report`.
    async fn save_report(&self, data: Js) {
        let Some(platform) = self.shell_platform() else {
            return;
        };
        let name = format!(
            "tt-report-{}.txt",
            tt_settings::js::number_to_string(self.wall_now().floor())
        );
        let default_path = platform
            .desktop_dir()
            .map_or_else(|| PathBuf::from(&name), |desktop| desktop.join(&name));
        let chosen = platform.save_file_dialog("Save report", &default_path);
        if let Some(path) = chosen.await {
            let text = json_with_tabs(&data.to_json().unwrap_or(Value::Null));
            if let Err(e) = std::fs::write(&path, text) {
                log::error!("Couldn't save the report to {}. {e}", path.display());
            }
        }
    }

    /// `pingAnalytics()`: the usage ping, at most once every 28 minutes.
    /// Returns whether it was sent.
    pub fn ping_analytics(&self) -> bool {
        // Skip if too recent
        if self.now() < self.st().shell.last_analytics_ping + ANALYTICS_MIN_GAP {
            return false;
        }

        let uuid = self.settings().get("uuid");
        // Port: the JavaScript logged the whole id. Plan section 9 (item 17)
        // keeps identifiers out of the logs, so only its start is logged.
        let shown: String = uuid.to_js_string().chars().take(8).collect();
        info!("Analytics: sending with UUID {shown}...");

        let body = self.analytics_body();
        if let Some(platform) = self.shell_platform() {
            let post = platform.http_post_json(ANALYTICS_URL, &body);
            crate::rt::spawn(async move {
                if let Err(e) = post.await {
                    info!("{e}");
                }
            });
        }
        self.st().shell.last_analytics_ping = self.now();
        true
    }

    /// What `ga4-mp`'s `send` posts for the app's `page_view` event:
    /// `{ client_id, events }`, with null parameters removed.
    pub fn analytics_body(&self) -> Value {
        let name = self.app_name();
        let version = &self.opts.app_version;
        let build = self
            .opts
            .app_build
            .clone()
            .filter(|b| !b.is_empty())
            .unwrap_or_default();
        let os_version = self
            .shell_platform()
            .map(|p| p.os_release())
            .unwrap_or_default();
        let event = json!({
            "name": "page_view",
            "params": {
                "page_location": format!("{name}/v{version}/{build}"),
                "page_title": format!("{name}/v{version}"),
                "page_referrer": name,
                "os_version": os_version,
                "app_type": name,
                "app_version": version,
                "engagement_time_msec": 1,
            }
        });
        let mut body = serde_json::Map::new();
        // `undefined` is left out by JSON.stringify
        if let Some(client_id) = self.settings().get("uuid").to_json() {
            body.insert("client_id".into(), client_id);
        }
        body.insert("events".into(), Value::Array(vec![event]));
        Value::Object(body)
    }

    /// `processSettings`' analytics half: ping now and every 29 minutes
    /// while `analytics` is on.
    pub fn apply_analytics_setting(&self) {
        let old = self.st().shell.analytics_interval.take();
        if let Some(interval) = old {
            interval.clear();
        }
        if self.settings().get("analytics").truthy() {
            self.ping_analytics();
            let interval = self.set_interval(ANALYTICS_FREQUENCY, |app| {
                app.ping_analytics();
            });
            self.st().shell.analytics_interval = Some(interval);
        }
    }
}

/// `JSON.stringify(value, null, '\t')`.
pub fn json_with_tabs(value: &Value) -> String {
    fn write(out: &mut String, value: &Value, depth: usize) {
        let indent = |out: &mut String, depth: usize| {
            out.push('\n');
            out.extend(std::iter::repeat_n('\t', depth));
        };
        match value {
            Value::Array(items) if !items.is_empty() => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    indent(out, depth + 1);
                    write(out, item, depth + 1);
                }
                indent(out, depth);
                out.push(']');
            }
            Value::Object(map) if !map.is_empty() => {
                out.push('{');
                for (i, (key, item)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    indent(out, depth + 1);
                    out.push_str(&Value::String(key.clone()).to_string());
                    out.push_str(": ");
                    write(out, item, depth + 1);
                }
                indent(out, depth);
                out.push('}');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(&mut out, value, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_with_tabs_matches_json_stringify() {
        let value = json!({ "a": [1, { "b": "c" }, []], "d": {}, "e": null });
        assert_eq!(
            json_with_tabs(&value),
            "{\n\t\"a\": [\n\t\t1,\n\t\t{\n\t\t\t\"b\": \"c\"\n\t\t},\n\t\t[]\n\t],\n\t\"d\": {},\n\t\"e\": null\n}"
        );
    }
}
