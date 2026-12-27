//! The Windows theme and accent colours. Port of `src/electron.js`:
//! `determineTheme` (2292), `getThemeRegistry` (2525), `getTrayIconPath`
//! (2581), `getAccentColors` (2590), `handleAccentChange` (5557) and the
//! theme listeners of `addEventListeners` (5537).
//!
//! The registry, the accent colour and the tray icon go through
//! [`crate::shell::ShellPlatform`]; what is read, sent and kept is here.

use crate::app::App;
use crate::shell::ThemeRegistry;
use log::info;
use tt_jsval::{Js, obj};

impl ThemeRegistry {
    /// A value as `reg.getValue` gave it: the number, or null when missing.
    fn value(v: Option<f64>) -> Js {
        v.map_or(Js::Null, Js::Num)
    }
}

impl App {
    /// `lastTheme`: the last `theme-settings` sent, or `false` before the
    /// first registry read. For windows that open later (the intro sends it
    /// when it's ready to show).
    pub fn last_theme(&self) -> Js {
        self.st().shell.last_theme.clone()
    }

    /// `getThemeRegistry()`: send the last theme, read Windows'
    /// personalization values, send and keep them, and update the tray icon.
    /// Electron also read the taskbar's saved position here; the flyout
    /// finds the taskbar itself.
    pub fn get_theme_registry(&self) {
        info!("Function: getThemeRegistry");

        let last = self.last_theme();
        if last.truthy() {
            self.send_to_all_windows("theme-settings", &last);
        }

        let theme_settings = Js::obj();
        let read = match self.shell_platform() {
            Some(platform) => platform.read_theme_registry(),
            None => Err("No registry".to_owned()),
        };
        match read {
            Ok(registry) => {
                for (key, value) in [
                    ("AppsUseLightTheme", registry.apps_use_light_theme),
                    ("EnableTransparency", registry.enable_transparency),
                    ("SystemUsesLightTheme", registry.system_uses_light_theme),
                    ("ColorPrevalence", registry.color_prevalence),
                ] {
                    theme_settings.put(key, ThemeRegistry::value(value));
                }
            }
            Err(e) => info!("Couldn't access theme registry {e}"),
        }

        let settings = self.settings();
        theme_settings.put("UseAcrylic", settings.get("useAcrylic"));
        if theme_settings.get("ColorPrevalence").truthy() {
            let theme = settings.get("theme");
            if theme.loose_eq(&Js::from("dark")) || theme.loose_eq(&Js::from("light")) {
                theme_settings.put("ColorPrevalence", false);
            }
        }

        // Send it off!
        self.send_to_all_windows("theme-settings", &theme_settings);
        self.st().shell.last_theme = theme_settings;
        self.update_tray_icon();
    }

    /// `getTrayIconPath()` as its parts: the light icons when Windows' system
    /// theme is light, and the icon set (`"icon"`, `"mdl2"` or `"fluent"`).
    pub fn tray_icon(&self) -> (bool, &'static str) {
        let light = self.last_theme().get("SystemUsesLightTheme").truthy();
        let icon = match self.settings().get("icon").as_str() {
            Some("mdl2") => "mdl2",
            Some("fluent") => "fluent",
            _ => "icon",
        };
        (light, icon)
    }

    /// `if (tray) tray.setImage(getTrayIconPath())`.
    pub fn update_tray_icon(&self) {
        if !self.platform.has_tray() {
            return;
        }
        let (light, icon) = self.tray_icon();
        if let Some(platform) = self.shell_platform() {
            platform.set_tray_icon(light, icon);
        }
    }

    /// `getAccentColors()`: the accent and its shades, merged with Windows'
    /// accent palette.
    pub fn get_accent_colors(&self) -> Js {
        let (accent, palette) = match self.shell_platform() {
            Some(platform) => (platform.accent_color(), platform.accent_palette()),
            None => (None, Vec::new()),
        };
        accent_colors(accent.as_deref(), &palette)
    }

    /// `handleAccentChange()`: 2 s after the last call, send the accent
    /// colours, read the theme again and update the tray icon.
    pub fn handle_accent_change(&self) {
        if let Some(timer) = self.st().shell.handle_accent_change_timeout.take() {
            timer.clear();
        }
        let timer = self.set_timeout(2000.0, |app| {
            info!("Event: handleAccentChange");
            app.send_to_all_windows("update-colors", &app.get_accent_colors());
            app.get_theme_registry();
            app.update_tray_icon();
            app.st().shell.handle_accent_change_timeout = None;
        });
        self.st().shell.handle_accent_change_timeout = Some(timer);
    }

    /// Windows says the accent, the colours or the theme changed
    /// (`systemPreferences` `accent-color-changed` and `color-changed`,
    /// `nativeTheme` `updated`). These are listened to from
    /// `addEventListeners` on (5 s after start-up), unless
    /// `disableThemeChanges` is set.
    pub fn theme_changed(&self) {
        if !self.st().events.listeners_attached {
            return;
        }
        if self.settings().get("disableThemeChanges").truthy() {
            return;
        }
        self.handle_accent_change();
    }
}

/// `getAccentColors()` from what Windows gave: the colorization colour
/// (`rrggbbaa`; `None` where it couldn't be read) and Windows' accent
/// palette (each entry becomes `{ r, g, b, hex }`; a palette `accent`
/// replaces the computed one).
///
/// The computed part is the colorization colour with its lightness kept
/// between 40% and 60% (`accent`), and at 48% (`medium`). Electron also
/// sent `lighter`, `light`, `mediumDark`, `dark` and `transparent` for its
/// CSS; nothing reads them now. An accent that isn't hex falls back to the
/// default accent.
pub fn accent_colors(accent: Option<&str>, palette: &[(String, [u8; 3])]) -> Js {
    let rgb = accent
        .filter(|a| a.len() == 8)
        .and_then(|a| a.get(..6))
        .and_then(parse_rgb)
        .unwrap_or([0, 120, 215]);
    let [h, s, l] = rgb_to_hsl(rgb.map(f64::from));
    let at_lightness = |level: f64| hex(hsl_to_rgb([h, s, level]).map(|v| v.round() as u8));
    let adjusted = if (40.0..=60.0).contains(&l) {
        hex(rgb)
    } else {
        at_lightness(l.clamp(40.0, 60.0))
    };
    let out = obj([
        ("accent", adjusted.into()),
        ("medium", at_lightness(48.0).into()),
    ]);
    for (name, [r, g, b]) in palette {
        out.put(
            name,
            obj([
                ("r", f64::from(*r).into()),
                ("g", f64::from(*g).into()),
                ("b", f64::from(*b).into()),
                ("hex", format!("#{r:02x}{g:02x}{b:02x}").into()),
            ]),
        );
    }
    out
}

/// Six hex digits as `[r, g, b]`.
fn parse_rgb(hex: &str) -> Option<[u8; 3]> {
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// `#RRGGBB`, upper case, as the `color` library wrote it.
fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// color-convert's `rgb.hsl`, unrounded.
fn rgb_to_hsl([r, g, b]: [f64; 3]) -> [f64; 3] {
    let r = r / 255.0;
    let g = g / 255.0;
    let b = b / 255.0;
    let min = r.min(g).min(b);
    let max = r.max(g).max(b);
    let delta = max - min;
    let mut h = if max == min {
        0.0
    } else if r == max {
        (g - b) / delta
    } else if g == max {
        2.0 + (b - r) / delta
    } else {
        4.0 + (r - g) / delta
    };
    h = (h * 60.0).min(360.0);
    if h < 0.0 {
        h += 360.0;
    }
    let l = (min + max) / 2.0;
    let s = if max == min {
        0.0
    } else if l <= 0.5 {
        delta / (max + min)
    } else {
        delta / (2.0 - max - min)
    };
    [h, s * 100.0, l * 100.0]
}

/// color-convert's `hsl.rgb`, unrounded.
fn hsl_to_rgb([h, s, l]: [f64; 3]) -> [f64; 3] {
    let h = h / 360.0;
    let s = s / 100.0;
    let l = l / 100.0;
    if s == 0.0 {
        let val = l * 255.0;
        return [val, val, val];
    }
    let t2 = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let t1 = 2.0 * l - t2;
    let mut rgb = [0.0; 3];
    for (i, out) in rgb.iter_mut().enumerate() {
        let mut t3 = h + 1.0 / 3.0 * -(i as f64 - 1.0);
        if t3 < 0.0 {
            t3 += 1.0;
        }
        if t3 > 1.0 {
            t3 -= 1.0;
        }
        let val = if 6.0 * t3 < 1.0 {
            t1 + (t2 - t1) * 6.0 * t3
        } else if 2.0 * t3 < 1.0 {
            t2
        } else if 3.0 * t3 < 2.0 {
            t1 + (t2 - t1) * (2.0 / 3.0 - t3) * 6.0
        } else {
            t1
        };
        *out = val * 255.0;
    }
    rgb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_accent() {
        let colors = accent_colors(None, &[]);
        assert_eq!(colors.get("accent").to_js_string(), "#0078D7");
        assert_eq!(colors.get("medium").to_js_string(), "#0089F5");
    }

    #[test]
    fn the_accent_is_kept_between_40_and_60_percent_lightness() {
        // Already in range: as given
        assert_eq!(
            accent_colors(Some("3080c0ff"), &[])
                .get("accent")
                .to_js_string(),
            "#3080C0"
        );
        // Near white and near black: moved to 60% and 40%
        let light = rgb_to_hsl([0xee as f64, 0xee as f64, 0xff as f64]);
        assert!(light[2] > 60.0);
        let colors = accent_colors(Some("eeeeffff"), &[]);
        let [_, _, l] = rgb_to_hsl(
            parse_rgb(&colors.get("accent").to_js_string()[1..])
                .unwrap()
                .map(f64::from),
        );
        assert!((l - 60.0).abs() < 0.5, "{l}");
        let colors = accent_colors(Some("101020ff"), &[]);
        let [_, _, l] = rgb_to_hsl(
            parse_rgb(&colors.get("accent").to_js_string()[1..])
                .unwrap()
                .map(f64::from),
        );
        assert!((l - 40.0).abs() < 0.5, "{l}");
    }
}
