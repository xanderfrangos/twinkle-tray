//! A real check of the flyout on this machine: a GPUI window with a trivial
//! view inside `tt_shell::flyout::Flyout`, and the hosted helper window on
//! GPUI's loop.
//!
//! It opens windows of its own and posts messages to them only: it never
//! moves the pointer, types, or takes focus (every show is without
//! activation). Captures go through GDI. Prints `RESULT` lines and ends with
//! `RESULT all_passed=…`.
//!
//! ```text
//! cargo run -p tt-shell --example flyout_check -- [--top] [out-dir]
//! ```
//!
//! With an out-dir, it also writes BMP captures there.

#![cfg_attr(not(windows), allow(unused))]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    win::main();
}

#[cfg(windows)]
mod win {
    use gpui::prelude::*;
    use gpui::{
        AsyncApp, Bounds, Context, FocusHandle, KeyDownEvent, Window, WindowBackgroundAppearance,
        WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div, point, px, rgb, size,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use tt_shell::flyout::geometry::{self, Request, Screen};
    use tt_shell::flyout::{
        Corner, Flyout, FlyoutEvent, FlyoutStyle, Material, Monitor, Phase, Placement,
        TaskbarOverride,
    };
    use tt_shell::{Rect, ShellOptions};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmFlush, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BOOL, w};

    const MAGENTA: u32 = 0xFF00FF;
    const CYAN: u32 = 0x00FFFF;
    /// The markers' size and their offset in the card, in DIPs.
    const MARK: f32 = 16.0;
    const MARK_AT: f32 = 10.0;
    const CARD_W: f32 = 356.0;

    thread_local! {
        static FLYOUT: RefCell<Option<Rc<Flyout>>> = const { RefCell::new(None) };
        static EVENTS: RefCell<Vec<FlyoutEvent>> = const { RefCell::new(Vec::new()) };
        static PASSED: Cell<bool> = const { Cell::new(true) };
    }

    fn flyout() -> Rc<Flyout> {
        FLYOUT.with_borrow(|f| f.clone()).expect("attached")
    }

    fn result(name: &str, ok: bool, detail: impl std::fmt::Display) {
        println!(
            "RESULT {name} {} {detail}",
            if ok { "ok" } else { "FAILED" }
        );
        if !ok {
            PASSED.set(false);
        }
    }

    // ---- the view ----

    struct Card {
        width: f32,
        height: f32,
        corner: Corner,
        inset: f32,
        focus: FocusHandle,
    }

    impl Card {
        fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
            // Losing activation dismisses the flyout
            cx.observe_window_activation(window, |_, window, _| {
                if !window.is_window_active() {
                    flyout().hide_later();
                }
            })
            .detach();
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Card {
                width: CARD_W,
                height: 200.0,
                corner: Corner::BottomRight,
                inset: 12.0,
                focus,
            }
        }
    }

    impl Render for Card {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut card = div()
                .absolute()
                .w(px(self.width))
                .h(px(self.height))
                .rounded(px(8.0))
                // Report the card's place after layout: the composition card
                // follows it
                .child(
                    canvas(
                        |b: Bounds<gpui::Pixels>, _, _| {
                            flyout().set_card(
                                f32::from(b.left()),
                                f32::from(b.top()),
                                f32::from(b.size.width),
                                f32::from(b.size.height),
                                8.0,
                            );
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(MARK_AT))
                        .top(px(MARK_AT))
                        .size(px(MARK))
                        .bg(rgb(MAGENTA)),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(MARK_AT))
                        .bottom(px(MARK_AT))
                        .size(px(MARK))
                        .bg(rgb(CYAN)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(40.0))
                        .top(px(10.0))
                        .text_color(rgb(0xffffff))
                        .child("tt-shell flyout check"),
                );
            let inset = px(self.inset);
            card = match self.corner {
                Corner::TopLeft => card.left(inset).top(inset),
                Corner::TopRight => card.right(inset).top(inset),
                Corner::BottomLeft => card.left(inset).bottom(inset),
                Corner::BottomRight => card.right(inset).bottom(inset),
            };
            div()
                .size_full()
                .relative()
                .track_focus(&self.focus)
                .on_key_down(|e: &KeyDownEvent, _, _| {
                    if e.keystroke.key == "escape" {
                        flyout().hide_later();
                    }
                })
                .child(card)
        }
    }

    // ---- screen reads ----

    /// The next frame the display shows, inside `r`, as BGRA rows.
    fn capture(r: Rect) -> Vec<u8> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        unsafe {
            let _ = DwmFlush();
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(dc, bitmap.into());
            let _ = BitBlt(
                dc,
                0,
                0,
                w,
                h,
                Some(screen),
                r.left,
                r.top,
                SRCCOPY | CAPTUREBLT,
            );
            SelectObject(dc, old);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            GetDIBits(
                dc,
                bitmap,
                0,
                h as u32,
                Some(buf.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            );
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
        }
        buf
    }

    fn write_bmp(path: &str, w: i32, h: i32, buf: &[u8]) {
        use std::io::Write;
        let Ok(mut f) = std::fs::File::create(path) else {
            return;
        };
        let n = buf.len() as u32;
        let mut hdr = Vec::new();
        hdr.extend_from_slice(b"BM");
        hdr.extend_from_slice(&(54 + n).to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes());
        hdr.extend_from_slice(&54u32.to_le_bytes());
        hdr.extend_from_slice(&40u32.to_le_bytes());
        hdr.extend_from_slice(&w.to_le_bytes());
        hdr.extend_from_slice(&(-h).to_le_bytes());
        hdr.extend_from_slice(&1u16.to_le_bytes());
        hdr.extend_from_slice(&32u16.to_le_bytes());
        hdr.extend_from_slice(&0u32.to_le_bytes());
        hdr.extend_from_slice(&n.to_le_bytes());
        hdr.extend_from_slice(&[0u8; 16]);
        let _ = f.write_all(&hdr);
        let _ = f.write_all(buf);
    }

    /// A capture and where it was taken.
    struct Shot {
        at: Rect,
        pixels: Vec<u8>,
    }

    impl Shot {
        fn take(at: Rect) -> Self {
            Shot {
                at,
                pixels: capture(at),
            }
        }
        fn w(&self) -> i32 {
            self.at.right - self.at.left
        }
        fn px(&self, x: i32, y: i32) -> [u8; 3] {
            let i = (((y - self.at.top) * self.w() + (x - self.at.left)) * 4) as usize;
            [self.pixels[i + 2], self.pixels[i + 1], self.pixels[i]]
        }
        fn is(&self, x: i32, y: i32, rgb: u32) -> bool {
            let want = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
            self.px(x, y)
                .iter()
                .zip(want)
                .all(|(a, b)| a.abs_diff(b) <= 8)
        }
        /// The top-left screen pixel of the first block of `rgb`, scanning
        /// rows.
        fn find(&self, rgb: u32) -> Option<(i32, i32)> {
            for y in self.at.top..self.at.bottom {
                for x in self.at.left..self.at.right {
                    if self.is(x, y, rgb)
                        && x + 2 < self.at.right
                        && y + 2 < self.at.bottom
                        && self.is(x + 2, y + 2, rgb)
                    {
                        return Some((x, y));
                    }
                }
            }
            None
        }
        /// Pixels outside `inside` that differ from `before`.
        fn changed_outside(&self, before: &Shot, inside: Rect) -> usize {
            let mut n = 0;
            for y in self.at.top..self.at.bottom {
                for x in self.at.left..self.at.right {
                    let within = x >= inside.left
                        && x < inside.right
                        && y >= inside.top
                        && y < inside.bottom;
                    if !within && self.px(x, y) != before.px(x, y) {
                        n += 1;
                    }
                }
            }
            n
        }
        fn save(&self, dir: &Option<String>, name: &str) {
            if let Some(dir) = dir {
                write_bmp(
                    &format!("{dir}/{name}.bmp"),
                    self.w(),
                    self.at.bottom - self.at.top,
                    &self.pixels,
                );
            }
        }
    }

    fn grow(r: Rect, by: i32) -> Rect {
        Rect {
            left: r.left - by,
            top: r.top - by,
            right: r.right + by,
            bottom: r.bottom + by,
        }
    }

    fn cloaked(hwnd: isize) -> bool {
        let mut value = 0u32;
        let _ = unsafe {
            DwmGetWindowAttribute(
                HWND(hwnd as *mut _),
                DWMWA_CLOAKED,
                (&raw mut value).cast(),
                4,
            )
        };
        value != 0
    }

    fn visible(hwnd: isize) -> bool {
        unsafe { IsWindowVisible(HWND(hwnd as *mut _)) }.as_bool()
    }

    fn window_rect(hwnd: isize) -> Rect {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(HWND(hwnd as *mut _), &mut r) };
        Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }

    fn post(hwnd: isize, message: u32, wparam: usize, lparam: isize) {
        let _ = unsafe {
            PostMessageW(
                Some(HWND(hwnd as *mut _)),
                message,
                WPARAM(wparam),
                LPARAM(lparam),
            )
        };
    }

    /// Monitors as (rect, work, scale).
    fn monitors() -> Vec<(Rect, Rect, f32)> {
        unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
            let list = unsafe { &mut *(list.0 as *mut Vec<(Rect, Rect, f32)>) };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
                let (mut x, mut y) = (96, 96);
                let _ = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
                let r = |r: RECT| Rect {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                };
                list.push((r(info.rcMonitor), r(info.rcWork), x as f32 / 96.0));
            }
            true.into()
        }
        let mut list = Vec::new();
        let _ =
            unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM((&raw mut list) as isize)) };
        list
    }

    /// A still, colourful window behind where the flyout appears, so the
    /// captures see nothing else of the screen.
    fn backdrop(r: Rect) -> HWND {
        extern "system" fn paint(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            unsafe {
                if msg != WM_PAINT {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let colours = [
                    0x3C14DCu32,
                    0x00A5FF,
                    0x32CD32,
                    0xE16941,
                    0xD30094,
                    0xF0F0F0,
                ];
                for (i, c) in colours.iter().cycle().take(40).enumerate() {
                    let brush = CreateSolidBrush(COLORREF(*c));
                    let x = i as i32 * 90;
                    FillRect(
                        dc,
                        &RECT {
                            left: x,
                            top: 0,
                            right: x + 90,
                            bottom: 4000,
                        },
                        brush,
                    );
                    let _ = DeleteObject(brush.into());
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
        }
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(paint),
                lpszClassName: w!("TtShellFlyoutCheckBackdrop"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("TtShellFlyoutCheckBackdrop"),
                w!(""),
                WS_POPUP,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                None,
                None,
                None,
                None,
            )
            .expect("backdrop window");
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(hwnd);
            hwnd
        }
    }

    fn move_backdrop(hwnd: HWND, r: Rect) {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE,
            );
            let _ = UpdateWindow(hwnd);
        }
    }

    // ---- the scenario ----

    async fn wait_for(cx: &AsyncApp, ms: u64, mut done: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            if done() {
                return true;
            }
            cx.background_executor()
                .timer(Duration::from_millis(5))
                .await;
        }
        done()
    }

    async fn sleep(cx: &AsyncApp, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    fn events() -> Vec<FlyoutEvent> {
        EVENTS.with_borrow_mut(std::mem::take)
    }

    fn lay_out(handle: &WindowHandle<Card>, cx: &mut AsyncApp, height: f32, p: &Placement) {
        let (corner, inset, width) = (p.corner, p.inset, card_width(p));
        let _ = handle.update(cx, |card, _, cx| {
            card.width = width;
            card.height = height;
            card.corner = corner;
            card.inset = inset;
            cx.notify();
        });
    }

    /// Where the magenta marker should be at rest, for a card of `height`.
    /// The card's width a placement was made for.
    fn card_width(p: &Placement) -> f32 {
        ((p.window.right - p.window.left) as f32 / p.scale - 2.0 * p.inset).round()
    }

    fn rest_marker(p: &Placement, height: f32) -> (i32, i32) {
        let card_w = card_width(p);
        let s = p.scale;
        let w = p.window;
        let (cx0, cy0) = match p.corner {
            Corner::TopLeft => (w.left as f32 + p.inset * s, w.top as f32 + p.inset * s),
            Corner::TopRight => (
                w.right as f32 - (p.inset + card_w) * s,
                w.top as f32 + p.inset * s,
            ),
            Corner::BottomLeft => (
                w.left as f32 + p.inset * s,
                w.bottom as f32 - (p.inset + height) * s,
            ),
            Corner::BottomRight => (
                w.right as f32 - (p.inset + card_w) * s,
                w.bottom as f32 - (p.inset + height) * s,
            ),
        };
        (
            (cx0 + MARK_AT * s).round() as i32,
            (cy0 + MARK_AT * s).round() as i32,
        )
    }

    fn near(a: (i32, i32), b: (i32, i32)) -> bool {
        (a.0 - b.0).abs() <= 2 && (a.1 - b.1).abs() <= 2
    }

    /// Shows at `p`, records frames through the slide, and checks it.
    async fn slide_check(
        name: &str,
        cx: &mut AsyncApp,
        hwnd: isize,
        p: Placement,
        height: f32,
        out: &Option<String>,
    ) {
        let area = grow(p.window, 40);
        let before = Shot::take(area);
        let recording = Arc::new(AtomicBool::new(true));
        let recorder = {
            let recording = recording.clone();
            std::thread::spawn(move || {
                let start = Instant::now();
                let mut frames = Vec::new();
                while recording.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(2) {
                    frames.push((start.elapsed().as_millis(), Shot::take(area)));
                }
                frames
            })
        };
        let started = Instant::now();
        flyout().show(&p, false);
        let shown = wait_for(cx, 1500, || events().contains(&FlyoutEvent::Shown)).await;
        let shown_ms = started.elapsed().as_millis();
        sleep(cx, 60).await;
        recording.store(false, Ordering::SeqCst);
        let frames = recorder.join().unwrap_or_default();
        result(
            &format!("{name}_shown"),
            shown && flyout().phase() == Phase::Shown,
            format!("in {shown_ms} ms, window={:?}", window_rect(hwnd)),
        );
        result(
            &format!("{name}_window_rect"),
            window_rect(hwnd) == p.window,
            format!("want {:?}", p.window),
        );
        // Nothing outside the window, in any frame
        let worst = frames
            .iter()
            .map(|(_, f)| f.changed_outside(&before, p.window))
            .max()
            .unwrap_or(0);
        result(
            &format!("{name}_nothing_outside"),
            worst == 0,
            format!("worst={worst} frames={}", frames.len()),
        );
        // The marker's path
        let mut path: Vec<(u128, (i32, i32))> = Vec::new();
        for (t, f) in &frames {
            if let Some(at) = f.find(MAGENTA)
                && path.last().is_none_or(|l| l.1 != at)
            {
                path.push((*t, at));
            }
        }
        let rest = rest_marker(&p, height);
        let last = Shot::take(area);
        last.save(out, &format!("{name}_rest"));
        if let Some((_, mid)) = frames.get(frames.len() / 4) {
            mid.save(out, &format!("{name}_early"));
        }
        let found = last.find(MAGENTA);
        result(
            &format!("{name}_marker_at_rest"),
            found.is_some_and(|f| near(f, rest)),
            format!("want {rest:?} got {found:?}"),
        );
        // The other marker shows the content isn't stretched or cut
        let cyan_want = (
            rest.0 + ((card_width(&p) - 2.0 * MARK_AT - MARK) * p.scale).round() as i32,
            rest.1 + ((height - 2.0 * MARK_AT - MARK) * p.scale).round() as i32,
        );
        let cyan = last.find(CYAN);
        result(
            &format!("{name}_far_marker"),
            cyan.is_some_and(|c| near(c, cyan_want)),
            format!("want {cyan_want:?} got {cyan:?}"),
        );
        if p.motion != tt_shell::flyout::Motion::Fade {
            result(
                &format!("{name}_slide_moves"),
                path.len() >= 4,
                format!(
                    "{} positions: {}",
                    path.len(),
                    path.iter()
                        .take(12)
                        .map(|(t, (x, y))| format!("{t}ms:{x},{y}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            );
        }
    }

    async fn hide_check(name: &str, cx: &mut AsyncApp, hwnd: isize) {
        events();
        // The marker's path out, while the window is still on screen
        let area = grow(window_rect(hwnd), 40);
        let recording = Arc::new(AtomicBool::new(true));
        let recorder = {
            let recording = recording.clone();
            std::thread::spawn(move || {
                let start = Instant::now();
                let mut path: Vec<(u128, (i32, i32))> = Vec::new();
                while recording.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(2) {
                    if let Some(at) = Shot::take(area).find(MAGENTA)
                        && path.last().is_none_or(|l| l.1 != at)
                    {
                        path.push((start.elapsed().as_millis(), at));
                    }
                }
                path
            })
        };
        flyout().hide();
        let hidden = wait_for(cx, 1000, || events().contains(&FlyoutEvent::Hidden)).await;
        recording.store(false, Ordering::SeqCst);
        let path = recorder.join().unwrap_or_default();
        println!(
            "PATH {name}_out {}",
            path.iter()
                .map(|(t, (x, y))| format!("{t}ms:{x},{y}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        result(
            &format!("{name}_hidden"),
            hidden && flyout().phase() == Phase::Hidden && cloaked(hwnd) && !visible(hwnd),
            format!(
                "phase={:?} cloaked={} visible={}",
                flyout().phase(),
                cloaked(hwnd),
                visible(hwnd)
            ),
        );
    }

    async fn scenario(
        cx: &mut AsyncApp,
        handle: WindowHandle<Card>,
        hwnd: isize,
        out: Option<String>,
    ) {
        let p = flyout().placement(Monitor::PrimaryTaskbar, CARD_W, 200.0, false);
        println!("placement {p:?}");
        let backdrop_hwnd = backdrop(grow(p.window, 80));
        sleep(cx, 400).await;
        events();

        // 1. Show, slide, rest
        lay_out(&handle, cx, 200.0, &p);
        sleep(cx, 50).await;
        slide_check("panel", cx, hwnd, p, 200.0, &out).await;
        hide_check("panel", cx, hwnd).await;

        // 2. Resize while hidden, then show
        let tall = flyout().placement(Monitor::PrimaryTaskbar, CARD_W, 320.0, false);
        lay_out(&handle, cx, 320.0, &tall);
        flyout().place(&tall);
        sleep(cx, 100).await;
        result(
            "resized_while_hidden",
            window_rect(hwnd) == tall.window && !visible(hwnd),
            format!("{:?}", window_rect(hwnd)),
        );
        sleep(cx, 300).await;
        slide_check("tall", cx, hwnd, tall, 320.0, &out).await;
        hide_check("tall", cx, hwnd).await;

        // 3. A hide in the middle of the slide in
        sleep(cx, 350).await;
        events();
        flyout().show(&tall, false);
        sleep(cx, 90).await;
        flyout().hide();
        let hidden = wait_for(cx, 1000, || flyout().phase() == Phase::Hidden).await;
        sleep(cx, 100).await;
        let seen = events();
        result(
            "hide_interrupts_slide",
            hidden && seen == [FlyoutEvent::Hidden] && cloaked(hwnd),
            format!("events={seen:?}"),
        );

        // 3b. A show in the middle of the slide out turns it around
        sleep(cx, 350).await;
        flyout().show(&tall, false);
        wait_for(cx, 1000, || flyout().phase() == Phase::Shown).await;
        events();
        flyout().hide();
        sleep(cx, 60).await;
        flyout().show(&tall, false);
        let shown = wait_for(cx, 1000, || flyout().phase() == Phase::Shown).await;
        sleep(cx, 100).await;
        let area = grow(tall.window, 40);
        let shot = Shot::take(area);
        shot.save(&out, "reversed");
        let rest = rest_marker(&tall, 320.0);
        let found = shot.find(MAGENTA);
        result(
            "show_turns_hide_around",
            shown && events() == [FlyoutEvent::Shown] && found.is_some_and(|f| near(f, rest)),
            format!("marker want {rest:?} got {found:?}"),
        );
        hide_check("reversed", cx, hwnd).await;

        // 4. Toggles: open, close, nothing while hiding, the reopen guard.
        // A toggle activates the panel, which this check must not do, so it
        // toggles the overlay, which never activates.
        sleep(cx, 350).await;
        events();
        let o = flyout().placement(Monitor::PrimaryTaskbar, 192.0, 54.0, true);
        lay_out(&handle, cx, 54.0, &o);
        flyout().toggle(&o);
        let opened = wait_for(cx, 1000, || flyout().phase() == Phase::Shown).await;
        flyout().toggle(&o);
        let hiding = flyout().phase() == Phase::Hiding;
        flyout().toggle(&o);
        let still_hiding = flyout().phase() == Phase::Hiding;
        wait_for(cx, 1000, || flyout().phase() == Phase::Hidden).await;
        flyout().toggle(&o);
        let guarded = flyout().phase() == Phase::Hidden;
        sleep(cx, 320).await;
        flyout().toggle(&o);
        let reopened = flyout().phase() == Phase::Showing;
        result(
            "toggles",
            opened && hiding && still_hiding && guarded && reopened,
            format!(
                "opened={opened} hiding={hiding} ignored_while_hiding={still_hiding} guarded={guarded} reopened={reopened}"
            ),
        );
        wait_for(cx, 1000, || flyout().phase() == Phase::Shown).await;
        hide_check("toggle", cx, hwnd).await;

        // 5. The overlay: bottom centre, can't be activated
        sleep(cx, 350).await;
        events();
        move_backdrop(backdrop_hwnd, grow(o.window, 80));
        sleep(cx, 200).await;
        slide_check("overlay", cx, hwnd, o, 54.0, &out).await;
        let style = unsafe { GetWindowLongPtrW(HWND(hwnd as *mut _), GWL_EXSTYLE) };
        result(
            "overlay_no_activate",
            style & WS_EX_NOACTIVATE.0 as isize != 0,
            format!("exstyle={style:#x}"),
        );
        hide_check("overlay", cx, hwnd).await;

        // 6. Esc hides, through the view
        let p = flyout().placement(Monitor::PrimaryTaskbar, CARD_W, 200.0, false);
        lay_out(&handle, cx, 200.0, &p);
        move_backdrop(backdrop_hwnd, grow(p.window, 80));
        sleep(cx, 350).await;
        events();
        flyout().show(&p, false);
        wait_for(cx, 1000, || flyout().phase() == Phase::Shown).await;
        let _ = handle.update(cx, |card, window, cx| window.focus(&card.focus, cx));
        post(hwnd, WM_KEYDOWN, 0x1B, 1);
        post(hwnd, WM_KEYUP, 0x1B, 0xC000_0001u32 as i32 as isize);
        let hidden = wait_for(cx, 1000, || flyout().phase() == Phase::Hidden).await;
        result("esc_hides", hidden, format!("phase={:?}", flyout().phase()));

        // 7. Losing activation hides (activation is faked by messages, so
        // nothing takes focus)
        sleep(cx, 350).await;
        flyout().show(&p, false);
        wait_for(cx, 1000, || flyout().phase() == Phase::Shown).await;
        post(hwnd, WM_ACTIVATE, 1, 0);
        sleep(cx, 50).await;
        post(hwnd, WM_ACTIVATE, 0, 0);
        let hidden = wait_for(cx, 1000, || flyout().phase() == Phase::Hidden).await;
        result(
            "deactivation_hides",
            hidden,
            format!("phase={:?}", flyout().phase()),
        );

        // 8. A monitor with another scale: GPUI's WM_DPICHANGED must not
        // keep its own size
        let others: Vec<_> = monitors()
            .into_iter()
            .filter(|(_, _, s)| (*s - p.scale).abs() > 0.01)
            .collect();
        match others.first() {
            Some(&(monitor, work, scale)) => {
                let screen = Screen {
                    monitor,
                    work,
                    scale,
                    taskbar: None,
                };
                let q = geometry::place(
                    &screen,
                    &Request {
                        card_width: CARD_W,
                        card_height: 200.0,
                        overlay: false,
                        windows11: true,
                    },
                    &TaskbarOverride::default(),
                );
                println!("other-scale placement {q:?}");
                move_backdrop(backdrop_hwnd, grow(q.window, 80));
                lay_out(&handle, cx, 200.0, &q);
                sleep(cx, 400).await;
                events();
                slide_check("other_scale", cx, hwnd, q, 200.0, &out).await;
                hide_check("other_scale", cx, hwnd).await;
            }
            None => println!("RESULT other_scale skipped (every monitor has the same scale)"),
        }
        unsafe {
            let _ = DestroyWindow(backdrop_hwnd);
        }

        // 9. Another GPUI window, hosted plainly
        let plain_at = (p.window.left - 300, p.window.top);
        let scale = p.scale;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(plain_at.0 as f32 / scale), px(plain_at.1 as f32 / scale)),
                size: size(px(120.0), px(80.0)),
            })),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };
        let plain = cx
            .update(|cx| cx.open_window(options, |_, cx| cx.new(|_| Plain)))
            .await;
        sleep(cx, 500).await;
        let plain_rect = Rect {
            left: plain_at.0,
            top: plain_at.1,
            right: plain_at.0 + (120.0 * scale) as i32,
            bottom: plain_at.1 + (80.0 * scale) as i32,
        };
        let shot = Shot::take(plain_rect);
        shot.save(&out, "plain");
        let cx_mid = (plain_rect.left + plain_rect.right) / 2;
        let cy_mid = (plain_rect.top + plain_rect.bottom) / 2;
        result(
            "plain_window_drawn",
            shot.is(cx_mid, cy_mid, MAGENTA),
            format!("centre={:?}", shot.px(cx_mid, cy_mid)),
        );
        if let Ok(plain) = plain {
            let _ = plain.update(cx, |_, window, _| window.remove_window());
        }
        sleep(cx, 100).await;
    }

    struct Plain;

    impl Render for Plain {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(rgb(MAGENTA))
        }
    }

    struct Stderr;

    impl log::Log for Stderr {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.target().starts_with("tt_shell")
        }
        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) {
                eprintln!("{:?} {} {}", Instant::now(), r.level(), r.args());
            }
        }
        fn flush(&self) {}
    }

    pub fn main() {
        if std::env::var_os("TRACE").is_some() {
            let _ = log::set_logger(&Stderr);
            log::set_max_level(log::LevelFilter::Trace);
        } else {
            let _ = log::set_logger(&Stderr);
            log::set_max_level(log::LevelFilter::Warn);
        }
        let args: Vec<String> = std::env::args().skip(1).collect();
        // --top: the panel at the top right, as with a top taskbar (for
        // when a notification sits over the bottom right)
        let top = args.iter().any(|a| a == "--top");
        let out = args.into_iter().find(|a| !a.starts_with("--"));
        if let Some(dir) = &out {
            let _ = std::fs::create_dir_all(dir);
        }
        tt_shell::flyout::install_swap_chain_hook();

        gpui_platform::application().run(move |cx| {
            // The hosted helper on GPUI's loop
            let shell = {
                let app = cx.to_async();
                tt_shell::create_hosted(
                    ShellOptions { tray: None },
                    |_| {},
                    move || {
                        println!("RESULT helper_closed ok (the closed callback ran)");
                        app.update(|cx| cx.quit());
                    },
                )
                .expect("helper window")
            };
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: size(px(380.0), px(224.0)),
                })),
                titlebar: None,
                focus: false,
                show: false,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            cx.spawn(async move |cx| {
                let handle = cx
                    .update(|cx| {
                        cx.open_window(options, move |window, cx| {
                            let RawWindowHandle::Win32(raw) =
                                HasWindowHandle::window_handle(window).unwrap().as_raw()
                            else {
                                unreachable!()
                            };
                            let hwnd = raw.hwnd.get();
                            let style = FlyoutStyle {
                                dark: true,
                                windows11: true,
                                material: Material::Acrylic,
                            };
                            let flyout = Flyout::attach(
                                hwnd,
                                style,
                                Box::new(|e| EVENTS.with_borrow_mut(|v| v.push(e))),
                            )
                            .expect("attach");
                            if top {
                                flyout.set_taskbar_override(TaskbarOverride {
                                    edge: Some(tt_shell::flyout::Edge::Top),
                                    gap: None,
                                });
                            }
                            FLYOUT.set(Some(Rc::new(flyout)));
                            cx.new(|cx| Card::new(window, cx))
                        })
                    })
                    .await
                    .expect("window");
                let hwnd = flyout().hwnd();

                // The helper answers calls from another thread through
                // GPUI's loop
                let asker = shell.clone();
                let answered = std::thread::spawn(move || {
                    let t = Instant::now();
                    let ok = asker.register_power_notifications();
                    asker.unregister_power_notifications();
                    (ok, t.elapsed())
                });
                while !answered.is_finished() {
                    sleep(cx, 10).await;
                }
                let (ok, took) = answered.join().unwrap();
                result(
                    "helper_answers_other_threads",
                    ok && took < Duration::from_secs(1),
                    format!("{took:?}"),
                );

                scenario(cx, handle, hwnd, out).await;

                println!("RESULT all_passed={}", PASSED.get());
                // Ends the helper; its closed callback ends GPUI's app
                shell.quit();
                sleep(cx, 2000).await;
                println!("RESULT helper_closed FAILED (no callback within 2 s)");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }
}
