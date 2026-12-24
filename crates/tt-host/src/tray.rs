//! The tray icon and the global mouse hook. Port of `src/electron.js`:
//! `createTray` and its `click` and `mouse-move` handlers, `setTrayMenu`
//! and its items (4858–4970), the hook's `mousewheel` handler in
//! `enableMouseEvents`, `pauseMouseEvents` and `willPauseMouseEvents`
//! (837–925), and the mouse-hook half of `addEventListeners` (5548).
//!
//! The shell draws the icon and the menu and reports clicks, mouse-overs
//! and wheel turns to the entry points here: [`App::tray_created`],
//! [`App::tray_clicked`], [`App::tray_menu_command`],
//! [`App::tray_mouse_move`] and [`App::tray_scroll`].

use crate::app::App;
use crate::events::PanelState;
use crate::shell::TrayMenuItem;
use log::info;
use tt_jsval::Js;

/// The ids of the tray menu's items.
pub mod ids {
    /// "Pause time adjustments" (`GENERIC_PAUSE_TOD`), a checkbox.
    pub const PAUSE_TIME_ADJUSTMENTS: u32 = 1;
    /// "Pause idle detection" (`GENERIC_PAUSE_IDLE`), a checkbox.
    pub const PAUSE_IDLE_DETECTION: u32 = 2;
    /// "Refresh displays".
    pub const REFRESH_DISPLAYS: u32 = 3;
    /// "Settings".
    pub const SETTINGS: u32 = 4;
    /// "Quit".
    pub const QUIT: u32 = 5;
    // The DEBUG submenu, shown when `settings.isDev`
    pub const DEBUG_RESTART_PANEL: u32 = 100;
    pub const DEBUG_RECREATE_TRAY: u32 = 101;
    /// `mainWindow?.minimize()`: the shell's.
    pub const DEBUG_MINIMIZE_PANEL: u32 = 102;
    /// `showPanel(false)`: the shell's.
    pub const DEBUG_HIDE_PANEL: u32 = 103;
    /// `mainWindow?.setOpacity(0)`: the shell's.
    pub const DEBUG_OPACITY_0: u32 = 104;
    /// `mainWindow?.setOpacity(1)`: the shell's.
    pub const DEBUG_OPACITY_1: u32 = 105;
    pub const DEBUG_CURRENT_TIME_OF_DAY: u32 = 106;
    /// `tryVibrancy(mainWindow, false)`: the shell's.
    pub const DEBUG_REMOVE_ACRYLIC: u32 = 107;
    pub const DEBUG_PAUSE_MOUSE: u32 = 108;
    /// `trySetForegroundWindow(forcedFocusID)`: the shell's.
    pub const DEBUG_LAST_ACTIVE_WINDOW: u32 = 109;
    /// The first profile in the profiles submenu; the rest follow in order.
    pub const PROFILE_FIRST: u32 = 1000;
}

/// `willPauseMouseEvents`' default delay.
pub const MOUSE_EVENTS_PAUSE_DELAY: f64 = 10000.0;

impl App {
    /// The tray's context menu, as `setTrayMenu` builds it.
    ///
    /// Port: the checkboxes show the current `tempSettings`. Electron's menu
    /// kept its own check, so a rebuilt menu (after any settings change)
    /// showed them unchecked while the pause stayed on.
    pub fn tray_menu(&self) -> Vec<TrayMenuItem> {
        self.build_tray_menu().0
    }

    /// The menu and the profiles behind its profile items.
    fn build_tray_menu(&self) -> (Vec<TrayMenuItem>, Vec<Js>) {
        let settings = self.settings();
        let temp = self.temp_settings();
        let mut items = Vec::new();

        // getTimeAdjustmentsMenuItem
        if settings.get("adjustmentTimes").get("length").truthy() {
            items.push(TrayMenuItem::Check {
                id: ids::PAUSE_TIME_ADJUSTMENTS,
                label: self.translate("GENERIC_PAUSE_TOD"),
                checked: temp.pause_time_adjustments,
            });
        }

        // getDetectIdleMenuItem
        if settings.get("detectIdleTimeEnabled").truthy() {
            items.push(TrayMenuItem::Check {
                id: ids::PAUSE_IDLE_DETECTION,
                label: self.translate("GENERIC_PAUSE_IDLE"),
                checked: temp.pause_idle_detection,
            });
        }

        // getProfilesMenuItem
        let mut profiles = Vec::new();
        let all = settings.get("profiles");
        if all.get("length").truthy() {
            let mut submenu = Vec::new();
            for profile in all.items() {
                if profile.get("showInMenu").truthy() && profile.get("setBrightness").truthy() {
                    let name = profile.get("name");
                    submenu.push(TrayMenuItem::Item {
                        id: ids::PROFILE_FIRST + profiles.len() as u32,
                        label: if name.is_nullish() {
                            String::new()
                        } else {
                            name.to_js_string()
                        },
                    });
                    profiles.push(profile);
                }
            }
            if !submenu.is_empty() {
                items.push(TrayMenuItem::Submenu {
                    label: self.translate("SETTINGS_PROFILES_TITLE"),
                    items: submenu,
                });
            }
        }

        // getPausableSeparatorMenuItem
        if settings.get("detectIdleTimeEnabled").truthy()
            || settings.get("adjustmentTimes").get("length").to_number() > 0.0
        {
            items.push(TrayMenuItem::Separator);
        }

        items.push(TrayMenuItem::Item {
            id: ids::REFRESH_DISPLAYS,
            label: self.translate("GENERIC_REFRESH_DISPLAYS"),
        });
        items.push(TrayMenuItem::Item {
            id: ids::SETTINGS,
            label: self.translate("GENERIC_SETTINGS"),
        });
        items.push(TrayMenuItem::Separator);

        // getDebugTrayMenuItems
        if settings.get("isDev").truthy() {
            let item = |id: u32, label: &str| TrayMenuItem::Item {
                id,
                label: label.into(),
            };
            items.push(TrayMenuItem::Submenu {
                label: "DEBUG".into(),
                items: vec![
                    item(ids::DEBUG_RESTART_PANEL, "RESTART PANEL"),
                    item(ids::DEBUG_RECREATE_TRAY, "RECREATE TRAY"),
                    item(ids::DEBUG_MINIMIZE_PANEL, "MINIMIZE PANEL"),
                    item(ids::DEBUG_HIDE_PANEL, "HIDE PANEL"),
                    item(ids::DEBUG_OPACITY_0, "OPACITY 0"),
                    item(ids::DEBUG_OPACITY_1, "OPACITY 1"),
                    item(ids::DEBUG_CURRENT_TIME_OF_DAY, "DO CURRENT TOD"),
                    item(ids::DEBUG_REMOVE_ACRYLIC, "REMOVE ACRYLIC"),
                    item(ids::DEBUG_PAUSE_MOUSE, "PAUSE MOUSE"),
                    item(ids::DEBUG_LAST_ACTIVE_WINDOW, "LAST ACTIVE WIN"),
                ],
            });
        }

        items.push(TrayMenuItem::Item {
            id: ids::QUIT,
            label: self.translate("GENERIC_QUIT"),
        });
        (items, profiles)
    }

    /// `setTrayMenu()`: give the tray icon its menu, if there is one.
    pub fn set_tray_menu(&self) {
        if !self.platform.has_tray() {
            return;
        }
        let (items, profiles) = self.build_tray_menu();
        self.st().shell.tray_profiles = profiles;
        if let Some(platform) = self.shell_platform() {
            platform.set_tray_menu(&items);
        }
    }

    /// The core half of `createTray()`, for the shell to call once it has
    /// added the tray icon (at start-up and after `recreateTray`): the icon,
    /// the tooltip, the menu, and the mouse-over throttle starts now.
    pub fn tray_created(&self) {
        self.st().shell.last_mouse_move = self.now();
        self.update_tray_icon();
        let dev = if self.opts.is_dev { " (Dev)" } else { "" };
        self.platform
            .set_tray_tooltip(&format!("Twinkle Tray{dev}"));
        self.set_tray_menu();
    }

    /// A click on the tray menu's item `id`. Returns false for an item the
    /// core leaves to the shell (the DEBUG submenu's window items) or
    /// doesn't know.
    pub fn tray_menu_command(&self, id: u32) -> bool {
        match id {
            ids::PAUSE_TIME_ADJUSTMENTS => {
                let paused = !self.temp_settings().pause_time_adjustments;
                self.set_pause_time_adjustments(paused);
                self.set_tray_menu();
            }
            ids::PAUSE_IDLE_DETECTION => {
                let paused = !self.temp_settings().pause_idle_detection;
                self.set_pause_idle_detection(paused);
                self.set_tray_menu();
            }
            ids::REFRESH_DISPLAYS => {
                let refresh = self.refresh_monitors(true, true, false, false, false, None);
                crate::rt::spawn(async move {
                    refresh.await;
                });
            }
            ids::SETTINGS => {
                if let Some(platform) = self.events_platform() {
                    platform.open_settings_window();
                }
            }
            ids::QUIT => self.quit_app(),
            ids::DEBUG_RESTART_PANEL => {
                if let Some(platform) = self.events_platform() {
                    platform.restart_panel(false);
                }
            }
            ids::DEBUG_RECREATE_TRAY => {
                if let Some(platform) = self.events_platform() {
                    platform.recreate_tray();
                }
            }
            ids::DEBUG_CURRENT_TIME_OF_DAY => {
                self.apply_current_adjustment_event(true, false);
            }
            ids::DEBUG_PAUSE_MOUSE => self.pause_mouse_events(true),
            id if id >= ids::PROFILE_FIRST => {
                let index = (id - ids::PROFILE_FIRST) as usize;
                let profile = self.st().shell.tray_profiles.get(index).cloned();
                match profile {
                    Some(profile) => self.apply_profile_brightness(&profile),
                    None => return false,
                }
            }
            _ => return false,
        }
        true
    }

    /// The tray icon's `click`: `toggleTray(true)`.
    pub fn tray_clicked(&self) {
        if let Some(platform) = self.events_platform() {
            platform.toggle_tray(true, false);
        }
    }

    /// The tray icon's `mouse-move`, at most every 500 ms: wake the panel
    /// up, and with `scrollShortcut` watch the mouse for 10 s so the wheel
    /// can adjust brightness. (The shell keeps the icon's rectangle for
    /// [`App::tray_scroll`].)
    pub fn tray_mouse_move(&self) {
        let now = self.now();
        if self.st().shell.last_mouse_move + 500.0 > now {
            return;
        }
        self.st().shell.last_mouse_move = now;
        self.try_eager_update(false);
        self.send_to_all_windows("panel-unsleep", &Js::Undefined);

        if self.settings().get("scrollShortcut").truthy() {
            // Start tracking cursor to determine when it leaves the tray
            let (hook, paused) = {
                let s = self.st();
                (s.shell.mouse_hook, s.shell.mouse_events_paused)
            };
            if hook && paused {
                self.pause_mouse_events(false);
            }
            self.will_pause_mouse_events(MOUSE_EVENTS_PAUSE_DELAY);
        }
    }

    /// The mouse hook's `mousewheel` over the tray icon: `delta` is in
    /// notches (the wheel delta divided by 120). The shell has already
    /// checked the cursor is within the icon's rectangle.
    pub fn tray_scroll(&self, delta: f64) {
        let settings = self.settings();
        if !settings.get("scrollShortcut").truthy() {
            return;
        }
        let rounded = tt_settings::js::round(delta);
        let delta = if settings.get("invertScroll").truthy() {
            -rounded
        } else {
            rounded
        };
        let amount = delta * settings.get("scrollShortcutAmount").to_number();

        self.set_recently_interacted(true);
        self.update_all_brightness(amount, "offset");

        // If panel isn't open, use the overlay
        let panel_state = self
            .events_platform()
            .map_or(PanelState::Hidden, |p| p.panel_state());
        if panel_state != PanelState::Visible {
            self.hotkey_overlay_start(3000.0, true);
        }

        self.pause_monitor_updates(); // Pause monitor updates to prevent judder
        self.will_pause_mouse_events(MOUSE_EVENTS_PAUSE_DELAY); // Delay pausing mouse events
    }

    /// `enableMouseEvents()`: start the global mouse hook, once, unless
    /// `disableMouseEvents`. Returns whether it started.
    pub fn enable_mouse_events(&self) -> bool {
        if self.st().shell.mouse_events_active || self.settings().get("disableMouseEvents").truthy()
        {
            return false;
        }
        self.st().shell.mouse_events_active = true;
        let started = self
            .shell_platform()
            .is_some_and(|p| p.enable_mouse_events());
        let mut s = self.st();
        s.shell.mouse_hook = started;
        // The hook runs once it's started
        s.shell.mouse_events_paused = !started;
        started
    }

    /// `pauseMouseEvents(paused)`: pause or resume the mouse hook, if it
    /// runs, and cancel a pause that was waiting.
    pub fn pause_mouse_events(&self, paused: bool) {
        // Clear timeout if set
        if let Some(timer) = self.st().shell.will_pause_mouse_events_timeout.take() {
            timer.clear();
        }
        let (hook, current) = {
            let s = self.st();
            (s.shell.mouse_hook, s.shell.mouse_events_paused)
        };
        if !hook || current == paused {
            return;
        }
        info!(
            "{} mouse events...",
            if paused { "Pausing" } else { "Resuming" }
        );
        self.st().shell.mouse_events_paused = paused;
        if let Some(platform) = self.automation_platform() {
            platform.pause_mouse_events(paused);
        }
    }

    /// `willPauseMouseEvents(time)`: pause the mouse hook `time` ms from now
    /// (10 s by default), unless something else pauses or resumes it first.
    pub fn will_pause_mouse_events(&self, time: f64) {
        if let Some(timer) = self.st().shell.will_pause_mouse_events_timeout.take() {
            timer.clear();
        }
        let timer = self.set_timeout(time, |app| {
            app.st().shell.will_pause_mouse_events_timeout = None;
            app.pause_mouse_events(true);
        });
        self.st().shell.will_pause_mouse_events_timeout = Some(timer);
    }
}
