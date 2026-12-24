//! The flyout window's composition tree and its show/hide rules (plan section 7.3).
//!
//!   root
//!   └─ panel            slides as one piece; the window itself never moves
//!      ├─ shadow
//!      ├─ card          rounded clip: host backdrop (acrylic) + tint and grain
//!      └─ content       GPUI's swap chain, the size of the window
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;
use windows_numerics::{Vector2, Vector3};

use crate::material;

thread_local! {
    static SWAP_CHAINS: RefCell<HashMap<isize, IDXGISwapChain1>> = RefCell::default();
    static CARD: RefCell<Option<Card>> = const { RefCell::new(None) };
}

/// Called by the patched GPUI renderer when a window gets a swap chain: once when it
/// opens, and again if the graphics device is lost.
pub fn host_swap_chain(hwnd: HWND, swap_chain: &IDXGISwapChain1) {
    SWAP_CHAINS.with_borrow_mut(|m| m.insert(hwnd.0 as isize, swap_chain.clone()));
    CARD.with_borrow(|c| {
        if let Some(card) = c.as_ref().filter(|c| c.hwnd == hwnd) {
            card.set_content(swap_chain).ok();
        }
    });
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase { Hidden, Showing, Shown, Hiding }

pub struct Card {
    hwnd: HWND,
    notify: HWND,
    compositor: Compositor,
    _target: DesktopWindowTarget,
    _queue: Option<windows::System::DispatcherQueueController>,
    panel: ContainerVisual,
    shadow: SpriteVisual,
    card: ContainerVisual,
    layers: [SpriteVisual; 2],
    geometry: CompositionRoundedRectangleGeometry,
    content: SpriteVisual,
    window: (f32, f32),
    scale: f32,
    generation: Cell<usize>,
}

fn attr<T>(hwnd: HWND, attribute: i32, value: T) {
    unsafe { let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attribute), &value as *const T as _, size_of::<T>() as u32); }
}

impl Card {
    /// `notify` gets `anim_done` with the slide's number when a slide ends.
    pub fn attach(hwnd: HWND, notify: HWND, rect: RECT, scale: f32, dark: bool) -> Result<()> {
        unsafe {
            // GPUI makes pop-ups with a caption style. A bare pop-up has no frame at all.
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_CLIPSIBLINGS).0 as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP).0 as isize);
            SetWindowPos(hwnd, Some(HWND_TOPMOST), rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top, SWP_FRAMECHANGED | SWP_NOACTIVATE)?;
        }
        attr(hwnd, 33, 1i32); // no DWM corners
        attr(hwnd, 34, 0xFFFF_FFFEu32); // no DWM border
        attr(hwnd, 17, 1i32); // allow the host backdrop brush
        attr(hwnd, 3, 1i32); // no DWM transitions
        attr(hwnd, 13, 1i32); // cloaked until shown

        // GPUI may already have made a queue for this thread; then this fails harmlessly
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            }).ok()
        };
        let compositor = Compositor::new()?;
        let target = unsafe { compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
        let window = ((rect.right - rect.left) as f32, (rect.bottom - rect.top) as f32);
        let window_size = Vector2 { X: window.0, Y: window.1 };

        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let panel = compositor.CreateContainerVisual()?;
        panel.SetSize(window_size)?;
        root.Children()?.InsertAtTop(&panel)?;

        // The shadow comes from a plain sprite behind the card (experiment 1)
        let shadow = compositor.CreateSpriteVisual()?;
        shadow.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 255, R: 0, G: 0, B: 0 })?)?;
        let drop = compositor.CreateDropShadow()?;
        drop.SetBlurRadius(20.0 * scale)?;
        drop.SetOpacity(0.35)?;
        shadow.SetShadow(&drop)?;

        let (luminosity, tint, tint_opacity, grain) = if dark {
            (Color { A: 222, R: 42, G: 42, B: 42 }, Color { A: 255, R: 42, G: 42, B: 42 }, 0.60, 0.040)
        } else {
            (Color { A: 225, R: 241, G: 241, B: 241 }, Color { A: 255, R: 241, G: 241, B: 241 }, 0.45, 0.111)
        };
        let backdrop = compositor.CreateSpriteVisual()?;
        backdrop.SetBrush(&material::acrylic_brush(&compositor, luminosity)?)?;
        let tint_layer = compositor.CreateSpriteVisual()?;
        tint_layer.SetBrush(&material::tint_brush(&compositor, tint, grain, 0.5)?)?;
        tint_layer.SetOpacity(tint_opacity)?;
        let card = compositor.CreateContainerVisual()?;
        let geometry = compositor.CreateRoundedRectangleGeometry()?;
        geometry.SetCornerRadius(Vector2 { X: 8.0 * scale, Y: 8.0 * scale })?;
        card.SetClip(&compositor.CreateGeometricClipWithGeometry(&geometry)?)?;
        card.Children()?.InsertAtTop(&backdrop)?;
        card.Children()?.InsertAtTop(&tint_layer)?;

        let content = compositor.CreateSpriteVisual()?;
        content.SetSize(window_size)?;

        panel.Children()?.InsertAtTop(&shadow)?;
        panel.Children()?.InsertAtTop(&card)?;
        panel.Children()?.InsertAtTop(&content)?;

        let this = Card {
            hwnd, notify, compositor, _target: target, _queue: queue, panel, shadow, card,
            layers: [backdrop, tint_layer], geometry, content, window, scale, generation: Cell::new(0),
        };
        let chain = SWAP_CHAINS.with_borrow(|m| m.get(&(hwnd.0 as isize)).cloned());
        this.set_content(&chain.expect("the GPUI patch is not active"))?;
        this.panel.SetOffset(this.below())?;
        CARD.set(Some(this));
        Ok(())
    }

    fn set_content(&self, swap_chain: &IDXGISwapChain1) -> Result<()> {
        let surface = unsafe { self.compositor.cast::<ICompositorInterop>()?.CreateCompositionSurfaceForSwapChain(swap_chain)? };
        let brush = self.compositor.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        self.content.SetBrush(&brush)
    }

    /// The card's place in the window, in pixels. The panel reports it when it changes.
    fn set_rect(&self, x: f32, y: f32, w: f32, h: f32) -> Result<()> {
        let size = Vector2 { X: w, Y: h };
        self.card.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        self.card.SetSize(size)?;
        self.geometry.SetSize(size)?;
        for layer in &self.layers { layer.SetSize(size)?; }
        let inset = 8.0 * self.scale;
        self.shadow.SetOffset(Vector3 { X: x + inset, Y: y + inset, Z: 0.0 })?;
        self.shadow.SetSize(Vector2 { X: w - 2.0 * inset, Y: h - 2.0 * inset })
    }

    fn below(&self) -> Vector3 { Vector3 { X: 0.0, Y: self.window.1, Z: 0.0 } }

    fn slide(&self, to: Vector3, ms: i64) -> Result<()> {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let animation = self.compositor.CreateVector3KeyFrameAnimation()?;
        animation.InsertExpressionKeyFrame(0.0, h!("this.StartingValue"))?;
        let ease = self.compositor.CreateCubicBezierEasingFunction(Vector2 { X: 0.1, Y: 0.9 }, Vector2 { X: 0.2, Y: 1.0 })?;
        animation.InsertKeyFrameWithEasingFunction(1.0, to, &ease)?;
        animation.SetDuration(TimeSpan { Duration: ms * 10_000 })?;
        let batch = self.compositor.CreateScopedBatch(CompositionBatchTypes::Animation)?;
        self.panel.StartAnimation(h!("Offset"), &animation)?;
        batch.End()?;
        let notify = self.notify.0 as isize;
        batch.Completed(&TypedEventHandler::new(move |_, _| {
            unsafe { PostMessageW(Some(HWND(notify as _)), crate::WM_ANIM_DONE, WPARAM(generation), LPARAM(0)).ok(); }
            Ok(())
        }))?;
        Ok(())
    }
}

fn with<R>(f: impl FnOnce(&Card) -> R) -> Option<R> { CARD.with_borrow(|c| c.as_ref().map(f)) }

pub fn set_rect(x: f32, y: f32, w: f32, h: f32) { with(|c| c.set_rect(x, y, w, h)); }
pub fn is_current(generation: usize) -> bool { with(|c| c.generation.get() == generation).unwrap_or(false) }
pub fn slide_in() { with(|c| c.slide(Vector3::zero(), 267)); }
pub fn slide_out() { with(|c| c.slide(c.below(), 200)); }
pub fn cloak(hwnd: HWND, on: bool) { attr(hwnd, 13, on as i32); }
