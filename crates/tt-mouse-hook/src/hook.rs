//! The hook thread: `MouseHookThread` and `HookCallback`
//! (`global-mouse-events.cc:89` and 110).

use crate::{MouseEvent, event_from_message};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HHOOK, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_MOUSEMOVE, WM_USER,
};

/// Posted to the hook thread when `paused` or `stopping` changes, as the
/// C++ posts `WM_USER` (line 156).
const WAKE: u32 = WM_USER;

type Callback = Box<dyn Fn(MouseEvent) + Send>;

thread_local! {
    /// The callback of the hook installed on this thread. A low-level hook
    /// procedure gets no context pointer, but Windows calls it on the
    /// thread that installed it, inside that thread's message loop.
    static CALLBACK: RefCell<Option<Callback>> = const { RefCell::new(None) };
}

struct Shared {
    paused: AtomicBool,
    stopping: AtomicBool,
    /// Whether the hook is installed right now, for the tests.
    hooked: AtomicBool,
}

/// A running low-level mouse hook. Dropping it removes the hook, stops the
/// thread and waits for it.
///
/// Pausing follows the npm module (`pauseMouseEvents`, line 152): it
/// removes the hook rather than dropping events, so a paused hook costs the
/// rest of the desktop nothing. Resuming installs it again. Twinkle Tray
/// keeps it paused except for 10 s after the pointer passes over the tray
/// icon and while the panel or overlay is open (`electron.js:898`).
pub struct MouseHook {
    shared: Arc<Shared>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl MouseHook {
    /// Starts the hook thread with the hook installed (not paused: the
    /// JavaScript resumes events as soon as it creates the hook,
    /// `index.js:41`). `callback` runs on the hook thread for each event and
    /// must return at once.
    ///
    /// Port: the npm module "leaks" a thread per call (`index.js:26`); here
    /// each hook has its thread and stops it when dropped.
    pub fn start(callback: impl Fn(MouseEvent) + Send + 'static) -> Result<MouseHook, String> {
        let shared = Arc::new(Shared {
            paused: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            hooked: AtomicBool::new(false),
        });
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let thread_shared = shared.clone();
        let callback: Callback = Box::new(callback);
        let thread = std::thread::Builder::new()
            .name("mouse hook".into())
            .spawn(move || run(&thread_shared, callback, &ready_tx))
            .map_err(|e| format!("couldn't start the mouse hook thread: {e}"))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(MouseHook {
                shared,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err("the mouse hook thread stopped while starting".into())
            }
        }
    }

    /// Removes the hook until [`MouseHook::resume`]. Does nothing when
    /// already paused.
    pub fn pause(&self) {
        if !self.shared.paused.swap(true, Ordering::SeqCst) {
            self.wake();
        }
    }

    /// Installs the hook again. Does nothing when not paused.
    pub fn resume(&self) {
        if self.shared.paused.swap(false, Ordering::SeqCst) {
            self.wake();
        }
    }

    /// `getPaused` (`index.js:61`).
    pub fn is_paused(&self) -> bool {
        self.shared.paused.load(Ordering::SeqCst)
    }

    fn wake(&self) {
        // SAFETY: posting to a thread id has no memory effects. The thread
        // made its message queue before `start` returned, so the post
        // can't be lost (the C++ worked around that race with flags, line 11).
        let _ = unsafe { PostThreadMessageW(self.thread_id, WAKE, WPARAM(0), LPARAM(0)) };
    }
}

impl Drop for MouseHook {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.wake();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn install() -> Result<HHOOK, String> {
    // SAFETY: `hook_proc` has the HOOKPROC signature; a low-level hook
    // needs no module handle.
    unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), None, 0) }
        .map_err(|e| format!("couldn't install the mouse hook: {e}"))
}

fn uninstall(hook: HHOOK) {
    // SAFETY: the hook came from SetWindowsHookExW on this thread.
    let _ = unsafe { UnhookWindowsHookEx(hook) };
}

fn run(shared: &Shared, callback: Callback, ready: &mpsc::Sender<Result<u32, String>>) {
    let mut msg = MSG::default();
    // Make this thread's message queue before anyone can post to it
    // SAFETY: `msg` is a valid MSG to fill; nothing is removed.
    let _ = unsafe { PeekMessageW(&mut msg, None, WAKE, WAKE, PM_NOREMOVE) };
    CALLBACK.with(|slot| *slot.borrow_mut() = Some(callback));

    let mut hook = match install() {
        Ok(hook) => Some(hook),
        Err(error) => {
            let _ = ready.send(Err(error));
            CALLBACK.with(|slot| slot.borrow_mut().take());
            return;
        }
    };
    shared.hooked.store(true, Ordering::SeqCst);
    // SAFETY: returns this thread's id.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    // The hook procedure runs inside GetMessageW
    // SAFETY: `msg` is a valid MSG to fill.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.message != WAKE {
            continue;
        }
        if shared.stopping.load(Ordering::SeqCst) {
            break;
        }
        let paused = shared.paused.load(Ordering::SeqCst);
        match hook {
            Some(installed) if paused => {
                uninstall(installed);
                hook = None;
            }
            // Port: the C++ ends the thread when the hook can't be installed
            // again (line 121); here it stays paused-in-effect until the
            // next resume tries again.
            None if !paused => hook = install().ok(),
            _ => {}
        }
        shared.hooked.store(hook.is_some(), Ordering::SeqCst);
    }

    if let Some(installed) = hook {
        uninstall(installed);
    }
    shared.hooked.store(false, Ordering::SeqCst);
    CALLBACK.with(|slot| slot.borrow_mut().take());
}

/// `HookCallback` (line 89). Must return quickly: Windows skips a hook that
/// takes longer than `LowLevelHooksTimeout`, and removes it after several.
unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Moves are the bulk of the calls; drop them before touching anything
    let message = wparam.0 as u32;
    if code >= 0 && message != WM_MOUSEMOVE {
        // SAFETY: for HC_ACTION, `lparam` points at an MSLLHOOKSTRUCT.
        let data = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if let Some(event) = event_from_message(message, data.pt.x, data.pt.y, data.mouseData) {
            CALLBACK.with(|slot| {
                if let Ok(slot) = slot.try_borrow()
                    && let Some(callback) = slot.as_ref()
                {
                    // A panic must not unwind into Windows
                    let _ = catch_unwind(AssertUnwindSafe(|| callback(event)));
                }
            });
        }
    }
    // Let Windows carry on with the event as normal
    // SAFETY: passes the hook's own arguments on.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_until(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Installs a real hook, which only watches; no input is sent.
    #[test]
    fn pausing_removes_the_hook_and_resuming_puts_it_back() {
        let hook = MouseHook::start(|_| {}).expect("hook starts");
        assert!(!hook.is_paused());
        assert!(hook.shared.hooked.load(Ordering::SeqCst));

        hook.pause();
        assert!(hook.is_paused());
        wait_until("the hook to go", || {
            !hook.shared.hooked.load(Ordering::SeqCst)
        });
        // Pausing twice changes nothing
        hook.pause();
        assert!(hook.is_paused());

        hook.resume();
        assert!(!hook.is_paused());
        wait_until("the hook to return", || {
            hook.shared.hooked.load(Ordering::SeqCst)
        });

        let shared = hook.shared.clone();
        drop(hook);
        assert!(!shared.hooked.load(Ordering::SeqCst));
    }

    #[test]
    fn two_hooks_run_side_by_side() {
        let first = MouseHook::start(|_| {}).expect("first hook");
        let second = MouseHook::start(|_| {}).expect("second hook");
        first.pause();
        assert!(!second.is_paused());
        drop(first);
        drop(second);
    }
}
