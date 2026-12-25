//! The system's look as one value (plan section 4.5), in place of the React
//! panel's `body` data attributes and CSS variables, and the colours the
//! panel draws with in each style (`src/css/vars.scss`, `panel.scss`,
//! `slider.scss`).

use gpui::{Rgba, rgb, rgba};
use serde_json::Value;

use crate::json::{loose_eq_zero, str_field, truthy};

/// The accent colours from `update-colors` that the panel uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Accent {
    /// `accent` (`--system-accent-color`): the Windows 10 slider thumb and
    /// the update bar.
    pub system: u32,
    /// `medium` (`--system-accent-medium`): the Windows 10 slider fill and the
    /// active link button.
    pub medium: u32,
    /// `accentDark1`: the Windows 11 slider in light mode.
    pub dark1: u32,
    /// `accentDark2`: the Windows 11 panel with a coloured taskbar.
    pub dark2: u32,
    /// `accentLight2`: the Windows 11 slider in dark mode.
    pub light2: u32,
}

impl Default for Accent {
    /// Windows' default blue.
    fn default() -> Self {
        Self {
            system: 0x0078d4,
            medium: 0x0089f5,
            dark1: 0x005a9e,
            dark2: 0x004275,
            light2: 0x60cdff,
        }
    }
}

impl Accent {
    /// From an `update-colors` payload. Palette entries are `{ r, g, b, hex }`
    /// objects, the older entries `#RRGGBB` strings; `accent` is either. A
    /// colour that is missing or unreadable keeps the default.
    pub fn from_colors(colors: &Value) -> Self {
        let default = Self::default();
        let read = |name: &str, fallback: u32| {
            let value = colors.get(name);
            let text = match value {
                Some(Value::String(s)) => Some(s.as_str()),
                Some(Value::Object(o)) => o.get("hex").and_then(Value::as_str),
                _ => None,
            };
            text.and_then(parse_hex).unwrap_or(fallback)
        };
        Self {
            system: read("accent", default.system),
            medium: read("medium", default.medium),
            dark1: read("accentDark1", default.dark1),
            dark2: read("accentDark2", default.dark2),
            light2: read("accentLight2", default.light2),
        }
    }
}

/// `#RRGGBB` or `#RGB`, any case.
pub fn parse_hex(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#')?;
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
            Some((r * 0x11) << 16 | (g * 0x11) << 8 | (b * 0x11))
        }
        _ => None,
    }
}

/// What the views need to know about the system's look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    /// Dark mode: the `theme` setting when it is "dark" or "light", else
    /// Windows' `SystemUsesLightTheme` (as `determineTheme` does).
    pub dark: bool,
    /// Windows 11 styles (the `isWin11` setting) rather than Windows 10's.
    pub windows11: bool,
    /// The material shows through (T9: `body[data-transparent]`): Windows'
    /// transparency effects (`EnableTransparency`) and the acrylic / Mica
    /// setting (`UseAcrylic`) are both on. When off, the panel draws a solid
    /// background of its own.
    pub transparency: bool,
    /// The acrylic / Mica setting (`UseAcrylic`, `useAcrylic`) is on.
    pub acrylic: bool,
    /// "Show accent colour on Start and taskbar" (`ColorPrevalence`).
    pub colored_taskbar: bool,
    /// Icons from Segoe Fluent Icons rather than Segoe MDL2 Assets: the
    /// `enableSunValley` setting, when the font is installed.
    pub fluent_icons: bool,
    /// Text in Segoe UI Variable rather than Segoe UI: `enableSunValley`,
    /// when the font is installed.
    pub variable_font: bool,
    /// The accent colours.
    pub accent: Accent,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            dark: true,
            windows11: true,
            transparency: true,
            acrylic: true,
            colored_taskbar: false,
            fluent_icons: true,
            variable_font: true,
            accent: Accent::default(),
        }
    }
}

/// Which of the two newer fonts are installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fonts {
    /// Segoe Fluent Icons (Windows 11, or installed by hand).
    pub fluent_icons: bool,
    /// Segoe UI Variable Text (Windows 11).
    pub variable: bool,
}

impl Fonts {
    /// From the names of the installed font families.
    pub fn from_names<S: AsRef<str>>(names: &[S]) -> Self {
        let has = |name: &str| names.iter().any(|n| n.as_ref().eq_ignore_ascii_case(name));
        Self {
            fluent_icons: has("Segoe Fluent Icons"),
            variable: has("Segoe UI Variable Text") || has("Segoe UI Variable"),
        }
    }
}

impl Theme {
    /// The theme from the last `theme-settings` (Windows' personalization
    /// values, or `null` before any), `update-colors` and `settings-updated`
    /// payloads.
    pub fn from_inputs(registry: &Value, colors: &Value, settings: &Value, fonts: Fonts) -> Self {
        let chosen = str_field(settings, "theme").map(str::to_ascii_lowercase);
        let dark = match chosen.as_deref() {
            Some("dark") => true,
            Some("light") => false,
            // T18: without Windows' values, dark, opaque and not coloured,
            // as the preload's fallback
            _ if !registry.is_object() => true,
            // T1: the taskbar's theme, not the apps' theme
            _ => loose_eq_zero(registry.get("SystemUsesLightTheme")),
        };
        let acrylic = registry.is_object() && !loose_eq_zero(registry.get("UseAcrylic"));
        let transparency = acrylic && !loose_eq_zero(registry.get("EnableTransparency"));
        // T8
        let colored_taskbar = registry
            .get("ColorPrevalence")
            .is_some_and(|v| !loose_eq_zero(Some(v)));
        let sun_valley = truthy(settings.get("enableSunValley"));
        Self {
            dark,
            windows11: truthy(settings.get("isWin11")),
            transparency,
            acrylic,
            colored_taskbar,
            fluent_icons: sun_valley && fonts.fluent_icons,
            variable_font: sun_valley && fonts.variable,
            accent: Accent::from_colors(colors),
        }
    }

    /// The main text colour.
    pub fn text(&self) -> Rgba {
        rgb(if self.dark || self.colored_taskbar {
            0xffffff
        } else {
            0x000000
        })
    }

    /// The slider's fill colour.
    pub fn accent(&self) -> Rgba {
        rgb(self.slider_fill())
    }

    fn slider_fill(&self) -> u32 {
        match (self.windows11, self.dark || self.colored_taskbar) {
            (true, true) => self.accent.light2,
            (true, false) => self.accent.dark1,
            (false, _) => self.accent.medium,
        }
    }

    /// The icon font for this theme.
    pub fn icon_font(&self) -> &'static str {
        if self.fluent_icons {
            "Segoe Fluent Icons"
        } else {
            "Segoe MDL2 Assets"
        }
    }

    /// The text font for this theme.
    pub fn text_font(&self) -> &'static str {
        if self.variable_font {
            "Segoe UI Variable Text"
        } else {
            "Segoe UI"
        }
    }

    /// The font for the panel's title and display names: Segoe UI Variable
    /// Small, light, in the normal mode.
    pub fn small_font(&self) -> &'static str {
        if self.variable_font {
            "Segoe UI Variable Small"
        } else {
            "Segoe UI"
        }
    }

    /// The colours to draw with in a display mode.
    pub fn palette(&self, overlay: bool) -> Palette {
        let dark = self.dark || self.colored_taskbar;
        let win10_overlay = overlay && !self.windows11;
        let background = if win10_overlay {
            Some(rgba(0x131313f2))
        } else if self.windows11 && self.colored_taskbar {
            Some(rgb(self.accent.dark2))
        } else if self.transparency {
            None
        } else if self.windows11 {
            Some(rgb(if dark { 0x242424 } else { 0xf2f2f2 }))
        } else if self.colored_taskbar {
            // T8: Windows 10 without transparency
            Some(rgb(if self.acrylic {
                self.accent.dark1
            } else {
                self.accent.dark2
            }))
        } else {
            Some(rgb(if dark { 0x1f1f1f } else { 0xe4e4e4 }))
        };
        let track = if win10_overlay {
            rgb(0x6a6a6a)
        } else if self.colored_taskbar {
            rgba(0xffffff6b)
        } else {
            match (self.windows11, dark) {
                (true, true) => rgb(0x9b9b9b),
                (true, false) => rgb(0x868686),
                (false, true) => rgba(0xffffff6b),
                (false, false) => rgba(0x0000006b),
            }
        };
        let text = if win10_overlay {
            rgb(0xffffff)
        } else {
            self.text()
        };
        Palette {
            background,
            text,
            track,
            fill: self.accent(),
            thumb: if win10_overlay {
                rgb(0xffffff)
            } else if self.windows11 {
                self.accent()
            } else {
                rgb(self.accent.system)
            },
            thumb_hover: if self.windows11 || win10_overlay {
                None
            } else {
                Some(text)
            },
            thumb_ring: rgb(if dark { 0x414141 } else { 0xffffff }),
            thumb_edge: thumb_edge(dark),
            border: match (self.windows11, overlay, dark) {
                (true, _, true) => Some(rgba(0xc5c5c528)),
                (true, _, false) => Some(rgba(0x41414144)),
                (false, false, true) => Some(rgb(0x434343)),
                (false, false, false) => Some(rgb(0xaaaaaa)),
                (false, true, _) => None,
            },
            bar: if dark {
                rgba(0x0000002e)
            } else {
                rgba(0x0000000a)
            },
            bar_line: rgba(0x00000024),
            link_active: rgb(self.accent.medium),
            update_bar: rgb(self.accent.system),
            button: match (self.windows11, dark) {
                (true, true) => rgba(0x8a8a8a2b),
                (true, false) => rgba(0xffffffc4),
                (false, true) => rgb(0x454545),
                (false, false) => rgb(0xc0c0c0),
            },
            button_hover: match (self.windows11, dark) {
                (true, true) => rgba(0xb1b1b123),
                (true, false) => rgba(0xfffffffa),
                (false, true) => rgb(0x454545),
                (false, false) => rgb(0xc0c0c0),
            },
            button_border: match (self.windows11, dark) {
                (true, true) => rgba(0x9797972b),
                (true, false) => rgba(0x5c5c5c2b),
                (false, true) => rgb(0x454545),
                (false, false) => rgb(0xc0c0c0),
            },
            button_border_hover: match (self.windows11, dark) {
                (true, true) => rgba(0x9797972b),
                (true, false) => rgba(0x5c5c5c2b),
                (false, true) => rgb(0x6f6f6f),
                (false, false) => rgb(0x555555),
            },
        }
    }
}

/// The 1 px edge of the Windows 11 slider thumb's ring: Windows 11's
/// `ControlStrokeColorDefault`, a little stronger in the light theme, where a
/// white ring would otherwise vanish into a light background.
pub fn thumb_edge(dark: bool) -> Rgba {
    rgba(if dark { 0xffffff12 } else { 0x0000001c })
}

/// The colours of one style, theme and display mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// The card's own background, where the React panel drew an opaque one:
    /// transparency off (T3, T4, T9), a coloured taskbar (T8), and the
    /// Windows 10 overlay (O19). `None` where the shell's material shows.
    pub background: Option<Rgba>,
    /// Text and icons.
    pub text: Rgba,
    /// The slider's track.
    pub track: Rgba,
    /// The slider's fill.
    pub fill: Rgba,
    /// The slider's thumb (Windows 11: its centre).
    pub thumb: Rgba,
    /// The Windows 10 thumb under the pointer.
    pub thumb_hover: Option<Rgba>,
    /// The ring around the Windows 11 thumb.
    pub thumb_ring: Rgba,
    /// The ring's 1 px edge.
    pub thumb_edge: Rgba,
    /// The card's edge, drawn by the view over the content.
    pub border: Option<Rgba>,
    /// The Windows 11 bottom bar's shade.
    pub bar: Rgba,
    /// The line above the Windows 11 bottom bar.
    pub bar_line: Rgba,
    /// The link button while levels are linked.
    pub link_active: Rgba,
    /// The update bar.
    pub update_bar: Rgba,
    /// Input source buttons.
    pub button: Rgba,
    /// Input source buttons under the pointer.
    pub button_hover: Rgba,
    /// Input source buttons' edge.
    pub button_border: Rgba,
    /// Input source buttons' edge under the pointer.
    pub button_border_hover: Rgba,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn registry(light: u32, transparency: u32, prevalence: u32) -> Value {
        json!({
            "AppsUseLightTheme": light,
            "EnableTransparency": transparency,
            "SystemUsesLightTheme": light,
            "ColorPrevalence": prevalence,
            "UseAcrylic": true,
        })
    }

    #[test]
    fn text_follows_dark_mode() {
        let dark = Theme::default();
        let light = Theme {
            dark: false,
            ..dark
        };
        assert_eq!(dark.text(), rgb(0xffffff));
        assert_eq!(light.text(), rgb(0x000000));
        assert_eq!(dark.accent(), rgb(0x60cdff));
        assert_eq!(light.accent(), rgb(0x005a9e));
    }

    #[test]
    fn dark_follows_the_setting_then_the_taskbar_theme() {
        let fonts = Fonts::default();
        let s = |theme: &str| json!({ "theme": theme, "isWin11": true });
        let light_system = registry(1, 1, 0);
        let dark_system = registry(0, 1, 0);
        assert!(!Theme::from_inputs(&light_system, &Value::Null, &s("default"), fonts).dark);
        assert!(Theme::from_inputs(&dark_system, &Value::Null, &s("default"), fonts).dark);
        assert!(Theme::from_inputs(&light_system, &Value::Null, &s("dark"), fonts).dark);
        assert!(!Theme::from_inputs(&dark_system, &Value::Null, &s("light"), fonts).dark);
        // Values read as JavaScript's `== 0` does
        let as_text = json!({ "SystemUsesLightTheme": "0" });
        assert!(Theme::from_inputs(&as_text, &Value::Null, &s("default"), fonts).dark);
        let missing = json!({});
        assert!(!Theme::from_inputs(&missing, &Value::Null, &s("default"), fonts).dark);
        // T18: nothing read yet
        let none = Theme::from_inputs(&Value::Null, &Value::Null, &s("default"), fonts);
        assert!(none.dark && !none.transparency && !none.colored_taskbar);
    }

    #[test]
    fn transparency_off_draws_a_solid_background() {
        let fonts = Fonts::default();
        let settings = json!({ "isWin11": true });
        let on = Theme::from_inputs(&registry(0, 1, 0), &Value::Null, &settings, fonts);
        let off = Theme::from_inputs(&registry(0, 0, 0), &Value::Null, &settings, fonts);
        assert!(on.transparency && !off.transparency);
        // T9: the acrylic / Mica setting off is opaque too
        let mut no_acrylic = registry(0, 1, 0);
        no_acrylic["UseAcrylic"] = json!(false);
        assert!(!Theme::from_inputs(&no_acrylic, &Value::Null, &settings, fonts).transparency);
        assert_eq!(on.palette(false).background, None);
        assert_eq!(off.palette(false).background, Some(rgb(0x242424)));
        let win10 = Theme {
            windows11: false,
            ..off
        };
        assert_eq!(win10.palette(false).background, Some(rgb(0x1f1f1f)));
        // The Windows 10 overlay is always nearly opaque
        assert_eq!(
            Theme {
                windows11: false,
                ..on
            }
            .palette(true)
            .background,
            Some(rgba(0x131313f2))
        );
    }

    #[test]
    fn coloured_taskbar_uses_the_accent() {
        let colors = json!({
            "accent": { "r": 0, "g": 120, "b": 212, "hex": "#0078d4" },
            "medium": "#0089F5",
            "accentDark1": { "hex": "#005a9e" },
            "accentDark2": { "hex": "#004275" },
            "accentLight2": { "hex": "#60cdff" },
        });
        let theme = Theme::from_inputs(
            &registry(0, 1, 1),
            &colors,
            &json!({ "isWin11": true }),
            Fonts::default(),
        );
        assert!(theme.colored_taskbar);
        assert_eq!(theme.palette(false).background, Some(rgb(0x004275)));
        assert_eq!(theme.palette(false).update_bar, rgb(0x0078d4));
    }

    #[test]
    fn accent_reads_both_formats() {
        let accent = Accent::from_colors(&json!({
            "accent": "#123456",
            "medium": "#ABCDEF",
            "accentDark1": { "hex": "#010203" },
            "accentLight2": "not a colour",
        }));
        assert_eq!(accent.system, 0x123456);
        assert_eq!(accent.medium, 0xabcdef);
        assert_eq!(accent.dark1, 0x010203);
        assert_eq!(accent.light2, Accent::default().light2);
        assert_eq!(parse_hex("#abc"), Some(0xaabbcc));
    }

    #[test]
    fn sun_valley_needs_the_setting_and_the_fonts() {
        let fonts =
            Fonts::from_names(&["Segoe UI", "Segoe Fluent Icons", "Segoe UI Variable Text"]);
        assert!(fonts.fluent_icons && fonts.variable);
        let on = Theme::from_inputs(
            &Value::Null,
            &Value::Null,
            &json!({ "enableSunValley": true }),
            fonts,
        );
        assert!(on.fluent_icons && on.variable_font);
        assert_eq!(on.icon_font(), "Segoe Fluent Icons");
        let off = Theme::from_inputs(
            &Value::Null,
            &Value::Null,
            &json!({ "enableSunValley": false }),
            fonts,
        );
        assert_eq!(off.icon_font(), "Segoe MDL2 Assets");
        assert_eq!(off.text_font(), "Segoe UI");
        let missing = Theme::from_inputs(
            &Value::Null,
            &Value::Null,
            &json!({ "enableSunValley": true }),
            Fonts::default(),
        );
        assert!(!missing.fluent_icons);
    }
}
