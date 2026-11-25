// Experiment 1: a composition card slides inside a window that never moves.
// Checks that nothing is drawn outside the window (next display, taskbar),
// that the material is live blur, and that there is no flash on first frame.
//
// usage: flyout-exp1 <right|bottom|inset> <host|wall> <outdir> [sprite|layer|none]
//   right  = window on the screen's right edge, card enters from the right
//   bottom = window on the taskbar's inner edge, card enters from below
//   inset  = like right, but 400 px in, with a test window standing in for the next display
//   host   = host-backdrop brush (Acrylic-like); wall = blurred-wallpaper brush (Mica-like)
//   layer  = shadow cast by a LayerVisual wrapper; known to turn the card black
#![allow(non_snake_case, clippy::all)]
use std::io::Write;
use std::time::{Duration, Instant};

use windows::core::*;
use windows::Foundation::TimeSpan;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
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
fn isect(a: &RECT, b: &RECT) -> RECT {
    RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) }
}

// ---------- desktop duplication over every output ----------
struct Dup {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    rect: RECT,
    staging: Option<ID3D11Texture2D>,
    last: Vec<u8>,
    valid: bool,
    frames: u32,
}

fn dup_init_all() -> Vec<Dup> {
    let mut v = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return v };
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let mut j = 0;
            while let Ok(out) = adapter.EnumOutputs(j) {
                j += 1;
                let Ok(desc) = out.GetDesc() else { continue };
                if !desc.AttachedToDesktop.as_bool() { continue; }
                let r = desc.DesktopCoordinates;
                let mut dev = None;
                let mut ctx = None;
                if let Err(e) = D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)) {
                    log(&format!("output {} device failed {:?}", rs(&r), e.code()));
                    continue;
                }
                let dev = dev.unwrap();
                let Ok(o1) = out.cast::<IDXGIOutput1>() else { continue };
                match o1.DuplicateOutput(&dev) {
                    Ok(dup) => {
                        log(&format!("output adapter={} idx={} rect={} rotation={}", i - 1, j - 1, rs(&r), desc.Rotation.0));
                        let n = (rw(&r) * rh(&r) * 4) as usize;
                        v.push(Dup { dev, ctx: ctx.unwrap(), dup, rect: r, staging: None, last: vec![0; n], valid: false, frames: 0 });
                    }
                    Err(e) => log(&format!("output {} duplicate failed {:?}", rs(&r), e.code())),
                }
            }
        }
    }
    v
}

fn dup_grab(d: &mut Dup, timeout_ms: u32) -> bool {
    unsafe {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        if let Err(e) = d.dup.AcquireNextFrame(timeout_ms, &mut info, &mut res) {
            if e.code() != DXGI_ERROR_WAIT_TIMEOUT { log(&format!("acquire error {:?} on {}", e.code(), rs(&d.rect))); }
            return false;
        }
        let tex: ID3D11Texture2D = res.unwrap().cast().unwrap();
        if d.staging.is_none() {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let mut st = None;
            d.dev.CreateTexture2D(&desc, None, Some(&mut st)).unwrap();
            d.staging = st;
        }
        let st = d.staging.as_ref().unwrap();
        d.ctx.CopyResource(st, &tex);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        d.ctx.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let (w, h) = (rw(&d.rect) as usize, rh(&d.rect) as usize);
        for row in 0..h {
            let src = std::slice::from_raw_parts((m.pData as *const u8).add(row * m.RowPitch as usize), w * 4);
            d.last[row * w * 4..(row + 1) * w * 4].copy_from_slice(src);
        }
        d.ctx.Unmap(st, 0);
        let _ = d.dup.ReleaseFrame();
        d.valid = true;
        d.frames += 1;
        true
    }
}

fn grab_all(dups: &mut [Dup], timeout_ms: u32) -> u32 {
    let mut n = 0;
    for d in dups.iter_mut() { if dup_grab(d, timeout_ms) { n += 1; } }
    n
}

// Copy a desktop-coordinate rectangle out of whichever outputs cover it.
fn region(dups: &[Dup], r: &RECT) -> Vec<u8> {
    let (w, h) = (rw(r).max(0) as usize, rh(r).max(0) as usize);
    let mut buf = vec![0u8; w * h * 4];
    for d in dups {
        if !d.valid { continue; }
        let x = isect(r, &d.rect);
        if rw(&x) <= 0 || rh(&x) <= 0 { continue; }
        let dw = rw(&d.rect) as usize;
        for y in x.top..x.bottom {
            let s = ((y - d.rect.top) as usize * dw + (x.left - d.rect.left) as usize) * 4;
            let t = ((y - r.top) as usize * w + (x.left - r.left) as usize) * 4;
            let len = rw(&x) as usize * 4;
            buf[t..t + len].copy_from_slice(&d.last[s..s + len]);
        }
    }
    buf
}

fn diff(a: &[u8], b: &[u8], tol: i32) -> usize {
    let mut n = 0;
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        if (p[0] as i32 - q[0] as i32).abs() > tol || (p[1] as i32 - q[1] as i32).abs() > tol || (p[2] as i32 - q[2] as i32).abs() > tol { n += 1; }
    }
    n
}

fn write_bmp(path: &str, w: i32, h: i32, buf: &[u8]) {
    let mut f = std::fs::File::create(path).unwrap();
    let data_len = buf.len() as u32;
    let mut hdr = Vec::new();
    hdr.extend_from_slice(b"BM");
    hdr.extend_from_slice(&(54 + data_len).to_le_bytes());
    hdr.extend_from_slice(&0u32.to_le_bytes());
    hdr.extend_from_slice(&54u32.to_le_bytes());
    hdr.extend_from_slice(&40u32.to_le_bytes());
    hdr.extend_from_slice(&w.to_le_bytes());
    hdr.extend_from_slice(&(-h).to_le_bytes());
    hdr.extend_from_slice(&1u16.to_le_bytes());
    hdr.extend_from_slice(&32u16.to_le_bytes());
    hdr.extend_from_slice(&0u32.to_le_bytes());
    hdr.extend_from_slice(&data_len.to_le_bytes());
    hdr.extend_from_slice(&[0u8; 16]);
    f.write_all(&hdr).unwrap();
    f.write_all(buf).unwrap();
}

// ---------- windows ----------
extern "system" fn stripes_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_PAINT {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let colors = [0x0000FFu32, 0x00FF00, 0xFF0000, 0x00FFFF, 0xFFFFFF, 0x000000, 0xFF00FF, 0x0080FF];
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let n = (rc.right / 36).max(1);
            for i in 0..n {
                let b = CreateSolidBrush(COLORREF(colors[i as usize % colors.len()]));
                let r = RECT { left: i * rc.right / n, top: 0, right: (i + 1) * rc.right / n, bottom: rc.bottom };
                FillRect(hdc, &r, b);
                let _ = DeleteObject(b.into());
            }
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_ERASEBKGND && GetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND) == 0 { return LRESULT(1); }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn pump(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    unsafe {
        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if Instant::now() >= end { break; }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn set_attr<T>(hwnd: HWND, attr: i32, v: &T) -> HRESULT {
    unsafe {
        match DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), v as *const T as _, std::mem::size_of::<T>() as u32) {
            Ok(()) => S_OK,
            Err(e) => e.code(),
        }
    }
}

unsafe extern "system" fn enum_proc(h: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    let v = &mut *(lp.0 as *mut Vec<HMONITOR>);
    v.push(h);
    BOOL(1)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).cloned().unwrap_or("right".into());
    let brush_kind = args.get(2).cloned().unwrap_or("host".into());
    let out = args.get(3).cloned().unwrap_or(".".into());
    let shadow_kind = args.get(4).cloned().unwrap_or("sprite".into());
    let tag = format!("{mode}_{brush_kind}_{shadow_kind}");
    std::fs::create_dir_all(&out).unwrap();
    let inset = mode == "inset";
    let from_right = mode == "right" || inset;

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // ---- layout ----
        let mut mons: Vec<HMONITOR> = Vec::new();
        let _ = EnumDisplayMonitors(None, None, Some(enum_proc), LPARAM(&mut mons as *mut _ as isize));
        let mut primary: Option<(RECT, RECT, HMONITOR)> = None;
        let mut others: Vec<RECT> = Vec::new();
        for h in &mons {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(*h, &mut mi).as_bool() { continue; }
            log(&format!("monitor {} work {} primary={}", rs(&mi.rcMonitor), rs(&mi.rcWork), mi.dwFlags & 1));
            if mi.dwFlags & 1 != 0 { primary = Some((mi.rcMonitor, mi.rcWork, *h)); } else { others.push(mi.rcMonitor); }
        }
        let (mon, work, hmon) = primary.expect("no primary monitor");
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let s = dx as f32 / 96.0;
        let px = |dip: f32| (dip * s).round() as i32;
        let mut tb = RECT::default();
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) { let _ = GetWindowRect(tray, &mut tb); }
        log(&format!("primary dpi={dx} scale={s} taskbar {}", rs(&tb)));
        let taskbar_bottom = tb.top >= work.bottom && tb.bottom == mon.bottom && rw(&tb) > rh(&tb);
        log(&format!("taskbar_at_bottom={taskbar_bottom}"));
        // display that starts exactly where the primary ends on the right
        let nb = others.iter().find(|r| r.left == mon.right && r.top < work.bottom && r.bottom > work.top).cloned();
        log(&format!("neighbour_right={}", nb.as_ref().map(rs).unwrap_or("none".into())));

        // "inset" stands in for a second display when only one is active: the window's
        // right edge is pulled 400 px in from the screen edge, and the strip beyond it
        // plays the part of the next display.
        let screen_right = work.left + rw(&work);
        let edge_x = if inset { screen_right - 400 } else { screen_right };
        // ---- geometry (physical px) ----
        let (ww, wh) = (px(420.0), px(560.0));
        let (cw, ch) = (px(356.0), px(480.0));
        let gap = px(12.0);
        let win = if from_right {
            let (ot, ob) = match &nb { Some(n) => (work.top.max(n.top), work.bottom.min(n.bottom)), None => (work.top, work.bottom) };
            let top = (ot + ((ob - ot) - wh) / 2).max(work.top);
            RECT { left: edge_x - ww, top, right: edge_x, bottom: top + wh }
        } else {
            RECT { left: edge_x - ww, top: work.bottom - wh, right: edge_x, bottom: work.bottom }
        };
        // card position inside the window, at rest and at start
        let rest = if from_right { (ww - cw - gap, px(40.0)) } else { (ww - cw - gap, wh - ch - gap) };
        let start = if from_right { (ww + px(60.0), rest.1) } else { (rest.0, wh + px(60.0)) };
        log(&format!("window {} card_rest=({},{}) card_start=({},{}) card={}x{}", rs(&win), rest.0, rest.1, start.0, start.1, cw, ch));
        let inside_work = win.left >= work.left && win.top >= work.top && win.right <= edge_x && win.bottom <= work.bottom;
        log(&format!("window_inside_work_area={inside_work}"));

        let stripes_rect = isect(&RECT { left: win.left - px(120.0), top: win.top - px(80.0), right: edge_x, bottom: win.bottom + px(80.0) }, &work);
        let sentinel_rect = if inset {
            Some(isect(&RECT { left: edge_x, top: win.top - 100, right: edge_x + 300, bottom: win.bottom + 100 }, &work))
        } else {
            nb.as_ref().map(|n| isect(&RECT { left: n.left, top: win.top - 100, right: n.left + 300, bottom: win.bottom + 100 }, n))
        };
        let tb_strip = isect(&RECT { left: win.left - 40, top: tb.top, right: win.right, bottom: tb.bottom }, &mon);
        let view = RECT {
            left: win.left - px(140.0),
            top: (win.top - px(100.0)).max(mon.top),
            right: if sentinel_rect.is_some() { edge_x + 320 } else { edge_x },
            bottom: if from_right { win.bottom + px(100.0) } else { mon.bottom },
        };

        // ---- helper windows ----
        let hinst = GetModuleHandleW(None)?;
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(stripes_proc), hInstance: hinst.into(), lpszClassName: w!("Exp1Stripes"), hCursor: cursor, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst.into(), lpszClassName: w!("Exp1Sentinel"), hCursor: cursor, hbrBackground: CreateSolidBrush(COLORREF(0x00FF00FF)), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst.into(), lpszClassName: w!("Exp1Fly"), hCursor: cursor, ..Default::default() });
        let helper_ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let stripes = CreateWindowExW(helper_ex, w!("Exp1Stripes"), w!("exp1 stripes"), WS_POPUP,
            stripes_rect.left, stripes_rect.top, rw(&stripes_rect), rh(&stripes_rect), None, None, Some(hinst.into()), None)?;
        let _ = ShowWindow(stripes, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(stripes);
        let sentinel = match &sentinel_rect {
            Some(r) => {
                let h = CreateWindowExW(helper_ex, w!("Exp1Sentinel"), w!("exp1 sentinel"), WS_POPUP, r.left, r.top, rw(r), rh(r), None, None, Some(hinst.into()), None)?;
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                let _ = UpdateWindow(h);
                Some(h)
            }
            None => None,
        };

        // ---- capture setup and baseline ----
        let mut dups = dup_init_all();
        pump(600);
        let got = grab_all(&mut dups, 500);
        pump(200);
        grab_all(&mut dups, 100);
        let valid = dups.iter().filter(|d| d.valid).count();
        log(&format!("capture outputs={} first_grab={} valid={}", dups.len(), got, valid));
        if valid == 0 { log("RESULT capture_unavailable (displays asleep?)"); }
        let base_win = region(&dups, &win);
        let base_nb = sentinel_rect.as_ref().map(|r| region(&dups, r));
        let base_tb = region(&dups, &tb_strip);
        // sanity: is the sentinel really magenta in the capture?
        if let Some(b) = &base_nb {
            let magenta = b.chunks_exact(4).filter(|p| p[0] > 250 && p[1] < 5 && p[2] > 250).count();
            log(&format!("sentinel_magenta_pixels={}/{}", magenta, b.len() / 4));
        }
        // edge lines: last line inside the window, first line outside it
        let (edge_in, edge_out) = if from_right {
            (RECT { left: edge_x - 1, top: win.top + rest.1, right: edge_x, bottom: win.top + rest.1 + ch },
             RECT { left: edge_x, top: win.top + rest.1, right: edge_x + 1, bottom: win.top + rest.1 + ch })
        } else {
            (RECT { left: win.left + rest.0, top: work.bottom - 1, right: win.left + rest.0 + cw, bottom: work.bottom },
             RECT { left: win.left + rest.0, top: work.bottom, right: win.left + rest.0 + cw, bottom: work.bottom + 1 })
        };
        let base_in = region(&dups, &edge_in);
        let base_out = region(&dups, &edge_out);
        write_bmp(&format!("{out}\\{tag}_00_baseline.bmp"), rw(&view), rh(&view), &region(&dups, &view));

        // ---- the flyout window: never moves after this ----
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = CreateWindowExW(ex, w!("Exp1Fly"), w!("exp1 flyout"), WS_POPUP, win.left, win.top, ww, wh, None, None, Some(hinst.into()), None)?;
        let corner: i32 = 1; // DWMWCP_DONOTROUND
        let none: u32 = 0xFFFFFFFE; // DWMWA_COLOR_NONE
        let on: i32 = 1;
        log(&format!("dwm corner={:?} border={:?} hostbackdrop={:?} transitions_off={:?} cloak={:?}",
            set_attr(hwnd, 33, &corner), set_attr(hwnd, 34, &none), set_attr(hwnd, 17, &on), set_attr(hwnd, 3, &on), set_attr(hwnd, 13, &on)));

        let _ctrl = CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?;
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = interop.CreateDesktopWindowTarget(hwnd, false)?;
        let root = compositor.CreateContainerVisual()?;
        root.SetSize(Vector2 { X: ww as f32, Y: wh as f32 })?;
        target.SetRoot(&root)?;

        let size = Vector2 { X: cw as f32, Y: ch as f32 };
        let panel = compositor.CreateContainerVisual()?;
        panel.SetSize(size)?;
        panel.SetOffset(Vector3 { X: start.0 as f32, Y: start.1 as f32, Z: 0.0 })?;
        let brush: CompositionBrush = if brush_kind == "wall" {
            compositor.TryCreateBlurredWallpaperBackdropBrush()?.cast()?
        } else {
            compositor.CreateHostBackdropBrush()?.cast()?
        };
        let backdrop = compositor.CreateSpriteVisual()?;
        backdrop.SetSize(size)?;
        backdrop.SetBrush(&brush)?;
        let tint = compositor.CreateSpriteVisual()?;
        tint.SetSize(size)?;
        tint.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0x80, R: 0x20, G: 0x20, B: 0x20 })?)?;
        let bar = compositor.CreateSpriteVisual()?; // stands in for content
        bar.SetSize(Vector2 { X: cw as f32 - 40.0 * s, Y: 40.0 * s })?;
        bar.SetOffset(Vector3 { X: 20.0 * s, Y: 20.0 * s, Z: 0.0 })?;
        bar.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0xFF, R: 0x00, G: 0x78, B: 0xD4 })?)?;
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
        sh.SetOpacity(0.6)?;
        sh.SetOffset(Vector3 { X: 0.0, Y: 8.0 * s, Z: 0.0 })?;
        match shadow_kind.as_str() {
            // shadow cast by a layer that wraps the card
            "layer" => {
                let layer = compositor.CreateLayerVisual()?;
                layer.SetSize(size)?;
                layer.SetShadow(&sh)?;
                layer.Children()?.InsertAtTop(&card)?;
                panel.Children()?.InsertAtTop(&layer)?;
            }
            // shadow cast by a plain sprite that sits behind the card
            "sprite" => {
                let caster = compositor.CreateSpriteVisual()?;
                caster.SetSize(Vector2 { X: size.X - 16.0 * s, Y: size.Y - 16.0 * s })?;
                caster.SetOffset(Vector3 { X: 8.0 * s, Y: 8.0 * s, Z: 0.0 })?;
                caster.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0xFF, R: 0, G: 0, B: 0 })?)?;
                caster.SetShadow(&sh)?;
                panel.Children()?.InsertAtTop(&caster)?;
                panel.Children()?.InsertAtTop(&card)?;
            }
            _ => { panel.Children()?.InsertAtTop(&card)?; }
        }
        root.Children()?.InsertAtTop(&panel)?;

        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        pump(250);
        let off: i32 = 0;
        log(&format!("uncloak={:?}", set_attr(hwnd, 13, &off)));
        // first-frame flash check: the card is still off-window, so the window must look empty
        let mut flash = 0usize;
        for _ in 0..4 {
            pump(40);
            grab_all(&mut dups, 20);
            flash = flash.max(diff(&region(&dups, &win), &base_win, 2));
        }
        log(&format!("RESULT first_frames_changed_pixels={flash}"));
        let mut wr = RECT::default();
        let _ = GetWindowRect(hwnd, &mut wr);
        log(&format!("foreground_is_flyout={} window_rect_now={}", GetForegroundWindow() == hwnd, rs(&wr)));

        // ---- enter: 2000 ms linear so each capture lands at a known point ----
        let run = |from: (i32, i32), to: (i32, i32), ms: i64| -> Result<()> {
            let anim = compositor.CreateVector3KeyFrameAnimation()?;
            anim.InsertKeyFrame(0.0, Vector3 { X: from.0 as f32, Y: from.1 as f32, Z: 0.0 })?;
            let lin = compositor.CreateLinearEasingFunction()?;
            anim.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: to.0 as f32, Y: to.1 as f32, Z: 0.0 }, &lin)?;
            anim.SetDuration(TimeSpan { Duration: ms * 10_000 })?;
            panel.StartAnimation(&HSTRING::from("Offset"), &anim)?;
            Ok(())
        };
        let mut worst_nb = 0usize;
        let mut worst_tb = 0usize;
        let mut worst_out = 0usize;
        let mut max_in = 0usize;
        let mut sample = |dups: &mut Vec<Dup>, label: &str, t: u128, save: bool| {
            let fresh = grab_all(dups, 20);
            let d_win = diff(&region(dups, &win), &base_win, 2);
            let d_nb = match (&sentinel_rect, &base_nb) { (Some(r), Some(b)) => diff(&region(dups, r), b, 2) as i64, _ => -1 };
            let d_tb = diff(&region(dups, &tb_strip), &base_tb, 8);
            let d_in = diff(&region(dups, &edge_in), &base_in, 2);
            let d_out = diff(&region(dups, &edge_out), &base_out, 2);
            if d_nb > 0 { worst_nb = worst_nb.max(d_nb as usize); }
            worst_tb = worst_tb.max(d_tb);
            worst_out = worst_out.max(d_out);
            max_in = max_in.max(d_in);
            log(&format!("{label} t={t}ms fresh_outputs={fresh} window_changed={d_win} next_display_changed={d_nb} taskbar_changed={d_tb} edge_inside_changed={d_in} edge_outside_changed={d_out}"));
            if save { write_bmp(&format!("{out}\\{tag}_{label}.bmp"), rw(&view), rh(&view), &region(dups, &view)); }
        };

        run(start, rest, 2000)?;
        let t0 = Instant::now();
        for i in 1..=10u64 {
            while t0.elapsed() < Duration::from_millis(i * 200) { pump(4); }
            sample(&mut dups, &format!("in{:02}", i), t0.elapsed().as_millis(), i == 3 || i == 6);
        }
        pump(400);
        sample(&mut dups, "rest", t0.elapsed().as_millis(), true);

        // ---- material check at rest: one row across the card, well below the content bar ----
        let row = RECT { left: win.left + rest.0 + px(24.0), top: win.top + rest.1 + ch / 2, right: win.left + rest.0 + cw - px(24.0), bottom: win.top + rest.1 + ch / 2 + 1 };
        let stats = |b: &[u8]| -> (i32, i32) {
            let px: Vec<&[u8]> = b.chunks_exact(4).collect();
            let mut max_step = 0;
            let (mut lo, mut hi) = (255i32, 0i32);
            for i in 0..px.len() {
                for c in 0..3 {
                    lo = lo.min(px[i][c] as i32);
                    hi = hi.max(px[i][c] as i32);
                    if i + 1 < px.len() { max_step = max_step.max((px[i][c] as i32 - px[i + 1][c] as i32).abs()); }
                }
            }
            (max_step, hi - lo)
        };
        let off_x = (row.left - win.left) as usize;
        let off_y = (row.top - win.top) as usize;
        let base_row: Vec<u8> = base_win[(off_y * ww as usize + off_x) * 4..(off_y * ww as usize + off_x + rw(&row) as usize) * 4].to_vec();
        let (b_step, b_range) = stats(&base_row);
        let (m_step, m_range) = stats(&region(&dups, &row));
        log(&format!("RESULT material_row background_max_step={b_step} background_range={b_range} material_max_step={m_step} material_range={m_range}"));

        // ---- exit: 1000 ms back out ----
        run(rest, start, 1000)?;
        let t1 = Instant::now();
        for i in 1..=5u64 {
            while t1.elapsed() < Duration::from_millis(i * 200) { pump(4); }
            sample(&mut dups, &format!("out{:02}", i), t1.elapsed().as_millis(), i == 3);
        }
        pump(300);
        sample(&mut dups, "gone", t1.elapsed().as_millis(), false);
        drop(sample);

        let _ = GetWindowRect(hwnd, &mut wr);
        let moved = wr.left != win.left || wr.top != win.top || wr.right != win.right || wr.bottom != win.bottom;
        log(&format!("RESULT window_moved={moved}"));
        log(&format!("RESULT worst_next_display_changed={} worst_taskbar_changed={} worst_edge_outside_changed={} max_edge_inside_changed={}",
            if sentinel_rect.is_some() { worst_nb as i64 } else { -1 }, worst_tb, worst_out, max_in));
        for d in &dups { log(&format!("output {} frames_captured={}", rs(&d.rect), d.frames)); }

        let _ = DestroyWindow(hwnd);
        if let Some(h) = sentinel { let _ = DestroyWindow(h); }
        let _ = DestroyWindow(stripes);
        pump(100);
    }
    Ok(())
}
