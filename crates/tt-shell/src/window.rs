//! The helper window: a hidden top-level window on the UI thread.
//!
//! It is a real (if never shown) top-level window, `WS_POPUP` with
//! `WS_EX_TOOLWINDOW`, not a message-only window: Windows sends the
//! broadcasts this needs (`WM_DISPLAYCHANGE`, `UxdDisplayChangeMessage`,
//! `WM_SETTINGCHANGE`, `TaskbarCreated`, `WM_POWERBROADCAST`,
//! `SC_MONITORPOWER`, `WM_ENDSESSION`) only to top-level windows.
//!
//! Other threads talk to it through [`Shell`]: each call goes onto a queue
//! and a private message wakes the window to run it. Calls that answer
//! wait for the answer for up to 2 s. Calls made on the UI thread itself run
//! at once. The window's state is only ever borrowed briefly: Win32 calls
//! such as `Shell_NotifyIconW`, `SetForegroundWindow` and `TrackPopupMenuEx`
//! can call back into the window procedure before they return, and a
//! borrow held across them would panic (plan section 4.3).

use crate::menu::{self, PopupMenu};
use crate::monitors::{self, MonitorSnapshot};
use crate::tray::{self, ClickFilter, IconHandle, TrayInput};
use crate::{MenuItem, Rect, ShellEvent, ShellOptions, TrayIcon};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ops::RangeInclusive;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};
use tt_windows_utils::{brightness_keys, power_events};
use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER,
    Shell_NotifyIconGetRect, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWLP_USERDATA, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, MSG, MSGFLT_ALLOW,
    PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, PostMessageW, RegisterClassExW,
    RegisterWindowMessageW, SC_MONITORPOWER, SM_MENUDROPALIGNMENT, SPI_SETHIGHCONTRAST,
    SPI_SETWORKAREA, SetForegroundWindow, SetWindowLongPtrW, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage, WM_APP, WM_CONTEXTMENU,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_DWMCOLORIZATIONCOLORCHANGED, WM_ENDSESSION, WM_HOTKEY,
    WM_INPUT, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NULL,
    WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_SYSCOMMAND,
    WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP, WTS_SESSION_LOCK,
    WTS_SESSION_UNLOCK,
};
use windows::core::{GUID, PCWSTR, w};

/// Wakes the window to run queued commands.
const WM_SHELL_COMMAND: u32 = WM_APP + 1;
/// Ends the window (and so [`MessageLoop::run`]).
const WM_SHELL_QUIT: u32 = WM_APP + 2;
/// The tray icon's callback message.
const WM_SHELL_TRAY: u32 = WM_APP + 3;
/// `NIN_SELECT | NINF_KEY`; the windows crate lacks it.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
/// The icon's `uID`. Windows remembers "show on the taskbar" by the
/// executable's path and this number, and Electron's first tray icon gets 3
/// (`NotifyIconHost`: a base of 2, plus a counter starting at 1). The same
/// number keeps the icon where the user put it after an upgrade.
const TRAY_ID: u32 = 3;
/// The ids an application may give `RegisterHotKey`.
const HOTKEY_IDS: RangeInclusive<i32> = 1..=0xBFFF;
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);
const END_SESSION_TIMEOUT: Duration = Duration::from_secs(5);
const CLASS_NAME: PCWSTR = w!("TwinkleTrayShellHelper");

/// A request from another thread.
#[derive(Debug)]
enum Command {
    SetTooltip(String),
    SetIcon(TrayIcon),
    SetMenu(Vec<MenuItem>),
    RecreateTray,
    RegisterHotkey {
        token: usize,
        modifiers: u32,
        vk: u16,
    },
    UnregisterAllHotkeys,
    RegisterBrightnessKeys,
    UnregisterBrightnessKeys,
    RegisterPower,
    UnregisterPower,
}

struct Queued {
    command: Command,
    reply: Option<mpsc::Sender<bool>>,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<Queued>,
    /// [`Shell::quit`] was called.
    quit: bool,
    /// The window is gone; nothing more will run.
    closed: bool,
}

/// What every thread shares.
struct Shared {
    id: u64,
    hwnd: isize,
    thread_id: u32,
    inner: Mutex<Inner>,
    /// Signalled when a command is queued or quit is called, for the
    /// `WM_ENDSESSION` wait.
    wake: Condvar,
    tray_rect: Mutex<Option<Rect>>,
    has_tray: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn post(&self, message: u32) -> bool {
        // SAFETY: posting to a window handle has no memory effects; a
        // destroyed window makes it fail.
        unsafe { PostMessageW(Some(self.hwnd()), message, WPARAM(0), LPARAM(0)) }.is_ok()
    }
}

thread_local! {
    /// The shells whose window lives on this thread, so calls made here
    /// can run at once.
    static LOCAL: RefCell<Vec<(u64, Weak<UiState>)>> = const { RefCell::new(Vec::new()) };
}

fn local_state(id: u64) -> Option<Rc<UiState>> {
    LOCAL.with(|local| {
        local
            .borrow()
            .iter()
            .find(|(i, _)| *i == id)
            .and_then(|(_, state)| state.upgrade())
    })
}

/// The handle to the helper window, usable from any thread.
#[derive(Clone)]
pub struct Shell {
    shared: Arc<Shared>,
}

/// Runs the UI thread's message loop until [`Shell::quit`]. Not `Send`: it
/// belongs to the thread that called [`create`]. Dropping it without
/// running it destroys the helper window.
pub struct MessageLoop {
    state: Rc<UiState>,
}

/// Creates the helper window on the calling thread, which must then run
/// [`MessageLoop::run`]. First sets the process to per-monitor (v2) DPI
/// awareness, ignoring "already set", so every coordinate here is in
/// physical pixels.
///
/// `sink` runs on this thread for every [`ShellEvent`], with no state
/// borrowed, so it may call back into the [`Shell`]. It should return
/// quickly (pushing onto a channel, say).
///
/// Needs Windows 10 1703 or later (`SetProcessDpiAwarenessContext`).
pub fn create(
    options: ShellOptions,
    sink: impl Fn(ShellEvent) + Send + 'static,
) -> Result<(Shell, MessageLoop), String> {
    let (shell, state) = create_window(options, Box::new(sink), None)?;
    Ok((shell, MessageLoop { state }))
}

/// Creates the helper window on the calling thread for a message loop that
/// is not ours: GPUI's (plan section 4.4). Windows delivers the window's
/// messages through whatever loop the thread runs; nothing here needs its
/// own loop or `WM_QUIT`.
///
/// The window lives until [`Shell::quit`] (or until something else destroys
/// it). Then, once every registration is undone and the tray icon is gone,
/// `closed` runs, on this thread, last of all: the place to end GPUI's app.
/// `sink` is as for [`create`].
///
/// `WM_ENDSESSION` still waits up to 5 s for [`Shell::quit`] inside the
/// window procedure, running queued [`Shell`] calls meanwhile, so the core's
/// quit steps must not need anything else from this thread (GPUI's loop is
/// blocked during the wait). The process may end during the wait or right
/// after it; nothing after it is needed.
pub fn create_hosted(
    options: ShellOptions,
    sink: impl Fn(ShellEvent) + Send + 'static,
    closed: impl FnOnce() + 'static,
) -> Result<Shell, String> {
    let (shell, _state) = create_window(options, Box::new(sink), Some(Box::new(closed)))?;
    // The window keeps its state alive until it is destroyed
    Ok(shell)
}

fn create_window(
    options: ShellOptions,
    sink: Box<dyn Fn(ShellEvent)>,
    closed: Option<Box<dyn FnOnce()>>,
) -> Result<(Shell, Rc<UiState>), String> {
    // SAFETY: plain calls; failure (awareness already set, by a manifest or
    // an earlier call) is ignored.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // SAFETY: the module handle of this executable.
    let instance = unsafe { GetModuleHandleW(None) }
        .map_err(|e| format!("couldn't get the module handle: {e}"))?;
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    // SAFETY: the class structure is complete and its strings are static.
    // A second shell in the process finds the class already there.
    if unsafe { RegisterClassExW(&class) } == 0 {
        // SAFETY: reads this thread's last error.
        let error = unsafe { GetLastError() };
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "couldn't register the helper window class: {error:?}"
            ));
        }
    }
    // SAFETY: the class is registered; the window is never shown.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!("Twinkle Tray helper"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
    .map_err(|e| format!("couldn't create the helper window: {e}"))?;

    // SAFETY: registers (or looks up) a named message id.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    if taskbar_created != 0 {
        // Let Explorer's message through when the app runs elevated
        // SAFETY: our window; no filter structure.
        let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, None) };
    }
    // The display configuration changed. `win32-displayconfig` listens for
    // this rather than `WM_DISPLAYCHANGE`, which its C++ says doesn't always
    // arrive.
    // SAFETY: registers (or looks up) a named message id.
    let display_config_changed = unsafe { RegisterWindowMessageW(w!("UxdDisplayChangeMessage")) };

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let shared = Arc::new(Shared {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        hwnd: hwnd.0 as isize,
        // SAFETY: returns this thread's id.
        thread_id: unsafe { GetCurrentThreadId() },
        inner: Mutex::default(),
        wake: Condvar::new(),
        tray_rect: Mutex::new(None),
        has_tray: AtomicBool::new(false),
    });
    let tray = options.tray.map(|tray| TrayState {
        hicon: tray::load_icon(tray.icon),
        tooltip: tray.tooltip,
        icon: tray.icon,
        menu: tray.menu,
        added: false,
    });
    let state = Rc::new(UiState {
        shared: shared.clone(),
        hwnd,
        sink,
        closed: RefCell::new(closed),
        taskbar_created,
        display_config_changed,
        tray: RefCell::new(tray),
        clicks: RefCell::new(ClickFilter::default()),
        started: Instant::now(),
        menu_open: Cell::new(false),
        hotkeys: RefCell::new(BTreeMap::new()),
        monitors: RefCell::new(monitors::snapshot()),
        brightness_keys: Cell::new(false),
        power: Cell::new(false),
        session: Cell::new(false),
        destroyed: Cell::new(false),
    });
    // The window holds one count of its state until WM_NCDESTROY
    // SAFETY: our window; the pointer comes from Rc::into_raw and is
    // released in window_proc.
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(state.clone()) as isize) };
    LOCAL.with(|local| local.borrow_mut().push((shared.id, Rc::downgrade(&state))));

    // powerMonitor's lock-screen and unlock-screen
    // SAFETY: our window.
    match unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } {
        Ok(()) => state.session.set(true),
        Err(e) => log::warn!("tt-shell: no lock and unlock events: {e}"),
    }
    state.add_tray();

    Ok((Shell { shared }, state))
}

impl Shell {
    /// The helper window's handle.
    pub fn helper_hwnd(&self) -> isize {
        self.shared.hwnd
    }

    /// Changes the tray tooltip (`setTrayPercent`, `electron.js:4971`).
    pub fn set_tray_tooltip(&self, text: String) {
        self.send(Command::SetTooltip(text));
    }

    /// Changes the tray image, for a theme or `icon` setting change.
    pub fn set_tray_icon(&self, icon: TrayIcon) {
        self.send(Command::SetIcon(icon));
    }

    /// Replaces the menu shown on the next right-click.
    pub fn set_tray_menu(&self, items: Vec<MenuItem>) {
        self.send(Command::SetMenu(items));
    }

    /// Removes the tray icon and adds it again (the `recreateTray` setting,
    /// `electron.js:4889`).
    pub fn recreate_tray(&self) {
        self.send(Command::RecreateTray);
    }

    /// Whether the tray icon is in the notification area now. False before
    /// Explorer has started and after it crashed, until it is back.
    pub fn has_tray(&self) -> bool {
        self.shared.has_tray.load(Ordering::SeqCst)
    }

    /// The tray icon's rectangle in physical pixels
    /// (`Shell_NotifyIconGetRect`), as last read: when the icon was added
    /// and on every pointer move over it. `None` without an icon.
    pub fn tray_rect(&self) -> Option<Rect> {
        *self
            .shared
            .tray_rect
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// `RegisterHotKey` on the helper window. `modifiers` are the `MOD_*`
    /// values of `tt_core::accelerator`, `vk` a virtual-key code. Pressing it
    /// sends [`ShellEvent::Hotkey`] with `token`, repeatedly while held
    /// (no `MOD_NOREPEAT`, as Electron's `globalShortcut`; the core
    /// throttles). False when Windows refuses (another app has it).
    pub fn register_hotkey(&self, token: usize, modifiers: u32, vk: u16) -> bool {
        self.ask(
            Command::RegisterHotkey {
                token,
                modifiers,
                vk,
            },
            "register_hotkey",
        )
    }

    /// Unregisters every hotkey registered through this shell.
    pub fn unregister_all_hotkeys(&self) {
        self.ask(Command::UnregisterAllHotkeys, "unregister_all_hotkeys");
    }

    /// Starts [`ShellEvent::BrightnessKey`] events
    /// (`tt_windows_utils::brightness_keys::register`).
    pub fn register_brightness_keys(&self) -> bool {
        self.ask(Command::RegisterBrightnessKeys, "register_brightness_keys")
    }

    pub fn unregister_brightness_keys(&self) -> bool {
        self.ask(
            Command::UnregisterBrightnessKeys,
            "unregister_brightness_keys",
        )
    }

    /// Starts [`ShellEvent::PowerSettingChange`] events for the 14 settings
    /// of `tt_windows_utils::power_events`. True when at least one
    /// registered.
    pub fn register_power_notifications(&self) -> bool {
        self.ask(Command::RegisterPower, "register_power_notifications")
    }

    pub fn unregister_power_notifications(&self) {
        self.ask(Command::UnregisterPower, "unregister_power_notifications");
    }

    /// Blocks until [`Shell::quit`] is called or `timeout` passes, running
    /// queued calls meanwhile when called on the window's thread, as the
    /// `WM_ENDSESSION` wait does. For the hosted window's owner when it
    /// must hold its thread while the core runs its quit steps (GPUI's own
    /// end-of-session handling): the core's [`Shell`] calls still get
    /// answered. Whether quit was called.
    pub fn wait_for_quit(&self, timeout: Duration) -> bool {
        if let Some(Some(state)) = self.here() {
            return state.wait_for_quit_within(timeout);
        }
        let deadline = Instant::now() + timeout;
        let mut inner = self.shared.lock();
        loop {
            if inner.quit {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            inner = self
                .shared
                .wake
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Ends the helper window, which ends [`MessageLoop::run`]. Also lets a
    /// waiting `WM_ENDSESSION` (or [`Shell::wait_for_quit`]) return. Never
    /// waits; safe from any thread. It doesn't need the window's loop to
    /// return: what waits is woken directly, and the window is destroyed
    /// whenever the loop next runs (if the process doesn't end first).
    pub fn quit(&self) {
        self.shared.lock().quit = true;
        self.shared.wake.notify_all();
        let _ = self.shared.post(WM_SHELL_QUIT);
    }

    /// The window's state when called on its thread.
    fn here(&self) -> Option<Option<Rc<UiState>>> {
        // SAFETY: returns this thread's id.
        let here = unsafe { GetCurrentThreadId() } == self.shared.thread_id;
        here.then(|| local_state(self.shared.id))
    }

    fn queue(&self, command: Command, reply: Option<mpsc::Sender<bool>>) -> bool {
        {
            let mut inner = self.shared.lock();
            if inner.closed {
                return false;
            }
            inner.queue.push_back(Queued { command, reply });
        }
        self.shared.wake.notify_all();
        self.shared.post(WM_SHELL_COMMAND)
    }

    /// Runs a command that doesn't answer.
    fn send(&self, command: Command) {
        match self.here() {
            Some(Some(state)) => {
                // Anything queued earlier goes first
                state.drain();
                state.run(command);
            }
            Some(None) => {}
            None => {
                let _ = self.queue(command, None);
            }
        }
    }

    /// Runs a command and waits up to 2 s for its answer.
    fn ask(&self, command: Command, what: &str) -> bool {
        match self.here() {
            Some(Some(state)) => {
                state.drain();
                return state.run(command);
            }
            Some(None) => return false,
            None => {}
        }
        let (reply, answer) = mpsc::channel();
        if !self.queue(command, Some(reply)) {
            log::warn!("tt-shell: {what}: the helper window is gone");
            return false;
        }
        match answer.recv_timeout(REPLY_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                log::warn!("tt-shell: {what}: no answer from the UI thread within 2 s");
                false
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => false,
        }
    }
}

impl MessageLoop {
    /// Gets and dispatches the thread's messages until the helper window
    /// ends ([`Shell::quit`]) or a `WM_QUIT` arrives.
    pub fn run(self) {
        let mut msg = MSG::default();
        while !self.state.destroyed.get() {
            // SAFETY: `msg` is a valid MSG to fill.
            if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
                break;
            }
            // SAFETY: `msg` came from GetMessageW.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for MessageLoop {
    fn drop(&mut self) {
        if !self.state.destroyed.get() {
            // SAFETY: our window, on its own thread.
            let _ = unsafe { DestroyWindow(self.state.hwnd) };
        }
    }
}

struct TrayState {
    tooltip: String,
    icon: TrayIcon,
    menu: Vec<MenuItem>,
    hicon: Option<IconHandle>,
    /// `NIM_ADD` succeeded and the icon hasn't been removed since.
    added: bool,
}

/// The window's state, on the UI thread only.
struct UiState {
    shared: Arc<Shared>,
    hwnd: HWND,
    sink: Box<dyn Fn(ShellEvent)>,
    /// [`create_hosted`]'s callback, run once the window is gone.
    closed: RefCell<Option<Box<dyn FnOnce()>>>,
    taskbar_created: u32,
    /// `UxdDisplayChangeMessage`'s id.
    display_config_changed: u32,
    tray: RefCell<Option<TrayState>>,
    clicks: RefCell<ClickFilter>,
    /// The clock for `clicks`.
    started: Instant,
    menu_open: Cell<bool>,
    /// `RegisterHotKey` id to token.
    hotkeys: RefCell<BTreeMap<i32, usize>>,
    monitors: RefCell<Vec<MonitorSnapshot>>,
    brightness_keys: Cell<bool>,
    power: Cell<bool>,
    session: Cell<bool>,
    destroyed: Cell<bool>,
}

/// The state of one of our windows, with a count held for the caller.
///
/// # Safety
/// `hwnd` must be a window of the helper class, on this thread.
unsafe fn state_of(hwnd: HWND) -> Option<Rc<UiState>> {
    // SAFETY: the user data of our class's windows is 0 or a pointer from
    // Rc::into_raw that the window still holds a count of.
    unsafe {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const UiState;
        if pointer.is_null() {
            return None;
        }
        Rc::increment_strong_count(pointer);
        Some(Rc::from_raw(pointer))
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: window_proc only runs for the helper class's windows.
    let handled = match unsafe { state_of(hwnd) } {
        Some(state) => {
            let result = catch_unwind(AssertUnwindSafe(|| state.handle(message, wparam, lparam)));
            if message == WM_NCDESTROY {
                // Release the window's count
                // SAFETY: our window; the pointer came from Rc::into_raw.
                unsafe {
                    let pointer = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const UiState;
                    if !pointer.is_null() {
                        drop(Rc::from_raw(pointer));
                    }
                }
            }
            result.unwrap_or_else(|_| {
                log::error!("tt-shell: panic while handling message {message:#x}");
                None
            })
        }
        None => None,
    };
    // SAFETY: passes the message's own arguments on.
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, message, wparam, lparam) })
}

/// Whether a `WM_SETTINGCHANGE` `lParam` is the string `expected`. Reads no
/// further than the first difference or the string's end.
///
/// # Safety
/// `lparam` must be 0 or point at a NUL-terminated UTF-16 string.
unsafe fn setting_name_is(lparam: LPARAM, expected: &str) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    let text = lparam.0 as *const u16;
    for (i, wanted) in expected.encode_utf16().chain([0]).enumerate() {
        // SAFETY: every unit up to here matched a non-NUL unit, so the
        // string goes on at least to `i`.
        if unsafe { *text.add(i) } != wanted {
            return false;
        }
    }
    true
}

/// The signed point packed in a version-4 tray callback's `wParam`.
fn point_of(wparam: WPARAM) -> (i32, i32) {
    let x = i32::from((wparam.0 & 0xFFFF) as u16 as i16);
    let y = i32::from(((wparam.0 >> 16) & 0xFFFF) as u16 as i16);
    (x, y)
}

impl UiState {
    fn emit(&self, event: ShellEvent) {
        (self.sink)(event);
    }

    fn handle(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match message {
            WM_SHELL_COMMAND => {
                self.drain();
                Some(LRESULT(0))
            }
            WM_SHELL_QUIT => {
                // SAFETY: our window, on its own thread.
                let _ = unsafe { DestroyWindow(self.hwnd) };
                Some(LRESULT(0))
            }
            WM_SHELL_TRAY => {
                self.on_tray(wparam, lparam);
                Some(LRESULT(0))
            }
            WM_POWERBROADCAST => {
                match wparam.0 as u32 {
                    PBT_POWERSETTINGCHANGE => {
                        // SAFETY: Windows passes a POWERBROADCAST_SETTING with
                        // PBT_POWERSETTINGCHANGE, valid while it's handled.
                        if let Some(setting) = unsafe { power_events::get_power_setting(lparam.0) }
                        {
                            self.emit(ShellEvent::PowerSettingChange {
                                name: setting.name.to_owned(),
                                guid: setting.guid,
                                data: setting.data,
                            });
                        }
                    }
                    PBT_APMSUSPEND => self.emit(ShellEvent::Suspend),
                    PBT_APMRESUMEAUTOMATIC => self.emit(ShellEvent::Resume),
                    _ => {}
                }
                Some(LRESULT(1))
            }
            WM_WTSSESSION_CHANGE => {
                match wparam.0 as u32 {
                    WTS_SESSION_LOCK => self.emit(ShellEvent::LockScreen),
                    WTS_SESSION_UNLOCK => self.emit(ShellEvent::UnlockScreen),
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_DISPLAYCHANGE => {
                self.emit(ShellEvent::WmDisplayChange);
                self.update_monitors();
                None
            }
            WM_SETTINGCHANGE => {
                if wparam.0 as u32 == SPI_SETWORKAREA.0 {
                    self.update_monitors();
                }
                // SAFETY: WM_SETTINGCHANGE's lParam is 0 or a string.
                if wparam.0 as u32 == SPI_SETHIGHCONTRAST.0
                    || unsafe { setting_name_is(lparam, "ImmersiveColorSet") }
                {
                    self.emit(ShellEvent::ThemeChanged);
                }
                None
            }
            WM_SYSCOLORCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
                self.emit(ShellEvent::ThemeChanged);
                None
            }
            WM_SYSCOMMAND if (wparam.0 as u32 & 0xFFF0) == SC_MONITORPOWER => {
                self.emit(ShellEvent::MonitorPower { state: lparam.0 });
                // DefWindowProc does the actual power change, as for any
                // window
                None
            }
            WM_HOTKEY => {
                let token = self.hotkeys.borrow().get(&(wparam.0 as i32)).copied();
                if let Some(token) = token {
                    self.emit(ShellEvent::Hotkey(token));
                }
                Some(LRESULT(0))
            }
            WM_INPUT => {
                self.emit(ShellEvent::BrightnessKey(brightness_keys::get_key(
                    lparam.0,
                )));
                // DefWindowProc cleans up after the input
                None
            }
            WM_QUERYENDSESSION => Some(LRESULT(1)),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    self.emit(ShellEvent::EndSession);
                    self.wait_for_quit();
                }
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                self.close();
                Some(LRESULT(0))
            }
            WM_NCDESTROY => {
                // Last of all, with nothing borrowed
                let closed = self.closed.borrow_mut().take();
                if let Some(closed) = closed {
                    closed();
                }
                None
            }
            _ if message == self.taskbar_created && message != 0 => {
                // Explorer restarted, and its notification area with it
                self.recreate_tray();
                self.emit(ShellEvent::TaskbarCreated);
                Some(LRESULT(0))
            }
            _ if message == self.display_config_changed && message != 0 => {
                self.emit(ShellEvent::DisplayConfigChanged);
                None
            }
            _ => None,
        }
    }

    /// Runs the queued commands, answering those that wait.
    fn drain(&self) {
        loop {
            let Some(queued) = self.shared.lock().queue.pop_front() else {
                break;
            };
            let result = self.run(queued.command);
            if let Some(reply) = queued.reply {
                let _ = reply.send(result);
            }
        }
    }

    fn run(&self, command: Command) -> bool {
        match command {
            Command::SetTooltip(text) => {
                let changed = match self.tray.borrow_mut().as_mut() {
                    Some(tray) if tray.tooltip != text => {
                        tray.tooltip = text;
                        true
                    }
                    _ => false,
                };
                if changed {
                    self.update_tray();
                }
                true
            }
            Command::SetIcon(icon) => {
                let unchanged = self.tray.borrow().as_ref().is_none_or(|t| t.icon == icon);
                if unchanged {
                    return true;
                }
                let new = tray::load_icon(icon);
                let old = self.tray.borrow_mut().as_mut().and_then(|tray| {
                    tray.icon = icon;
                    std::mem::replace(&mut tray.hicon, new)
                });
                self.update_tray();
                // Only once the shell has its copy of the new one
                drop(old);
                true
            }
            Command::SetMenu(items) => {
                if let Some(tray) = self.tray.borrow_mut().as_mut() {
                    tray.menu = items;
                }
                true
            }
            Command::RecreateTray => self.recreate_tray(),
            Command::RegisterHotkey {
                token,
                modifiers,
                vk,
            } => self.register_hotkey(token, modifiers, vk),
            Command::UnregisterAllHotkeys => {
                self.unregister_all_hotkeys();
                true
            }
            Command::RegisterBrightnessKeys => {
                let ok = brightness_keys::register(self.hwnd.0 as isize);
                self.brightness_keys.set(self.brightness_keys.get() || ok);
                ok
            }
            Command::UnregisterBrightnessKeys => {
                self.brightness_keys.set(false);
                brightness_keys::unregister()
            }
            Command::RegisterPower => {
                let ok = power_events::register_power_setting_notifications(self.hwnd.0 as isize);
                self.power.set(ok);
                ok
            }
            Command::UnregisterPower => {
                self.power.set(false);
                power_events::unregister_power_setting_notifications()
            }
        }
    }

    /// `WM_ENDSESSION`: the core runs its quit steps now and calls
    /// [`Shell::quit`]; once this returns, Windows may end the process.
    /// Commands keep running meanwhile, so the core's quit steps never wait
    /// on this thread.
    fn wait_for_quit(&self) {
        if !self.wait_for_quit_within(END_SESSION_TIMEOUT) {
            log::warn!("tt-shell: the session is ending and quit wasn't called within 5 s");
        }
    }

    /// Runs queued commands until [`Shell::quit`] or the timeout. Whether
    /// quit was called.
    fn wait_for_quit_within(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            self.drain();
            let inner = self.shared.lock();
            if inner.quit {
                return true;
            }
            if !inner.queue.is_empty() {
                continue;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let _ = self
                .shared
                .wake
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// `WM_DESTROY`: undoes every registration and lets waiting callers go.
    fn close(&self) {
        self.destroyed.set(true);
        self.remove_tray();
        if let Some(tray) = self.tray.borrow_mut().as_mut() {
            tray.hicon = None;
        }
        self.unregister_all_hotkeys();
        if self.brightness_keys.replace(false) {
            brightness_keys::unregister();
        }
        if self.power.replace(false) {
            power_events::unregister_power_setting_notifications();
        }
        if self.session.replace(false) {
            // SAFETY: our window, registered in `create`.
            let _ = unsafe { WTSUnRegisterSessionNotification(self.hwnd) };
        }
        let pending = {
            let mut inner = self.shared.lock();
            inner.closed = true;
            std::mem::take(&mut inner.queue)
        };
        // Dropping the reply senders answers their callers with false
        drop(pending);
        let id = self.shared.id;
        LOCAL.with(|local| local.borrow_mut().retain(|(i, _)| *i != id));
    }

    fn update_monitors(&self) {
        let now = monitors::snapshot();
        let before = self.monitors.replace(now.clone());
        for event in monitors::diff(&before, &now) {
            self.emit(event);
        }
    }

    // The tray icon

    fn notify_data(&self, tray: &TrayState) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            uFlags: NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_SHELL_TRAY,
            szTip: tray::tooltip_units(&tray.tooltip),
            ..Default::default()
        };
        if let Some(icon) = &tray.hicon {
            data.hIcon = icon.0;
            data.uFlags |= NIF_ICON;
        }
        data
    }

    fn identity(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            ..Default::default()
        }
    }

    fn set_added(&self, added: bool) {
        if let Some(tray) = self.tray.borrow_mut().as_mut() {
            tray.added = added;
        }
        self.shared.has_tray.store(added, Ordering::SeqCst);
        if !added {
            *self
                .shared
                .tray_rect
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = None;
        }
    }

    /// `NIM_ADD` and `NIM_SETVERSION` with the current tooltip and image.
    fn add_tray(&self) -> bool {
        let data = self
            .tray
            .borrow()
            .as_ref()
            .map(|tray| self.notify_data(tray));
        let Some(mut data) = data else {
            return false;
        };
        // SAFETY: a complete NOTIFYICONDATAW for our window.
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool();
        if added {
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            // SAFETY: as above.
            let _ = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) };
        } else {
            log::warn!("tt-shell: couldn't add the tray icon; waiting for Explorer");
        }
        self.set_added(added);
        if added {
            self.refresh_tray_rect();
        }
        added
    }

    /// `NIM_DELETE` when the icon was added.
    fn remove_tray(&self) {
        if self.tray.borrow().as_ref().is_some_and(|tray| tray.added) {
            // SAFETY: identifies our icon.
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.identity()) };
        }
        self.set_added(false);
    }

    /// Removes the icon whatever we think its state is, then adds it.
    fn recreate_tray(&self) -> bool {
        if self.tray.borrow().is_none() {
            return false;
        }
        // SAFETY: identifies our icon; fails harmlessly when it isn't there.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.identity()) };
        self.set_added(false);
        self.add_tray()
    }

    /// `NIM_MODIFY` after a tooltip or image change. Port: like Chromium, a
    /// failure isn't retried here; `TaskbarCreated` adds the icon back.
    fn update_tray(&self) {
        let data = self
            .tray
            .borrow()
            .as_ref()
            .filter(|tray| tray.added)
            .map(|tray| self.notify_data(tray));
        if let Some(data) = data {
            // SAFETY: a complete NOTIFYICONDATAW for our window.
            if !unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool() {
                log::debug!("tt-shell: couldn't update the tray icon");
            }
        }
    }

    fn refresh_tray_rect(&self) {
        let identifier = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            guidItem: GUID::zeroed(),
        };
        // SAFETY: identifies our icon.
        if let Ok(r) = unsafe { Shell_NotifyIconGetRect(&identifier) } {
            *self
                .shared
                .tray_rect
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(Rect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            });
        }
    }

    /// A tray callback: with `NOTIFYICON_VERSION_4`, the low word of
    /// `lParam` is the event and `wParam` holds the point.
    fn on_tray(&self, wparam: WPARAM, lparam: LPARAM) {
        let event = (lparam.0 as u32) & 0xFFFF;
        let input = match event {
            WM_LBUTTONDOWN => Some(TrayInput::LeftDown),
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => Some(TrayInput::LeftOther),
            NIN_SELECT => Some(TrayInput::Select),
            NIN_KEYSELECT => Some(TrayInput::KeySelect),
            _ => None,
        };
        if let Some(input) = input {
            let now = self.started.elapsed().as_millis() as u64;
            let click = self.clicks.borrow_mut().accept(input, now);
            if click {
                self.emit(ShellEvent::TrayClick);
            }
            return;
        }
        match event {
            WM_MOUSEMOVE => {
                self.refresh_tray_rect();
                self.emit(ShellEvent::TrayMouseMove);
            }
            // Port: Electron opened the menu on right button down; Windows
            // sends WM_CONTEXTMENU on right button up and for the keyboard
            // (Shift+F10, the menu key).
            WM_CONTEXTMENU => {
                let (x, y) = point_of(wparam);
                self.show_menu(x, y);
            }
            _ => {}
        }
    }

    fn show_menu(&self, x: i32, y: i32) {
        if self.menu_open.replace(true) {
            return;
        }
        let items = self
            .tray
            .borrow()
            .as_ref()
            .map(|tray| tray.menu.clone())
            .unwrap_or_default();
        let chosen = self.track_menu(&items, x, y);
        self.menu_open.set(false);
        if let Some(id) = chosen {
            self.emit(ShellEvent::TrayMenu(id));
        }
    }

    /// Shows the menu at the point and waits for a choice. Runs a modal
    /// loop: the window procedure keeps running meanwhile.
    fn track_menu(&self, items: &[MenuItem], x: i32, y: i32) -> Option<u32> {
        if items.is_empty() {
            return None;
        }
        let (entries, ids) = menu::plan(items);
        let popup = PopupMenu::build(&entries)?;
        // SAFETY: a plain metric read.
        let align = if unsafe { GetSystemMetrics(SM_MENUDROPALIGNMENT) } != 0 {
            TPM_RIGHTALIGN
        } else {
            TPM_LEFTALIGN
        };
        let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | align;
        // SAFETY: our window and a live menu. The documented tray-menu
        // workaround: make the window foreground first, so the menu closes
        // when the user clicks elsewhere, and post a message after, so a
        // second right-click works.
        let command = unsafe {
            let _ = SetForegroundWindow(self.hwnd);
            let command = TrackPopupMenuEx(popup.0, flags.0, x, y, self.hwnd, None).0;
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            command
        };
        drop(popup);
        menu::chosen(&ids, command)
    }

    // Hotkeys

    fn register_hotkey(&self, token: usize, modifiers: u32, vk: u16) -> bool {
        let id = {
            let hotkeys = self.hotkeys.borrow();
            HOTKEY_IDS.clone().find(|id| !hotkeys.contains_key(id))
        };
        let Some(id) = id else {
            return false;
        };
        // SAFETY: our window, on its own thread.
        let registered = unsafe {
            RegisterHotKey(
                Some(self.hwnd),
                id,
                HOT_KEY_MODIFIERS(modifiers),
                u32::from(vk),
            )
        }
        .is_ok();
        if registered {
            self.hotkeys.borrow_mut().insert(id, token);
        }
        registered
    }

    fn unregister_all_hotkeys(&self) {
        let ids: Vec<i32> = std::mem::take(&mut *self.hotkeys.borrow_mut())
            .into_keys()
            .collect();
        for id in ids {
            // SAFETY: our window, on its own thread.
            let _ = unsafe { UnregisterHotKey(Some(self.hwnd), id) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_names_compare_whole_strings() {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let exact = wide("ImmersiveColorSet");
        let longer = wide("ImmersiveColorSetX");
        let shorter = wide("Immersive");
        let lparam = |text: &[u16]| LPARAM(text.as_ptr() as isize);
        // SAFETY: each is a NUL-terminated wide string, or 0.
        unsafe {
            assert!(setting_name_is(lparam(&exact), "ImmersiveColorSet"));
            assert!(!setting_name_is(lparam(&longer), "ImmersiveColorSet"));
            assert!(!setting_name_is(lparam(&shorter), "ImmersiveColorSet"));
            assert!(!setting_name_is(LPARAM(0), "ImmersiveColorSet"));
        }
    }

    #[test]
    fn tray_points_are_signed() {
        assert_eq!(point_of(WPARAM(0x0438_0780)), (1920, 1080));
        // A display left of and above the primary one
        assert_eq!(point_of(WPARAM(0xFFF6_FC18)), (-1000, -10));
    }
}
