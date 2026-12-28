//! The flyout window's composition tree (plan section 7.3, "Visual tree"):
//!
//! ```text
//! root
//! └─ panel          offset (slide) and opacity (fade) animated
//!    ├─ shadow      a plain sprite behind the card, inset by the radius
//!    ├─ card        rounded clip
//!    │  ├─ base     the material
//!    │  └─ top      its colour layer (and grain)
//!    ├─ content     GPUI's swap chain, the size of the window
//!    └─ border      1 px stroke
//! ```
//!
//! The content is a sibling of the card that slides with it, not a child of
//! the clip, so GPUI's own rounding draws the panel's edge. Everything is in
//! physical pixels.

use super::host::{self, CONTENT_SIZE};
use super::material::{self, Material};
use crate::flyout::geometry::{Edge, Motion};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBatchTypes, CompositionRoundedRectangleGeometry, CompositionSpriteShape, Compositor,
    ContainerVisual, DropShadow, ShapeVisual, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, Interface as _, Result, h};
use windows_numerics::{Vector2, Vector3};

/// Slide in: experiment 11's curve and length.
const SLIDE_IN_MS: i64 = 267;
const SLIDE_OUT_MS: i64 = 200;
const FADE_IN_MS: i64 = 150;
const FADE_OUT_MS: i64 = 120;
/// The Windows 11 slide in, as Electron's: `transform 0.5s
/// cubic-bezier(0.075, 0.82, 0.165, 1)` in `panel.scss`.
const SHIFT_IN_MS: i64 = 500;
/// Its slide back out. Electron's card vanished at once; this goes back the
/// way it came, all the way out of the window so it doesn't vanish half
/// seen, on the same curve so it moves away from the first frame. Played
/// backwards, the curve would hold still for most of the time and then jump.
const SHIFT_OUT_MS: i64 = 200;
/// How long a slide may take to report its end before the flyout ends it
/// itself: composition animations don't run while the displays are off,
/// and their end is never reported then.
pub(crate) const SLIDE_BACKSTOP_MS: u32 = SHIFT_IN_MS as u32 + 300;
type Curve = (Vector2, Vector2);
const EASE: Curve = (Vector2 { X: 0.1, Y: 0.9 }, Vector2 { X: 0.2, Y: 1.0 });
const EASE_OUT_CIRC: Curve = (Vector2 { X: 0.075, Y: 0.82 }, Vector2 { X: 0.165, Y: 1.0 });

/// The card's rectangle in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CardRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    pub scale: f32,
}

pub(crate) struct Tree {
    compositor: Compositor,
    target: DesktopWindowTarget,
    panel: ContainerVisual,
    shadow: SpriteVisual,
    drop: DropShadow,
    card: ContainerVisual,
    clip: CompositionRoundedRectangleGeometry,
    base: SpriteVisual,
    top: SpriteVisual,
    content: SpriteVisual,
    border: ShapeVisual,
    border_geometry: CompositionRoundedRectangleGeometry,
    border_shape: CompositionSpriteShape,
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = self.target.Close();
    }
}

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

impl Tree {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let compositor = host::compositor()?;
        let target = host::window_target(&compositor, hwnd)?;
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let panel = compositor.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&panel)?;

        let shadow = compositor.CreateSpriteVisual()?;
        shadow.SetBrush(&compositor.CreateColorBrushWithColor(Color {
            A: 255,
            R: 0,
            G: 0,
            B: 0,
        })?)?;
        let drop = compositor.CreateDropShadow()?;
        shadow.SetShadow(&drop)?;

        let card = compositor.CreateContainerVisual()?;
        let clip = compositor.CreateRoundedRectangleGeometry()?;
        card.SetClip(&compositor.CreateGeometricClipWithGeometry(&clip)?)?;
        let base = compositor.CreateSpriteVisual()?;
        let top = compositor.CreateSpriteVisual()?;
        card.Children()?.InsertAtTop(&base)?;
        card.Children()?.InsertAtTop(&top)?;

        let content = compositor.CreateSpriteVisual()?;
        content.SetSize(CONTENT_SIZE)?;

        let border = compositor.CreateShapeVisual()?;
        border.SetSize(CONTENT_SIZE)?;
        let border_geometry = compositor.CreateRoundedRectangleGeometry()?;
        let border_shape = compositor.CreateSpriteShapeWithGeometry(&border_geometry)?;
        border.Shapes()?.Append(&border_shape)?;

        let children = panel.Children()?;
        children.InsertAtTop(&shadow)?;
        children.InsertAtTop(&card)?;
        children.InsertAtTop(&content)?;
        children.InsertAtTop(&border)?;

        Ok(Tree {
            compositor,
            target,
            panel,
            shadow,
            drop,
            card,
            clip,
            base,
            top,
            content,
            border,
            border_geometry,
            border_shape,
        })
    }

    pub fn set_content(&self, chain: &IDXGISwapChain1) -> Result<()> {
        self.content
            .SetBrush(&host::swap_chain_brush(&self.compositor, chain)?)
    }

    pub fn set_material(&self, material: Material, dark: bool, windows11: bool) -> Result<()> {
        let layers = material::layers(&self.compositor, material, dark, windows11)?;
        self.base.SetBrush(&layers.base)?;
        match layers.top {
            Some((brush, opacity)) => {
                self.top.SetBrush(&brush)?;
                self.top.SetOpacity(opacity)?;
                self.top.SetIsVisible(true)?;
            }
            None => self.top.SetIsVisible(false)?,
        }
        // panel.scss: the inset 1 px edge and the drop shadow
        let edge = if dark {
            Color {
                A: 0x28,
                R: 0xC5,
                G: 0xC5,
                B: 0xC5,
            }
        } else {
            Color {
                A: 0x44,
                R: 0x41,
                G: 0x41,
                B: 0x41,
            }
        };
        self.border_shape
            .SetStrokeBrush(&self.compositor.CreateColorBrushWithColor(edge)?)?;
        self.drop.SetOpacity(if dark { 0.45 } else { 0.40 })?;
        Ok(())
    }

    /// Sizes the card, its clip, material, shadow and border.
    pub fn set_card(&self, r: CardRect) -> Result<()> {
        let size = v2(r.w.max(0.0), r.h.max(0.0));
        self.card.SetOffset(v3(r.x, r.y))?;
        self.card.SetSize(size)?;
        self.clip.SetSize(size)?;
        self.clip.SetCornerRadius(v2(r.radius, r.radius))?;
        self.base.SetSize(size)?;
        self.top.SetSize(size)?;
        // A plain sprite casts the shadow (a LayerVisual turns the card
        // black, experiment 1). Inset by the radius so its square corners
        // stay under the rounded card.
        let inset = r.radius.min(size.X / 2.0).min(size.Y / 2.0);
        self.shadow.SetOffset(v3(r.x + inset, r.y + inset))?;
        self.shadow
            .SetSize(v2(size.X - 2.0 * inset, size.Y - 2.0 * inset))?;
        self.drop.SetBlurRadius(12.0 * r.scale)?;
        self.drop.SetOffset(v3(0.0, 5.0 * r.scale))?;
        let stroke = r.scale.max(1.0).round();
        self.border_shape.SetStrokeThickness(stroke)?;
        self.border_geometry
            .SetOffset(v2(r.x + stroke / 2.0, r.y + stroke / 2.0))?;
        self.border_geometry
            .SetSize(v2((size.X - stroke).max(0.0), (size.Y - stroke).max(0.0)))?;
        let inner = (r.radius - stroke / 2.0).max(0.0);
        self.border_geometry.SetCornerRadius(v2(inner, inner))?;
        let visible = size.X > 0.0 && size.Y > 0.0;
        self.card.SetIsVisible(visible)?;
        self.shadow.SetIsVisible(visible && r.radius >= 0.0)?;
        self.border.SetIsVisible(visible)?;
        Ok(())
    }

    /// The panel's offset with the card fully beyond `edge` of a window of
    /// `size`.
    fn outside(edge: Edge, size: (f32, f32)) -> Vector3 {
        match edge {
            Edge::Bottom => v3(0.0, size.1),
            Edge::Top => v3(0.0, -size.1),
            Edge::Right => v3(size.0, 0.0),
            Edge::Left => v3(-size.0, 0.0),
        }
    }

    /// The panel's offset `distance` DIPs towards `from`.
    fn shifted(from: Edge, distance: f32, scale: f32) -> Vector3 {
        let d = distance * scale;
        match from {
            Edge::Bottom => v3(0.0, d),
            Edge::Top => v3(0.0, -d),
            Edge::Right => v3(d, 0.0),
            Edge::Left => v3(-d, 0.0),
        }
    }

    /// The panel's offset where a closing ends: fully out of the window, the
    /// way it came in. `None` when it fades in place.
    fn gone(motion: Motion, size: (f32, f32)) -> Option<Vector3> {
        match motion {
            Motion::Through(edge) | Motion::Shift { from: edge, .. } => {
                Some(Self::outside(edge, size))
            }
            Motion::Fade => None,
        }
    }

    /// Puts the panel where an opening starts: beyond the edge, shifted
    /// off its place, or in place and transparent when it fades.
    pub fn reset_for_open(&self, motion: Motion, size: (f32, f32), scale: f32) -> Result<()> {
        self.panel.StopAnimation(h!("Offset"))?;
        self.panel.StopAnimation(h!("Opacity"))?;
        let (offset, opacity) = match motion {
            Motion::Through(edge) => (Self::outside(edge, size), 1.0),
            Motion::Shift { from, distance } => (Self::shifted(from, distance, scale), 1.0),
            Motion::Fade => (v3(0.0, 0.0), 0.0),
        };
        self.panel.SetOffset(offset)?;
        self.panel.SetOpacity(opacity)
    }

    /// Slides (or fades) in, from wherever the panel is now. `notify` gets
    /// `message` with `generation` when it ends.
    pub fn animate_in(&self, motion: Motion, notify: (HWND, u32), generation: u64) -> Result<()> {
        let home = v3(0.0, 0.0);
        match motion {
            Motion::Through(_) => self.slide(home, SLIDE_IN_MS, EASE, notify, generation),
            Motion::Shift { .. } => {
                self.slide(home, SHIFT_IN_MS, EASE_OUT_CIRC, notify, generation)
            }
            Motion::Fade => self.fade(1.0, FADE_IN_MS, notify, generation),
        }
    }

    /// Ends any slide at once at its end: in place (`shown`) or where a
    /// closing ends. Stopping an animation keeps its current value, which
    /// the compositor may only work out at the next commit, so call
    /// [`Tree::settle`] again from a later message.
    pub fn finish(&self, motion: Motion, size: (f32, f32), shown: bool) -> Result<()> {
        self.panel.StopAnimation(h!("Offset"))?;
        self.panel.StopAnimation(h!("Opacity"))?;
        self.settle(motion, size, shown)
    }

    /// Sets the panel's offset and opacity to a slide's end, without
    /// touching animations.
    pub fn settle(&self, motion: Motion, size: (f32, f32), shown: bool) -> Result<()> {
        let (offset, opacity) = match (shown, Self::gone(motion, size)) {
            (true, _) => (v3(0.0, 0.0), 1.0),
            (false, Some(away)) => (away, 1.0),
            (false, None) => (v3(0.0, 0.0), 0.0),
        };
        self.panel.SetOffset(offset)?;
        self.panel.SetOpacity(opacity)?;
        Ok(())
    }

    pub fn animate_out(
        &self,
        motion: Motion,
        size: (f32, f32),
        notify: (HWND, u32),
        generation: u64,
    ) -> Result<()> {
        match (motion, Self::gone(motion, size)) {
            (Motion::Shift { .. }, Some(to)) => {
                self.slide(to, SHIFT_OUT_MS, EASE_OUT_CIRC, notify, generation)
            }
            (_, Some(to)) => self.slide(to, SLIDE_OUT_MS, EASE, notify, generation),
            (_, None) => self.fade(0.0, FADE_OUT_MS, notify, generation),
        }
    }

    fn ease(&self, curve: Curve) -> Result<windows::UI::Composition::CubicBezierEasingFunction> {
        self.compositor
            .CreateCubicBezierEasingFunction(curve.0, curve.1)
    }

    fn slide(
        &self,
        to: Vector3,
        ms: i64,
        curve: Curve,
        notify: (HWND, u32),
        generation: u64,
    ) -> Result<()> {
        let animation = self.compositor.CreateVector3KeyFrameAnimation()?;
        // From wherever it is, so a hide can turn a slide around
        animation.InsertExpressionKeyFrame(0.0, h!("this.StartingValue"))?;
        animation.InsertKeyFrameWithEasingFunction(1.0, to, &self.ease(curve)?)?;
        animation.SetDuration(TimeSpan {
            Duration: ms * 10_000,
        })?;
        self.run(h!("Offset"), &animation.cast()?, notify, generation)
    }

    fn fade(&self, to: f32, ms: i64, notify: (HWND, u32), generation: u64) -> Result<()> {
        let animation = self.compositor.CreateScalarKeyFrameAnimation()?;
        animation.InsertExpressionKeyFrame(0.0, h!("this.StartingValue"))?;
        animation.InsertKeyFrameWithEasingFunction(1.0, to, &self.ease(EASE)?)?;
        animation.SetDuration(TimeSpan {
            Duration: ms * 10_000,
        })?;
        self.run(h!("Opacity"), &animation.cast()?, notify, generation)
    }

    fn run(
        &self,
        property: &HSTRING,
        animation: &windows::UI::Composition::CompositionAnimation,
        notify: (HWND, u32),
        generation: u64,
    ) -> Result<()> {
        let batch = self
            .compositor
            .CreateScopedBatch(CompositionBatchTypes::Animation)?;
        self.panel.StartAnimation(property, animation)?;
        batch.End()?;
        let (hwnd, message) = (notify.0.0 as isize, notify.1);
        batch.Completed(&TypedEventHandler::new(move |_, _| {
            // Handled from the message loop, never inside a composition call
            // SAFETY: posting has no memory effects; a gone window fails.
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    message,
                    WPARAM(generation as usize),
                    LPARAM(0),
                )
            };
            Ok(())
        }))?;
        Ok(())
    }
}
