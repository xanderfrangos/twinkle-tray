//! GPUI's swap chains, through the patched renderer's `SWAP_CHAIN_HOST`
//! hook (plan sections 4.5 and 7.3).
//!
//! With the hook installed GPUI puts no window's drawing on screen itself,
//! so every GPUI window's swap chain comes here. The flyout claims its
//! window's; any other window (settings, intro) is hosted plainly, the way
//! GPUI would have: a composition target on the window with the swap chain
//! as its only visual.
//!
//! The hook runs on the UI thread (GPUI creates its windows and recovers
//! from a lost device there), so the state is per thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::System::DispatcherQueue;
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionStretch, Compositor, SpriteVisual};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::IDXGISwapChain1;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::WinRT::Composition::{ICompositorDesktopInterop, ICompositorInterop};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;
use windows::core::Interface;
use windows_numerics::Vector2;

/// What a claimed window's swap chain goes to.
pub(crate) type ContentSink = dyn Fn(&IDXGISwapChain1);

/// Big enough for any window: the swap chain draws at its own size from the
/// top left (no stretch), so a window can grow without touching the visual.
pub(crate) const CONTENT_SIZE: Vector2 = Vector2 {
    X: 16384.0,
    Y: 16384.0,
};

static UI_THREAD: AtomicU32 = AtomicU32::new(0);

struct Plain {
    target: DesktopWindowTarget,
    sprite: SpriteVisual,
}

impl Drop for Plain {
    fn drop(&mut self) {
        let _ = self.target.Close();
    }
}

struct Hosted {
    chain: IDXGISwapChain1,
    plain: Option<Plain>,
    owner: Option<Weak<ContentSink>>,
}

#[derive(Default)]
struct Thread {
    compositor: Option<Compositor>,
    _queue: Option<DispatcherQueueController>,
    windows: HashMap<isize, Hosted>,
}

thread_local! {
    static THREAD: RefCell<Thread> = RefCell::default();
}

/// Installs the hook. Call on the UI thread before GPUI opens a window; a
/// second call does nothing.
pub fn install_swap_chain_hook() {
    // SAFETY: returns this thread's id.
    let _ = UI_THREAD.compare_exchange(
        0,
        unsafe { GetCurrentThreadId() },
        Ordering::SeqCst,
        Ordering::SeqCst,
    );
    let _ = gpui_renderer_d3d11::SWAP_CHAIN_HOST.set(on_swap_chain);
}

/// Whether the hook is in place, so GPUI's windows show nothing unless
/// hosted here.
pub fn swap_chain_hook_installed() -> bool {
    gpui_renderer_d3d11::SWAP_CHAIN_HOST.get().is_some()
}

/// The thread's compositor, made with a dispatcher queue for the thread if
/// it has none (composition needs one; GPUI does not make it).
pub(crate) fn compositor() -> windows::core::Result<Compositor> {
    if let Some(c) = THREAD.with_borrow(|t| t.compositor.clone()) {
        return Ok(c);
    }
    let queue = if DispatcherQueue::GetForCurrentThread().is_ok() {
        None
    } else {
        // SAFETY: plain call; GPUI has initialised COM on this thread.
        Some(unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })
        }?)
    };
    let compositor = Compositor::new()?;
    THREAD.with_borrow_mut(|t| {
        t.compositor = Some(compositor.clone());
        if queue.is_some() {
            t._queue = queue;
        }
    });
    Ok(compositor)
}

/// A surface brush showing the swap chain at its own size, from the top left.
pub(crate) fn swap_chain_brush(
    compositor: &Compositor,
    chain: &IDXGISwapChain1,
) -> windows::core::Result<windows::UI::Composition::CompositionSurfaceBrush> {
    // SAFETY: a live swap chain from the renderer.
    let surface = unsafe {
        compositor
            .cast::<ICompositorInterop>()?
            .CreateCompositionSurfaceForSwapChain(chain)
    }?;
    let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
    brush.SetStretch(CompositionStretch::None)?;
    brush.SetHorizontalAlignmentRatio(0.0)?;
    brush.SetVerticalAlignmentRatio(0.0)?;
    Ok(brush)
}

/// Makes a composition target on the window. Fails when the window already
/// has one.
pub(crate) fn window_target(
    compositor: &Compositor,
    hwnd: HWND,
) -> windows::core::Result<DesktopWindowTarget> {
    // SAFETY: a live window on this thread.
    unsafe {
        compositor
            .cast::<ICompositorDesktopInterop>()?
            .CreateDesktopWindowTarget(hwnd, false)
    }
}

fn host_plainly(hwnd: HWND, chain: &IDXGISwapChain1) -> windows::core::Result<Plain> {
    let compositor = compositor()?;
    let target = window_target(&compositor, hwnd)?;
    let sprite = compositor.CreateSpriteVisual()?;
    sprite.SetSize(CONTENT_SIZE)?;
    sprite.SetBrush(&swap_chain_brush(&compositor, chain)?)?;
    target.SetRoot(&sprite)?;
    Ok(Plain { target, sprite })
}

/// The hook: GPUI made (or remade, after losing the device) a window's
/// swap chain.
fn on_swap_chain(hwnd: HWND, chain: &IDXGISwapChain1) {
    // SAFETY: returns this thread's id.
    if unsafe { GetCurrentThreadId() } != UI_THREAD.load(Ordering::SeqCst) {
        log::error!("tt-shell: a GPUI swap chain arrived off the UI thread; it isn't shown");
        return;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let key = hwnd.0 as isize;
        // Forget closed windows
        THREAD.with_borrow_mut(|t| {
            // SAFETY: IsWindow accepts any handle.
            t.windows
                .retain(|&h, _| h == key || unsafe { IsWindow(Some(HWND(h as *mut _))) }.as_bool())
        });
        let (owner, plain_sprite) = THREAD.with_borrow_mut(|t| {
            let entry = t.windows.entry(key).or_insert_with(|| Hosted {
                chain: chain.clone(),
                plain: None,
                owner: None,
            });
            entry.chain = chain.clone();
            let owner = entry.owner.as_ref().and_then(Weak::upgrade);
            if owner.is_none() {
                entry.owner = None;
            }
            (owner, entry.plain.as_ref().map(|p| p.sprite.clone()))
        });
        if let Some(owner) = owner {
            owner(chain);
            return;
        }
        match plain_sprite {
            Some(sprite) => {
                let brush = compositor().and_then(|c| swap_chain_brush(&c, chain));
                match brush.and_then(|b| sprite.SetBrush(&b)) {
                    Ok(()) => {}
                    Err(e) => log::error!("tt-shell: couldn't show a new swap chain: {e}"),
                }
            }
            None => match host_plainly(hwnd, chain) {
                Ok(plain) => THREAD.with_borrow_mut(|t| {
                    if let Some(entry) = t.windows.get_mut(&key) {
                        entry.plain = Some(plain);
                    }
                }),
                Err(e) => log::error!("tt-shell: couldn't show a GPUI window: {e}"),
            },
        }
    }));
    if result.is_err() {
        log::error!("tt-shell: panic while hosting a GPUI swap chain");
    }
}

/// Takes the window's swap chain over: drops its plain hosting, if any, and
/// sends this and every later swap chain to `owner`. The current swap
/// chain, if GPUI has made one.
pub(crate) fn claim(hwnd: HWND, owner: &Rc<ContentSink>) -> Option<IDXGISwapChain1> {
    let (chain, plain) = THREAD.with_borrow_mut(|t| match t.windows.get_mut(&(hwnd.0 as isize)) {
        Some(entry) => {
            entry.owner = Some(Rc::downgrade(owner));
            (Some(entry.chain.clone()), entry.plain.take())
        }
        None => (None, None),
    });
    // Its target goes before the claimer makes its own
    drop(plain);
    chain
}

/// Gives the window back: its swap chain is hosted plainly again.
pub(crate) fn release(hwnd: HWND) {
    let chain = THREAD.with_borrow_mut(|t| {
        t.windows.get_mut(&(hwnd.0 as isize)).map(|entry| {
            entry.owner = None;
            entry.chain.clone()
        })
    });
    // SAFETY: IsWindow accepts any handle.
    if let Some(chain) = chain.filter(|_| unsafe { IsWindow(Some(hwnd)) }.as_bool()) {
        on_swap_chain(hwnd, &chain);
    }
}

/// The window's current swap chain.
pub(crate) fn swap_chain(hwnd: HWND) -> Option<IDXGISwapChain1> {
    THREAD.with_borrow(|t| t.windows.get(&(hwnd.0 as isize)).map(|e| e.chain.clone()))
}
