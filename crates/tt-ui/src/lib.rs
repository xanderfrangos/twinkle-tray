//! The UI, drawn with GPUI (plan section 4.5).
//!
//! Phase 5c step 1: the flyout panel and the hotkey overlay ([`Panel`]),
//! ported from `src/components/BrightnessPanel.jsx` and the components and
//! styles it uses. Settings and intro arrive with phase 5d. This crate has no
//! Win32 code: `tt-shell` creates the windows and the flyout's composition
//! card, and the views talk to the core only through the UI messages
//! `tt-host` already sends and receives (plan section 13.4).
//!
//! # Using the panel
//!
//! ```ignore
//! let panel = cx.new(|cx| Panel::new(PanelOptions { send, on_card }, window, cx));
//! // Every host-to-page message, by channel:
//! panel.update(cx, |panel, cx| panel.host_event("monitors-updated", &monitors, cx));
//! // Shown and hidden, by the shell:
//! panel.update(cx, |panel, cx| panel.set_visible(true, window, cx));
//! ```
//!
//! - `send` gets every page-to-host message as the React panel sent it
//!   (channel and JSON payload), for `App::handle_ui_message` or the shell
//!   (`blur-panel`, `open-settings`).
//! - `on_card` gets the card's rectangle after layout. The card keeps its
//!   natural height and rests in the [`Placement`] corner; outside it the
//!   view draws nothing, so the shell's material, clip, border and shadow
//!   go there.
//! - The behaviour is in [`model::PanelModel`], which needs no window and is
//!   what the tests drive; [`Panel`] draws it and forwards input.
//!
//! `examples/panel.rs` opens the panel with made-up displays and captures it
//! in each style and theme. `examples/text_check.rs` is check G3.
//!
//! Comments name rows of `FEATURE_CHECKLIST.md` (C19, K8, …) where a row
//! drives the code.

#![forbid(unsafe_code)]

pub mod fluent;
pub mod i18n;
mod icons;
mod json;
pub mod model;
pub mod motion;
mod panel;
pub mod text;
pub mod theme;

pub use icons::Icons;
pub use model::{DisplayMode, PanelModel};
pub use panel::{CARD_WIDTH, CardLayout, OVERLAY_WIDTH, Panel, PanelOptions, Placement, Send};
pub use text::{Paragraph, paragraph};
pub use theme::{Accent, Fonts, Palette, Theme};
pub mod intro;
pub mod settings;
