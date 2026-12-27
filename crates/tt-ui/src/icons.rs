//! The few icons gpui-component draws in the controls of ours that still
//! use it (text boxes, tooltips, the changelog), as GPUI assets. Without an
//! asset source every one of its icons drew nothing. Register with
//! `gpui_platform::application().with_assets(tt_ui::Icons)`.
//!
//! Our controls draw Windows' icon font instead (Segoe Fluent Icons or
//! Segoe MDL2 Assets), as the React pages did, except the expand arrow,
//! which turns: it is an SVG drawn to the font's lines (`tt/`).

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

/// gpui-component's icon paths, drawn as simple 24 px strokes.
const ICONS: &[(&str, &str)] = &[
    ("icons/check.svg", "<path d='M5 12.5l4.5 4.5L19 7.5'/>"),
    ("icons/chevron-down.svg", "<path d='M6 9l6 6 6-6'/>"),
    ("icons/chevron-up.svg", "<path d='M6 15l6-6 6 6'/>"),
    ("icons/chevron-left.svg", "<path d='M15 6l-6 6 6 6'/>"),
    ("icons/chevron-right.svg", "<path d='M9 6l6 6-6 6'/>"),
    ("icons/close.svg", "<path d='M6 6l12 12M18 6L6 18'/>"),
    ("icons/minus.svg", "<path d='M5 12h14'/>"),
    ("icons/plus.svg", "<path d='M5 12h14M12 5v14'/>"),
    (
        "icons/copy.svg",
        "<rect x='8' y='8' width='12' height='12' rx='2'/><path d='M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2'/>",
    ),
];

/// Ours, whole SVGs on a 16 px em: the expand arrows of Segoe Fluent Icons
/// and Segoe MDL2 Assets (`E70D`), drawn to the same lines so they can turn
/// (GPUI turns an SVG, not text).
const OWN: &[(&str, &str)] = &[
    (
        "tt/expand-fluent.svg",
        "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16' viewBox='0 0 16 16' \
         fill='none' stroke='currentColor' stroke-width='1' stroke-linecap='round' \
         stroke-linejoin='round'><path d='M2.5 5.5L8 11l5.5-5.5'/></svg>",
    ),
    (
        "tt/expand-mdl2.svg",
        "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16' viewBox='0 0 16 16' \
         fill='none' stroke='currentColor' stroke-width='1' stroke-linecap='butt' \
         stroke-linejoin='miter'><path d='M0.5 4L8 11.5 15.5 4'/></svg>",
    ),
];

/// The icons, for [`gpui::Application::with_assets`].
pub struct Icons;

fn svg(body: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' \
         fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' \
         stroke-linejoin='round'>{body}</svg>"
    )
}

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, whole)) = OWN.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(whole.as_bytes())));
        }
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, body)| Cow::Owned(svg(body).into_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .chain(OWN)
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_icons_load_and_others_dont() {
        let check = Icons.load("icons/check.svg").unwrap().unwrap();
        let text = std::str::from_utf8(&check).unwrap();
        assert!(text.starts_with("<svg") && text.contains("M5 12.5"));
        assert!(Icons.load("icons/nothing.svg").unwrap().is_none());
        assert_eq!(Icons.list("icons/").unwrap().len(), ICONS.len());
        let expand = Icons.load("tt/expand-fluent.svg").unwrap().unwrap();
        assert!(std::str::from_utf8(&expand).unwrap().contains("M2.5 5.5"));
        assert_eq!(Icons.list("tt/").unwrap().len(), OWN.len());
    }
}
