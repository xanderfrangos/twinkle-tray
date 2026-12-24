//! The scripted run. Input goes to the test's window as messages, so the real pointer,
//! keyboard and focus are left alone.
use std::time::{Duration, Instant};

use gpui::{AsyncApp, WindowHandle};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::capture::{self, write_bmp};
use crate::card::Phase;
use crate::panel::Panel;
use crate::*;

fn send(msg: u32, wp: usize, x: i32, y: i32) {
    let lp = (y as u32) << 16 | (x as u32 & 0xFFFF);
    unsafe { PostMessageW(Some(HWND(FLYOUT.load(Ordering::SeqCst) as _)), msg, WPARAM(wp), LPARAM(lp as i32 as isize)).ok(); }
}
fn phase() -> u8 { PHASE.load(Ordering::SeqCst) }
fn cpu_ms() -> f64 {
    let (mut a, mut b, mut kernel, mut user) = Default::default();
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user).ok(); }
    let ms = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 10_000.0;
    ms(kernel) + ms(user)
}

pub async fn run(out: String, rect: RECT, scale: f32, handle: WindowHandle<Panel>, cx: &mut AsyncApp) {
    std::fs::create_dir_all(&out).unwrap();
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let timer = cx.background_executor().clone();
    let wait = |ms: u64| timer.timer(Duration::from_millis(ms));
    let levels = |cx: &mut AsyncApp| handle.update(cx, |p, _, _| p.levels()).unwrap();
    let renders = |cx: &mut AsyncApp| handle.update(cx, |p, _, _| p.renders).unwrap();
    // Slider position in window pixels for a level
    let at = |cx: &mut AsyncApp, i: usize, level: f32| {
        let b = handle.update(cx, |p, _, _| p.track(i)).unwrap();
        let x = f32::from(b.left()) + 5.0 + (f32::from(b.size.width) - 10.0) * level / 100.0;
        ((x * scale).round() as i32, (f32::from(b.center().y) * scale).round() as i32)
    };
    backdrop(rect);
    wait(500).await;

    // ---- the slide, every frame the display showed ----
    let recorder = std::thread::spawn(move || {
        let before = capture::frame(&rect);
        post(WM_SHOW);
        let start = Instant::now();
        let mut frames = Vec::new();
        while start.elapsed() < Duration::from_millis(600) {
            frames.push((start.elapsed().as_secs_f64() * 1000.0, capture::frame(&rect)));
        }
        (before, frames)
    });
    while !recorder.is_finished() { wait(20).await; }
    let (before, frames) = recorder.join().unwrap();
    let last = frames.last().unwrap().1.clone();
    write_bmp(&format!("{out}/rest.bmp"), w, h, &last);

    let px = |buf: &[u8], x: i32, y: i32| { let i = ((y * w + x) * 4) as usize; [buf[i] as i32, buf[i + 1] as i32, buf[i + 2] as i32] };
    // The panel's text and icons: near white on the dark card, near black on the light one
    let light = px(&last, w - 30, h - 60)[0] > 128;
    let text = |p: [i32; 3], slack: i32| p.iter().all(|&c| if light { c < 70 + slack } else { c > 215 - slack });
    let marks: Vec<(i32, i32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| text(px(&last, x, y), 0) && (0..3).any(|c| (px(&last, x, y)[c] - px(&before, x, y)[c]).abs() > 60))
        .collect();
    // For each frame, find how far down the panel's text is, and how well it matches there
    let mut seen: Vec<(f64, i32, f32)> = Vec::new();
    for (t, f) in &frames {
        let best = (0..h).map(|dy| {
            let visible: Vec<_> = marks.iter().filter(|p| p.1 + dy < h).collect();
            if visible.len() < 40 { return (dy, 0.0) }
            let hit = visible.iter().filter(|p| text(px(f, p.0, p.1 + dy), 25)).count();
            (dy, hit as f32 / visible.len() as f32)
        }).fold((h, 0.0f32), |a, b| if b.1 > a.1 + 0.001 { b } else { a });
        if best.1 > 0.8 && seen.last().is_none_or(|s| s.1 != best.0) { seen.push((*t, best.0, best.1)); }
    }
    println!("RESULT slide_positions={}", seen.iter().map(|s| format!("{:.0}ms:{}px", s.0, s.1)).collect::<Vec<_>>().join(" "));
    println!("RESULT slide_distinct_frames={} only_moves_up={} text_at_rest={}", seen.len(),
        seen.windows(2).all(|p| p[1].1 < p[0].1), seen.last().is_some_and(|s| s.1 == 0));
    if let Some(mid) = frames.iter().find(|f| seen.iter().any(|s| s.0 == f.0 && s.1 > 25 && s.1 < 110)) {
        write_bmp(&format!("{out}/mid-slide.bmp"), w, h, &mid.1);
    }

    // ---- input ----
    let (x0, y0) = at(cx, 0, 50.0);
    let (x1, _) = at(cx, 0, 85.0);
    send(WM_MOUSEMOVE, 0, x0, y0);
    wait(30).await;
    send(WM_LBUTTONDOWN, MK_LBUTTON_, x0, y0);
    for i in 1..=20 { send(WM_MOUSEMOVE, MK_LBUTTON_, x0 + (x1 - x0) * i / 20, y0); wait(8).await; }
    // Off the slider, still held: the drag must carry on
    send(WM_MOUSEMOVE, MK_LBUTTON_, x1, y0 + 60);
    wait(250).await;
    write_bmp(&format!("{out}/drag.bmp"), w, h, &capture::frame(&rect));
    send(WM_LBUTTONUP, 0, x1, y0);
    wait(60).await;
    println!("RESULT drag want=[85, 70] got={:?}", levels(cx));

    let (x2, y2) = at(cx, 1, 70.0);
    for _ in 0..5 { send(WM_MOUSEWHEEL, (-120i32 << 16) as u32 as usize, rect.left + x2, rect.top + y2); wait(20).await; }
    wait(60).await;
    println!("RESULT wheel_5_down want=[85, 65] got={:?}", levels(cx));

    for key in [VK_RIGHT, VK_RIGHT, VK_LEFT, VK_HOME] {
        send(WM_KEYDOWN, key.0 as usize, 1, 0);
        send(WM_KEYUP, key.0 as usize, 1, 0xC000u32 as i32);
        wait(30).await;
    }
    println!("RESULT keys_right_right_left_home want=[0, 65] got={:?}", levels(cx));

    handle.update(cx, |p, _, cx| p.toggle_link(cx)).unwrap();
    wait(300).await;
    write_bmp(&format!("{out}/linked.bmp"), w, h, &capture::frame(&rect));
    handle.update(cx, |p, _, cx| p.toggle_link(cx)).unwrap();
    wait(200).await;

    // ---- cost while open and idle ----
    let (c0, r0) = (cpu_ms(), renders(cx));
    wait(3000).await;
    println!("RESULT open_idle_3s cpu_ms={:.0} renders={}", cpu_ms() - c0, renders(cx) - r0);

    // ---- repeated show and hide ----
    let mut bad = 0;
    for _ in 0..15 {
        post(WM_HIDE);
        let t = Instant::now();
        while phase() != Phase::Hidden as u8 && t.elapsed() < Duration::from_secs(1) { wait(10).await; }
        if phase() != Phase::Hidden as u8 { bad += 1; }
        wait(320).await;
        post(WM_SHOW);
        let t = Instant::now();
        while phase() != Phase::Shown as u8 && t.elapsed() < Duration::from_secs(1) { wait(10).await; }
        if phase() != Phase::Shown as u8 { bad += 1; }
    }
    println!("RESULT show_hide_cycles=15 stuck={bad}");
    println!("READY pid={}", std::process::id());
    let hold = std::env::var("HOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    wait(hold).await;

    println!("RESULT levels_after_hold={:?}", levels(cx));
    post(WM_HIDE);
    wait(700).await;
    let (c0, r0) = (cpu_ms(), renders(cx));
    wait(3000).await;
    println!("RESULT hidden_idle_3s cpu_ms={:.0} renders={}", cpu_ms() - c0, renders(cx) - r0);
    std::process::exit(0);
}

/// A colourful window behind the flyout, so the acrylic has something to blur and the
/// captures show nothing else from the screen.
fn backdrop(rect: RECT) {
    extern "system" fn paint(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            if msg != WM_PAINT { return DefWindowProcW(hwnd, msg, wp, lp); }
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let colours = [0x3C14DCu32, 0x00A5FF, 0x32CD32, 0xE16941, 0xD30094, 0xF0F0F0];
            for (i, c) in colours.iter().enumerate() {
                let brush = CreateSolidBrush(COLORREF(*c));
                let x = i as i32 * 100;
                FillRect(dc, &RECT { left: x, top: 0, right: x + 100, bottom: 2000 }, brush);
                let _ = DeleteObject(brush.into());
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
    }
    unsafe {
        let class = WNDCLASSW { lpfnWndProc: Some(paint), lpszClassName: w!("GpuiFlyoutBackdrop"), ..Default::default() };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("GpuiFlyoutBackdrop"), w!(""), WS_POPUP,
            rect.left - 100, rect.top - 60, rect.right - rect.left + 100, rect.bottom - rect.top + 60, None, None, None, None).unwrap();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(HWND(FLYOUT.load(Ordering::SeqCst) as _), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

const MK_LBUTTON_: usize = 1;
