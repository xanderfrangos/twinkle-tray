//! Where the flyout window goes (plan section 7.3, "Geometry"). Pure: the
//! screen is read elsewhere (`screen.rs`) and passed in, so every taskbar
//! layout can be tested here.
//!
//! The window never moves while it animates, and its edges lie on the
//! edges the card can slide through: the taskbar's inner edge (the "clip
//! edge") and the side of the work area the card rests against. The window's
//! own bounds clip the card, so nothing can reach the taskbar or another
//! display.

use crate::Rect;

/// A side of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

impl Edge {
    /// The old app's names: `"LEFT"`, `"TOP"`, `"RIGHT"`, `"BOTTOM"`
    /// (`repositionPanel`, `electron.js:4329`; the panel's `taskbar` event).
    pub fn name(self) -> &'static str {
        match self {
            Edge::Left => "LEFT",
            Edge::Top => "TOP",
            Edge::Right => "RIGHT",
            Edge::Bottom => "BOTTOM",
        }
    }
}

/// A corner of the window, as `gpui::Corner` names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// A taskbar as measured: its window's rectangle in physical pixels and the
/// side of its monitor it is on. When it auto-hides, the rectangle keeps the
/// taskbar's size; only its position changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taskbar {
    pub edge: Edge,
    pub rect: Rect,
    pub auto_hide: bool,
}

/// One monitor, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub monitor: Rect,
    pub work: Rect,
    /// Effective DPI / 96.
    pub scale: f32,
    /// `None` when the monitor shows no taskbar.
    pub taskbar: Option<Taskbar>,
}

/// The `overrideTaskbarPosition` and `overrideTaskbarGap` settings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TaskbarOverride {
    pub edge: Option<Edge>,
    /// The distance from the monitor's edge to the flyout, in DIPs.
    pub gap: Option<f32>,
}

/// What to place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    /// The card's size in DIPs, as the view lays it out.
    pub card_width: f32,
    pub card_height: f32,
    /// The hotkey overlay rather than the panel.
    pub overlay: bool,
    /// The Windows 11 style (inset card, shadow margin) rather than
    /// Windows 10's flush one.
    pub windows11: bool,
}

/// Where the window goes and how the view lays itself out in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The window's rectangle in physical pixels.
    pub window: Rect,
    /// The monitor's scale (effective DPI / 96).
    pub scale: f32,
    /// The side the taskbar is on (after any override).
    pub taskbar_edge: Edge,
    /// How the card comes in and goes out.
    pub motion: Motion,
    /// The window corner the card rests in.
    pub corner: Corner,
    /// The card's distance from the two window edges of `corner`, in DIPs.
    /// The other two sides keep the shadow margin, the same size on Windows
    /// 11, so the window is the card plus twice this.
    pub inset: f32,
    pub overlay: bool,
}

/// How the card comes in when the flyout opens, and goes out when it closes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Fades in and out where it rests (the Windows 10 overlay, which
    /// touches no edge).
    Fade,
    /// Slides in from fully beyond the edge, and back out (Windows 10).
    Through(Edge),
    /// Slides in from `distance` DIPs off its place towards `from`, and back
    /// out there, cut by the window's edge, with no fade (Windows 11).
    Shift { from: Edge, distance: f32 },
}

/// How far the Windows 11 card slides in: `translateX(220px)` (and
/// `translateY(220px)` for the overlay) in `panel.scss`.
pub const WIN11_SHIFT: f32 = 220.0;

/// The card's distance from the work area on Windows 11 (`top: 12px; left:
/// 12px; width: calc(100vw - 24px)` in `panel.scss`), and the shadow's room
/// on its other sides. Windows 10's card is flush with the edges.
const WIN11_INSET: f32 = 12.0;
/// The Windows 10 overlay's offset from the work area's left and the
/// monitor's top (`panelOffset + 10`, `panelOffset + 20` in
/// `hotkeyOverlayShow`, `electron.js:2150`).
const WIN10_OVERLAY_X: f32 = 50.0;
const WIN10_OVERLAY_Y: f32 = 60.0;
/// Used when an auto-hidden taskbar's thickness can't be read.
const DEFAULT_TASKBAR: f32 = 48.0;

fn px(dip: f32, scale: f32) -> i32 {
    (dip * scale).round() as i32
}

/// Which side of `monitor` a taskbar rectangle is on: the side it is
/// closest to along its short axis.
pub fn edge_of(taskbar: Rect, monitor: Rect) -> Edge {
    let width = taskbar.right - taskbar.left;
    let height = taskbar.bottom - taskbar.top;
    if width >= height {
        let to_top = (taskbar.top - monitor.top).abs();
        let to_bottom = (monitor.bottom - taskbar.bottom).abs();
        if to_top < to_bottom {
            Edge::Top
        } else {
            Edge::Bottom
        }
    } else {
        let to_left = (taskbar.left - monitor.left).abs();
        let to_right = (monitor.right - taskbar.right).abs();
        if to_left < to_right {
            Edge::Left
        } else {
            Edge::Right
        }
    }
}

/// The side the work area is cut on, as `taskbarPosition` worked it out
/// when nothing better was known.
fn edge_from_work_area(monitor: Rect, work: Rect) -> Edge {
    if work.left > monitor.left {
        Edge::Left
    } else if work.top > monitor.top {
        Edge::Top
    } else if work.right < monitor.right {
        Edge::Right
    } else {
        Edge::Bottom
    }
}

fn side(rect: Rect, edge: Edge) -> i32 {
    match edge {
        Edge::Left => rect.left,
        Edge::Top => rect.top,
        Edge::Right => rect.right,
        Edge::Bottom => rect.bottom,
    }
}

fn set_side(rect: &mut Rect, edge: Edge, value: i32) {
    match edge {
        Edge::Left => rect.left = value,
        Edge::Top => rect.top = value,
        Edge::Right => rect.right = value,
        Edge::Bottom => rect.bottom = value,
    }
}

/// `value` pixels in from the monitor's `edge`.
fn inward(monitor: Rect, edge: Edge, value: i32) -> i32 {
    match edge {
        Edge::Left | Edge::Top => side(monitor, edge) + value,
        Edge::Right | Edge::Bottom => side(monitor, edge) - value,
    }
}

/// The area the flyout may use: the work area, with the taskbar side moved
/// to the clip edge (plan 7.3 geometry step 3).
fn usable_area(screen: &Screen, edge: Edge, overrides: &TaskbarOverride) -> Rect {
    let mut area = screen.work;
    if let Some(gap) = overrides.gap {
        set_side(
            &mut area,
            edge,
            inward(screen.monitor, edge, px(gap.max(0.0), screen.scale)),
        );
        return area;
    }
    let Some(taskbar) = screen.taskbar else {
        return area;
    };
    // An auto-hidden taskbar leaves the work area whole; the flyout still
    // stops where the taskbar shows. Only when the taskbar really takes no
    // room (per-monitor auto-hide mods leave the global setting stale), as
    // `taskbarActuallyHidden` checks.
    let hidden = side(screen.work, edge) == side(screen.monitor, edge);
    if taskbar.auto_hide && hidden && taskbar.edge == edge {
        let r = taskbar.rect;
        let measured = match edge {
            Edge::Top | Edge::Bottom => r.bottom - r.top,
            Edge::Left | Edge::Right => r.right - r.left,
        };
        let limit = match edge {
            Edge::Top | Edge::Bottom => (screen.monitor.bottom - screen.monitor.top) / 2,
            Edge::Left | Edge::Right => (screen.monitor.right - screen.monitor.left) / 2,
        };
        let thickness = if measured > 4 && measured < limit {
            measured
        } else {
            px(DEFAULT_TASKBAR, screen.scale)
        };
        set_side(&mut area, edge, inward(screen.monitor, edge, thickness));
    }
    area
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let left = a.left.max(b.left);
    let top = a.top.max(b.top);
    Rect {
        left,
        top,
        right: a.right.min(b.right).max(left),
        bottom: a.bottom.min(b.bottom).max(top),
    }
}

/// Places a card of `request`'s size on `screen`.
pub fn place(screen: &Screen, request: &Request, overrides: &TaskbarOverride) -> Placement {
    let scale = if screen.scale > 0.0 {
        screen.scale
    } else {
        1.0
    };
    let edge = overrides.edge.unwrap_or_else(|| {
        screen
            .taskbar
            .map(|t| t.edge)
            .unwrap_or_else(|| edge_from_work_area(screen.monitor, screen.work))
    });
    let screen = Screen { scale, ..*screen };
    let area = usable_area(&screen, edge, overrides);
    let inset = if request.windows11 { WIN11_INSET } else { 0.0 };
    let width = px(request.card_width + 2.0 * inset, scale);
    let height = px(request.card_height + 2.0 * inset, scale);

    if request.overlay && !request.windows11 {
        // Top left, away from every edge: it fades instead of sliding
        let left = area.left + px(WIN10_OVERLAY_X, scale);
        let top = (screen.monitor.top + px(WIN10_OVERLAY_Y, scale)).max(area.top);
        let window = intersect(
            Rect {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
            area,
        );
        return Placement {
            window,
            scale,
            taskbar_edge: edge,
            motion: Motion::Fade,
            corner: Corner::TopLeft,
            inset,
            overlay: true,
        };
    }

    if request.overlay {
        // Bottom centre of the area, above the taskbar when it is at the
        // bottom; it slides up through the bottom edge
        let left = area.left + ((area.right - area.left) - width) / 2;
        let window = intersect(
            Rect {
                left,
                top: area.bottom - height,
                right: left + width,
                bottom: area.bottom,
            },
            area,
        );
        return Placement {
            window,
            scale,
            taskbar_edge: edge,
            motion: Motion::Shift {
                from: Edge::Bottom,
                distance: WIN11_SHIFT,
            },
            corner: Corner::BottomLeft,
            inset,
            overlay: true,
        };
    }

    // The panel: in the trailing corner by the taskbar
    let corner = match edge {
        Edge::Bottom | Edge::Right => Corner::BottomRight,
        Edge::Top => Corner::TopRight,
        Edge::Left => Corner::BottomLeft,
    };
    let (left, right) = match corner {
        Corner::TopLeft | Corner::BottomLeft => (area.left, area.left + width),
        Corner::TopRight | Corner::BottomRight => (area.right - width, area.right),
    };
    let (top, bottom) = match corner {
        Corner::TopLeft | Corner::TopRight => (area.top, area.top + height),
        Corner::BottomLeft | Corner::BottomRight => (area.bottom - height, area.bottom),
    };
    Placement {
        window: intersect(
            Rect {
                left,
                top,
                right,
                bottom,
            },
            area,
        ),
        scale,
        taskbar_edge: edge,
        motion: if request.windows11 {
            // From the right, or from the left by a left taskbar. Electron's
            // left rule was nested in the wrong block and never applied, so
            // it came from the right there too.
            Motion::Shift {
                from: if edge == Edge::Left {
                    Edge::Left
                } else {
                    Edge::Right
                },
                distance: WIN11_SHIFT,
            }
        } else {
            Motion::Through(edge)
        },
        corner,
        inset,
        overlay: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// A 2560x1440 monitor at `x`, its taskbar `thick` px on `edge`.
    fn screen(x: i32, edge: Edge, thick: i32, auto_hide: bool, scale: f32) -> Screen {
        let monitor = rect(x, 0, x + 2560, 1440);
        let bar = match edge {
            Edge::Bottom => rect(x, 1440 - thick, x + 2560, 1440),
            Edge::Top => rect(x, 0, x + 2560, thick),
            Edge::Left => rect(x, 0, x + thick, 1440),
            Edge::Right => rect(x + 2560 - thick, 0, x + 2560, 1440),
        };
        let mut work = monitor;
        if !auto_hide {
            set_side(&mut work, edge, inward(monitor, edge, thick));
        }
        Screen {
            monitor,
            work,
            scale,
            taskbar: Some(Taskbar {
                edge,
                rect: bar,
                auto_hide,
            }),
        }
    }

    fn panel(windows11: bool) -> Request {
        Request {
            card_width: 356.0,
            card_height: 300.0,
            overlay: false,
            windows11,
        }
    }

    const NONE: TaskbarOverride = TaskbarOverride {
        edge: None,
        gap: None,
    };

    #[test]
    fn bottom_taskbar_windows11() {
        let p = place(
            &screen(0, Edge::Bottom, 48, false, 1.0),
            &panel(true),
            &NONE,
        );
        // 356 + 24 by 300 + 24, flush with the taskbar and the right edge
        assert_eq!(p.window, rect(2560 - 380, 1392 - 324, 2560, 1392));
        assert_eq!(p.corner, Corner::BottomRight);
        assert_eq!(
            p.motion,
            Motion::Shift {
                from: Edge::Right,
                distance: 220.0
            }
        );
        assert_eq!(p.taskbar_edge, Edge::Bottom);
        assert_eq!(p.inset, 12.0);
    }

    #[test]
    fn bottom_taskbar_windows10_is_flush() {
        let p = place(
            &screen(0, Edge::Bottom, 40, false, 1.0),
            &panel(false),
            &NONE,
        );
        assert_eq!(p.window, rect(2560 - 356, 1400 - 300, 2560, 1400));
        assert_eq!(p.inset, 0.0);
        assert_eq!(p.motion, Motion::Through(Edge::Bottom));
    }

    #[test]
    fn every_edge() {
        let s = |e| screen(0, e, 48, false, 1.0);
        let top = place(&s(Edge::Top), &panel(true), &NONE);
        assert_eq!(top.window, rect(2180, 48, 2560, 48 + 324));
        assert_eq!(top.corner, Corner::TopRight);
        let left = place(&s(Edge::Left), &panel(true), &NONE);
        assert_eq!(left.window, rect(48, 1440 - 324, 48 + 380, 1440));
        assert_eq!(left.corner, Corner::BottomLeft);
        // On the screen's bottom edge (checklist W15: the JavaScript raised
        // it by the taskbar's width)
        let right = place(&s(Edge::Right), &panel(true), &NONE);
        assert_eq!(right.window, rect(2512 - 380, 1440 - 324, 2512, 1440));
        assert_eq!(right.corner, Corner::BottomRight);
        // Windows 11 comes in from the right, or the left by a left taskbar
        let from = |p: Placement| match p.motion {
            Motion::Shift { from, .. } => from,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            [from(top), from(left), from(right)],
            [Edge::Right, Edge::Left, Edge::Right]
        );
    }

    #[test]
    fn auto_hide_stops_at_the_taskbar() {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            let s = screen(0, edge, 48, true, 1.0);
            assert_eq!(s.work, s.monitor);
            let p = place(&s, &panel(true), &NONE);
            assert_eq!(
                side(p.window, edge),
                inward(s.monitor, edge, 48),
                "{edge:?}"
            );
        }
    }

    #[test]
    fn auto_hide_setting_ignored_when_the_taskbar_takes_room() {
        // A per-monitor mod keeps this taskbar shown: the work area is cut
        let mut s = screen(0, Edge::Bottom, 48, false, 1.0);
        s.taskbar.as_mut().unwrap().auto_hide = true;
        let p = place(&s, &panel(true), &NONE);
        assert_eq!(p.window.bottom, 1392);
    }

    #[test]
    fn auto_hide_with_an_unreadable_thickness() {
        let mut s = screen(0, Edge::Bottom, 48, true, 1.5);
        s.taskbar.as_mut().unwrap().rect = rect(0, 1438, 2560, 1440);
        let p = place(&s, &panel(true), &NONE);
        assert_eq!(p.window.bottom, 1440 - 72);
    }

    #[test]
    fn scaling() {
        let p = place(
            &screen(0, Edge::Bottom, 72, false, 1.5),
            &panel(true),
            &NONE,
        );
        // 380 x 324 DIPs at 150%
        assert_eq!(p.window, rect(2560 - 570, 1368 - 486, 2560, 1368));
        assert_eq!(p.scale, 1.5);
        let p = place(
            &screen(0, Edge::Bottom, 60, false, 1.25),
            &panel(true),
            &NONE,
        );
        assert_eq!(p.window.right - p.window.left, 475);
        assert_eq!(p.window.bottom - p.window.top, 405);
    }

    #[test]
    fn secondary_monitors_left_and_right_of_the_primary() {
        let right = place(
            &screen(2560, Edge::Bottom, 48, false, 1.0),
            &panel(true),
            &NONE,
        );
        assert_eq!(right.window, rect(5120 - 380, 1392 - 324, 5120, 1392));
        let left = place(
            &screen(-2560, Edge::Bottom, 48, false, 1.0),
            &panel(true),
            &NONE,
        );
        assert_eq!(left.window, rect(-380, 1392 - 324, 0, 1392));
    }

    #[test]
    fn a_monitor_without_a_taskbar() {
        let mut s = screen(2560, Edge::Bottom, 48, false, 1.0);
        s.taskbar = None;
        s.work = s.monitor;
        let p = place(&s, &panel(true), &NONE);
        assert_eq!(p.window, rect(5120 - 380, 1440 - 324, 5120, 1440));
        // Without a taskbar window, the cut work area still says where
        s.work.left += 40;
        assert_eq!(place(&s, &panel(true), &NONE).taskbar_edge, Edge::Left);
    }

    #[test]
    fn a_card_larger_than_the_area_is_cut_to_it() {
        let mut big = panel(true);
        big.card_height = 2000.0;
        let p = place(&screen(0, Edge::Bottom, 48, false, 1.0), &big, &NONE);
        assert_eq!(p.window, rect(2180, 0, 2560, 1392));
    }

    #[test]
    fn overrides() {
        let s = screen(0, Edge::Bottom, 48, false, 1.0);
        let o = TaskbarOverride {
            edge: Some(Edge::Top),
            gap: Some(30.0),
        };
        let p = place(&s, &panel(true), &o);
        assert_eq!(p.window, rect(2180, 30, 2560, 30 + 324));
        let o = TaskbarOverride {
            edge: None,
            gap: Some(100.0),
        };
        assert_eq!(place(&s, &panel(true), &o).window.bottom, 1340);
    }

    #[test]
    fn overlay_windows11_bottom_centre() {
        let s = screen(0, Edge::Bottom, 48, false, 1.0);
        let r = Request {
            card_width: 192.0,
            card_height: 54.0,
            overlay: true,
            windows11: true,
        };
        let p = place(&s, &r, &NONE);
        assert_eq!(p.window, rect(1172, 1392 - 78, 1172 + 216, 1392));
        assert_eq!(
            p.motion,
            Motion::Shift {
                from: Edge::Bottom,
                distance: 220.0
            }
        );
        assert!(p.overlay);
        // Above an auto-hidden taskbar, on a secondary monitor
        let p = place(&screen(2560, Edge::Bottom, 48, true, 1.0), &r, &NONE);
        assert_eq!(p.window, rect(2560 + 1172, 1392 - 78, 2560 + 1388, 1392));
        // A top taskbar leaves it at the bottom of the work area
        let p = place(&screen(0, Edge::Top, 48, false, 1.0), &r, &NONE);
        assert_eq!(p.window.bottom, 1440);
        // Centred on the work area beside a left taskbar (checklist O13: the
        // JavaScript left out the work area's origin)
        let p = place(&screen(0, Edge::Left, 48, false, 1.0), &r, &NONE);
        assert_eq!(p.window, rect(48 + 1148, 1440 - 78, 48 + 1148 + 216, 1440));
    }

    #[test]
    fn overlay_windows10_top_left_fades() {
        let r = Request {
            card_width: 66.0,
            card_height: 138.0,
            overlay: true,
            windows11: false,
        };
        let p = place(&screen(0, Edge::Bottom, 40, false, 1.0), &r, &NONE);
        assert_eq!(p.window, rect(50, 60, 116, 198));
        assert_eq!(p.motion, Motion::Fade);
        assert_eq!(p.corner, Corner::TopLeft);
        // Right of a left taskbar, at 150%
        let p = place(&screen(0, Edge::Left, 60, false, 1.5), &r, &NONE);
        assert_eq!(p.window, rect(60 + 75, 90, 60 + 75 + 99, 90 + 207));
    }

    #[test]
    fn edges_of_taskbar_windows() {
        let m = rect(-1920, 0, 0, 1080);
        assert_eq!(edge_of(rect(-1920, 1032, 0, 1080), m), Edge::Bottom);
        assert_eq!(edge_of(rect(-1920, 0, 0, 48), m), Edge::Top);
        assert_eq!(edge_of(rect(-1920, 0, -1872, 1080), m), Edge::Left);
        assert_eq!(edge_of(rect(-48, 0, 0, 1080), m), Edge::Right);
        // Auto-hidden: moved almost off the monitor, size kept
        assert_eq!(edge_of(rect(-1920, 1078, 0, 1126), m), Edge::Bottom);
    }
}
