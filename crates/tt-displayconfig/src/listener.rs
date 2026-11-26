//! The display-change listener and the refresh-rate context, from
//! `win32-displayconfig.cc:123` and `index.js:566`.

use crate::types::{ExtractedDisplayConfig, Win32Error};
use crate::{DisplayGeometry, extract_display_config, refresh_rate_at, refresh_rate_geometry};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{ERROR_OPERATION_ABORTED, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, MSG, PostThreadMessageW,
    RegisterWindowMessageW, TranslateMessage, WM_USER, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW,
};
use windows::core::w;

/// What a listener callback receives: the display configuration after a
/// change, or the error that stopped the listener or the query.
pub type DisplayChange = Result<Vec<ExtractedDisplayConfig>, Win32Error>;

/// Watches for display changes on its own thread. Dropping it stops the
/// thread and waits for it.
///
/// Like the Node module, it reacts to the registered `UxdDisplayChangeMessage`
/// that Windows broadcasts, not to `WM_DISPLAYCHANGE` (the C++ explains that
/// the documented message does not arrive reliably). The callback runs on the
/// listener thread: once at start with the current configuration (as the
/// Node module calls a new listener with the configuration it already has),
/// then after every change.
pub struct DisplayChangeListener {
    running: Arc<AtomicBool>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl DisplayChangeListener {
    /// Starts listening. Unlike the C++, a failure to create the hidden
    /// window is returned here rather than passed to the callback.
    pub fn start(
        mut callback: impl FnMut(DisplayChange) + Send + 'static,
    ) -> Result<Self, Win32Error> {
        let running = Arc::new(AtomicBool::new(true));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, Win32Error>>();
        let thread_running = running.clone();
        let thread = std::thread::Builder::new()
            .name("display-change listener".into())
            .spawn(move || run(&thread_running, &ready_tx, &mut callback))
            .map_err(|e| Win32Error {
                code: e.raw_os_error().unwrap_or(0) as u32,
            })?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                running,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(Win32Error {
                    code: ERROR_OPERATION_ABORTED.0,
                })
            }
        }
    }
}

impl Drop for DisplayChangeListener {
    fn drop(&mut self) {
        if self.running.swap(false, Ordering::SeqCst) {
            // SAFETY: posting a message to a thread id has no memory effects.
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_USER, WPARAM(0), LPARAM(0)) };
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn last_error() -> Win32Error {
    // SAFETY: reads the calling thread's last-error value.
    Win32Error {
        code: unsafe { GetLastError() }.0,
    }
}

fn run(
    running: &AtomicBool,
    ready: &mpsc::Sender<Result<u32, Win32Error>>,
    callback: &mut impl FnMut(DisplayChange),
) {
    // A hidden top-level window on this thread receives the broadcast.
    // SAFETY: plain Win32 calls with valid static strings.
    let window = unsafe {
        let instance = GetModuleHandleW(None).ok().map(Into::into);
        CreateWindowExW(
            WS_EX_TRANSPARENT,
            w!("STATIC"),
            w!("win32-displayconfig Broadcast Event Monitor"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )
    };
    // SAFETY: registers (or looks up) a named message id.
    let display_change = unsafe { RegisterWindowMessageW(w!("UxdDisplayChangeMessage")) };
    let window = match window {
        Ok(window) if display_change != 0 => window,
        Ok(window) => {
            let error = last_error();
            // SAFETY: the window belongs to this thread.
            let _ = unsafe { DestroyWindow(window) };
            let _ = ready.send(Err(error));
            return;
        }
        Err(e) => {
            let _ = ready.send(Err(Win32Error {
                code: e.code().0 as u32 & 0xffff,
            }));
            return;
        }
    };
    // The window made this thread's message queue, so stop messages can arrive
    // SAFETY: returns this thread's id.
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    callback(extract_display_config());

    let mut msg = MSG::default();
    let mut response = 0;
    while running.load(Ordering::SeqCst) {
        // SAFETY: `msg` is a valid MSG to fill.
        response = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
        if response <= 0 {
            break;
        }
        if msg.message == display_change {
            callback(extract_display_config());
        }
        // SAFETY: `msg` came from GetMessageW.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    let was_running = running.swap(false, Ordering::SeqCst);
    if response < 0 {
        callback(Err(last_error()));
    } else if response == 0 && was_running {
        // WM_QUIT while still wanted
        callback(Err(Win32Error {
            code: ERROR_OPERATION_ABORTED.0,
        }));
    }
    // SAFETY: the window belongs to this thread.
    let _ = unsafe { DestroyWindow(window) };
}

/// `VerticalRefreshRateContext`: keeps each display's rectangle and refresh
/// rate up to date and answers which rate applies at a screen point.
pub struct VerticalRefreshRateContext {
    state: Arc<(Mutex<Option<Vec<DisplayGeometry>>>, Condvar)>,
    _listener: DisplayChangeListener,
}

impl VerticalRefreshRateContext {
    pub fn new() -> Result<Self, Win32Error> {
        let state: Arc<(Mutex<Option<Vec<DisplayGeometry>>>, Condvar)> = Arc::default();
        let shared = state.clone();
        let listener = DisplayChangeListener::start(move |change| {
            // An error clears the geometry, as in the JS
            let geometry = change
                .map(|c| refresh_rate_geometry(&c))
                .unwrap_or_default();
            let (lock, ready) = &*shared;
            *lock.lock().unwrap_or_else(|e| e.into_inner()) = Some(geometry);
            ready.notify_all();
        })?;
        Ok(Self {
            state,
            _listener: listener,
        })
    }

    /// The lowest refresh rate of the displays at the point, waiting for the
    /// first configuration if needed. `None` outside every display.
    pub fn find_vertical_refresh_rate_for_display_point(&self, x: f64, y: f64) -> Option<f64> {
        let (lock, ready) = &*self.state;
        let mut geometry = lock.lock().unwrap_or_else(|e| e.into_inner());
        while geometry.is_none() {
            geometry = ready.wait(geometry).unwrap_or_else(|e| e.into_inner());
        }
        refresh_rate_at(geometry.as_deref().unwrap_or_default(), x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn calls_back_at_start_and_on_each_change_message() {
        let (tx, rx) = mpsc::channel();
        let listener = DisplayChangeListener::start(move |change| {
            let _ = tx.send(change.map(|c| c.len()));
        })
        .expect("listener starts");
        let first = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("initial configuration");
        assert!(first.is_ok());

        // Post the change message to the listener's thread only, rather than
        // broadcasting it to every window on the desktop
        // SAFETY: registers a message id and posts it; no pointers involved.
        unsafe {
            let message = RegisterWindowMessageW(w!("UxdDisplayChangeMessage"));
            PostThreadMessageW(listener.thread_id, message, WPARAM(0), LPARAM(0)).expect("post");
        }
        let second = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("configuration after the change");
        assert_eq!(second, first);

        // Stopping is not an error
        drop(listener);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }
}
