//! Prints the foreground window, then every change, for 15 seconds (or the
//! number of seconds given). Only watches; it sends nothing to any window.
//!
//! ```text
//! cargo run -p tt-active-window --example watch -- 30
//! ```

#[cfg(windows)]
fn main() {
    use std::time::{Duration, Instant};

    let seconds = std::env::args()
        .nth(1)
        .and_then(|arg| arg.parse().ok())
        .unwrap_or(15);

    println!(
        "get_active_window: {:?}",
        tt_active_window::get_active_window()
    );

    let start = Instant::now();
    let subscription = tt_active_window::subscribe(move |info| {
        let at = start.elapsed().as_secs_f32();
        match info {
            Some(window) => println!(
                "{at:6.2}s  pid {:<6} {:?}  title {:?}  path {:?}",
                window.pid, window.application, window.title, window.path
            ),
            None => println!("{at:6.2}s  none"),
        }
    })
    .expect("subscribes");

    println!("watching for {seconds} s");
    std::thread::sleep(Duration::from_secs(seconds));
    subscription.stop();
    println!("stopped");
}

#[cfg(not(windows))]
fn main() {
    eprintln!("tt-active-window only works on Windows");
}
