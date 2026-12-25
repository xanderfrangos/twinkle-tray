//! Pieces drawn the same way in the flyout panel and the settings window:
//! the slider bar (`slider.scss`, shared by the React panel and settings
//! window through `Slider.jsx`).

use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, BoxShadow, Rgba, SharedString, div, ease_in_out,
    point, px, relative,
};

/// A slider bar's colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliderColors {
    pub track: Rgba,
    pub fill: Rgba,
    /// The thumb (Windows 11: the dot in its centre).
    pub thumb: Rgba,
    /// The ring around the Windows 11 thumb (`--slider-thumb-border`).
    pub ring: Rgba,
    /// The ring's 1 px edge, as Windows 11's own slider draws it, so a white
    /// ring still shows on a light background.
    pub edge: Rgba,
}

/// The height of a Windows 11 bar.
pub const WIN11_BAR_HEIGHT: f32 = 18.0;
/// How far inside each end of a Windows 11 bar the thumb's centre stops.
pub const WIN11_INSET: f32 = 5.0;
/// The height of a Windows 10 bar.
pub const WIN10_BAR_HEIGHT: f32 = 24.0;
/// How far inside each end of a Windows 10 bar the thumb's centre stops.
pub const WIN10_INSET: f32 = 4.0;

/// T7: a Windows 11 bar's track, fill and thumb, for an 18 px tall bar at
/// `level` (0 to 1). The thumb's centre runs from 5 px inside one end to
/// 5 px inside the other, as a range input's does. `thumb` false leaves it
/// out (O16). `key` names the thumb's grow animation and must change with
/// `hot` (under the pointer or dragged).
pub fn win11_bar(
    level: f32,
    hot: bool,
    key: impl Into<SharedString>,
    colors: SliderColors,
    thumb: bool,
) -> Vec<AnyElement> {
    let mut parts = vec![
        div()
            .absolute()
            .top(px(7.0))
            .left_0()
            .w_full()
            .h(px(4.0))
            .rounded_full()
            .bg(colors.track)
            .into_any_element(),
        div()
            .absolute()
            .top(px(7.0))
            .left_0()
            .w(relative(level))
            .h(px(4.0))
            .rounded_full()
            .bg(colors.fill)
            .into_any_element(),
    ];
    if !thumb {
        return parts;
    }
    // K14: the dot grows from 10 to 13 px and the ring thins
    let (from, to) = if hot { (10.0, 13.0) } else { (13.0, 10.0) };
    parts.push(
        div()
            .absolute()
            .top_0()
            .left_0()
            .right(px(2.0 * WIN11_INSET))
            .h_full()
            .child(
                div()
                    .absolute()
                    .left(relative(level))
                    .ml(px(WIN11_INSET - 9.0))
                    .size(px(18.0))
                    .rounded_full()
                    .bg(colors.ring)
                    .border_1()
                    .border_color(colors.edge)
                    // `0 0.5px 3px 0 rgba(0,0,0,0.6)`, cast by the 10 px dot
                    // (the ring is a spread shadow over it), so the ring
                    // hides all but its edge. GPUI's blur is the gaussian's
                    // deviation, half of CSS's blur radius.
                    .shadow(vec![BoxShadow {
                        color: gpui::black().opacity(0.6),
                        offset: point(px(0.0), px(0.5)),
                        blur_radius: px(1.5),
                        spread_radius: px(-4.0),
                        inset: false,
                    }])
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().rounded_full().bg(colors.thumb).with_animation(
                        key.into(),
                        Animation::new(Duration::from_millis(150)).with_easing(ease_in_out),
                        move |dot, t| dot.size(px(from + (to - from) * t)),
                    )),
            )
            .into_any_element(),
    );
    parts
}

/// T6: a Windows 10 bar's 2 px track, fill and 8 × 24 thumb, for a 24 px
/// tall bar at `level` (0 to 1).
pub fn win10_bar(level: f32, colors: SliderColors) -> Vec<AnyElement> {
    vec![
        div()
            .absolute()
            .top(px(11.0))
            .left_0()
            .w_full()
            .h(px(2.0))
            .bg(colors.track)
            .into_any_element(),
        div()
            .absolute()
            .top(px(11.0))
            .left_0()
            .w(relative(level))
            .h(px(2.0))
            .bg(colors.fill)
            .into_any_element(),
        div()
            .absolute()
            .top_0()
            .left_0()
            .right(px(2.0 * WIN10_INSET))
            .h_full()
            .child(
                div()
                    .absolute()
                    .left(relative(level))
                    .top_0()
                    .w(px(2.0 * WIN10_INSET))
                    .h(px(WIN10_BAR_HEIGHT))
                    .rounded(px(20.0))
                    .bg(colors.thumb),
            )
            .into_any_element(),
    ]
}
