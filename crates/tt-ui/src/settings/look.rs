//! The settings window's colours and sizes in each style, from
//! `src/css/vars.scss`, `page.scss`, `settings-option.scss` and
//! `common.scss`, and the same look pushed into gpui-component's theme so
//! its controls match.
//!
//! The React window read the theme from `body` data attributes:
//! `data-theme` (dark or light: the `theme` setting, else the taskbar's
//! theme), `data-is-win11` (the `isWin11` setting) and `data-transparent`
//! (Windows' transparency and the Mica setting, always off on Windows 10).
//! [`crate::theme::Theme`] reads the same inputs.

use gpui::{App, Hsla, Rgba, px, rgb, rgba};
use gpui_component::{Theme as ComponentTheme, ThemeMode};
use serde_json::Value;

use crate::fluent::SliderColors;
use crate::theme::{Accent, Theme, parse_hex, thumb_edge};

/// The colours and sizes the settings window draws with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// Windows 11 styles rather than Windows 10's.
    pub windows11: bool,
    pub dark: bool,
    /// DWM draws Mica behind the window (Windows 11 22H2 or later, the
    /// Windows 11 style, and transparency on), so the window draws no
    /// background of its own.
    pub mica: bool,
    /// The window's background; `None` over Mica.
    pub window_bg: Option<Rgba>,
    /// The navigation's background (Windows 10 only).
    pub sidebar_bg: Option<Rgba>,
    /// Titles and labels (`--page-text`).
    pub text: Rgba,
    /// Paragraphs (`--page-text-mid`).
    pub text_mid: Rgba,
    /// A setting row's card (`--page-section-bg`); `None` on Windows 10.
    pub card_bg: Option<Rgba>,
    /// The card's edge (`inset 0 0 0 1px rgba(0,0,0,0.08)`).
    pub card_border: Option<Rgba>,
    /// The background of Windows 10 rows that have one
    /// (`win10-has-background`: hotkeys, time adjustments, features).
    pub win10_row_bg: Rgba,
    /// The line above a child row (`--button-border`).
    pub child_border: Rgba,
    /// Text boxes and selects: background, under the pointer, edge.
    pub control_bg: Rgba,
    pub control_hover: Rgba,
    pub control_border: Rgba,
    /// The edge of text boxes and toggles (`--input-border`).
    pub input_border: Rgba,
    /// The edge under the pointer (Windows 10: `--input-border-hover`).
    pub input_border_hover: Rgba,
    /// Buttons (`.button`): background, under the pointer, edge.
    pub button_bg: Rgba,
    pub button_hover: Rgba,
    pub button_border: Rgba,
    /// Primary buttons (`.button-primary`): background, under the pointer,
    /// text.
    pub primary_bg: Rgba,
    pub primary_hover: Rgba,
    pub primary_text: Rgba,
    /// A toggle that is on: background, and its knob.
    pub switch_on: Rgba,
    pub switch_on_knob: Rgba,
    /// A navigation item under the pointer, and the active one's background.
    pub nav_hover: Rgba,
    pub nav_active_bg: Option<Rgba>,
    /// The bar beside the active navigation item.
    pub nav_indicator: Rgba,
    /// The title bar's buttons: icon, icon under the pointer, background
    /// under the pointer, and the close button's.
    pub caption_icon: Rgba,
    pub caption_icon_hover: Rgba,
    pub caption_hover: Rgba,
    pub close_hover: Rgba,
    /// The keyboard focus ring.
    pub focus: Rgba,
    /// The accent, for links and progress (`--system-accent-color`).
    pub accent: Rgba,
    /// Sliders (`slider.scss`, the same bar as the panel's).
    pub slider: SliderColors,
    /// Corner radius of controls, buttons and cards.
    pub radius: f32,
    pub button_radius: f32,
    pub card_radius: f32,
    /// Fonts: text, page titles (Segoe UI Variable Display), descriptions
    /// (Segoe UI Variable Small), icons.
    pub font: &'static str,
    pub title_font: &'static str,
    pub small_font: &'static str,
    pub icon_font: &'static str,
}

/// `accentLight3`, which [`Accent`] doesn't keep: Windows 11's primary button
/// in dark mode.
fn accent_light3(colors: &Value) -> u32 {
    let text = match colors.get("accentLight3") {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(Value::Object(o)) => o.get("hex").and_then(Value::as_str),
        _ => None,
    };
    text.and_then(parse_hex).unwrap_or(0x99ebff)
}

impl Look {
    /// The look for the system's theme. `colors` is the last
    /// `update-colors` payload; `native_mica` says whether DWM can draw Mica
    /// (Windows 11 22H2 or later).
    pub fn new(theme: &Theme, colors: &Value, native_mica: bool) -> Self {
        let a: Accent = theme.accent;
        let light3 = accent_light3(colors);
        let dark = theme.dark;
        // `processTheme`: no transparency on Windows 10
        let mica = native_mica && theme.windows11 && theme.transparency;
        let (font, title_font, small_font) = if theme.variable_font {
            (
                "Segoe UI Variable Text",
                "Segoe UI Variable Display",
                "Segoe UI Variable Small",
            )
        } else {
            ("Segoe UI", "Segoe UI", "Segoe UI")
        };
        let base = |light: u32, dark_value: u32| rgb(if dark { dark_value } else { light });
        let base_a = |light: u32, dark_value: u32| rgba(if dark { dark_value } else { light });
        if theme.windows11 {
            Self {
                windows11: true,
                dark,
                mica,
                window_bg: (!mica).then(|| base(0xf1f3f9, 0x202020)),
                sidebar_bg: None,
                text: base(0x000000, 0xffffff),
                text_mid: base(0x333333, 0xbbbbbb),
                card_bg: Some(base_a(0xffffff98, 0xffffff0a)),
                // Drawn in light mode only: on a dark page the edge reads as a
                // pale line around the card
                card_border: (!dark).then(|| rgba(0x00000014)),
                win10_row_bg: base(0xe4e4e4, 0x1f1f1f),
                child_border: base_a(0x5c5c5c2b, 0x9797972b),
                control_bg: base_a(0xffffff98, 0xffffff0a),
                control_hover: base_a(0xfffffffa, 0xb1b1b123),
                control_border: base_a(0x5c5c5c2b, 0x9797972b),
                input_border: base_a(0x000000c4, 0xffffffc4),
                input_border_hover: base_a(0x000000c4, 0xffffffc4),
                button_bg: base_a(0xffffffc4, 0x8a8a8a2b),
                button_hover: base_a(0xfffffffa, 0xb1b1b123),
                button_border: base_a(0x5c5c5c2b, 0x9797972b),
                primary_bg: rgb(if dark { light3 } else { a.dark1 }),
                primary_hover: rgb(if dark { a.light2 } else { a.dark2 }),
                primary_text: base(0xf1f3f9, 0x202020),
                switch_on: rgb(if dark { a.light2 } else { a.dark2 }),
                switch_on_knob: base(0xf1f3f9, 0x202020),
                nav_hover: base_a(0x16161626, 0xffffff26),
                nav_active_bg: Some(base_a(0x16161626, 0xffffff26)),
                nav_indicator: rgb(if dark { a.light2 } else { a.dark2 }),
                caption_icon: rgb(0x888888),
                caption_icon_hover: base(0x000000, 0xffffff),
                caption_hover: rgba(0x7a7a7a33),
                close_hover: rgba(0xe81123e6),
                focus: base(0x000000, 0xffffff),
                accent: rgb(a.system),
                slider: SliderColors {
                    track: base(0x868686, 0x9b9b9b),
                    fill: rgb(if dark { a.light2 } else { a.dark1 }),
                    thumb: rgb(if dark { a.light2 } else { a.dark1 }),
                    ring: base(0xffffff, 0x414141),
                    edge: thumb_edge(dark),
                },
                radius: 5.0,
                button_radius: 6.0,
                card_radius: 4.0,
                font,
                title_font,
                small_font,
                icon_font: theme.icon_font(),
            }
        } else {
            Self {
                windows11: false,
                dark,
                mica: false,
                window_bg: Some(base(0xffffff, 0x030303)),
                sidebar_bg: Some(base(0xe4e4e4, 0x1f1f1f)),
                text: base(0x000000, 0xffffff),
                text_mid: base(0x333333, 0xbbbbbb),
                card_bg: None,
                card_border: None,
                win10_row_bg: base(0xe4e4e4, 0x1f1f1f),
                child_border: base(0xffffff, 0x030303),
                control_bg: base(0xffffff, 0x030303),
                control_hover: base(0xffffff, 0x030303),
                control_border: base(0x555555, 0x6f6f6f),
                input_border: base(0x555555, 0x6f6f6f),
                input_border_hover: base(0x000000, 0xffffff),
                button_bg: base(0xc0c0c0, 0x454545),
                button_hover: base(0xc0c0c0, 0x454545),
                button_border: base(0xc0c0c0, 0x454545),
                primary_bg: base(0xc0c0c0, 0x454545),
                primary_hover: base(0xc0c0c0, 0x454545),
                primary_text: base(0x000000, 0xffffff),
                switch_on: rgb(a.system),
                switch_on_knob: rgb(0xffffff),
                nav_hover: base_a(0x16161626, 0xffffff26),
                nav_active_bg: None,
                nav_indicator: rgb(a.system),
                caption_icon: rgb(0x888888),
                caption_icon_hover: base(0x000000, 0xffffff),
                caption_hover: rgba(0x7a7a7a33),
                close_hover: rgba(0xe81123e6),
                focus: base(0x000000, 0xffffff),
                accent: rgb(a.system),
                slider: SliderColors {
                    track: base_a(0x0000006b, 0xffffff6b),
                    fill: rgb(a.medium),
                    thumb: rgb(a.system),
                    ring: rgb(a.system),
                    edge: rgb(a.system),
                },
                radius: 0.0,
                button_radius: 0.0,
                card_radius: 0.0,
                font,
                title_font,
                small_font,
                icon_font: theme.icon_font(),
            }
        }
    }

    /// Windows 11 with Segoe UI Variable installed and the Sun Valley
    /// setting on: the title bar and navigation use Segoe UI Variable.
    pub fn variable_font(&self) -> bool {
        self.windows11 && self.font == "Segoe UI Variable Text"
    }

    /// The background a menu (a select's list) draws.
    pub fn menu_bg(&self) -> Rgba {
        match (self.windows11, self.dark) {
            (true, true) => rgb(0x2c2c2c),
            (true, false) => rgb(0xf9f9f9),
            (false, true) => rgb(0x2b2b2b),
            (false, false) => rgb(0xf2f2f2),
        }
    }

    /// The solid colour behind everything, for controls that need one (a
    /// select's list over Mica).
    pub fn solid_bg(&self) -> Rgba {
        self.window_bg.unwrap_or(if self.dark {
            rgb(0x202020)
        } else {
            rgb(0xf1f3f9)
        })
    }
}

fn hsla(c: Rgba) -> Hsla {
    c.into()
}

/// Pushes the look into gpui-component's global theme, so its text boxes,
/// tooltips, scroll bars and markdown match the window.
/// The theme is global to the app; only the settings window uses
/// gpui-component, so that is safe. Every window is redrawn.
pub fn apply_component_theme(look: &Look, cx: &mut App) {
    let mode = if look.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if ComponentTheme::global(cx).mode != mode {
        // Loads that mode's built-in colours; ours go over them below
        ComponentTheme::change(mode, None, cx);
    }
    let look = *look;
    ComponentTheme::update(cx, move |theme| {
        let text = hsla(look.text);
        let bg = hsla(look.solid_bg());
        let menu = hsla(look.menu_bg());
        let hover = hsla(look.nav_hover);
        theme.font_family = look.font.into();
        theme.font_size = px(14.0);
        theme.radius = px(look.radius);
        theme.radius_lg = px(look.radius.max(look.card_radius));
        theme.shadow = look.windows11;
        // gpui-component's root paints this over the whole window, so over
        // Mica it must let the backdrop through; menus and lists keep their
        // own solid colours below
        theme.colors.background = if look.mica {
            gpui::transparent_black()
        } else {
            bg
        };
        theme.colors.foreground = text;
        theme.colors.muted = hsla(look.control_bg);
        theme.colors.muted_foreground = hsla(look.text_mid);
        theme.colors.border = hsla(look.control_border);
        theme.colors.input = hsla(look.control_border);
        theme.colors.ring = hsla(look.focus);
        theme.colors.caret = text;
        theme.colors.selection = hsla(look.accent).opacity(0.4);
        theme.colors.primary = hsla(look.switch_on);
        theme.colors.primary_hover = hsla(look.primary_hover);
        theme.colors.primary_active = hsla(look.primary_hover);
        theme.colors.primary_foreground = hsla(look.primary_text);
        theme.colors.accent = hover;
        theme.colors.accent_foreground = text;
        theme.colors.popover = menu;
        theme.colors.popover_foreground = text;
        theme.colors.list = menu;
        theme.colors.list_hover = hover;
        theme.colors.list_active = hover;
        theme.colors.list_active_border = hsla(look.nav_indicator);
        // Windows 11 draws an off switch hollow with a dark edge; the
        // component has no edge, so a faint fill stands in for it
        theme.colors.switch = if look.windows11 {
            hsla(rgba(if look.dark { 0xffffff26 } else { 0x00000026 }))
        } else {
            hsla(look.button_bg)
        };
        theme.colors.switch_thumb = hsla(look.input_border);
        theme.colors.slider_bar = hsla(look.switch_on);
        theme.colors.slider_thumb = hsla(look.switch_on);
        theme.colors.link = text;
        theme.colors.link_hover = hsla(look.text_mid);
        theme.colors.link_active = hsla(look.text_mid);
        theme.colors.progress_bar = hsla(look.accent);
        theme.colors.scrollbar = gpui::transparent_black();
        theme.colors.scrollbar_thumb = hsla(rgba(0x7a7a7aff));
        theme.colors.scrollbar_thumb_hover = hsla(rgba(0x7a7a7aff));
        theme.colors.window_border = hsla(look.control_border);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mica_needs_windows_11_22h2_and_transparency() {
        let theme = Theme::default();
        assert!(Look::new(&theme, &Value::Null, true).mica);
        assert!(Look::new(&theme, &Value::Null, true).window_bg.is_none());
        assert!(!Look::new(&theme, &Value::Null, false).mica);
        let opaque = Theme {
            transparency: false,
            ..theme
        };
        assert_eq!(
            Look::new(&opaque, &Value::Null, true).window_bg,
            Some(rgb(0x202020))
        );
        let win10 = Theme {
            windows11: false,
            ..theme
        };
        let look = Look::new(&win10, &Value::Null, true);
        assert!(!look.mica);
        assert_eq!(look.window_bg, Some(rgb(0x030303)));
        assert_eq!(look.sidebar_bg, Some(rgb(0x1f1f1f)));
    }

    #[test]
    fn accent_reaches_toggles_and_buttons() {
        let colors = json!({
            "accent": { "hex": "#112233" },
            "accentDark1": { "hex": "#010101" },
            "accentDark2": { "hex": "#020202" },
            "accentLight2": { "hex": "#0a0a0a" },
            "accentLight3": { "hex": "#0b0b0b" },
        });
        let mut theme = Theme {
            accent: Accent::from_colors(&colors),
            ..Theme::default()
        };
        let dark = Look::new(&theme, &colors, false);
        assert_eq!(dark.switch_on, rgb(0x0a0a0a));
        assert_eq!(dark.primary_bg, rgb(0x0b0b0b));
        theme.dark = false;
        let light = Look::new(&theme, &colors, false);
        assert_eq!(light.switch_on, rgb(0x020202));
        assert_eq!(light.primary_bg, rgb(0x010101));
        theme.windows11 = false;
        assert_eq!(Look::new(&theme, &colors, false).switch_on, rgb(0x112233));
    }
}
