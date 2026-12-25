//! Hardware, power and session events. Port of `src/electron.js`: the
//! `WM_POWERBROADCAST`, `WM_DISPLAYCHANGE` and `WM_SYSCOMMAND` hooks
//! (4137–4220), `addEventListeners`, `handleMonitorChange`,
//! `clearRecentlyWokeUpLater`, `powerMonitor.on("resume")`,
//! `handleMetricsChange` and the `suspend`, `lock-screen` and
//! `unlock-screen` handlers (5523–5797).
//!
//! The platform watches Windows and hands each event to
//! [`App::handle_system_event`]; what happens next is here, with every
//! debounce and guard of the JavaScript. The outside interfaces (command
//! line, pipe, UDP) are in [`crate::interfaces`], the windows' messages in
//! [`crate::channels`].
//!
//! The theme listeners are [`App::theme_changed`] (`crate::theme`), the
//! mouse hook is in [`crate::tray`]. The core calls
//! [`EventsPlatform::event_listeners_added`] where `addEventListeners`
//! attached the display listeners.

use crate::app::App;
use crate::displays::BadDisplayBlock;
use crate::rt::{Timeout, wait};
use futures::future::LocalBoxFuture;
use log::info;
use std::cell::Cell;
use std::net::SocketAddr;
use std::rc::Rc;
use tt_jsval::Js;

/// The events part of `electron.js`'s module-level variables.
#[derive(Default)]
pub struct EventsState {
    /// `skipFirstMonChange`: the first display-change event after start-up
    /// has been seen (and ignored).
    pub skip_first_mon_change: bool,
    /// `handleChangeTimeout1`: the pending `handleMetricsChange` work. It
    /// stays set after the timer fires, until the work ends. The presence
    /// handler's clear empties it (a fix, plan section 11).
    pub handle_change_timeout1: Option<Timeout>,
    /// `handleChangeTimeout2`: the pending `handleMonitorChange` work, with
    /// the same lifetime rules.
    pub handle_change_timeout2: Option<Timeout>,
    /// `recentlyWokeUpTimeout`.
    pub recently_woke_up_timeout: Option<Timeout>,
    /// `resumeRecoveryInProgress`.
    pub resume_recovery_in_progress: bool,
    /// `resumeRecoveryHandled`: the post-resume refresh actually completed.
    pub resume_recovery_handled: bool,
    /// `addEventListeners` has run: display-change and metrics-change
    /// notifications from `win32-displayconfig` and Electron's `screen`
    /// are only listened to from then on (5 s after start-up).
    pub listeners_attached: bool,
    /// `udp.server`: the UDP command server is running.
    pub udp_server: bool,
}

/// Something Windows reported, as the platform hands it to
/// [`App::handle_system_event`].
#[derive(Debug, Clone, PartialEq)]
pub enum SystemEvent {
    /// `win32-displayconfig`'s `addDisplayChangeListener` callback.
    DisplayConfigChanged,
    /// Electron's `screen` `display-added`.
    DisplayAdded,
    /// Electron's `screen` `display-removed`.
    DisplayRemoved,
    /// Electron's `screen` `display-metrics-changed`.
    DisplayMetricsChanged,
    /// `WM_DISPLAYCHANGE` (126) on the flyout's window.
    WmDisplayChange,
    /// `WM_POWERBROADCAST` with `PBT_POWERSETTINGCHANGE` (32787), decoded
    /// as `PowerEvents.getPowerSetting` does: the setting's name (such as
    /// `GUID_SESSION_USER_PRESENCE`, `""` when unknown), its GUID, and its
    /// data as a number (the first DWORD of `POWERBROADCAST_SETTING.Data`).
    /// Other `WM_POWERBROADCAST` messages aren't passed on.
    PowerSettingChange {
        name: String,
        guid: String,
        data: f64,
    },
    /// `WM_SYSCOMMAND` with `SC_MONITORPOWER` (61808); `state` is the
    /// `lParam` (2: the display is being shut off).
    MonitorPower { state: i64 },
    /// `powerMonitor` `suspend`.
    Suspend,
    /// `powerMonitor` `resume`.
    Resume,
    /// `powerMonitor` `lock-screen`.
    LockScreen,
    /// `powerMonitor` `unlock-screen`.
    UnlockScreen,
}

/// `handleClientMessage` as a transport calls it: the message text and, for
/// UDP, the sender (`None` for the named pipe). Resolves to the reply, or
/// `None` where the JavaScript resolved `undefined`; the transport must then
/// send the text `undefined`, as `` `${response}` `` did.
pub type ClientMessageHandler =
    Rc<dyn Fn(String, Option<SocketAddr>) -> LocalBoxFuture<'static, Option<String>>>;

/// `panelState` in `electron.js`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelState {
    #[default]
    Hidden,
    Visible,
    Overlay,
}

/// What events and interfaces need from Windows and the windows: the UDP
/// server, the tray and flyout hooks, relaunching. Implemented by tt-app
/// (UDP, relaunch, UUIDs) and tt-shell (the tray and windows, phase 5).
/// Every method with a default body is something a host without that
/// service can do without.
pub trait EventsPlatform {
    /// `udp.start(port)`'s socket work (`electron.js` 6588): bind a UDP
    /// socket to the first free port of `port`, `port + 13137`,
    /// `port + 1603` (whole numbers from 1 to 65535 only), on 127.0.0.1, or
    /// on every address when `remote` (`udpRemote`) is set. Hand each
    /// datagram to `handler` with the sender's address and send its reply
    /// back to the sender (`undefined` for `None`). Returns the port bound
    /// (`udpPortActive`), or why none could be. tt-app's `UdpServer::start`.
    fn start_udp_server(
        &self,
        _port: f64,
        _remote: bool,
        _handler: ClientMessageHandler,
    ) -> Result<u16, String> {
        Err("UDP isn't available".into())
    }

    /// `udp.stop()`: close the UDP server.
    fn stop_udp_server(&self) {}

    /// A new random UUID (`crypto.randomUUID()`), for the defaults that
    /// `reset-settings` restores (`udpKey`, `uuid`).
    fn new_uuid(&self) -> Option<String> {
        None
    }

    /// `app.relaunch(); app.exit()` for `restartOnWake`: start a new copy
    /// of the app with the same arguments and end this one (the quit
    /// handlers run, so the tray icon is removed). Returns false if it
    /// can't, and the core then recovers from the resume itself.
    fn relaunch(&self) -> bool {
        false
    }

    /// `recreateTray()` (`electron.js` 4874): remove and re-add the tray
    /// icon (the `recreateTray` setting, after hardware changes and resume).
    fn recreate_tray(&self) {}

    /// `restartPanel(show)` (`electron.js` 4266): destroy and re-create the
    /// flyout window, showing it if `show`.
    fn restart_panel(&self, _show: bool) {}

    /// `panelSize.visible`: the flyout is on screen (shown, not hidden).
    fn panel_visible(&self) -> bool {
        false
    }

    /// `panelState`: hidden, visible, or showing the hotkey overlay.
    fn panel_state(&self) -> PanelState {
        PanelState::Hidden
    }

    /// `toggleTray(doRefresh, isOverlay)` (`electron.js` 5062): show or
    /// hide the flyout. Its core half is the platform's to call when it
    /// shows the flyout with `do_refresh` and not as an overlay:
    /// `app.toggle_tray_refresh()` (an eager update, which clears a stale
    /// sliders lock, the theme, the settings, the accent colours and the
    /// update notice).
    fn toggle_tray(&self, _do_refresh: bool, _is_overlay: bool) {}

    /// `createSettings()`: open the settings window, or bring it forward.
    fn open_settings_window(&self) {}

    /// The platform's half of `addEventListeners` (`electron.js` 5537), 5 s
    /// after start-up. Display notifications go to
    /// [`App::handle_system_event`] and theme notifications to
    /// `App::theme_changed` from start-up on; the core ignores the ones
    /// `addEventListeners` attached until then. The core starts the mouse
    /// hook itself (`App::enable_mouse_events`), paused.
    fn event_listeners_added(&self) {}
}

impl App {
    /// The platform's event services, if it has them.
    pub fn events_platform(&self) -> Option<&dyn EventsPlatform> {
        self.platform.events()
    }

    /// Hand an event from Windows to its handler.
    pub fn handle_system_event(&self, event: SystemEvent) {
        let settings = self.settings();
        // The notifications `addEventListeners` subscribes to arrive only
        // once it has run
        let attached = self.st().events.listeners_attached;
        match event {
            SystemEvent::DisplayConfigChanged => {
                if attached && settings.get("useWin32Event").truthy() {
                    self.handle_monitor_change("win32");
                }
            }
            SystemEvent::DisplayAdded => {
                if attached && settings.get("useElectronEvents").truthy() {
                    self.handle_monitor_change("display-added");
                }
            }
            SystemEvent::DisplayRemoved => {
                if attached && settings.get("useElectronEvents").truthy() {
                    self.handle_monitor_change("display-removed");
                }
            }
            SystemEvent::DisplayMetricsChanged => {
                if attached && settings.get("useElectronEvents").truthy() {
                    self.handle_metrics_change("display-metrics-changed");
                }
            }
            SystemEvent::WmDisplayChange => {
                if settings.get("useWmDisplayChangeEvent").truthy()
                    && !settings.get("disablePowerNotifications").truthy()
                {
                    self.handle_metrics_change("wm_displaychange");
                }
            }
            SystemEvent::PowerSettingChange { name, guid, data } => {
                self.handle_power_setting_change(&name, &guid, data);
            }
            SystemEvent::MonitorPower { state } => self.handle_monitor_power(state),
            SystemEvent::Suspend => self.on_suspend(),
            SystemEvent::Resume => self.spawn(|app| async move { app.on_resume().await }),
            SystemEvent::LockScreen => self.on_lock_screen(),
            SystemEvent::UnlockScreen => self.on_unlock_screen(),
        }
    }

    /// The `WM_POWERBROADCAST` hook (`PBT_POWERSETTINGCHANGE`): user
    /// presence and the internal panel's brightness.
    pub fn handle_power_setting_change(&self, name: &str, guid: &str, data: f64) {
        let settings = self.settings();
        if settings.get("disablePowerNotifications").truthy() {
            return;
        }
        if !name.is_empty() || !guid.is_empty() {
            let label = if name.is_empty() { guid } else { name };
            info!("Event: {label} ({})", Js::Num(data).to_js_string());
        }

        match name {
            "GUID_SESSION_USER_PRESENCE" => {
                if !settings.get("useGuidPresenceEvent").truthy() {
                    return;
                }
                if data == 2.0 {
                    // Idle
                    let mut s = self.st();
                    if !s.is_windows_user_idle {
                        info!("Displays have gone to sleep.");
                        // If we were about to do a hardware event, stop.
                        // Fix (plan section 11): the JavaScript cleared the
                        // timers but kept them set, so they still counted as
                        // pending and later metrics changes skipped their
                        // re-apply.
                        if let Some(timer) = s.events.handle_change_timeout1.take() {
                            timer.clear();
                        }
                        if let Some(timer) = s.events.handle_change_timeout2.take() {
                            timer.clear();
                        }
                    }
                    s.is_windows_user_idle = true;
                } else if data == 0.0 {
                    // Active
                    if !self.st().is_windows_user_idle {
                        return;
                    }
                    self.st().is_windows_user_idle = false;
                    info!("Displays have woken up.");
                    if self.st().monitor_thread_start_deferred {
                        self.start_monitor_thread(false);
                    }
                    self.st().recently_woke_up = true;
                    self.handle_metrics_change("GUID_SESSION_USER_PRESENCE");
                    if !self.st().events.resume_recovery_in_progress {
                        self.clear_recently_woke_up_later();
                    }
                }
            }
            // "Turn off my screen after" (GUID_VIDEO_POWERDOWN_TIMEOUT) and
            // "Make my device sleep after" (GUID_STANDBY_TIMEOUT) are only logged
            "GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS" => {
                // Internal display brightness change
                if !settings.get("useGuidBrightnessEvent").truthy() {
                    return;
                }
                if self.st().ignore_brightness_event {
                    return;
                }
                let monitors = self.monitors();
                for key in monitors.keys() {
                    let monitor = monitors.get(&key);
                    // The slider drives the ramp on these, so the backlight
                    // isn't its value
                    if monitor.get("type").strict_eq(&Js::from("wmi"))
                        && !self.uses_gamma_slider(&monitor)
                    {
                        let normalized = crate::brightness::normalize_js(
                            data,
                            true,
                            &monitor.get("min"),
                            &monitor.get("max"),
                            &monitor.get("calibration"),
                        );
                        monitor.put("brightness", normalized);
                        monitor.put("brightnessRaw", data);

                        // Map hardware back into the extended slider range
                        if self.uses_extended_minimum(&monitor) {
                            self.release_extended_minimum_ramp(&monitor, normalized);
                            monitor.put(
                                "brightness",
                                self.get_extended_minimum_level(&monitor, normalized),
                            );
                        }
                    }
                }
                self.set_tray_percent();
                self.send_to_all_windows("monitors-updated", &self.monitors());
            }
            _ => {}
        }
    }

    /// The `WM_SYSCOMMAND` hook: `SC_MONITORPOWER` is only logged.
    pub fn handle_monitor_power(&self, state: i64) {
        let settings = self.settings();
        if !settings.get("useScMonitorPowerEvent").truthy()
            || settings.get("disablePowerNotifications").truthy()
        {
            return;
        }
        if state == 2 {
            // 2 = Display is being shut off
            info!("Event: SC_MONITORPOWER");
        }
    }

    /// `addEventListeners()`, 5 s after start-up.
    pub fn add_event_listeners(&self) {
        self.st().events.listeners_attached = true;
        if let Some(platform) = self.events_platform() {
            platform.event_listeners_added();
        }

        self.enable_mouse_events();
        // Disable mouse events at startup
        self.pause_mouse_events(true);

        self.light_sensor_start();
    }

    /// `handleMonitorChange(t)`: a display was added, removed or changed.
    /// Re-apply brightness `hardwareRestoreSeconds` (default 5) after the
    /// last such event.
    pub fn handle_monitor_change(&self, t: &str) {
        info!("Event: handleMonitorChange ({t})");

        // Skip event that happens at startup
        if !self.st().events.skip_first_mon_change {
            self.st().events.skip_first_mon_change = true;
            return;
        }

        if self.st().events.resume_recovery_in_progress {
            info!("Resume recovery is already handling {t}.");
            return;
        }

        info!("Hardware change detected.");

        let block = self.block_bad_displays("handleMonitorChange");

        // Defer actions for a moment just in case of repeat events
        if let Some(timer) = self.st().events.handle_change_timeout2.take() {
            timer.clear();
        }
        let delay = self.restore_seconds_ms("hardwareRestoreSeconds", 5.0);
        let own_id = Rc::new(Cell::new(0));
        let id = own_id.clone();
        let timer = self.set_timeout(delay, move |app| {
            app.spawn(move |app| async move {
                let settings = app.settings();
                if app.reload_tray_setting()
                    && let Some(platform) = app.events_platform()
                {
                    platform.recreate_tray();
                }

                // Reset all known displays
                let linked = app.has_enabled_linked_features();
                app.refresh_monitors(true, false, false, linked, false, None)
                    .await;

                // During startup grace period, use current monitor
                // brightness instead of saved profile. This prevents
                // overwriting brightness that was manually set before
                // shutdown.
                if !settings.get("disableAutoApply").truthy() {
                    let grace = app.st().is_startup_grace_period;
                    app.set_known_brightness(grace, false, 1.0);
                }
                app.handle_background_update(true); // Apply Time Of Day Adjustments

                // If displays not shown, refresh mainWindow
                if app.reload_flyout_setting()
                    && !app.panel_visible()
                    && let Some(platform) = app.events_platform()
                {
                    platform.restart_panel(false);
                }

                // Fix (plan section 11): only if a newer event didn't
                // replace this timer while the refresh ran
                let mut s = app.st();
                if s.events.handle_change_timeout2.as_ref().map(Timeout::id) == Some(id.get()) {
                    s.events.handle_change_timeout2 = None;
                }
            });
        });
        own_id.set(timer.id());
        self.st().events.handle_change_timeout2 = Some(timer);

        self.set_timeout(delay, move |app| {
            app.spawn(|app| async move {
                app.release_bad_display_block(&block).await;
            });
        });
    }

    /// `clearRecentlyWokeUpLater()`: "recently woke" lasts 15 s.
    pub fn clear_recently_woke_up_later(&self) {
        if let Some(timer) = self.st().events.recently_woke_up_timeout.take() {
            timer.clear();
        }
        let timer = self.set_timeout(15000.0, |app| {
            let mut s = app.st();
            s.recently_woke_up = false;
            s.events.resume_recovery_handled = false;
            s.events.recently_woke_up_timeout = None;
        });
        self.st().events.recently_woke_up_timeout = Some(timer);
    }

    /// `powerMonitor.on("resume")`: restart the worker, give Windows
    /// `wakeRestoreSeconds` (default 8) to wake up, then refresh and
    /// re-apply.
    pub async fn on_resume(&self) {
        info!("Resuming......");
        {
            let mut s = self.st();
            s.recently_woke_up = true;
            s.events.resume_recovery_in_progress = true;
            s.events.resume_recovery_handled = false;
            if let Some(timer) = s.events.recently_woke_up_timeout.take() {
                timer.clear();
            }
            if let Some(timer) = s.events.handle_change_timeout1.take() {
                timer.clear();
            }
            if let Some(timer) = s.events.handle_change_timeout2.take() {
                timer.clear();
            }
        }
        let mut block = Some(self.block_bad_displays("powerMonitor:resume"));
        self.set_recently_interacted(false);

        if self.settings().get("restartOnWake").truthy() {
            // The quit handler cleans up the tray icon if it exists.
            if self.events_platform().is_some_and(|p| p.relaunch()) {
                return;
            }
            // Port: Electron could always relaunch. A host that can't
            // recovers as if the setting were off.
            info!("Couldn't relaunch after resume. Recovering instead.");
        }

        if let Err(error) = self.recover_after_resume(&mut block).await {
            if let Some(block) = block.take() {
                self.spawn(|app| async move {
                    app.release_bad_display_block(&block).await;
                });
            }
            log::error!("Couldn't restore monitor thread after resume. {error}");
        }

        // Native sensor handles and external sensor connections may not
        // survive sleep. Reconnect even when monitor thread recovery failed;
        // the sensors don't depend on it.
        self.light_sensor_resume().await;
        self.st().events.resume_recovery_in_progress = false;
        self.clear_recently_woke_up_later();
    }

    /// The `try` block of the resume handler.
    async fn recover_after_resume(
        &self,
        block: &mut Option<BadDisplayBlock>,
    ) -> Result<(), String> {
        self.stop_monitor_thread().wait().await?;
        // If a concurrent recovery path (e.g. the thread's own error
        // handler) already started a replacement, adopt it instead of
        // treating the start as a failure.
        let thread = self
            .start_monitor_thread(true)
            .or_else(|| self.st().monitors_thread_real.clone())
            .ok_or("Monitor thread could not be restarted after resume.")?;
        self.wait_for_monitor_thread_ready(Some(thread)).await?;

        // Give Windows a few seconds to... you know... wake up.
        wait(self.restore_seconds_ms("wakeRestoreSeconds", 8.0)).await;
        if let Some(block) = block.take() {
            self.spawn(|app| async move {
                app.release_bad_display_block(&block).await;
            });
        }

        // A replacement worker always needs an initial inventory before it
        // can service brightness/VCP requests, even when automatic refresh
        // behavior has been disabled by the user. Hardware events are
        // dropped while recovery is in progress, so don't let panel
        // interactions (which keep extending pausedMonitorUpdates) stall it
        // indefinitely.
        let refresh_wait_deadline = self.now() + 30000.0;
        loop {
            let busy = {
                let s = self.st();
                s.is_refreshing || s.paused_monitor_updates.is_some()
            };
            if !(busy && self.now() < refresh_wait_deadline) {
                break;
            }
            wait(50.0).await;
        }
        let refresh_requested = self.now();
        let linked = self.has_enabled_linked_features();
        self.refresh_monitors(true, true, true, linked, false, None)
            .await;

        let settings = self.settings();
        if !settings.get("disableAutoRefresh").truthy() {
            let recently_interacted = self.st().has_recently_interacted.is_some();
            if !settings.get("disableAutoApply").truthy() && !recently_interacted {
                self.set_known_brightness(false, false, 1.0);
            }
            if let Some(platform) = self.events_platform() {
                if self.reload_tray_setting() {
                    platform.recreate_tray();
                }
                // Fix (plan section 11): this read `recreateFlyout`, which
                // the settings window never sets; it now reads
                // `reloadFlyout`, as the hardware-change path does.
                if self.reload_flyout_setting() && !platform.panel_visible() {
                    platform.restart_panel(false);
                }
            }

            // Check if time adjustments should apply
            self.apply_current_adjustment_event(true, false);
        }

        // refreshMonitors returns silently when it can't run (thread died,
        // another refresh in flight, updates paused). Only mark recovery as
        // handled when the inventory actually completed, so unlock-screen
        // can still trigger a refresh otherwise.
        let mut s = self.st();
        s.events.resume_recovery_handled = s.last_completed_refresh >= refresh_requested;
        Ok(())
    }

    /// `handleMetricsChange(type)`: a display's resolution, scale or power
    /// changed. Re-apply brightness `idleRestoreSeconds` (default 7) after
    /// the last such event.
    pub fn handle_metrics_change(&self, kind: &str) {
        info!("Event: handleMetricsChange ({kind})");

        if self.st().events.resume_recovery_in_progress {
            info!("Resume recovery is already handling {kind}.");
            return;
        }

        let block = self.block_bad_displays("handleMetricsChange");

        // Defer actions for a moment just in case of repeat events
        if let Some(timer) = self.st().events.handle_change_timeout1.take() {
            timer.clear();
        }
        let delay = self.restore_seconds_ms("idleRestoreSeconds", 7.0);
        let own_id = Rc::new(Cell::new(0));
        let id = own_id.clone();
        let timer = self.set_timeout(delay, move |app| {
            app.spawn(move |app| async move {
                // if handleMonitorChange is going to run, we don't need to do anything
                if app.st().events.handle_change_timeout2.is_some() {
                    return;
                }

                // Do a quick check to ensure handles are all good
                let linked = app.has_enabled_linked_features();
                app.refresh_monitors(true, false, false, linked, false, None)
                    .await;

                // During startup grace period, use current monitor
                // brightness instead of saved profile. This prevents
                // overwriting brightness that was manually set before
                // shutdown.
                let recently_interacted = app.st().has_recently_interacted.is_some();
                if !app.settings().get("disableAutoApply").truthy() && !recently_interacted {
                    let grace = app.st().is_startup_grace_period;
                    app.set_known_brightness(grace, false, 1.0);
                }
                app.handle_background_update(true); // Apply Time Of Day Adjustments

                // Fix (plan section 11): as in handleMonitorChange
                let mut s = app.st();
                if s.events.handle_change_timeout1.as_ref().map(Timeout::id) == Some(id.get()) {
                    s.events.handle_change_timeout1 = None;
                }
            });
        });
        own_id.set(timer.id());
        self.st().events.handle_change_timeout1 = Some(timer);

        // Fix (plan section 11): the block defaulted to 3 s against the
        // debounce's 7 s, so it was gone before the re-apply it was for. It
        // now lasts as long as the debounce, as in handleMonitorChange.
        self.set_timeout(delay, move |app| {
            app.spawn(|app| async move {
                app.release_bad_display_block(&block).await;
            });
        });
    }

    /// `powerMonitor.on("suspend")`.
    pub fn on_suspend(&self) {
        info!("Event: suspend");
        let mut s = self.st();
        s.recently_woke_up = true;
        s.events.resume_recovery_handled = false;
        if let Some(timer) = s.events.recently_woke_up_timeout.take() {
            timer.clear();
        }
    }

    /// `powerMonitor.on("lock-screen")`.
    pub fn on_lock_screen(&self) {
        info!("Event: lock-screen");
        if self.settings().get("disableOnLockScreen").truthy() {
            let mut s = self.st();
            s.recently_woke_up = true;
            s.events.resume_recovery_handled = false;
        }
    }

    /// `powerMonitor.on("unlock-screen")`: refresh unless the resume
    /// recovery already did.
    pub fn on_unlock_screen(&self) {
        info!("Event: unlock-screen");
        if !self.st().recently_woke_up {
            return;
        }
        let (in_progress, handled) = {
            let s = self.st();
            (
                s.events.resume_recovery_in_progress,
                s.events.resume_recovery_handled,
            )
        };
        if in_progress {
            info!("Resume recovery is already handling unlock-screen.");
            return;
        }
        if !handled && !self.settings().get("disableAutoRefresh").truthy() {
            self.handle_metrics_change("unlock-screen");
        }
        self.clear_recently_woke_up_later();
    }

    /// `parseInt(settings[key] || fallback) * 1000`.
    fn restore_seconds_ms(&self, key: &str, fallback: f64) -> f64 {
        let value = self.settings().get(key);
        let value = if value.truthy() {
            value
        } else {
            Js::Num(fallback)
        };
        value.parse_int() * 1000.0
    }

    /// Whether to re-create the flyout after hardware changes and resume.
    fn reload_tray_setting(&self) -> bool {
        let settings = self.settings();
        // Fix (checklist SD20): the Debug page's "Reload tray icon on
        // hardware events" saves `reloadTray`, but this read only
        // `recreateTray` (a default that nothing sets), so the toggle did
        // nothing. Both are read, as for the flyout.
        settings.get("reloadTray").truthy() || settings.get("recreateTray").truthy()
    }

    fn reload_flyout_setting(&self) -> bool {
        let settings = self.settings();
        // Fix (plan section 11): the settings window sets only
        // `reloadFlyout`; `recreateFlyout` (a default that nothing sets) is
        // still honoured for hand-edited files.
        settings.get("reloadFlyout").truthy() || settings.get("recreateFlyout").truthy()
    }

    /// `panelSize.visible`, false without a flyout.
    fn panel_visible(&self) -> bool {
        self.events_platform().is_some_and(|p| p.panel_visible())
    }
}
