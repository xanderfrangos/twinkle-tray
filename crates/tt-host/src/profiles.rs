//! App profiles: follow the foreground window, apply a matching profile's
//! brightness, and restore the earlier levels when it loses focus. Port of
//! `src/electron.js` lines 4422–4525. The foreground window comes from the
//! platform (it replaces `@paymoapp/active-window`).

use crate::app::App;
use crate::rt;
use log::info;
use tt_jsval::{Js, arr, obj};

/// `ignoreAppList`: apps left out of the window history. Electron's list
/// named `twinkletray.exe` and its dev binary `electron.exe`; the Rust app
/// ships as `Twinkle Tray.exe` and runs as `twinkle-tray.exe` in development.
pub const IGNORE_APP_LIST: [&str; 3] = ["Twinkle Tray.exe", "twinkle-tray.exe", "explorer.exe"];

/// The profiles' part of `electron.js`'s module-level variables.
pub struct ProfileState {
    /// `currentProfile`: the profile matching the foreground window, or
    /// `undefined`/`false`.
    pub current_profile: Js,
    /// `windowHistory`: the last 8 apps focused, `{ app, path }`.
    pub window_history: Js,
    /// `preProfileBrightness`: the known displays from before a brightness
    /// profile applied.
    pub pre_profile_brightness: Js,
    /// `focusTrackingID`.
    pub focus_tracking_id: u64,
}

impl Default for ProfileState {
    fn default() -> Self {
        Self {
            current_profile: Js::Undefined,
            window_history: arr(Vec::new()),
            pre_profile_brightness: Js::obj(),
            focus_tracking_id: 0,
        }
    }
}

/// `path.basename(p)` for Windows paths.
fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['\\', '/']);
    trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed)
}

impl App {
    /// `focusTrackingID` is set.
    pub fn focus_tracking_active(&self) -> bool {
        self.st().automation.profiles.focus_tracking_id != 0
    }

    /// `startFocusTracking()`.
    pub fn start_focus_tracking(&self) {
        if self.focus_tracking_active() {
            return; // Already tracking
        }
        let id = self
            .automation_platform()
            .map_or(0, |p| p.start_focus_tracking());
        self.st().automation.profiles.focus_tracking_id = id;
        info!("Starting focus tracking... (#{id})");
    }

    /// `stopFocusTracking()`.
    pub fn stop_focus_tracking(&self) {
        let id = self.st().automation.profiles.focus_tracking_id;
        if id != 0 {
            info!("Stopping focus tracking...");
            if let Some(p) = self.automation_platform() {
                p.stop_focus_tracking(id);
            }
            self.st().automation.profiles.focus_tracking_id = 0;
        }
    }

    /// The window history, for the `get-window-history` message.
    pub fn window_history(&self) -> Js {
        self.st().automation.profiles.window_history.clone()
    }

    /// The foreground window changed: `ActiveWindow.subscribe`'s callback.
    /// `window` is `{ title, application, path, pid }` or null.
    pub fn active_window_changed(&self, window: Js) {
        // Reports after unsubscribing are not delivered
        if !self.focus_tracking_active() {
            return;
        }
        self.spawn(|app| async move { app.handle_active_window(window).await });
    }

    /// The body of `startFocusTracking`'s subscription.
    async fn handle_active_window(&self, window: Js) {
        if !window.truthy() {
            return;
        }
        let settings = self.settings();
        if settings
            .get("profiles")
            .get("length")
            .loose_eq(&Js::Num(0.0))
        {
            return;
        }

        let profile = self.window_matches_profile(&window);

        // `path.basename` of a non-string throws, ending the callback
        let path = window.get("path");
        let Some(path_text) = path.as_str() else {
            info!("Focus tracking: window has no path");
            return;
        };
        if !IGNORE_APP_LIST.contains(&basename(path_text)) {
            let history = self.window_history();
            // Remove from history if exists
            if let Js::Arr(items) = &history {
                let mut items = items.borrow_mut();
                if let Some(index) = items.iter().position(|w| w.get("path").strict_eq(&path)) {
                    items.remove(index);
                }
                // Add current window
                items.insert(
                    0,
                    obj([("app", window.get("application")), ("path", path.clone())]),
                );
                // Limit history
                items.truncate(8);
            }
            self.send_to_all_windows("window-history", &history);
        }

        // Port: the `forcedFocusID` branch that pulled focus back from the
        // overlay is dead code (plan section 11) and isn't ported.
        let current_has_brightness = self
            .st()
            .automation
            .profiles
            .current_profile
            .get("setBrightness")
            .truthy();
        if profile.get("setBrightness").truthy() {
            // Set brightness, if available.
            // Fix (plan section 11): only save the levels when no brightness
            // profile is applied yet. Switching between two brightness
            // profiles saved the first profile's levels as the ones to
            // restore.
            if !current_has_brightness {
                // First, save current brightness for later
                self.update_known_displays(true, true);
                rt::tick().await;
                let known = self.st().last_known_displays.clone().unwrap_or_default();
                self.st().automation.profiles.pre_profile_brightness = known.shallow_copy();
            }
            // Then apply user profile brightness
            self.apply_profile_brightness(&profile);
        } else if current_has_brightness {
            // Last profile had brightness settings
            // So we should restore the last known brightness
            let pre = self.st().automation.profiles.pre_profile_brightness.clone();
            self.apply_profile(&pre, false, 1.0);
        }
        self.st().automation.profiles.current_profile = profile;
    }

    /// `windowMatchesProfile(window)`: the last profile whose `path` (a
    /// comma-separated list) appears in the window's path, ignoring case.
    pub fn window_matches_profile(&self, window: &Js) -> Js {
        if !window.truthy() {
            return Js::Bool(false);
        }
        let mut found_profile = Js::Undefined;
        let profiles = self.settings().get("profiles");
        let window_path = window.get("path");
        if profiles.get("length").truthy() && window_path.get("length").truthy() {
            let window_path = window_path.to_js_string().to_lowercase();
            for profile in profiles.items() {
                let paths = profile.get("path");
                if !paths.get("length").truthy() {
                    continue;
                }
                for path in paths.to_js_string().split(',') {
                    let path = path.trim().to_lowercase();
                    // Fix (checklist SH28): an empty piece, as in
                    // "game.exe,", matched every window
                    if !path.is_empty() && window_path.contains(&path) {
                        found_profile = profile.clone();
                    }
                }
            }
        }
        if found_profile.truthy() {
            info!(
                "Matched window to profile {}",
                found_profile.get("name").to_js_string()
            );
        }
        found_profile
    }

    /// `applyProfileBrightness(profile)`.
    pub fn apply_profile_brightness(&self, profile: &Js) {
        for monitor in self.monitors().values() {
            // Displays whose slider was never moved have no stored level.
            // Use the 50 the settings slider shows.
            let level = profile
                .get("monitors")
                .get(&monitor.get("id").to_js_string());
            let level = if crate::brightness::is_finite_number(&level) {
                level
            } else {
                Js::Num(50.0)
            };
            self.update_brightness(
                &monitor.get("id"),
                &level,
                true,
                &Js::from("brightness"),
                true,
                false,
            );
        }
        self.send_to_all_windows("monitors-updated", &self.monitors());
    }
}

#[cfg(test)]
mod tests {
    use super::basename;

    #[test]
    fn basename_takes_the_last_part_of_windows_paths() {
        assert_eq!(
            basename("C:\\Program Files\\Twinkle Tray\\TwinkleTray.exe"),
            "TwinkleTray.exe"
        );
        assert_eq!(basename("C:/apps/explorer.exe"), "explorer.exe");
        assert_eq!(basename("explorer.exe"), "explorer.exe");
        assert_eq!(basename("C:\\dir\\"), "dir");
    }
}
