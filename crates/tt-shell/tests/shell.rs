//! The helper window on a real UI thread. Messages are posted to the helper
//! window only; nothing is broadcast, no input is sent, and no tray icon is
//! added except in the ignored test.

#![cfg(windows)]

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tt_shell::{IconStyle, MenuItem, Shell, ShellEvent, ShellOptions, TrayIcon, TrayOptions};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PostMessageW,
    RegisterWindowMessageW, SPI_SETHIGHCONTRAST, SPI_SETWORKAREA, SendMessageW, WM_DISPLAYCHANGE,
    WM_DWMCOLORIZATIONCOLORCHANGED, WM_ENDSESSION, WM_HOTKEY, WM_INPUT, WM_POWERBROADCAST,
    WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_WTSSESSION_CHANGE,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use windows::core::w;

/// Ctrl+Alt+Shift+F24 and F23: no keyboard has them, so no one else wants
/// them. Each test uses its own, as the tests run side by side.
const MODIFIERS: u32 = 0x0001 | 0x0002 | 0x0004;
const VK_F24: u16 = 0x87;
const VK_F23: u16 = 0x86;

struct Running {
    shell: Shell,
    events: mpsc::Receiver<ShellEvent>,
    ended: mpsc::Receiver<()>,
    thread: JoinHandle<()>,
}

/// Creates a shell on a new UI thread and runs its loop there. `on_ui` runs
/// on that thread before the loop starts.
fn start(options: ShellOptions, on_ui: impl FnOnce(&Shell) + Send + 'static) -> Running {
    let (event_tx, events) = mpsc::channel();
    let (shell_tx, shell_rx) = mpsc::channel();
    let (ended_tx, ended) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let (shell, message_loop) = tt_shell::create(options, move |event| {
            let _ = event_tx.send(event);
        })
        .expect("the shell starts");
        on_ui(&shell);
        shell_tx.send(shell).expect("the test is waiting");
        message_loop.run();
        let _ = ended_tx.send(());
    });
    let shell = shell_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the shell is created");
    Running {
        shell,
        events,
        ended,
        thread,
    }
}

fn post(shell: &Shell, message: u32, wparam: usize, lparam: isize) {
    // SAFETY: posts to the test's own helper window; no pointers.
    unsafe {
        PostMessageW(
            Some(HWND(shell.helper_hwnd() as *mut _)),
            message,
            WPARAM(wparam),
            LPARAM(lparam),
        )
    }
    .unwrap_or_else(|e| panic!("posting {message:#x}: {e}"));
}

/// For messages Windows won't let anyone post (`WM_SETTINGCHANGE`): waits
/// for the window to handle it.
fn send(shell: &Shell, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: sends to the test's own helper window; `lparam` is 0 or a
    // pointer that outlives the call.
    unsafe {
        SendMessageW(
            HWND(shell.helper_hwnd() as *mut _),
            message,
            Some(WPARAM(wparam)),
            Some(LPARAM(lparam)),
        )
    }
    .0
}

/// Waits for `wanted`, skipping anything else Windows happens to send
/// meanwhile (a real theme or display change, say).
fn expect(events: &mpsc::Receiver<ShellEvent>, wanted: &ShellEvent) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(event) if &event == wanted => return,
            Ok(_) => {}
            Err(_) => panic!("no {wanted:?}"),
        }
    }
}

/// Nothing matching `unwanted` arrives within a short while.
fn expect_no(events: &mpsc::Receiver<ShellEvent>, unwanted: impl Fn(&ShellEvent) -> bool) {
    let deadline = Instant::now() + Duration::from_millis(200);
    while let Ok(event) = events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        assert!(!unwanted(&event), "unexpected {event:?}");
    }
}

#[test]
fn posted_messages_become_events_and_quit_ends_the_loop() {
    let running = start(ShellOptions::default(), |_| {});
    let (shell, events) = (&running.shell, &running.events);
    assert!(!shell.has_tray());
    assert_eq!(shell.tray_rect(), None);

    post(shell, WM_DISPLAYCHANGE, 32, 0x0438_0780);
    expect(events, &ShellEvent::WmDisplayChange);
    let display_config = unsafe { RegisterWindowMessageW(w!("UxdDisplayChangeMessage")) };
    post(shell, display_config, 0, 0);
    expect(events, &ShellEvent::DisplayConfigChanged);
    // The displays didn't change, so no screen events follow
    send(shell, WM_SETTINGCHANGE, SPI_SETWORKAREA.0 as usize, 0);
    expect_no(events, |e| {
        matches!(
            e,
            ShellEvent::DisplayAdded
                | ShellEvent::DisplayRemoved
                | ShellEvent::DisplayMetricsChanged
        )
    });

    post(shell, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize, 1);
    expect(events, &ShellEvent::LockScreen);
    post(shell, WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize, 1);
    expect(events, &ShellEvent::UnlockScreen);

    post(shell, WM_POWERBROADCAST, PBT_APMSUSPEND as usize, 0);
    expect(events, &ShellEvent::Suspend);
    // Windows sends both on a wake by a person; resume is reported once
    post(shell, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize, 0);
    post(shell, WM_POWERBROADCAST, PBT_APMRESUMESUSPEND as usize, 0);
    expect(events, &ShellEvent::Resume);
    expect_no(events, |e| *e == ShellEvent::Resume);

    post(shell, WM_SYSCOLORCHANGE, 0, 0);
    expect(events, &ShellEvent::ThemeChanged);
    post(shell, WM_DWMCOLORIZATIONCOLORCHANGED, 0, 0);
    expect(events, &ShellEvent::ThemeChanged);
    send(shell, WM_SETTINGCHANGE, SPI_SETHIGHCONTRAST.0 as usize, 0);
    expect(events, &ShellEvent::ThemeChanged);
    // The light/dark switch names its area in a string
    let area: Vec<u16> = "ImmersiveColorSet".encode_utf16().chain([0]).collect();
    send(shell, WM_SETTINGCHANGE, 0, area.as_ptr() as isize);
    expect(events, &ShellEvent::ThemeChanged);
    // Another area is not a theme change
    let other: Vec<u16> = "Environment".encode_utf16().chain([0]).collect();
    send(shell, WM_SETTINGCHANGE, 0, other.as_ptr() as isize);
    expect_no(events, |e| *e == ShellEvent::ThemeChanged);

    // Not a real raw input handle, so not a brightness key
    post(shell, WM_INPUT, 0, 1);
    expect(events, &ShellEvent::BrightnessKey(""));

    // SAFETY: looks up a named message id.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    post(shell, taskbar_created, 0, 0);
    expect(events, &ShellEvent::TaskbarCreated);

    // Hotkey ids start at 1
    if shell.register_hotkey(42, MODIFIERS, VK_F24) {
        post(shell, WM_HOTKEY, 1, 0);
        expect(events, &ShellEvent::Hotkey(42));
    }
    // An id no one registered
    post(shell, WM_HOTKEY, 999, 0);
    expect_no(events, |e| matches!(e, ShellEvent::Hotkey(_)));
    shell.unregister_all_hotkeys();

    // Registering for power settings and raw input only subscribes
    assert!(shell.register_power_notifications());
    shell.unregister_power_notifications();
    assert!(shell.register_brightness_keys());
    assert!(shell.unregister_brightness_keys());

    assert_eq!(
        send(shell, WM_QUERYENDSESSION, 0, 0),
        1,
        "the session may end"
    );

    // The session ends: the window waits for quit, still running commands
    post(shell, WM_ENDSESSION, 1, 0);
    expect(events, &ShellEvent::EndSession);
    let asked = Instant::now();
    let _ = shell.register_hotkey(43, MODIFIERS, VK_F24);
    shell.unregister_all_hotkeys();
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "commands run during the wait"
    );
    assert!(
        running
            .ended
            .recv_timeout(Duration::from_millis(300))
            .is_err(),
        "still waiting for quit"
    );

    let quit = Instant::now();
    shell.quit();
    running
        .ended
        .recv_timeout(Duration::from_secs(2))
        .expect("quit ends the loop");
    assert!(quit.elapsed() < Duration::from_secs(2));
    running.thread.join().expect("the UI thread ends cleanly");

    // Once the window is gone, calls answer false at once
    let late = Instant::now();
    assert!(!running.shell.register_hotkey(44, MODIFIERS, VK_F24));
    assert!(late.elapsed() < Duration::from_millis(500));
}

#[test]
fn register_hotkey_is_answered_from_any_thread() {
    // On the UI thread itself the call runs at once rather than waiting on
    // its own queue
    let (on_ui_tx, on_ui) = mpsc::channel();
    let running = start(ShellOptions::default(), move |shell| {
        let asked = Instant::now();
        let registered = shell.register_hotkey(7, MODIFIERS, VK_F23);
        shell.unregister_all_hotkeys();
        let _ = on_ui_tx.send((registered, asked.elapsed()));
    });
    let (_, took) = on_ui.recv().expect("the UI thread asked");
    assert!(took < Duration::from_secs(1), "no self-deadlock: {took:?}");

    let shell = running.shell.clone();
    let other = std::thread::spawn(move || {
        let asked = Instant::now();
        let registered = shell.register_hotkey(8, MODIFIERS, VK_F23);
        shell.unregister_all_hotkeys();
        (registered, asked.elapsed())
    });
    let (registered, took) = other.join().expect("the other thread");
    assert!(
        took < Duration::from_secs(1),
        "answered, not timed out: {took:?}"
    );
    // The key isn't held anywhere else in a test run
    assert!(registered);

    running.shell.quit();
    running.thread.join().expect("the UI thread ends cleanly");
}

#[test]
fn shell_is_send_and_sync() {
    fn check<T: Send + Sync + Clone>() {}
    check::<Shell>();
}

/// Shows a real tray icon for a second. Run with `--ignored`.
#[test]
#[ignore = "adds a real tray icon"]
fn shows_a_tray_icon() {
    let options = ShellOptions {
        tray: Some(TrayOptions {
            tooltip: "Twinkle Tray (test)".into(),
            icon: TrayIcon {
                light: false,
                style: IconStyle::Fluent,
            },
            menu: vec![
                MenuItem::Item {
                    id: 1,
                    label: "Refresh & rescan".into(),
                },
                MenuItem::Separator,
                MenuItem::Item {
                    id: 2,
                    label: "Quit".into(),
                },
            ],
        }),
    };
    let running = start(options, |_| {});
    let shell = &running.shell;
    assert!(shell.has_tray());
    let rect = shell.tray_rect().expect("the icon has a place");
    assert!(rect.right > rect.left && rect.bottom > rect.top, "{rect:?}");

    std::thread::sleep(Duration::from_millis(500));
    shell.set_tray_tooltip("Twinkle Tray (test) (50%)".into());
    shell.set_tray_icon(TrayIcon {
        light: true,
        style: IconStyle::Mdl2,
    });
    shell.set_tray_menu(vec![MenuItem::Check {
        id: 3,
        label: "Paused".into(),
        checked: true,
    }]);
    shell.recreate_tray();
    std::thread::sleep(Duration::from_millis(500));
    // A call that waits, so the ones above have run
    shell.unregister_all_hotkeys();
    assert!(shell.has_tray());

    shell.quit();
    running.thread.join().expect("the UI thread ends cleanly");
    assert!(!running.shell.has_tray());
}

/// The hosted helper on a loop that isn't the shell's (standing in for
/// GPUI's): its messages arrive, calls from other threads are answered, the
/// end-of-session wait still works, and quit runs the `closed` callback last,
/// with no `WM_QUIT` involved.
#[test]
fn hosted_helper_runs_on_a_foreign_loop() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };

    let (event_tx, events) = mpsc::channel();
    let (shell_tx, shell_rx) = mpsc::channel();
    let (closed_tx, closed) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let shell = tt_shell::create_hosted(
            ShellOptions::default(),
            move |event| {
                let _ = event_tx.send(event);
            },
            move || {
                flag.store(true, Ordering::SeqCst);
                let _ = closed_tx.send(Instant::now());
            },
        )
        .expect("the hosted shell starts");
        shell_tx.send(shell).expect("the test is waiting");
        // A loop of someone else's: it stops only when told to, and a
        // WM_QUIT would be its business, not the shell's
        let mut msg = MSG::default();
        while !done.load(Ordering::SeqCst) {
            // SAFETY: `msg` is a valid MSG to fill.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                assert_ne!(msg.message, 0x0012, "the shell posted WM_QUIT");
                // SAFETY: `msg` came from PeekMessageW.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    let shell = shell_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the shell is created");

    post(&shell, WM_POWERBROADCAST, PBT_APMSUSPEND as usize, 0);
    expect(&events, &ShellEvent::Suspend);
    let asked = Instant::now();
    assert!(shell.register_hotkey(44, MODIFIERS, VK_F23));
    shell.unregister_all_hotkeys();
    assert!(asked.elapsed() < Duration::from_secs(1));

    post(&shell, WM_ENDSESSION, 1, 0);
    expect(&events, &ShellEvent::EndSession);
    assert!(
        closed.recv_timeout(Duration::from_millis(300)).is_err(),
        "still waiting for quit"
    );
    let quit = Instant::now();
    shell.quit();
    let at = closed
        .recv_timeout(Duration::from_secs(2))
        .expect("quit runs the closed callback");
    assert!(at.duration_since(quit) < Duration::from_secs(2));
    thread.join().expect("the UI thread ends cleanly");
    // The window is gone: calls do nothing and don't wait
    let after = Instant::now();
    assert!(!shell.register_hotkey(45, MODIFIERS, VK_F23));
    assert!(after.elapsed() < Duration::from_millis(500));
}

/// `Shell::wait_for_quit` on the window's thread keeps answering other
/// threads' calls until quit, as the end-of-session wait does.
#[test]
fn wait_for_quit_answers_calls_meanwhile() {
    let (shell_tx, shell_rx) = mpsc::channel();
    let (result_tx, result) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let (shell, message_loop) =
            tt_shell::create(ShellOptions::default(), |_| {}).expect("the shell starts");
        shell_tx.send(shell.clone()).expect("the test is waiting");
        let quit = shell.wait_for_quit(Duration::from_secs(5));
        let _ = result_tx.send(quit);
        message_loop.run();
    });
    let shell = shell_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the shell is created");
    let asked = Instant::now();
    assert!(shell.register_power_notifications());
    shell.unregister_power_notifications();
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "answered during the wait"
    );
    assert!(!shell.wait_for_quit(Duration::from_millis(50)));
    shell.quit();
    assert!(
        result
            .recv_timeout(Duration::from_secs(2))
            .expect("the wait ends")
    );
    thread.join().expect("the UI thread ends cleanly");
}
