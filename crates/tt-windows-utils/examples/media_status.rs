//! Prints what the idle detection would see, once a second for 10 s: the
//! current media session's playback status and whether the foreground
//! window is fullscreen. Only reads; plays, pauses and moves nothing.
//!
//! ```text
//! cargo run -p tt-windows-utils --example media_status
//! ```

use std::time::{Duration, Instant};
use tt_windows_utils::media_status::MediaWatcher;
use tt_windows_utils::window_utils::{foreground_window, foreground_window_fullscreen};

#[cfg(windows)]
fn class_name(hwnd: isize) -> String {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut buffer = [0u16; 256];
    // SAFETY: writes at most the buffer's length.
    let length = unsafe { GetClassNameW(HWND(hwnd as *mut _), &mut buffer) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

fn main() {
    // As the app does (tt-shell), so window and display rectangles are both
    // in physical pixels.
    #[cfg(windows)]
    // SAFETY: before any window exists.
    unsafe {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let started = Instant::now();
    let watcher = match MediaWatcher::start() {
        Ok(watcher) => watcher,
        Err(error) => {
            eprintln!("couldn't start: {error}");
            return;
        }
    };
    println!("started in {:?}", started.elapsed());

    let asked = Instant::now();
    match watcher.playback_info() {
        Some(info) => println!(
            "info in {:?}: source {:?}, type {}, {} track(s), title {} chars",
            asked.elapsed(),
            info.source,
            info.kind,
            info.tracks,
            info.title.chars().count()
        ),
        None => println!("info in {:?}: none (no current session)", asked.elapsed()),
    }

    let mut slowest = Duration::ZERO;
    for second in 1..=10 {
        let asked = Instant::now();
        let status = watcher.playback_status();
        slowest = slowest.max(asked.elapsed());
        let hwnd = foreground_window();
        #[cfg(windows)]
        let class = class_name(hwnd);
        #[cfg(not(windows))]
        let class = String::new();
        println!(
            "{second:>2}s  status {status:?}  fullscreen {:?}  (foreground {hwnd:#x} {class})",
            foreground_window_fullscreen(),
        );
        std::thread::sleep(Duration::from_secs(1));
    }
    println!("slowest status read: {slowest:?}");

    let stopping = Instant::now();
    drop(watcher);
    println!("stopped in {:?}", stopping.elapsed());
}
