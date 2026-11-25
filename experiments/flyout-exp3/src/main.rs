// Experiment 3: frame pacing of the composition slide, on every display.
//
// For each display, a still window sits on the display's right edge and a card
// with a bright green bar slides in (267 ms) and out (200 ms), with linear easing
// so the card moves several pixels on every refresh. A capture thread per display
// reads one row of pixels through desktop duplication on every frame the display
// shows, with the frame's present time, and finds the card's edge in it.
//
// Three ways of running the app's main (UI) thread during the slide:
//   idle   - the thread waits for messages, as a real app would
//   busy   - the thread spins without pumping for 400 ms, starting 5 ms after the
//            animation was started (so the start has been handed to the compositor)
//   frozen - the thread spins for 400 ms immediately after starting the animation
//
// usage: flyout-exp3 [cycles_per_variant] [display index, or "all"]
#![allow(non_snake_case, clippy::all)]
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::*;
use windows::core::Result;
use windows::Foundation::TimeSpan;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Color;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

fn log(s: &str) {
    println!("{s}");
    let _ = std::io::stdout().flush();
}
fn rw(r: &RECT) -> i32 { r.right - r.left }
fn rh(r: &RECT) -> i32 { r.bottom - r.top }
fn rs(r: &RECT) -> String { format!("[{},{} {}x{}]", r.left, r.top, rw(r), rh(r)) }
fn qpc() -> i64 { let mut v = 0i64; unsafe { let _ = QueryPerformanceCounter(&mut v); } v }
fn qpf() -> i64 { let mut v = 0i64; unsafe { let _ = QueryPerformanceFrequency(&mut v); } v }

#[derive(Clone, Copy)]
struct Rec { t: i64, acc: u32, x: i32 }

// One capture thread per display. Only a single row of pixels is copied per frame.
fn capture(out_rect: RECT, strip: RECT, stop: Arc<AtomicBool>, ready: Arc<AtomicBool>, recs: Arc<Mutex<Vec<Rec>>>) {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return };
        let mut found = None;
        let mut i = 0;
        'outer: while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let mut j = 0;
            while let Ok(out) = adapter.EnumOutputs(j) {
                j += 1;
                if let Ok(d) = out.GetDesc() { if d.DesktopCoordinates == out_rect { found = Some((adapter.clone(), out)); break 'outer; } }
            }
        }
        let Some((adapter, out)) = found else { log("capture: output not found"); ready.store(true, Ordering::SeqCst); return };
        let mut dev = None;
        let mut ctx = None;
        if D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).is_err() { ready.store(true, Ordering::SeqCst); return; }
        let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
        let dup = match out.cast::<IDXGIOutput1>().and_then(|o| o.DuplicateOutput(&dev)) {
            Ok(d) => d,
            Err(e) => { log(&format!("capture: duplicate failed {:?}", e.code())); ready.store(true, Ordering::SeqCst); return; }
        };
        let w = rw(&strip) as u32;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w, Height: 1, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0,
        };
        let mut st = None;
        dev.CreateTexture2D(&desc, None, Some(&mut st)).unwrap();
        let st = st.unwrap();
        let bx = D3D11_BOX {
            left: (strip.left - out_rect.left) as u32, top: (strip.top - out_rect.top) as u32, front: 0,
            right: (strip.right - out_rect.left) as u32, bottom: (strip.top - out_rect.top + 1) as u32, back: 1,
        };
        ready.store(true, Ordering::SeqCst);
        while !stop.load(Ordering::SeqCst) {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            match dup.AcquireNextFrame(50, &mut info, &mut res) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                Err(e) => { log(&format!("capture: acquire error {:?}", e.code())); break; }
            }
            if info.LastPresentTime != 0 {
                let tex: ID3D11Texture2D = res.unwrap().cast().unwrap();
                ctx.CopySubresourceRegion(&st, 0, 0, 0, 0, &tex, 0, Some(&bx));
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                if ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).is_ok() {
                    let row = std::slice::from_raw_parts(m.pData as *const u8, w as usize * 4);
                    let mut x = -1;
                    for (i, p) in row.chunks_exact(4).enumerate() {
                        if p[1] > 180 && p[0] < 80 && p[2] < 80 { x = strip.left + i as i32; break; }
                    }
                    ctx.Unmap(&st, 0);
                    recs.lock().unwrap().push(Rec { t: info.LastPresentTime, acc: info.AccumulatedFrames, x });
                }
            }
            let _ = dup.ReleaseFrame();
        }
    }
}

extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

// Waits for messages without polling, so the thread is truly idle between them.
fn pump(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    unsafe {
        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let now = Instant::now();
            if now >= end { break; }
            let left = (end - now).as_millis() as u32;
            MsgWaitForMultipleObjects(None, false, left.max(1), QS_ALLINPUT);
        }
    }
}
fn spin(ms: u64) { let end = Instant::now() + Duration::from_millis(ms); while Instant::now() < end { std::hint::spin_loop(); } }

fn set_attr<T>(hwnd: HWND, attr: i32, v: &T) {
    unsafe { let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), v as *const T as _, std::mem::size_of::<T>() as u32); }
}

unsafe extern "system" fn enum_proc(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    (*(lp.0 as *mut Vec<HMONITOR>)).push(h);
    BOOL(1)
}

fn thread_cpu_ms() -> f64 {
    unsafe {
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let _ = GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u);
        let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 10_000.0;
        f(k) + f(u)
    }
}

fn dwm_counters() -> (u64, u64, u64) {
    unsafe {
        let mut t = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        if DwmGetCompositionTimingInfo(HWND::default(), &mut t).is_ok() { (t.cFramesDropped, t.cFramesMissed, t.cFramesLate) } else { (0, 0, 0) }
    }
}

struct Anim { variant: &'static str, enter: bool, t0: i64, dur_ms: f64 }

#[derive(Default)]
struct Stats { anims: usize, ok: usize, hitches: usize, worst_frames: f64, latency_ms: Vec<f64>, frames: usize, expected: f64, coalesced: usize, reversals: usize, incomplete: usize }

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let cycles: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(25);
    let which = args.get(2).cloned().unwrap_or("all".into());
    let freq = qpf() as f64;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut mons: Vec<HMONITOR> = Vec::new();
        let _ = EnumDisplayMonitors(None, None, Some(enum_proc), LPARAM(&mut mons as *mut _ as isize));

        let hinst = GetModuleHandleW(None)?;
        let arrow = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst.into(), lpszClassName: w!("Exp3Black"), hCursor: arrow, hbrBackground: CreateSolidBrush(COLORREF(0)), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst.into(), lpszClassName: w!("Exp3Fly"), hCursor: arrow, ..Default::default() });
        let _dq = CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA,
        })?;
        let compositor = Compositor::new()?;

        for (idx, hmon) in mons.iter().enumerate() {
            if which != "all" && which != idx.to_string() { continue; }
            let mut mi = MONITORINFOEXW::default();
            mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if !GetMonitorInfoW(*hmon, &mut mi.monitorInfo).as_bool() { continue; }
            let (mon, work) = (mi.monitorInfo.rcMonitor, mi.monitorInfo.rcWork);
            let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
            let _ = EnumDisplaySettingsW(PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm);
            let hz = dm.dmDisplayFrequency.max(1) as f64;
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = GetDpiForMonitor(*hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let s = dx as f32 / 96.0;
            let px = |d: f32| (d * s).round() as i32;
            let primary = mi.monitorInfo.dwFlags & 1 != 0;
            log(&format!("DISPLAY {idx} {} primary={primary} refresh={hz}Hz scale={}%", rs(&mon), (s * 100.0).round()));

            let (ww, wh) = (px(420.0), px(300.0));
            let top = work.top + (rh(&work) - wh) / 2;
            let win = RECT { left: work.right - ww, top, right: work.right, bottom: top + wh };
            let (cw, ch) = (px(356.0), px(240.0));
            let rest = (ww - cw - px(12.0), px(24.0));
            let start = (ww + px(8.0), rest.1);
            let strip = RECT { left: win.left, top: win.top + rest.1 + px(13.0), right: win.right, bottom: win.top + rest.1 + px(13.0) + 1 };

            let black = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("Exp3Black"), w!("exp3 background"), WS_POPUP,
                win.left - px(40.0), win.top - px(40.0), ww + px(40.0), wh + px(80.0), None, None, Some(hinst.into()), None)?;
            let _ = ShowWindow(black, SW_SHOWNOACTIVATE);
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP, w!("Exp3Fly"), w!("exp3 flyout"), WS_POPUP,
                win.left, win.top, ww, wh, None, None, Some(hinst.into()), None)?;
            let (corner, none, on): (i32, u32, i32) = (1, 0xFFFFFFFE, 1);
            set_attr(hwnd, 33, &corner); set_attr(hwnd, 34, &none); set_attr(hwnd, 17, &on); set_attr(hwnd, 3, &on);

            let target = compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)?;
            let root = compositor.CreateContainerVisual()?;
            root.SetSize(Vector2 { X: ww as f32, Y: wh as f32 })?;
            target.SetRoot(&root)?;
            let size = Vector2 { X: cw as f32, Y: ch as f32 };
            let panel = compositor.CreateContainerVisual()?;
            panel.SetSize(size)?;
            let backdrop = compositor.CreateSpriteVisual()?;
            backdrop.SetSize(size)?;
            backdrop.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
            let tint = compositor.CreateSpriteVisual()?;
            tint.SetSize(size)?;
            tint.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0x99, R: 0x30, G: 0x30, B: 0x30 })?)?;
            let bar = compositor.CreateSpriteVisual()?;
            bar.SetSize(Vector2 { X: cw as f32, Y: 6.0 * s })?;
            bar.SetOffset(Vector3 { X: 0.0, Y: 10.0 * s, Z: 0.0 })?;
            bar.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0xFF, R: 0, G: 0xFF, B: 0 })?)?;
            let geom = compositor.CreateRoundedRectangleGeometry()?;
            geom.SetSize(size)?;
            geom.SetCornerRadius(Vector2 { X: 8.0 * s, Y: 8.0 * s })?;
            let card = compositor.CreateContainerVisual()?;
            card.SetSize(size)?;
            card.SetClip(&compositor.CreateGeometricClipWithGeometry(&geom)?)?;
            card.Children()?.InsertAtTop(&backdrop)?;
            card.Children()?.InsertAtTop(&tint)?;
            card.Children()?.InsertAtTop(&bar)?;
            let sh = compositor.CreateDropShadow()?;
            sh.SetBlurRadius(24.0 * s)?;
            sh.SetOpacity(0.5)?;
            let caster = compositor.CreateSpriteVisual()?;
            caster.SetSize(Vector2 { X: size.X - 16.0 * s, Y: size.Y - 16.0 * s })?;
            caster.SetOffset(Vector3 { X: 8.0 * s, Y: 8.0 * s, Z: 0.0 })?;
            caster.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0xFF, R: 0, G: 0, B: 0 })?)?;
            caster.SetShadow(&sh)?;
            panel.Children()?.InsertAtTop(&caster)?;
            panel.Children()?.InsertAtTop(&card)?;
            root.Children()?.InsertAtTop(&panel)?;
            panel.SetOffset(Vector3 { X: start.0 as f32, Y: start.1 as f32, Z: 0.0 })?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            pump(500);

            let stop = Arc::new(AtomicBool::new(false));
            let ready = Arc::new(AtomicBool::new(false));
            let recs = Arc::new(Mutex::new(Vec::<Rec>::new()));
            let th = { let (stop, ready, recs) = (stop.clone(), ready.clone(), recs.clone()); std::thread::spawn(move || capture(mon, strip, stop, ready, recs)) };
            while !ready.load(Ordering::SeqCst) { pump(10); }
            pump(300);

            let lin = compositor.CreateLinearEasingFunction()?;
            let slide = |from: (i32, i32), to: (i32, i32), ms: i64| -> Result<()> {
                let a = compositor.CreateVector3KeyFrameAnimation()?;
                a.InsertKeyFrame(0.0, Vector3 { X: from.0 as f32, Y: from.1 as f32, Z: 0.0 })?;
                a.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: to.0 as f32, Y: to.1 as f32, Z: 0.0 }, &lin)?;
                a.SetDuration(TimeSpan { Duration: ms * 10_000 })?;
                panel.StartAnimation(&HSTRING::from("Offset"), &a)?;
                Ok(())
            };
            let hold = |variant: &str, ms: u64| match variant {
                "busy" => { pump(5); spin(400); pump(ms.saturating_sub(405)); }
                "frozen" => { spin(400); pump(ms.saturating_sub(400)); }
                _ => pump(ms),
            };

            let mut anims: Vec<Anim> = Vec::new();
            let mut idle_cpu = 0.0;
            let dwm0 = dwm_counters();
            let plan: Vec<&'static str> = std::iter::repeat("idle").take(cycles)
                .chain(std::iter::repeat("busy").take(cycles))
                .chain(std::iter::repeat("frozen").take(5)).collect();
            for variant in plan {
                let cpu0 = thread_cpu_ms();
                let t0 = qpc();
                slide(start, rest, 267)?;
                anims.push(Anim { variant, enter: true, t0, dur_ms: 267.0 });
                hold(variant, 267 + 250);
                let t1 = qpc();
                slide(rest, start, 200)?;
                anims.push(Anim { variant, enter: false, t0: t1, dur_ms: 200.0 });
                hold(variant, 200 + 250);
                if variant == "idle" { idle_cpu += thread_cpu_ms() - cpu0; }
            }
            let dwm1 = dwm_counters();
            pump(200);
            stop.store(true, Ordering::SeqCst);
            while !th.is_finished() { pump(10); }
            let _ = th.join();
            let recs = recs.lock().unwrap().clone();

            // ---- analysis ----
            let to_ms = |d: i64| d as f64 * 1000.0 / freq;
            // Windows composes this display's frames at this interval. It can be faster
            // than the display's own refresh (the compositor runs at the fastest display's rate).
            let mut gaps: Vec<f64> = recs.windows(2).map(|w| to_ms(w[1].t - w[0].t)).filter(|d| *d > 0.5 && *d < 40.0).collect();
            gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let period_ms = gaps.get(gaps.len() / 2).cloned().unwrap_or(1000.0 / hz);
            let mut all_intervals: Vec<f64> = Vec::new();
            let mut stats: Vec<(&str, Stats)> = vec![("idle", Stats::default()), ("busy", Stats::default()), ("frozen", Stats::default())];
            for (k, a) in anims.iter().enumerate() {
                let mut end_t = a.t0 + ((a.dur_ms + 240.0) / 1000.0 * freq) as i64;
                if let Some(n) = anims.get(k + 1) { end_t = end_t.min(n.t0); }
                let seq: Vec<Rec> = recs.iter().filter(|r| r.t >= a.t0 && r.t <= end_t).cloned().collect();
                let st = &mut stats.iter_mut().find(|(n, _)| *n == a.variant).unwrap().1;
                st.anims += 1;
                // position before the animation: the last frame before t0
                let before = recs.iter().filter(|r| r.t < a.t0).last().map(|r| r.x).unwrap_or(-1);
                let fin = seq.last().map(|r| r.x).unwrap_or(-1);
                let Some(first) = seq.iter().position(|r| r.x != before) else { st.incomplete += 1; continue };
                let Some(done) = seq.iter().position(|r| r.x == fin) else { st.incomplete += 1; continue };
                if done < first { st.incomplete += 1; continue; }
                st.latency_ms.push(to_ms(seq[first].t - a.t0));
                let span = &seq[first..=done];
                let mut ok = true;
                for w in span.windows(2) {
                    let dt = to_ms(w[1].t - w[0].t);
                    all_intervals.push(dt);
                    if dt > 1.5 * period_ms { st.hitches += 1; ok = false; }
                    st.worst_frames = st.worst_frames.max(dt / period_ms);
                    let (xa, xb) = (w[0].x, w[1].x);
                    if xa >= 0 && xb >= 0 && ((a.enter && xb > xa) || (!a.enter && xb < xa)) { st.reversals += 1; ok = false; }
                }
                st.coalesced += span.iter().filter(|r| r.acc > 1).count();
                st.frames += span.len();
                st.expected += a.dur_ms / period_ms;
                if ok { st.ok += 1; }
            }
            if std::env::var("EXP3_DUMP").is_ok() {
                for a in anims.iter().take(2) {
                    let end_t = a.t0 + ((a.dur_ms + 100.0) / 1000.0 * freq) as i64;
                    let seq: Vec<String> = recs.iter().filter(|r| r.t >= a.t0 - (0.02 * freq) as i64 && r.t <= end_t)
                        .map(|r| format!("{:.1}:{}{}", to_ms(r.t - a.t0), r.x, if r.acc > 1 { format!("(acc{})", r.acc) } else { String::new() })).collect();
                    log(&format!("dump enter={} {}", a.enter, seq.join(" ")));
                }
            }
            all_intervals.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let median = all_intervals.get(all_intervals.len() / 2).cloned().unwrap_or(0.0);
            log(&format!("RESULT display={idx} refresh={hz}Hz scale={}% frames_captured={} composed_every_ms={:.2} (display refresh period {:.2}) median_interval_while_moving_ms={:.2}",
                (s * 100.0).round(), recs.len(), period_ms, 1000.0 / hz, median));
            for (name, st) in &stats {
                let mut l = st.latency_ms.clone();
                l.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let med = l.get(l.len() / 2).cloned().unwrap_or(-1.0);
                let max = l.last().cloned().unwrap_or(-1.0);
                log(&format!("RESULT display={idx} {name}: animations={} smooth={} hitches={} worst_gap={:.1}_frames reversals={} incomplete={} frames_shown={} of_expected={:.0} capture_coalesced={} start_latency_ms median={:.1} max={:.1}",
                    st.anims, st.ok, st.hitches, st.worst_frames, st.reversals, st.incomplete, st.frames, st.expected, st.coalesced, med, max));
            }
            log(&format!("RESULT display={idx} ui_thread_cpu_ms during {} idle cycles={:.1} dwm_dropped={} dwm_missed={} dwm_late={}",
                cycles, idle_cpu, dwm1.0.wrapping_sub(dwm0.0), dwm1.1.wrapping_sub(dwm0.1), dwm1.2.wrapping_sub(dwm0.2)));

            let _ = DestroyWindow(hwnd);
            let _ = DestroyWindow(black);
            drop(target);
            pump(200);
        }
    }
    Ok(())
}
