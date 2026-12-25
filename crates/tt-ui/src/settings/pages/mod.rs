//! One file per page, each with `pub fn render(ui: &mut Ui) -> Vec<AnyElement>`
//! returning the page's sections. See `../README.md`.

pub mod debug;
pub mod features;
pub mod general;
pub mod hotkeys;
pub mod light_sensor;
pub mod monitors;
pub mod time;
pub mod updates;

use gpui::AnyElement;

use super::model::Page;
use super::window::Ui;

/// The shown page's sections.
pub fn render(page: Page, ui: &mut Ui) -> Vec<AnyElement> {
    match page {
        Page::General => general::render(ui),
        Page::Monitors => monitors::render(ui),
        Page::Features => features::render(ui),
        Page::Time => time::render(ui),
        Page::Hotkeys => hotkeys::render(ui),
        Page::LightSensor => light_sensor::render(ui),
        Page::Updates => updates::render(ui),
        Page::Debug => debug::render(ui),
    }
}
