//! The watch thread: `watchActiveWindow`, `runWatchThread` and
//! `WinEventProcCb` (`ActiveWindow.cpp:82`, 296 and 367), and the N-API
//! `subscribe` and `unsubscribe` over them (`napi/module.cpp:33` and 77).

use crate::WindowInfo;
use crate::window::get_active_window;
use std::cell::RefCell;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_OBJECT_NAMECHANGE, EVENT_SYSTEM_FOREGROUND, GetForegroundWindow,
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WINEVENT_OUTOFCONTEXT,
    WM_USER,
};

/// Posted to the watch thread to make it look at `stopping`, as the C++
/// posts `WM_NULL` (`ActiveWindow.cpp:118`).
const WAKE: u32 = WM_USER;

type Callback = Box<dyn Fn(Option<WindowInfo>) + Send>;

/// What the event hook needs from the subscription.
struct Watch {
    callback: Callback,
    stopping: Arc<AtomicBool>,
}

thread_local! {
    /// The subscription whose thread this is. Windows calls an
    /// out-of-context event hook on the thread that set it, inside that
    /// thread's message loop, with no context pointer; the C++ looked the
    /// context up in a map keyed by hook (`ActiveWindow.cpp:381`).
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// A running watch on the foreground window, from [`subscribe`]. Stopping it
/// or dropping it removes the hooks, ends the thread's message loop and
/// waits for the thread to finish; no callback runs after that. A callback
/// under way is waited for, so don't stop it from a thread the callback
/// waits on. When the callback itself stops it, nothing waits: the thread
/// finishes once the callback returns.
///
/// The thread sends no message to any window, the foreground window's
/// included, so stopping from a thread that owns windows (the app's UI
/// thread, say) can't leave the two waiting on each other.
///
/// Port: the C++ runs one thread for every subscriber of an `ActiveWindow`
/// and calls each subscriber in turn (`ActiveWindow.cpp:89`). Here each
/// subscription has a thread and hooks of its own; Twinkle Tray only ever
/// has one.
#[must_use = "dropping the subscription stops it"]
#[derive(Debug)]
pub struct Subscription {
    stopping: Arc<AtomicBool>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

/// Starts watching the foreground window (`subscribe`,
/// `napi/module.cpp:33`). `callback` runs on a thread the subscription owns:
/// once straight away with the window in front now, then each time another
/// window comes to the front and each time the front window's title (or the
/// name of anything it reports to accessibility tools) changes. Unchanged
/// windows are reported again; it is up to the callback to skip repeats.
/// `None` is reported where the npm module reports `null`: when there is no
/// foreground window or it can't be described ([`get_active_window`]).
///
/// The callback holds up the next report while it runs, so it should be
/// quick. A panic in it is caught and the watch goes on, as the C++ ignores
/// exceptions from callbacks (`ActiveWindow.cpp:390`). The callback may stop
/// the subscription; it then gets no further calls.
///
/// Fails when the thread can't start or Windows won't set a hook.
///
/// Port: the npm module reports only changes; nothing reaches the callback
/// until the first one. Here the first call is the window in front at the
/// start, so a profile applies to the app that is already in front.
pub fn subscribe(
    callback: impl Fn(Option<WindowInfo>) + Send + 'static,
) -> io::Result<Subscription> {
    let stopping = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::channel::<io::Result<u32>>();
    let thread_stopping = stopping.clone();
    let callback: Callback = Box::new(callback);
    let thread = std::thread::Builder::new()
        .name("active window".into())
        .spawn(move || run(thread_stopping, callback, &ready_tx))?;
    match ready_rx.recv() {
        Ok(Ok(thread_id)) => Ok(Subscription {
            stopping,
            thread_id,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        }
        Err(_) => {
            let _ = thread.join();
            Err(io::Error::other(
                "the active window thread stopped while starting",
            ))
        }
    }
}

impl Subscription {
    /// Stops watching (`unsubscribe`, `napi/module.cpp:77`). The same as
    /// dropping the subscription.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // SAFETY: posting to a thread id has no memory effects. The thread
        // made its message queue before `subscribe` returned, so the post
        // can't be lost.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WAKE, WPARAM(0), LPARAM(0)) };
        let Some(thread) = self.thread.take() else {
            return;
        };
        // Stopped from inside the callback: the loop ends once the callback
        // returns, and waiting here would be waiting on itself
        if thread.thread().id() != std::thread::current().id() {
            let _ = thread.join();
        }
    }
}

/// One event hook, removed when dropped.
struct Hook(HWINEVENTHOOK);

impl Hook {
    /// Hooks one event from every process and thread, delivered to this
    /// thread's message loop (`ActiveWindow.cpp:300`).
    fn install(event: u32, name: &str) -> io::Result<Hook> {
        // SAFETY: `event_proc` has the WINEVENTPROC signature; an
        // out-of-context hook needs no module handle.
        let hook = unsafe {
            SetWinEventHook(
                event,
                event,
                None,
                Some(event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            Err(io::Error::other(format!("couldn't hook {name}")))
        } else {
            Ok(Hook(hook))
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: the hook came from SetWinEventHook on this thread and is
        // removed once.
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

/// `runWatchThread` (`ActiveWindow.cpp:296`).
fn run(stopping: Arc<AtomicBool>, callback: Callback, ready: &mpsc::Sender<io::Result<u32>>) {
    let mut msg = MSG::default();
    // Make this thread's message queue before anyone can post to it
    // SAFETY: `msg` is a valid MSG to fill; nothing is removed.
    let _ = unsafe { PeekMessageW(&mut msg, None, WAKE, WAKE, PM_NOREMOVE) };
    WATCH.with(|slot| {
        *slot.borrow_mut() = Some(Watch {
            callback,
            stopping: stopping.clone(),
        });
    });

    // Each event is hooked on its own, as in the C++: one hook over the
    // range between them would also take frequent events such as location
    // changes, which Windows would then deliver from every app.
    //
    // Port: the C++ carries on without a hook it couldn't set; here
    // `subscribe` fails.
    let hooks = Hook::install(EVENT_SYSTEM_FOREGROUND, "EVENT_SYSTEM_FOREGROUND").and_then(|a| {
        Hook::install(EVENT_OBJECT_NAMECHANGE, "EVENT_OBJECT_NAMECHANGE").map(|b| [a, b])
    });
    let hooks = match hooks {
        Ok(hooks) => hooks,
        Err(error) => {
            let _ = ready.send(Err(error));
            drop(WATCH.with(|slot| slot.borrow_mut().take()));
            return;
        }
    };
    // SAFETY: returns this thread's id.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    report();

    // The event hooks run inside GetMessageW.
    //
    // Port: the C++ also sets a 500 ms timer so the loop looks at its stop
    // flag at least that often, since a stop asked for before the thread
    // had a message queue would post to nothing. Here the queue exists
    // before `subscribe` returns, so the stop's post always arrives.
    // SAFETY: `msg` is a valid MSG to fill. With no window filter the
    // result is never -1, only 0 for WM_QUIT.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.message == WAKE && msg.hwnd.is_invalid() {
            if stopping.load(Ordering::SeqCst) {
                break;
            }
            continue;
        }
        // SAFETY: `msg` came from GetMessageW.
        unsafe { DispatchMessageW(&msg) };
    }

    drop(hooks);
    // Dropped outside the borrow, in case the callback owns this
    // subscription and dropping it comes back to the subscription's Drop
    drop(WATCH.with(|slot| slot.borrow_mut().take()));
}

/// Describes the foreground window and hands it to this thread's callback,
/// unless the subscription is stopping.
fn report() {
    WATCH.with(|slot| {
        // A shared borrow, so a callback that runs a message loop (and with
        // it this function) again still gets the nested report
        let Ok(slot) = slot.try_borrow() else {
            return;
        };
        let Some(watch) = slot.as_ref() else {
            return;
        };
        if watch.stopping.load(Ordering::SeqCst) {
            return;
        }
        // A panic must not unwind into Windows
        let _ = catch_unwind(AssertUnwindSafe(|| (watch.callback)(get_active_window())));
    });
}

/// `WinEventProcCb` (`ActiveWindow.cpp:367`): a foreground change, or a
/// name change of the foreground window, reports the foreground window.
unsafe extern "system" fn event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND && event != EVENT_OBJECT_NAMECHANGE {
        return;
    }
    // Name changes come from every window on the desktop; only the
    // foreground window's count. As in the C++, any object of that window
    // counts, not only the window itself.
    // SAFETY: takes no arguments.
    if event == EVENT_OBJECT_NAMECHANGE && window != unsafe { GetForegroundWindow() } {
        return;
    }
    report();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    /// Sets real event hooks, which only watch; nothing is sent to any
    /// window.
    #[test]
    fn reports_the_current_window_at_once_and_nothing_after_stopping() {
        let (tx, rx) = mpsc::channel();
        let subscription = subscribe(move |info| {
            let _ = tx.send(info);
        })
        .expect("subscribes");
        let first = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a report at once");
        println!("foreground now: {first:?}");
        subscription.stop();
        // The thread is gone and took the sender with it, after any report
        // already under way
        while rx.recv_timeout(Duration::from_secs(5)).is_ok() {}
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn two_subscriptions_run_side_by_side() {
        let (first_tx, first_rx) = mpsc::channel();
        let (second_tx, second_rx) = mpsc::channel();
        let first = subscribe(move |_| {
            let _ = first_tx.send(());
        })
        .expect("first subscribes");
        let second = subscribe(move |_| {
            let _ = second_tx.send(());
        })
        .expect("second subscribes");
        first_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the first reports");
        second_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the second reports");
        drop(first);
        // The second still runs after the first stops
        assert!(!second.thread.as_ref().expect("a thread").is_finished());
        drop(second);
    }

    #[test]
    fn the_callback_may_stop_its_own_subscription() {
        let slot: Arc<Mutex<Option<Subscription>>> = Arc::new(Mutex::new(None));
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let callback_slot = slot.clone();
        let go_rx = Mutex::new(go_rx);
        let subscription = subscribe(move |_| {
            // Wait until the test has stored the subscription
            let _ = go_rx.lock().expect("unpoisoned").recv();
            let own = callback_slot.lock().expect("unpoisoned").take();
            drop(own);
            let _ = done_tx.send(());
        })
        .expect("subscribes");
        *slot.lock().expect("unpoisoned") = Some(subscription);
        go_tx.send(()).expect("the callback is waiting");
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the callback dropped its subscription without hanging");
        assert!(slot.lock().expect("unpoisoned").is_none());
    }

    #[test]
    fn a_panicking_callback_does_not_end_the_watch() {
        let (tx, rx) = mpsc::channel();
        let subscription = subscribe(move |_| {
            let _ = tx.send(());
            panic!("a callback panic");
        })
        .expect("subscribes");
        rx.recv_timeout(Duration::from_secs(5)).expect("a report");
        // The thread is still running its loop, so the stop is a clean one
        assert!(
            !subscription
                .thread
                .as_ref()
                .expect("a thread")
                .is_finished()
        );
        subscription.stop();
    }
}
