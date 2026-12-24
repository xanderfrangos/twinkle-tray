//! Start-up and quit. Port of `app.on("ready")`, `before-quit` and `quit`
//! in `src/electron.js` (lines 310–316 and 4764–4833).
//!
//! Port: the windows the JavaScript creates at start-up (intro, panel) are
//! the shell's (phase 5).

use crate::app::App;
use log::info;
use std::rc::Rc;
use tt_jsval::obj;

impl App {
    /// `app.on("ready")`: find out whether WMI works, start the worker, and
    /// once it's ready, refresh and start the automation.
    pub async fn on_ready(&self) {
        // The JavaScript starts the idle check when electron.js loads
        self.start_idle_monitor();
        self.get_theme_registry();
        self.get_localization();
        self.st().app_ready = true;

        self.do_wmi_bridge_test().await;
        // Windows may already say the user is away, so the monitors may be
        // off. The power event handler starts the process when the screens
        // wake, and the startup steps below run once it's ready.
        if self.start_monitor_thread(false).is_none() && self.st().is_windows_user_idle {
            info!("Displays are off. Starting the monitor thread when they wake.");
            self.st().monitor_thread_start_deferred = true;
        }
        let me = Rc::downgrade(&self.rc());
        self.monitors_thread_once("ready", move |_| {
            if let Some(app) = me.upgrade() {
                app.spawn(|app| async move { app.after_first_ready().await });
            }
        });
    }

    /// The `monitorsThread.once("ready")` handler of start-up.
    async fn after_first_ready(&self) {
        let name = self.translate("GENERIC_DISPLAY_SINGLE");
        self.monitors_thread_send(obj([
            ("type", "localization".into()),
            (
                "localization",
                obj([("GENERIC_DISPLAY_SINGLE", name.into())]),
            ),
        ]));

        self.st().is_refreshing = false;
        let linked = self.has_enabled_linked_features();
        self.refresh_monitors(true, true, false, linked, false, None)
            .await;

        let settings = self.settings();
        if settings.get("brightnessAtStartup").truthy() {
            self.set_known_brightness(false, false, 1.0);
        }
        if settings.get("checkTimeAtStartup").truthy() {
            self.st().last_time_event = None;
            self.set_timeout(3500.0, |app| app.handle_background_update(true));
        }
        self.restart_background_update();

        // Set startup grace period to prevent delayed handlers from
        // overwriting current brightness
        self.st().is_startup_grace_period = true;
        self.set_timeout(30000.0, |app| {
            app.st().is_startup_grace_period = false;
            info!("Startup grace period ended");
        });

        self.set_timeout(5000.0, |app| app.add_event_listeners());
    }

    /// `app.on('before-quit')`.
    pub fn before_quit(&self) {
        let mut s = self.st();
        s.is_app_quitting = true;
        if let Some(timer) = s.monitor_inventory_recovery_timer.take() {
            timer.clear();
        }
    }

    /// `app.on('quit')`: hand back the gamma ramps, and save settings that
    /// were still waiting for their debounce (fix, plan section 11).
    pub fn on_quit(&self) {
        self.restore_gamma_ramps_on_quit();
        if self.st().write_settings_timeout.is_some() {
            self.save_settings_now();
        }
    }
}
