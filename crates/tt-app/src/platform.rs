//! The real [`tt_host::Platform`]: the worker and probe processes, the
//! gamma ramp, the locale, logging, the monitor-off broadcast, the UDP
//! server, and the shell on the UI thread (the tray, hotkeys, raw input),
//! the mouse hook, the display-change listener, the foreground window,
//! media status and the light sensor. The windows come with phases 5c and
//! 5d.
//!
//! It lives on the core thread. Calls into the UI thread go through
//! [`tt_shell::Shell`], which never makes the core wait longer than a
//! moment.

use crate::core_thread::{CoreEvent, CoreSender};
use crate::ui_link::{UiCommand, UiLink};
use crate::{authenticode, desktop, logger, net, udp, win, worker_process};
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tt_core::accelerator::Accelerator;
use tt_host::automation::{AutomationPlatform, GeoResponse};
use tt_host::events::{ClientMessageHandler, EventsPlatform, PanelState};
use tt_host::platform::{ChildProcess, EventSink, Platform};
use tt_host::shell::{DownloadProgress, HttpResponse, ShellPlatform, ThemeRegistry, TrayMenuItem};
use tt_jsval::Js;
use tt_shell::Shell;

pub struct AppPlatform {
    /// This executable, started again with `--monitor-worker` or `--probe-wmi`.
    pub exe: PathBuf,
    shell: Shell,
    /// Where the mouse hook and the display listener send their events.
    events: CoreSender,
    udp: RefCell<Option<udp::UdpServer>>,
    mouse_hook: RefCell<Option<tt_mouse_hook::MouseHook>>,
    display_listener: RefCell<Option<tt_displayconfig::DisplayChangeListener>>,
    /// Focus tracking for app profiles: its id and the subscription.
    focus: RefCell<Option<(u64, tt_active_window::Subscription)>>,
    last_focus_id: Cell<u64>,
    /// The media session watcher, started the first time idle detection
    /// asks (or why it couldn't start).
    media: RefCell<Option<Result<tt_windows_utils::media_status::MediaWatcher, String>>>,
    /// `app.quit()` was asked for (the tray's Quit, an update starting).
    quit: Rc<tokio::sync::Notify>,
    /// The UI thread's windows.
    ui: UiLink,
}

impl AppPlatform {
    pub fn new(exe: PathBuf, shell: Shell, events: CoreSender, ui: UiLink) -> Self {
        Self {
            exe,
            shell,
            events,
            udp: RefCell::new(None),
            mouse_hook: RefCell::new(None),
            display_listener: RefCell::new(None),
            focus: RefCell::new(None),
            last_focus_id: Cell::new(0),
            media: RefCell::new(None),
            quit: Rc::new(tokio::sync::Notify::new()),
            ui,
        }
    }

    /// Resolves once `app.quit()` has been asked for.
    pub fn quit_requested(&self) -> Rc<tokio::sync::Notify> {
        self.quit.clone()
    }

    /// The last quit step: stop the hook and listener threads. The helper
    /// window gives back its hotkeys, raw input and power notifications,
    /// and removes the tray icon, when it closes.
    pub fn shut_down(&self) {
        self.mouse_hook.borrow_mut().take();
        self.display_listener.borrow_mut().take();
        if let Some((_, subscription)) = self.focus.borrow_mut().take() {
            subscription.stop();
        }
        self.media.borrow_mut().take();
        self.stop_udp_server();
    }
}

/// `getTrayIconPath()`: the light icon set for a light taskbar
/// (`SystemUsesLightTheme`), in the style the `icon` setting names.
pub fn tray_icon(light: bool, style: &str) -> tt_shell::TrayIcon {
    let style = match style {
        "mdl2" => tt_shell::IconStyle::Mdl2,
        "fluent" => tt_shell::IconStyle::Fluent,
        _ => tt_shell::IconStyle::Icon,
    };
    tt_shell::TrayIcon { light, style }
}

/// The core's tray menu in the shell's terms.
fn menu_items(items: &[TrayMenuItem]) -> Vec<tt_shell::MenuItem> {
    items
        .iter()
        .map(|item| match item {
            TrayMenuItem::Item { id, label } => tt_shell::MenuItem::Item {
                id: *id,
                label: label.clone(),
            },
            TrayMenuItem::Check { id, label, checked } => tt_shell::MenuItem::Check {
                id: *id,
                label: label.clone(),
                checked: *checked,
            },
            TrayMenuItem::Separator => tt_shell::MenuItem::Separator,
            TrayMenuItem::Submenu { label, items } => tt_shell::MenuItem::Submenu {
                label: label.clone(),
                items: menu_items(items),
            },
        })
        .collect()
}

impl Platform for AppPlatform {
    fn spawn_worker(
        &self,
        args: &[String],
        sink: EventSink,
    ) -> Result<Box<dyn ChildProcess>, String> {
        worker_process::spawn_worker(&self.exe, args, sink)
    }

    fn spawn_wmi_probe(&self, sink: EventSink) -> Result<Box<dyn ChildProcess>, String> {
        worker_process::spawn_wmi_probe(&self.exe, sink)
    }

    fn has_tray(&self) -> bool {
        self.shell.has_tray()
    }

    fn set_tray_tooltip(&self, text: &str) {
        self.shell.set_tray_tooltip(text.to_owned());
    }

    fn set_gamma_ramp(&self, path: &str, level: f64) -> bool {
        tt_windows_utils::display_brightness::set_brightness(path, level)
    }

    fn turn_off_displays(&self) {
        win::turn_off_displays();
    }

    fn wall_clock_ms(&self) -> Option<f64> {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_millis() as f64)
    }

    fn locale(&self) -> String {
        win::user_locale()
    }

    fn send_to_all_windows(&self, channel: &str, data: &Js) {
        self.ui.host_event(channel, data);
    }

    fn set_logging_enabled(&self, enabled: bool) {
        logger::set_logging_enabled(enabled);
    }

    fn events(&self) -> Option<&dyn EventsPlatform> {
        Some(self)
    }

    fn automation(&self) -> Option<&dyn AutomationPlatform> {
        Some(self)
    }

    fn shell(&self) -> Option<&dyn ShellPlatform> {
        Some(self)
    }
}

impl ShellPlatform for AppPlatform {
    fn set_tray_icon(&self, light: bool, icon: &str) {
        self.shell.set_tray_icon(tray_icon(light, icon));
    }

    fn set_tray_menu(&self, items: &[TrayMenuItem]) {
        self.shell.set_tray_menu(menu_items(items));
    }

    /// `require("global-mouse-events")` and its listeners: start the hook,
    /// whose wheel and button events go to the core.
    fn enable_mouse_events(&self) -> bool {
        if self.mouse_hook.borrow().is_some() {
            return true;
        }
        let events = self.events.clone();
        match tt_mouse_hook::MouseHook::start(move |event| {
            let _ = events.send(CoreEvent::Mouse(event));
        }) {
            Ok(hook) => {
                *self.mouse_hook.borrow_mut() = Some(hook);
                true
            }
            Err(e) => {
                log::error!("Couldn't start the mouse hook: {e}");
                false
            }
        }
    }

    fn read_theme_registry(&self) -> Result<ThemeRegistry, String> {
        let p = tt_shell::system::read_personalize()?;
        let number = |value: Option<u32>| value.map(f64::from);
        Ok(ThemeRegistry {
            apps_use_light_theme: number(p.apps_use_light_theme),
            enable_transparency: number(p.enable_transparency),
            system_uses_light_theme: number(p.system_uses_light_theme),
            color_prevalence: number(p.color_prevalence),
        })
    }

    fn read_taskbar_registry(&self) -> Result<Vec<u8>, String> {
        tt_shell::system::read_stuck_rects()
    }

    fn accent_color(&self) -> Option<String> {
        tt_shell::system::accent_color()
    }

    fn accent_palette(&self) -> Vec<(String, [u8; 3])> {
        tt_shell::system::accent_palette()
            .into_iter()
            .map(|(name, rgb)| (name.to_owned(), rgb))
            .collect()
    }

    /// `nativeTheme.themeSource`: for the windows (phase 5c).
    fn set_native_theme(&self, _theme: &str) {}

    /// `enableStartup` / `disableStartup`: the value runs this executable.
    fn set_run_at_login(&self, value_name: &str, enabled: bool) -> Result<(), String> {
        let command = format!("\"{}\"", self.exe.display());
        tt_shell::system::set_run_key(value_name, enabled.then_some(command.as_str()))
    }

    fn set_startup_task(&self, enabled: bool) -> Result<(), String> {
        let ok = if enabled {
            tt_windows_utils::app_startup::enable()
        } else {
            tt_windows_utils::app_startup::disable()
        };
        if ok {
            Ok(())
        } else {
            Err("The startup task couldn't be changed".into())
        }
    }

    /// The `portable` feature's build (plan 13.1).
    fn is_portable(&self) -> bool {
        crate::variant::Variant::current() == crate::variant::Variant::Portable
    }

    fn http_get(&self, url: &str) -> LocalBoxFuture<'static, Result<HttpResponse, String>> {
        let url = url.to_owned();
        async move {
            let response = net::get_async(url).await?;
            Ok(HttpResponse {
                status: response.status,
                body: response.text(),
            })
        }
        .boxed_local()
    }

    fn http_post_json(
        &self,
        url: &str,
        body: &serde_json::Value,
    ) -> LocalBoxFuture<'static, Result<u16, String>> {
        net::post_json_async(url.to_owned(), body.to_string()).boxed_local()
    }

    fn download(
        &self,
        url: &str,
        path: &Path,
        progress: DownloadProgress,
    ) -> LocalBoxFuture<'static, Result<u64, String>> {
        net::download_async(url.to_owned(), path.to_owned(), move |written| {
            progress(written)
        })
        .boxed_local()
    }

    fn run_installer(&self, path: &Path) -> Result<(), String> {
        authenticode::check_installer(path, &self.exe)?;
        desktop::start_detached(path)
    }

    fn os_release(&self) -> String {
        desktop::os_release()
    }

    fn quit(&self) {
        self.quit.notify_one();
    }

    fn save_file_dialog(
        &self,
        title: &str,
        default_path: &Path,
    ) -> LocalBoxFuture<'static, Option<PathBuf>> {
        desktop::save_file_dialog(title.to_owned(), default_path.to_owned()).boxed_local()
    }

    fn desktop_dir(&self) -> Option<PathBuf> {
        desktop::desktop_dir()
    }
}

/// Yoctopuce sensors still report unavailable.
impl AutomationPlatform for AppPlatform {
    fn utc_offset_minutes(&self, epoch_ms: f64) -> i64 {
        win::utc_offset_minutes(epoch_ms)
    }

    fn system_idle_seconds(&self) -> f64 {
        win::system_idle_seconds()
    }

    fn foreground_window_fullscreen(&self) -> Result<bool, String> {
        tt_windows_utils::window_utils::foreground_window_fullscreen()
    }

    /// From the watcher's cache, so the once-a-second ask never waits.
    fn media_playback_status(&self) -> Result<String, String> {
        let mut media = self.media.borrow_mut();
        let watcher = media.get_or_insert_with(tt_windows_utils::media_status::MediaWatcher::start);
        match watcher {
            Ok(watcher) => watcher.playback_status(),
            Err(e) => Err(e.clone()),
        }
    }

    /// Each change goes to the core as [`CoreEvent::ActiveWindow`], with
    /// this subscription's id so a report from an older one is dropped.
    fn start_focus_tracking(&self) -> u64 {
        let id = self.last_focus_id.get() + 1;
        self.last_focus_id.set(id);
        let events = self.events.clone();
        let subscribed = tt_active_window::subscribe(move |window| {
            let window = window.map(|w| {
                serde_json::json!({
                    "title": w.title,
                    "application": w.application,
                    "path": w.path,
                    "pid": w.pid,
                })
            });
            let _ = events.send(CoreEvent::ActiveWindow { id, window });
        });
        match subscribed {
            Ok(subscription) => {
                if let Some((_, old)) = self.focus.borrow_mut().replace((id, subscription)) {
                    old.stop();
                }
                id
            }
            Err(e) => {
                log::error!("Couldn't start focus tracking: {e}");
                0
            }
        }
    }

    fn stop_focus_tracking(&self, id: u64) {
        let current = self.focus.borrow().as_ref().map(|(i, _)| *i);
        if current == Some(id)
            && let Some((_, subscription)) = self.focus.borrow_mut().take()
        {
            subscription.stop();
        }
    }

    fn ambient_light_sensors(&self) -> Result<Js, String> {
        let sensors = tt_ambient_sensor::get_ambient_light_sensors()?;
        let list = sensors
            .into_iter()
            .map(|s| {
                serde_json::json!({
                    "id": s.id,
                    "name": s.name,
                    "state": s.state,
                    "currentLux": s.current_lux,
                })
            })
            .collect();
        Ok(Js::from_json(&serde_json::Value::Array(list)))
    }

    fn ambient_light_lux(&self) -> Result<Js, String> {
        Ok(tt_ambient_sensor::get_lux_value()?.map_or(Js::Null, Js::Num))
    }

    fn unregister_all_hotkeys(&self) {
        self.shell.unregister_all_hotkeys();
    }

    fn register_hotkey(&self, accelerator: &Accelerator, token: usize) -> bool {
        self.shell
            .register_hotkey(token, accelerator.modifiers, accelerator.vk)
    }

    /// Raw input goes to the helper window, which always exists.
    fn has_panel_window(&self) -> bool {
        self.ui.panel.has_window()
    }

    fn panel_window_focused(&self) -> bool {
        self.ui.panel.focused()
    }

    fn hotkey_overlay_show(&self, monitor_count: usize, overlay_type: &str) -> bool {
        if !self.ui.panel.has_window() {
            return false;
        }
        self.ui.send(UiCommand::ShowOverlay {
            monitor_count,
            overlay_type: overlay_type.to_owned(),
        });
        true
    }

    fn hotkey_overlay_hide(&self) {
        self.ui.send(UiCommand::HideOverlay);
    }

    fn send_to_settings_window(&self, channel: &str, data: &Js) {
        self.ui.send(UiCommand::SettingsEvent {
            channel: channel.to_owned(),
            data: data.to_json().unwrap_or_default(),
        });
    }

    fn settings_window_focused(&self) -> bool {
        self.ui.panel.settings_focused()
    }

    /// Dropped: the composition material replaces the fake Mica's
    /// wallpaper copy (plan section 7.3).
    fn send_mica_wallpaper(&self) {}

    fn has_raw_input_window(&self) -> bool {
        true
    }

    fn register_brightness_keys(&self) -> Result<bool, String> {
        Ok(self.shell.register_brightness_keys())
    }

    fn unregister_brightness_keys(&self) -> Result<(), String> {
        self.shell.unregister_brightness_keys();
        Ok(())
    }

    /// The core logs and only calls this when the state changes.
    fn pause_mouse_events(&self, paused: bool) {
        if let Some(hook) = self.mouse_hook.borrow().as_ref() {
            if paused {
                hook.pause();
            } else {
                hook.resume();
            }
        }
    }

    fn is_appx(&self) -> bool {
        tt_windows_utils::app_startup::is_packaged()
    }

    fn fetch_geolocation(&self) -> LocalBoxFuture<'static, Result<GeoResponse, String>> {
        async {
            let response = net::get_async("https://geo.twinkletray.com/".into()).await?;
            Ok(GeoResponse {
                status: response.status,
                lat: response.header("X-Geo-Lat").map(str::to_owned),
                long: response.header("X-Geo-Long").map(str::to_owned),
            })
        }
        .boxed_local()
    }
}

impl EventsPlatform for AppPlatform {
    fn start_udp_server(
        &self,
        port: f64,
        remote: bool,
        handler: ClientMessageHandler,
    ) -> Result<u16, String> {
        let handler: udp::UdpHandler = Rc::new(move |message, from| {
            let reply = handler(message, Some(from));
            async move { reply.await.unwrap_or_else(|| "undefined".into()) }.boxed_local()
        });
        let server = udp::UdpServer::start(port, remote, handler).map_err(|e| e.to_string())?;
        let bound = server.port();
        *self.udp.borrow_mut() = Some(server);
        Ok(bound)
    }

    fn stop_udp_server(&self) {
        if let Some(server) = self.udp.borrow_mut().take() {
            server.stop();
        }
    }

    fn new_uuid(&self) -> Option<String> {
        Some(win::new_uuid())
    }

    fn recreate_tray(&self) {
        self.shell.recreate_tray();
    }

    fn panel_visible(&self) -> bool {
        self.ui.panel.state() == PanelState::Visible
    }

    fn panel_state(&self) -> PanelState {
        self.ui.panel.state()
    }

    /// `toggleTray`. The overlay half is `hotkey_overlay_show`. Opening the
    /// flyout with `do_refresh` runs the core's refresh first, as the
    /// JavaScript did before showing it.
    fn toggle_tray(&self, do_refresh: bool, is_overlay: bool) {
        if is_overlay {
            return;
        }
        if do_refresh && self.ui.panel.state() != PanelState::Visible {
            let _ = self.events.send(CoreEvent::TrayRefresh);
        }
        self.ui.send(UiCommand::Toggle);
    }

    fn restart_panel(&self, show: bool) {
        self.ui.send(UiCommand::RestartPanel { show });
    }

    fn open_settings_window(&self) {
        let _ = self.events.send(CoreEvent::OpenSettings);
    }

    /// `addEventListeners`' display-change listener (`win32-displayconfig`).
    /// Like the Node module, it reports once at start, which the core skips
    /// as the first display change.
    fn event_listeners_added(&self) {
        if self.display_listener.borrow().is_some() {
            return;
        }
        let events = self.events.clone();
        match tt_displayconfig::DisplayChangeListener::start(move |change| {
            if let Err(e) = &change {
                log::info!("Display change listener: {e:?}");
            }
            let _ = events.send(CoreEvent::DisplayConfigChanged);
        }) {
            Ok(listener) => *self.display_listener.borrow_mut() = Some(listener),
            Err(e) => log::error!("Couldn't listen for display changes: {e:?}"),
        }
    }
}
