//! The Windows theme and accent colours. Port of `src/electron.js`:
//! `determineTheme` (2292), `getThemeRegistry` (2525), `getTrayIconPath`
//! (2581), `getAccentColors` (2590), `handleAccentChange` (5557) and the
//! theme listeners of `addEventListeners` (5537), with the maths of the
//! `color` npm library (4.2.3) that `getAccentColors` uses.
//!
//! The registry, the accent colour and the tray icon go through
//! [`crate::shell::ShellPlatform`]; what is read, sent and kept is here.

use crate::app::App;
use crate::shell::ThemeRegistry;
use log::info;
use tt_core::taskbar::Edge;
use tt_jsval::{Js, obj};

/// `detectedTaskbarPos`, `detectedTaskbarHeight` and `detectedTaskbarHide`:
/// what the `StuckRects3` registry value last said, for placing the flyout
/// when the taskbar auto-hides.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DetectedTaskbar {
    /// `detectedTaskbarPos`: `None` until a value names an edge (it starts
    /// `false`); a later value outside 0-3 leaves it as it was.
    pub position: Option<Edge>,
    /// `detectedTaskbarHeight`: `None` until read; NaN when the value was
    /// too short.
    pub height: Option<f64>,
    /// `detectedTaskbarHide`.
    pub auto_hide: bool,
}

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

    /// `nativeTheme.themeSource`: `"system"` until settings are processed,
    /// then `"light"` or `"dark"`.
    pub fn native_theme_source(&self) -> String {
        self.st().shell.native_theme_source.clone()
    }

    /// What the taskbar registry value last said.
    pub fn detected_taskbar(&self) -> DetectedTaskbar {
        self.st().shell.taskbar
    }

    /// `determineTheme(themeName)`: the user's choice, or Windows' app theme
    /// from `lastTheme.SystemUsesLightTheme`.
    pub fn determine_theme(&self, theme_name: &Js) -> &'static str {
        let light = self.last_theme().get("SystemUsesLightTheme").truthy();
        tt_core::util::determine_theme(&theme_name.to_js_string(), light)
    }

    /// `nativeTheme.themeSource = determineTheme(settings.theme)`.
    pub fn apply_native_theme(&self) {
        let source = self.determine_theme(&self.settings().get("theme"));
        self.st().shell.native_theme_source = source.to_owned();
        if let Some(platform) = self.shell_platform() {
            platform.set_native_theme(source);
        }
    }

    /// `getThemeRegistry()`: send the last theme, read Windows'
    /// personalization values, send and keep them, update the tray icon, and
    /// read where the taskbar is.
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

        // Taskbar position, for use only if auto-hide is on
        let bytes = match self.shell_platform() {
            Some(platform) => platform.read_taskbar_registry(),
            None => Err("No registry".to_owned()),
        };
        match bytes {
            Ok(bytes) => {
                let rects = tt_core::taskbar::parse_stuck_rects(&bytes);
                let mut s = self.st();
                let taskbar = &mut s.shell.taskbar;
                taskbar.height = Some(rects.height);
                taskbar.auto_hide = rects.auto_hide;
                if rects.edge.is_some() {
                    taskbar.position = rects.edge;
                }
            }
            Err(e) => info!("Couldn't access taskbar registry {e}"),
        }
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
    /// colours, read the theme again, refresh the Mica wallpaper 100 ms
    /// later, and update the tray icon.
    pub fn handle_accent_change(&self) {
        if let Some(timer) = self.st().shell.handle_accent_change_timeout.take() {
            timer.clear();
        }
        let timer = self.set_timeout(2000.0, |app| {
            info!("Event: handleAccentChange");
            app.send_to_all_windows("update-colors", &app.get_accent_colors());
            app.get_theme_registry();
            app.set_timeout(100.0, |app| {
                if let Some(platform) = app.automation_platform() {
                    platform.send_mica_wallpaper();
                }
            });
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

/// `getAccentColors()` from what Windows gave: `systemPreferences
/// .getAccentColor()` (`rrggbbaa`; `None` where it threw) and the
/// `windows-accent-colors` palette (each entry becomes `{ r, g, b, hex }`,
/// and a palette `accent` replaces the computed one, as `Object.assign`
/// does).
///
/// Port: an accent that isn't hex made the `color` library throw, and the
/// colours were never sent; it falls back to the default accent here.
pub fn accent_colors(accent: Option<&str>, palette: &[(String, [u8; 3])]) -> Js {
    let detected = accent
        .filter(|a| a.encode_utf16().count() == 8)
        .and_then(|a| a.get(..6))
        .and_then(Color::from_hex)
        .unwrap_or(Color::new(Model::Rgb, [0.0, 120.0, 215.0]));
    let accent = detected;
    let match_lumi = |color: Color, level: f64| {
        let mut adjusted = color.hsl();
        adjusted.c[2] = level * 100.0;
        adjusted
    };
    let mut adjusted_accent = accent;
    if accent.hsl().c[2] > 60.0 {
        adjusted_accent = match_lumi(accent, 0.6);
    }
    if accent.hsl().c[2] < 40.0 {
        adjusted_accent = match_lumi(accent, 0.4);
    }

    // Start w/ old format
    let out = obj([
        ("accent", adjusted_accent.hex().into()),
        ("lighter", match_lumi(accent, 0.85).hex().into()),
        ("light", match_lumi(accent, 0.52).hex().into()),
        ("medium", match_lumi(accent, 0.48).hex().into()),
        (
            "mediumDark",
            match_lumi(accent, 0.33).desaturate(0.1).hex().into(),
        ),
        (
            "dark",
            match_lumi(accent, 0.275).desaturate(0.1).hex().into(),
        ),
        (
            "transparent",
            match_lumi(accent, 0.275)
                .desaturate(0.1)
                .rgb()
                .string()
                .into(),
        ),
    ]);

    // Merge in new format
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

/// The two models of the `color` library that `getAccentColors` uses.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Model {
    Rgb,
    Hsl,
}

/// A `Color` object: its model and its three channels. Built through
/// [`Color::new`], which clamps the channels as the library's constructor
/// does; writing to `c` afterwards is unclamped, like writing to
/// `color.color[i]`.
#[derive(Debug, Clone, Copy)]
struct Color {
    model: Model,
    c: [f64; 3],
}

/// `Math.max(lo, Math.min(hi, v))`.
fn limit(v: f64, hi: f64) -> f64 {
    tt_settings::js::clamp(v, 0.0, hi)
}

impl Color {
    /// `new Color(channels, model)`, with the library's limiters.
    fn new(model: Model, c: [f64; 3]) -> Self {
        let c = match model {
            Model::Rgb => c.map(|v| limit(v, 255.0)),
            Model::Hsl => [
                ((c[0] % 360.0) + 360.0) % 360.0,
                limit(c[1], 100.0),
                limit(c[2], 100.0),
            ],
        };
        Self { model, c }
    }

    /// `Color("#" + hex, "hex")` for six hex digits.
    fn from_hex(hex: &str) -> Option<Self> {
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(f64::from);
        Some(Self::new(Model::Rgb, [byte(0)?, byte(2)?, byte(4)?]))
    }

    /// `color.hsl()`.
    fn hsl(self) -> Self {
        match self.model {
            Model::Hsl => Self::new(Model::Hsl, self.c),
            Model::Rgb => Self::new(Model::Hsl, rgb_to_hsl(self.c)),
        }
    }

    /// `color.rgb()`.
    fn rgb(self) -> Self {
        match self.model {
            Model::Rgb => Self::new(Model::Rgb, self.c),
            Model::Hsl => Self::new(Model::Rgb, hsl_to_rgb(self.c)),
        }
    }

    /// `color.round(places)`.
    fn round(self, places: usize) -> Self {
        Self::new(self.model, self.c.map(|v| to_fixed(v, places)))
    }

    /// `color.desaturate(ratio)`.
    fn desaturate(self, ratio: f64) -> Self {
        let mut hsl = self.hsl();
        hsl.c[1] -= hsl.c[1] * ratio;
        hsl
    }

    /// `color.hex()`: `#RRGGBB`, upper case.
    fn hex(self) -> String {
        let [r, g, b] = self.rgb().round(0).c;
        format!("#{}{}{}", hex_double(r), hex_double(g), hex_double(b))
    }

    /// `color.string()` of an RGB colour: `rgb(r, g, b)`, from the channels
    /// rounded to one place and then to whole numbers.
    fn string(self) -> String {
        let me = if self.model == Model::Rgb {
            self
        } else {
            self.rgb()
        };
        let [r, g, b] = me.round(1).c.map(|v| whole(tt_settings::js::round(v)));
        format!("rgb({r}, {g}, {b})")
    }
}

/// A whole number as JavaScript prints it (`-0` prints as `0`).
fn whole(v: f64) -> String {
    tt_settings::js::number_to_string(if v == 0.0 { 0.0 } else { v })
}

/// color-string's `hexDouble`: `Math.round(num).toString(16).toUpperCase()`,
/// at least two digits.
fn hex_double(num: f64) -> String {
    // The channels are whole numbers from 0 to 255 by now
    let n = tt_settings::js::round(num) as i64;
    format!("{n:02X}")
}

/// `Number(x.toFixed(places))`: the nearest number with that many decimals,
/// the larger on a tie, judged on the exact value of `x`.
fn to_fixed(x: f64, places: usize) -> f64 {
    if !x.is_finite() || x.abs() >= 1e21 {
        return x;
    }
    // Enough digits to hold every double in the range the colours use
    // exactly, so the digit after the last kept one decides
    let text = format!("{:.*}", places + 80, x.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes().take(places)).collect();
    if frac.as_bytes().get(places).is_some_and(|d| *d >= b'5') {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let split = digits.len() - places;
    let mut out = String::from_utf8_lossy(&digits[..split]).into_owned();
    if places > 0 {
        out.push('.');
        out.push_str(&String::from_utf8_lossy(&digits[split..]));
    }
    let value: f64 = out.parse().unwrap_or(f64::NAN);
    // toFixed of a negative number is "-" and the toFixed of its magnitude
    if x < 0.0 { -value } else { value }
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
    fn to_fixed_rounds_ties_up_on_the_exact_value() {
        assert_eq!(to_fixed(0.25, 1), 0.3);
        assert_eq!(to_fixed(0.75, 1), 0.8);
        // 1.005 and 254.95 are just below themselves as doubles (as Node
        // gives them)
        assert_eq!(to_fixed(1.005, 2), 1.0);
        assert_eq!(to_fixed(254.95, 1), 254.9);
        assert_eq!(to_fixed(2.5, 0), 3.0);
        assert_eq!(to_fixed(9.96, 1), 10.0);
        assert_eq!(to_fixed(-2.5, 0), -3.0);
        assert_eq!(to_fixed(12.46, 1), 12.5);
    }

    #[test]
    fn the_default_accent() {
        let colors = accent_colors(None, &[]);
        assert_eq!(colors.get("accent").to_js_string(), "#0078D7");
        assert_eq!(colors.get("transparent").to_js_string(), "rgb(7, 78, 133)");
    }
}
