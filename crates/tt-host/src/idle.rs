//! Idle detection: dim the displays when the user is away, and restore them
//! on return. Port of `src/electron.js` lines 5797–5935.
//!
//! `isUserIdle` and `isWindowsUserIdle` are `State::is_user_idle` and
//! `State::is_windows_user_idle`, which the rest of the app reads.

use crate::app::App;
use crate::displays::BadDisplayBlock;
use crate::rt::{self, Timeout};
use log::info;
use tt_jsval::Js;

/// The idle part of `electron.js`'s module-level variables.
#[derive(Default)]
pub struct IdleState {
    /// `userIdleDimmed`: the displays were dimmed for idle.
    pub user_idle_dimmed: bool,
    /// `idleMonitorBlock`.
    pub idle_monitor_block: Option<BadDisplayBlock>,
    /// `idleMonitor`: the 5 s check for going idle.
    pub idle_monitor: Option<Timeout>,
    /// `notIdleMonitor`: the 1 s check while idle.
    pub not_idle_monitor: Option<Timeout>,
    /// `lastIdleTime`, in seconds.
    pub last_idle_time: f64,
}

impl App {
    /// `let idleMonitor = setInterval(idleCheckLong, 5000)`.
    ///
    /// Port: the JavaScript starts this when the module loads; the host
    /// starts it once the app exists.
    pub fn start_idle_monitor(&self) {
        let timer = self.set_interval(5000.0, |app| app.idle_check_long());
        if let Some(old) = self.st().automation.idle.idle_monitor.replace(timer) {
            old.clear();
        }
    }

    /// `powerMonitor.getSystemIdleTime()`. Never idle without the service.
    fn system_idle_time(&self) -> f64 {
        self.automation_platform()
            .map_or(0.0, |p| p.system_idle_seconds())
    }

    /// `getIdleSettingValue()`: the idle time setting, in seconds.
    pub fn get_idle_setting_value(&self) -> f64 {
        let settings = self.settings();
        settings.get("detectIdleTimeSeconds").parse_int()
            + settings.get("detectIdleTimeMinutes").to_number() * 60.0
    }

    /// `idleCheckLong()`: every 5 s, start the short check once the user has
    /// been idle long enough (3 minutes when dimming is off, to restore
    /// brightness on return).
    pub fn idle_check_long(&self) {
        if self.st().automation.temp_settings.pause_idle_detection {
            return;
        }
        let idle_time = self.system_idle_time();
        self.st().automation.idle.last_idle_time = idle_time;
        let threshold = if self.settings().get("detectIdleTimeEnabled").truthy() {
            self.get_idle_setting_value()
        } else {
            180.0
        };
        if idle_time >= threshold && self.st().automation.idle.not_idle_monitor.is_none() {
            self.spawn(|app| async move { app.start_idle_check_short().await });
        }
    }

    /// `startIdleCheckShort()`.
    pub async fn start_idle_check_short(&self) {
        self.st().is_user_idle = true;
        self.update_known_displays(true, true);
        rt::tick().await;
        // Port: `preIdleMonitors` was copied from the known displays here,
        // but nothing ever read it.
        info!("Started short idle monitor.");
        let timer = self.set_interval(1000.0, |app| app.idle_check_short());
        if let Some(old) = self.st().automation.idle.not_idle_monitor.replace(timer) {
            old.clear();
        }
    }

    /// `isFocusedWindowFullscreen()`.
    pub fn is_focused_window_fullscreen(&self) -> bool {
        if !self.settings().get("detectIdleCheckFullscreen").truthy() {
            return false;
        }
        let result = self.automation_platform().map_or_else(
            || Err("Not available".to_owned()),
            |p| p.foreground_window_fullscreen(),
        );
        result.unwrap_or_else(|e| {
            info!("{e}");
            false
        })
    }

    /// `isMediaPlaying()`.
    pub fn is_media_playing(&self) -> bool {
        if !self.settings().get("detectIdleMedia").truthy() {
            return false;
        }
        let result = self.automation_platform().map_or_else(
            || Err("Not available".to_owned()),
            |p| p.media_playback_status(),
        );
        match result {
            Ok(status) => status == "playing",
            Err(e) => {
                info!("{e}");
                false
            }
        }
    }

    /// Release a block without waiting for it (`block.release()`).
    fn release_block_later(&self, block: BadDisplayBlock) {
        self.spawn(|app| async move {
            app.release_bad_display_block(&block).await;
        });
    }

    /// `idleCheckShort()`: every second while idle. Dim once the idle time
    /// is reached; on return, restore, and restore again a few seconds
    /// later in case the displays take a moment.
    pub fn idle_check_short(&self) {
        let idle_time = self.system_idle_time();
        let settings = self.settings();
        let detect_enabled = settings.get("detectIdleTimeEnabled").truthy();

        let dimmed = self.st().automation.idle.user_idle_dimmed;
        if !dimmed
            && detect_enabled
            && !settings.get("disableAutoApply").truthy()
            && idle_time >= self.get_idle_setting_value()
            && !self.is_focused_window_fullscreen()
            && !self.is_media_playing()
        {
            info!("User idle. Dimming displays.");
            self.st().automation.idle.user_idle_dimmed = true;
            // Port: the JavaScript kept a released block and released it
            // again here, which only logged a failure.
            let old = self.st().automation.idle.idle_monitor_block.take();
            if let Some(old) = old {
                self.release_block_later(old);
            }
            let block = self.block_bad_displays("idle:start");
            self.st().automation.idle.idle_monitor_block = Some(block);
            let transition_monitors = Js::obj();
            let transition_speed = settings.get("idleTransitionSpeed");
            for monitor in self.monitors().values() {
                if !self.should_skip_display(&monitor, true) {
                    if transition_speed.truthy() {
                        transition_monitors.put(&monitor.get("id").to_js_string(), 0);
                    } else {
                        self.update_brightness(
                            &monitor.get("id"),
                            &Js::Num(0.0),
                            true,
                            &Js::from("brightness"),
                            true,
                            false,
                        );
                    }
                }
            }
            if !transition_monitors.keys().is_empty() {
                self.transition_brightness(0.0, transition_monitors, transition_speed.to_number());
            }
        }

        let (is_user_idle, last_idle_time) = {
            let s = self.st();
            (s.is_user_idle, s.automation.idle.last_idle_time)
        };
        // Fix (plan section 11): with dimming off, the long check starts this
        // at 3 minutes but the JavaScript compared against the idle setting
        // (5 minutes by default), so it "woke" at once and re-applied
        // brightness every few seconds until the setting's time passed. Use
        // the threshold the long check used.
        let wake_threshold = if detect_enabled {
            self.get_idle_setting_value()
        } else {
            180.0
        };
        if is_user_idle && (idle_time < last_idle_time || idle_time < wake_threshold) {
            // Wake up
            info!("User no longer idle after {last_idle_time} seconds.");
            if let Some(timer) = self.st().automation.idle.not_idle_monitor.take() {
                timer.clear();
            }

            // Different behavior depending on if idle dimming is on
            if detect_enabled {
                // Always restore when dimmed
                let block = self.block_bad_displays("idle:restore");
                self.set_known_brightness(false, false, 1.0);
                self.release_block_later(block);
            } else {
                // Not dimmed, try checking ToD first. sKB as backup.
                let found_event = self.apply_current_adjustment_event(true, true);
                if found_event.is_none() && !settings.get("disableAutoApply").truthy() {
                    self.set_known_brightness(false, false, 1.0);
                }
            }

            let old = self.st().automation.idle.idle_monitor_block.take();
            if let Some(old) = old {
                self.release_block_later(old);
            }

            // Wait a little longer, re-apply known brightness in case
            // monitors take a moment, and finish up
            let restore = settings.get("idleRestoreSeconds");
            let restore = if restore.truthy() {
                restore
            } else {
                Js::Num(4.0)
            };
            self.set_timeout(restore.parse_int() * 1000.0, |app| {
                {
                    let mut s = app.st();
                    s.is_user_idle = false;
                    s.automation.idle.user_idle_dimmed = false;
                    s.automation.idle.last_idle_time = 1.0;
                }
                let block = app.block_bad_displays("idle:end");
                let settings = app.settings();
                // Similar logic to above
                if settings.get("detectIdleTimeEnabled").truthy() {
                    // Always restore when dimmed, then check ToD
                    app.set_known_brightness(false, false, 1.0);
                    app.apply_current_adjustment_event(true, false);
                } else {
                    // Not dimmed, try checking ToD first. sKB as backup.
                    let found_event = app.apply_current_adjustment_event(true, true);
                    if found_event.is_none() && !settings.get("disableAutoApply").truthy() {
                        app.set_known_brightness(false, false, 1.0);
                    }
                }
                app.release_block_later(block);
            });
        }
        self.st().automation.idle.last_idle_time = idle_time;
    }
}
