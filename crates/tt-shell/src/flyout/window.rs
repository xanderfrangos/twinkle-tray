//! [`Flyout`]: GPUI's flyout window with the card, and the show and hide
//! rules applied to it.
//!
//! Slide ends, the wait for GPUI's first frame and [`Flyout::hide_later`]
//! arrive as messages to a small message-only window of the flyout's own,
//! so they run from the message loop, never inside a composition or GPUI
//! call. No state is borrowed across a Win32 call that can send messages
//! (`SetWindowPos`, `ShowWindow`, `SetForegroundWindow` all can, into
//! GPUI's window and from there into the view), nor while the event
//! callback runs.

use super::card::{CardRect, SLIDE_BACKSTOP_MS, Tree};
use super::geometry::{self, Placement, Request, Screen, TaskbarOverride};
use super::host::{self, ContentSink};
use super::screen::{self, Monitor};
use super::state::{Ended, Machine, Phase, Step};
use super::{FlyoutEvent, FlyoutStyle};
use crate::Rect;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;
use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW,
    GetWindowRect, HWND_MESSAGE, HWND_TOPMOST, IsWindow, KillTimer, PostMessageW, RegisterClassExW,
    SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOW_EX_STYLE,
    WM_APP, WM_TIMER, WNDCLASSEXW, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const WM_SLIDE_ENDED: u32 = WM_APP + 1;
const WM_HIDE_LATER: u32 = WM_APP + 2;
/// Sets the card where a slide ended, a message after the slide was ended
/// by hand (see `Tree::finish`).
const WM_SETTLE: u32 = WM_APP + 3;
const REVEAL_TIMER: usize = 1;
/// Ends a slide whose end isn't reported (see [`SLIDE_BACKSTOP_MS`]).
const SLIDE_TIMER: usize = 2;
/// How often to look for GPUI's first frame; Windows rounds it up to its
/// timer tick (about 15.6 ms).
const REVEAL_POLL_MS: u32 = 10;
/// Ticks to wait for a frame before showing anyway: GPUI draws nothing when
/// nothing changed, and then the last frame is still right.
const REVEAL_TICKS: u32 = 2;
const NOTIFY_CLASS: PCWSTR = w!("TwinkleTrayFlyoutNotify");

// DWMWINDOWATTRIBUTE values; some are newer than the windows crate's names
const DWMWA_TRANSITIONS_FORCEDISABLED: i32 = 3;
const DWMWA_CLOAK: i32 = 13;
const DWMWA_USE_HOSTBACKDROPBRUSH: i32 = 17;
const DWMWA_USE_IMMERSIVE_DARK_MODE: i32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: i32 = 33;
const DWMWA_BORDER_COLOR: i32 = 34;
const DWMWA_SYSTEMBACKDROP_TYPE: i32 = 38;
const DWMWCP_DONOTROUND: i32 = 1;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const DWMSBT_NONE: i32 = 1;

/// No rounded corners and no border from Windows 11 on a see-through window
/// of ours, such as the intro: Electron's transparent windows had neither,
/// so only the drawn card shows.
pub fn borderless(hwnd: isize) {
    let hwnd = HWND(hwnd as _);
    attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    attribute(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
}

/// Tells Windows whether a window of ours is dark, for its frame and for the
/// Mica behind it. GPUI follows the apps' theme; Twinkle Tray follows the
/// taskbar's theme or the `theme` setting, as Electron's `nativeTheme` did.
pub fn dark_frame(hwnd: isize, dark: bool) {
    attribute(
        HWND(hwnd as _),
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        i32::from(dark),
    );
}

fn attribute<T>(hwnd: HWND, attribute: i32, value: T) {
    // SAFETY: `value` lives for the call and its size is passed; unknown
    // attributes (older Windows) fail harmlessly.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(attribute),
            (&raw const value).cast(),
            size_of::<T>() as u32,
        )
    };
}

/// The card's rectangle as the view reports it, in window DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CardDips {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
}

/// Waiting for GPUI's first frame before uncloaking.
#[derive(Clone, Copy, Debug)]
struct Reveal {
    generation: u64,
    presents: Option<u32>,
    ticks: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LastRequest {
    monitor: Monitor,
    card_width: f32,
    card_height: f32,
    overlay: bool,
}

struct Inner {
    hwnd: HWND,
    notify: HWND,
    events: Box<dyn Fn(FlyoutEvent)>,
    machine: RefCell<Machine>,
    tree: Option<Tree>,
    /// Keeps the swap chain claim alive.
    _sink: Rc<ContentSink>,
    style: Cell<FlyoutStyle>,
    card: Cell<Option<CardDips>>,
    placement: Cell<Option<Placement>>,
    last_request: Cell<Option<LastRequest>>,
    overrides: Cell<TaskbarOverride>,
    activate: Cell<bool>,
    reveal: Cell<Option<Reveal>>,
    epoch: Instant,
}

thread_local! {
    static NOTIFIES: RefCell<Vec<(isize, Weak<Inner>)>> = const { RefCell::new(Vec::new()) };
}

/// GPUI's flyout window with its composition card. Not `Send`: it lives on
/// the UI thread. Dropping it gives the window back to plain hosting.
pub struct Flyout {
    inner: Rc<Inner>,
}

fn notify_window() -> Result<HWND, String> {
    // SAFETY: the module handle of this executable.
    let instance =
        unsafe { GetModuleHandleW(None) }.map_err(|e| format!("no module handle: {e}"))?;
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(notify_proc),
        hInstance: instance.into(),
        lpszClassName: NOTIFY_CLASS,
        ..Default::default()
    };
    // SAFETY: a complete class with static strings.
    if unsafe { RegisterClassExW(&class) } == 0 {
        // SAFETY: reads this thread's last error.
        let error = unsafe { GetLastError() };
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("couldn't register the flyout's class: {error:?}"));
        }
    }
    // SAFETY: a message-only window of the class just registered.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            NOTIFY_CLASS,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|e| format!("couldn't create the flyout's message window: {e}"))
}

unsafe extern "system" fn notify_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let inner = NOTIFIES.with_borrow(|n| {
        n.iter()
            .find(|(h, _)| *h == hwnd.0 as isize)
            .and_then(|(_, w)| w.upgrade())
    });
    if let Some(inner) = inner {
        let handled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match message {
            WM_SLIDE_ENDED => {
                inner.slide_ended(wparam.0 as u64);
                true
            }
            WM_HIDE_LATER => {
                inner.hide();
                true
            }
            WM_SETTLE => {
                inner.settle(wparam.0 as u64);
                true
            }
            WM_TIMER if wparam.0 == REVEAL_TIMER => {
                inner.reveal_tick();
                true
            }
            WM_TIMER if wparam.0 == SLIDE_TIMER => {
                inner.slide_overdue();
                true
            }
            _ => false,
        }));
        match handled {
            Ok(true) => return LRESULT(0),
            Ok(false) => {}
            Err(_) => {
                log::error!("tt-shell: panic in the flyout handling message {message:#x}");
                return LRESULT(0);
            }
        }
    }
    // SAFETY: passes the message's own arguments on.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn width(r: Rect) -> i32 {
    r.right - r.left
}

fn height(r: Rect) -> i32 {
    r.bottom - r.top
}

impl Flyout {
    /// Takes GPUI's flyout window: sets the window styles and DWM
    /// attributes of plan 7.3, builds the composition tree, and from then on
    /// puts the window's swap chain in the card. The window stays cloaked
    /// and hidden until [`Flyout::show`].
    ///
    /// Open the window with GPUI as a hidden pop-up (`WindowKind::PopUp`,
    /// `show: false`, `focus: false`, not movable or resizable, transparent
    /// background), after [`super::install_swap_chain_hook`]. `events` runs
    /// from the message loop with nothing borrowed, so it may call back in.
    pub fn attach(
        hwnd: isize,
        style: FlyoutStyle,
        events: Box<dyn Fn(FlyoutEvent)>,
    ) -> Result<Self, String> {
        let hwnd = HWND(hwnd as *mut _);
        // SAFETY: IsWindow accepts any handle.
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            return Err("not a window".into());
        }
        if !host::swap_chain_hook_installed() {
            return Err(
                "install_swap_chain_hook wasn't called before GPUI opened its first window".into(),
            );
        }

        // SAFETY: style changes on a window of this thread. GPUI makes
        // pop-ups with no style bits at all; a bare WS_POPUP has no frame.
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_CLIPSIBLINGS).0 as isize);
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                (WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP).0 as isize,
            );
        }
        attribute(hwnd, DWMWA_CLOAK, 1i32);
        attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
        attribute(hwnd, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
        attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
        attribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1i32);
        if style.windows11 {
            attribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, 1i32);
        }
        // SAFETY: our window; applies the style change.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        };

        // The swap chain may arrive again (a lost device); the claim sends
        // it to the tree once the flyout exists
        let slot: Rc<RefCell<Weak<Inner>>> = Rc::new(RefCell::new(Weak::new()));
        let sink: Rc<ContentSink> = {
            let slot = slot.clone();
            Rc::new(move |chain| {
                let inner = slot.borrow().upgrade();
                if let Some(tree) = inner.as_ref().and_then(|i| i.tree.as_ref())
                    && let Err(e) = tree.set_content(chain)
                {
                    log::error!("tt-shell: couldn't show the flyout's new swap chain: {e}");
                }
            })
        };
        let chain = host::claim(hwnd, &sink);
        let built = (|| {
            let tree = Tree::new(hwnd).map_err(|e| format!("couldn't build the card: {e}"))?;
            if let Some(chain) = &chain {
                tree.set_content(chain)
                    .map_err(|e| format!("couldn't show GPUI's drawing: {e}"))?;
            }
            tree.set_material(style.material, style.dark, style.windows11)
                .map_err(|e| format!("couldn't make the material: {e}"))?;
            Ok::<_, String>(tree)
        })();
        let tree = match built {
            Ok(tree) => tree,
            Err(e) => {
                host::release(hwnd);
                return Err(e);
            }
        };
        let notify = match notify_window() {
            Ok(notify) => notify,
            Err(e) => {
                drop(tree);
                host::release(hwnd);
                return Err(e);
            }
        };
        let inner = Rc::new(Inner {
            hwnd,
            notify,
            events,
            machine: RefCell::new(Machine::default()),
            tree: Some(tree),
            _sink: sink,
            style: Cell::new(style),
            card: Cell::new(None),
            placement: Cell::new(None),
            last_request: Cell::new(None),
            overrides: Cell::new(TaskbarOverride::default()),
            activate: Cell::new(true),
            reveal: Cell::new(None),
            epoch: Instant::now(),
        });
        *slot.borrow_mut() = Rc::downgrade(&inner);
        NOTIFIES.with_borrow_mut(|n| n.push((notify.0 as isize, Rc::downgrade(&inner))));
        Ok(Flyout { inner })
    }

    /// GPUI's window.
    pub fn hwnd(&self) -> isize {
        self.inner.hwnd.0 as isize
    }

    /// The card's rectangle in window DIPs and its corner radius, as the
    /// view reports it after layout. The card, its clip, material, shadow
    /// and border follow it at once, also mid-slide.
    pub fn set_card(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        self.inner.card.set(Some(CardDips { x, y, w, h, radius }));
        self.inner.apply_card();
    }

    /// Where the window goes for a card of this size (DIPs) on that
    /// monitor. Reads the monitor and taskbar now; remembered for
    /// [`Flyout::reposition`].
    pub fn placement(
        &self,
        monitor: Monitor,
        card_width: f32,
        card_height: f32,
        overlay: bool,
    ) -> Placement {
        let request = LastRequest {
            monitor,
            card_width,
            card_height,
            overlay,
        };
        self.inner.last_request.set(Some(request));
        self.inner.compute(request)
    }

    /// Places the window now, without showing or hiding it: for a new card
    /// size while hidden (the card's height follows the number of displays)
    /// or while shown.
    pub fn place(&self, placement: &Placement) {
        self.inner.placement.set(Some(*placement));
        self.inner.position(placement.window, false);
        self.inner.apply_card();
    }

    /// Recomputes the last [`Flyout::placement`] (after `TaskbarCreated`, a
    /// work-area change or a display change) and moves the window there.
    /// The new placement, for the view's corner and inset; `None` before
    /// the first `placement`.
    pub fn reposition(&self) -> Option<Placement> {
        let request = self.inner.last_request.get()?;
        let placement = self.inner.compute(request);
        if self.inner.placement.get() != Some(placement) {
            self.place(&placement);
        }
        Some(placement)
    }

    /// The `overrideTaskbarPosition` and `overrideTaskbarGap` settings, for
    /// later placements.
    pub fn set_taskbar_override(&self, overrides: TaskbarOverride) {
        self.inner.overrides.set(overrides);
    }

    /// Opens at `placement`: positions the window while still cloaked,
    /// waits for GPUI's frame, uncloaks and slides in. With `activate`,
    /// takes the foreground (a tray click or hotkey grants the right);
    /// without (the overlay), the window can't be activated at all, even by
    /// a click. During a hide to the same placement, turns it around; to
    /// another (the overlay going, the panel coming), ends the hide at once
    /// and opens afresh. Does nothing when showing or shown: hide first to
    /// switch between the panel and the overlay.
    ///
    /// Returns at once: the slide runs off the UI thread once started, but
    /// only starts when the thread is back in its message loop.
    pub fn show(&self, placement: &Placement, activate: bool) {
        if self.phase() == Phase::Hiding && self.inner.placement.get() != Some(*placement) {
            self.inner.end_hide_now();
        }
        let step = self.inner.machine.borrow_mut().show();
        self.inner.step(step, Some((placement, activate)));
    }

    /// Slides out, then cloaks and hides. Also interrupts a slide in.
    pub fn hide(&self) {
        self.inner.hide();
    }

    /// [`Flyout::hide`] from the message loop, after the current message:
    /// for the view, while GPUI is handling an event (Esc, losing
    /// activation).
    pub fn hide_later(&self) {
        // SAFETY: posting has no memory effects.
        let _ =
            unsafe { PostMessageW(Some(self.inner.notify), WM_HIDE_LATER, WPARAM(0), LPARAM(0)) };
    }

    /// A tray click or hotkey: open when hidden, close when showing or
    /// shown, nothing while hiding, and no reopening within 300 ms of a
    /// hide ending. Activates unless `placement` is the overlay's.
    pub fn toggle(&self, placement: &Placement) {
        let now = self.inner.now_ms();
        let step = self.inner.machine.borrow_mut().toggle(now);
        self.inner.step(step, Some((placement, !placement.overlay)));
    }

    pub fn phase(&self) -> Phase {
        self.inner.machine.borrow().phase()
    }

    /// Whether the window shows the overlay (by the last placement shown).
    pub fn is_overlay(&self) -> bool {
        self.inner.placement.get().is_some_and(|p| p.overlay)
    }

    pub fn style(&self) -> FlyoutStyle {
        self.inner.style.get()
    }

    /// Rebuilds the material for a theme, transparency or style change.
    pub fn set_style(&self, style: FlyoutStyle) {
        let old = self.inner.style.replace(style);
        if style.windows11 && !old.windows11 {
            attribute(self.inner.hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, 1i32);
        }
        if let Some(tree) = &self.inner.tree
            && let Err(e) = tree.set_material(style.material, style.dark, style.windows11)
        {
            log::error!("tt-shell: couldn't change the flyout's material: {e}");
        }
    }
}

impl Inner {
    fn tree(&self) -> &Tree {
        self.tree
            .as_ref()
            .expect("the tree lives as long as the flyout")
    }

    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn scale(&self) -> f32 {
        // SAFETY: a plain query; 0 for a bad handle.
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
    }

    fn apply_card(&self) {
        let Some(c) = self.card.get() else {
            return;
        };
        let s = self.scale();
        let rect = CardRect {
            x: (c.x * s).round(),
            y: (c.y * s).round(),
            w: (c.w * s).round(),
            h: (c.h * s).round(),
            radius: c.radius * s,
            scale: s,
        };
        if let Err(e) = self.tree().set_card(rect) {
            log::error!("tt-shell: couldn't size the flyout's card: {e}");
        }
    }

    fn compute(&self, request: LastRequest) -> Placement {
        let screen = screen::read(request.monitor)
            .or_else(|| screen::read(Monitor::PrimaryTaskbar))
            .unwrap_or(Screen {
                monitor: Rect {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                },
                work: Rect {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1040,
                },
                scale: 1.0,
                taskbar: None,
            });
        geometry::place(
            &screen,
            &Request {
                card_width: request.card_width,
                card_height: request.card_height,
                overlay: request.overlay,
                windows11: self.style.get().windows11,
            },
            &self.overrides.get(),
        )
    }

    /// Moves the window, topmost, without activating it. Moving it to a
    /// monitor with another scale makes GPUI apply the size Windows
    /// suggests for the new DPI (`WM_DPICHANGED`), so put it back.
    fn position(&self, r: Rect, show: bool) {
        let mut flags = SWP_NOACTIVATE;
        if show {
            flags |= SWP_SHOWWINDOW;
        }
        for _ in 0..3 {
            // SAFETY: our window; sends messages to GPUI's window procedure
            // with nothing borrowed here.
            let _ = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    r.left,
                    r.top,
                    width(r),
                    height(r),
                    flags,
                )
            };
            let mut now = RECT::default();
            // SAFETY: our window.
            let _ = unsafe { GetWindowRect(self.hwnd, &mut now) };
            if (now.left, now.top, now.right, now.bottom) == (r.left, r.top, r.right, r.bottom) {
                break;
            }
            flags = SWP_NOACTIVATE;
        }
    }

    fn set_no_activate(&self, no_activate: bool) {
        // SAFETY: our window's extended style.
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let flag = WS_EX_NOACTIVATE.0 as isize;
            let new = if no_activate {
                style | flag
            } else {
                style & !flag
            };
            if new != style {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, new);
            }
        }
    }

    fn slide_from(&self) -> Option<geometry::Edge> {
        self.placement.get().and_then(|p| p.slide_from)
    }

    fn window_size(&self) -> (f32, f32) {
        self.placement.get().map_or((0.0, 0.0), |p| {
            (width(p.window) as f32, height(p.window) as f32)
        })
    }

    fn notify_target(&self) -> (HWND, u32) {
        (self.notify, WM_SLIDE_ENDED)
    }

    /// Whether a reveal was waiting (the window is still cloaked).
    fn stop_reveal(&self) -> bool {
        let waiting = self.reveal.take().is_some();
        if waiting {
            // SAFETY: our window's timer.
            let _ = unsafe { KillTimer(Some(self.notify), REVEAL_TIMER) };
        }
        waiting
    }

    fn present_count(&self) -> Option<u32> {
        let chain = host::swap_chain(self.hwnd)?;
        // SAFETY: a live swap chain.
        unsafe { chain.GetLastPresentCount() }.ok()
    }

    fn step(&self, step: Option<Step>, show: Option<(&Placement, bool)>) {
        log::trace!("flyout: step {step:?}");
        match step {
            Some(Step::Open(generation)) => {
                if let Some((placement, activate)) = show {
                    self.open(placement, activate, generation);
                }
            }
            Some(Step::Reverse(generation)) => {
                let _ = self.stop_reveal();
                if self.activate.get() {
                    // SAFETY: our window.
                    let _ = unsafe { SetForegroundWindow(self.hwnd) };
                }
                self.start_in(generation);
            }
            Some(Step::Close(generation)) => self.close(generation),
            None => {}
        }
    }

    fn open(&self, placement: &Placement, activate: bool, generation: u64) {
        let _ = self.stop_reveal();
        self.activate.set(activate);
        self.placement.set(Some(*placement));
        self.set_no_activate(!activate);
        // Still cloaked: shown, so GPUI draws at the new size
        attribute(self.hwnd, DWMWA_CLOAK, 1i32);
        self.position(placement.window, true);
        self.apply_card();
        if let Err(e) = self
            .tree()
            .reset_for_open(placement.slide_from, self.window_size())
        {
            log::error!("tt-shell: couldn't place the flyout's card: {e}");
        }
        if activate {
            // SAFETY: our window. A tray click or hotkey gives the right.
            let _ = unsafe { SetForegroundWindow(self.hwnd) };
        }
        self.reveal.set(Some(Reveal {
            generation,
            presents: self.present_count(),
            ticks: 0,
        }));
        // SAFETY: a timer on our message window.
        if unsafe { SetTimer(Some(self.notify), REVEAL_TIMER, REVEAL_POLL_MS, None) } == 0 {
            self.reveal_now(generation);
        }
    }

    /// GPUI drew (or had nothing to draw): uncloak and slide in.
    fn reveal_tick(&self) {
        let Some(mut reveal) = self.reveal.get() else {
            // SAFETY: our window's timer.
            let _ = unsafe { KillTimer(Some(self.notify), REVEAL_TIMER) };
            return;
        };
        let current = {
            let machine = self.machine.borrow();
            machine.generation() == reveal.generation && machine.phase() == Phase::Showing
        };
        if !current {
            self.stop_reveal();
            return;
        }
        reveal.ticks += 1;
        let drawn = self.present_count() != reveal.presents;
        if drawn || reveal.ticks >= REVEAL_TICKS {
            self.stop_reveal();
            self.reveal_now(reveal.generation);
        } else {
            self.reveal.set(Some(reveal));
        }
    }

    fn reveal_now(&self, generation: u64) {
        log::trace!("flyout: reveal {generation}");
        attribute(self.hwnd, DWMWA_CLOAK, 0i32);
        self.start_in(generation);
    }

    fn start_in(&self, generation: u64) {
        match self
            .tree()
            .animate_in(self.slide_from(), self.notify_target(), generation)
        {
            Ok(()) => self.slide_started(),
            Err(e) => {
                log::error!("tt-shell: couldn't start the flyout's slide: {e}");
                let _ = self
                    .tree()
                    .finish(self.slide_from(), self.window_size(), true);
                self.slide_ended(generation);
                self.settle_later(generation);
            }
        }
    }

    /// Arms the backstop for the slide just started.
    fn slide_started(&self) {
        log::trace!("flyout: slide started");
        // SAFETY: a timer on our message window; replaces an earlier one.
        let _ = unsafe { SetTimer(Some(self.notify), SLIDE_TIMER, SLIDE_BACKSTOP_MS, None) };
    }

    /// The slide didn't report its end in time: end it here, at its end.
    fn slide_overdue(&self) {
        log::trace!("flyout: slide overdue");
        // SAFETY: our window's timer.
        let _ = unsafe { KillTimer(Some(self.notify), SLIDE_TIMER) };
        let (generation, phase) = {
            let machine = self.machine.borrow();
            (machine.generation(), machine.phase())
        };
        let shown = match phase {
            Phase::Showing if self.reveal.get().is_none() => true,
            Phase::Hiding => false,
            _ => return,
        };
        log::debug!("tt-shell: the flyout's slide didn't report its end; ending it");
        if let Err(e) = self
            .tree()
            .finish(self.slide_from(), self.window_size(), shown)
        {
            log::error!("tt-shell: couldn't end the flyout's slide: {e}");
        }
        self.slide_ended(generation);
        self.settle_later(generation);
    }

    fn settle_later(&self, generation: u64) {
        // SAFETY: posting has no memory effects.
        let _ = unsafe {
            PostMessageW(
                Some(self.notify),
                WM_SETTLE,
                WPARAM(generation as usize),
                LPARAM(0),
            )
        };
    }

    fn settle(&self, generation: u64) {
        let (current, phase) = {
            let machine = self.machine.borrow();
            (machine.generation() == generation, machine.phase())
        };
        if current && matches!(phase, Phase::Shown | Phase::Hidden) {
            let _ =
                self.tree()
                    .settle(self.slide_from(), self.window_size(), phase == Phase::Shown);
        }
    }

    /// Ends a running hide where it would end.
    fn end_hide_now(&self) {
        let generation = self.machine.borrow().generation();
        let _ = self
            .tree()
            .finish(self.slide_from(), self.window_size(), false);
        self.slide_ended(generation);
        self.settle_later(generation);
    }

    fn hide(&self) {
        let step = self.machine.borrow_mut().hide();
        self.step(step, None);
    }

    fn close(&self, generation: u64) {
        // Still cloaked: nothing to slide
        let started = !self.stop_reveal()
            && match self.tree().animate_out(
                self.slide_from(),
                self.window_size(),
                self.notify_target(),
                generation,
            ) {
                Ok(()) => true,
                Err(e) => {
                    log::error!("tt-shell: couldn't start the flyout's slide out: {e}");
                    false
                }
            };
        if started {
            self.slide_started();
        } else {
            let _ = self
                .tree()
                .finish(self.slide_from(), self.window_size(), false);
            self.slide_ended(generation);
            self.settle_later(generation);
        }
    }

    fn slide_ended(&self, generation: u64) {
        let now = self.now_ms();
        let ended = self.machine.borrow_mut().slide_ended(generation, now);
        log::trace!("flyout: slide {generation} ended: {ended:?}");
        if ended.is_some() {
            // SAFETY: our window's timer.
            let _ = unsafe { KillTimer(Some(self.notify), SLIDE_TIMER) };
        }
        match ended {
            Some(Ended::Shown) => (self.events)(FlyoutEvent::Shown),
            Some(Ended::Hidden) => {
                attribute(self.hwnd, DWMWA_CLOAK, 1i32);
                // SAFETY: our window; nothing borrowed.
                let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
                (self.events)(FlyoutEvent::Hidden);
            }
            None => {}
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let notify = self.notify.0 as isize;
        NOTIFIES.with_borrow_mut(|n| n.retain(|(h, _)| *h != notify));
        // SAFETY: our message window, on its thread.
        unsafe {
            let _ = KillTimer(Some(self.notify), REVEAL_TIMER);
            let _ = KillTimer(Some(self.notify), SLIDE_TIMER);
            let _ = DestroyWindow(self.notify);
        }
        // The card's target goes before plain hosting makes its own
        self.tree = None;
        host::release(self.hwnd);
    }
}
