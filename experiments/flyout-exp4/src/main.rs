// Experiment 4: how close the card's material is to the real Quick Settings.
//
// A window covering the main display's work area shows a test background. Over
// each background the test captures, at the same spot on screen:
//   qs   - the real Quick Settings (opened with Win+A, closed with Esc)
//   card - our composition card: host backdrop brush plus a tint layer
//   dwm  - an ordinary window with the DWM transient (acrylic) backdrop, active
// Crops are written as BMP files; analyze.py compares them.
//
// usage: flyout-exp4 <outdir> [dark|light] [tint A,R,G,B]
//        flyout-exp4 <outdir> [dark|light] acrylic <luminosity A,R,G,B> <tint A,R,G,B>
//   tint    - a plain colour layer over the backdrop
//   acrylic - the acrylic luminosity step as a composition effect graph: the
//             backdrop's colour is kept and its brightness replaced by the luminosity
//             colour (Color blend); the tint then goes on top as a plain colour layer.
//             Defaults are the values fitted to Quick Settings for the theme given.
// EXP4_SKIP_QS=1 keeps earlier Quick Settings and DWM captures in <outdir>, so the
// card can be tuned against captures taken in the other theme.
//
// This presses Win+A and Esc, and clicks once inside its own acrylic window
// for each background. It runs for about a minute.
#![allow(non_snake_case, clippy::all)]
use std::cell::RefCell;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::*;
use windows::core::Result;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::*;
use windows::Win32::Graphics::Direct2D::{CLSID_D2D1Blend, CLSID_D2D1Flood};
use windows::Win32::System::WinRT::Graphics::Direct2D::*;
use windows::UI::Color;
use windows::UI::Composition::*;
use windows_core::implement;
use windows_numerics::Vector2;

// ---------- a minimal Direct2D effect description for composition ----------
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect { id: GUID, props: Vec<IPropertyValue>, sources: Vec<IGraphicsEffectSource>, name: RefCell<HSTRING> }

impl IGraphicsEffect_Impl for Effect_Impl {
    fn Name(&self) -> Result<HSTRING> { Ok(self.name.borrow().clone()) }
    fn SetName(&self, n: &HSTRING) -> Result<()> { *self.name.borrow_mut() = n.clone(); Ok(()) }
}
impl IGraphicsEffectSource_Impl for Effect_Impl {}
impl IGraphicsEffectD2D1Interop_Impl for Effect_Impl {
    fn GetEffectId(&self) -> Result<GUID> { Ok(self.id) }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> { Err(E_INVALIDARG.into()) }
    fn GetPropertyCount(&self) -> Result<u32> { Ok(self.props.len() as u32) }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> { self.props.get(i as usize).cloned().ok_or_else(|| E_BOUNDS.into()) }
    fn GetSource(&self, i: u32) -> Result<IGraphicsEffectSource> { self.sources.get(i as usize).cloned().ok_or_else(|| E_BOUNDS.into()) }
    fn GetSourceCount(&self) -> Result<u32> { Ok(self.sources.len() as u32) }
}

fn effect(id: GUID, props: Vec<IPropertyValue>, sources: Vec<IGraphicsEffectSource>) -> IGraphicsEffect {
    Effect { id, props, sources, name: RefCell::new(HSTRING::new()) }.into()
}
// Flood (ColorSource): property 0 is the colour as four floats, not premultiplied
fn flood(c: Color) -> Result<IGraphicsEffect> {
    let v = [c.R as f32 / 255.0, c.G as f32 / 255.0, c.B as f32 / 255.0, c.A as f32 / 255.0];
    Ok(effect(CLSID_D2D1Flood, vec![PropertyValue::CreateSingleArray(&v)?.cast()?], vec![]))
}
// Blend. Tested: in composition, the Color mode takes hue and saturation from
// source 0 and brightness from source 1 (the reverse of the order first assumed).
const BLEND_COLOR: u32 = 22;
const BLEND_LUMINOSITY: u32 = 23;
fn blend(mode: u32, source0: &IGraphicsEffectSource, source1: &IGraphicsEffectSource) -> Result<IGraphicsEffect> {
    Ok(effect(CLSID_D2D1Blend, vec![PropertyValue::CreateUInt32(mode)?.cast()?], vec![source0.clone(), source1.clone()]))
}

// Border (tiling): properties 0 and 1 are the edge modes for x and y; 1 = wrap
const BORDER_WRAP: u32 = 1;

// The grain: a 256x256 tile of grey pixels (a bell curve around mid-grey, 128 +/- 32),
// drawn once into a composition drawing surface and repeated with a wrapping Border
// effect. See tint_brush for how it is applied.
fn noise_tile(compositor: &Compositor) -> Result<CompositionSurfaceBrush> {
    use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::System::WinRT::Composition::{ICompositionDrawingSurfaceInterop, ICompositorInterop};
    const N: u32 = 256;
    unsafe {
        let mut dev = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)?;
        let dxgi: IDXGIDevice = dev.unwrap().cast()?;
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let d2d = factory.CreateDevice(&dxgi)?;
        let gdev = compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?;
        let surface = gdev.CreateDrawingSurface(windows::Foundation::Size { Width: N as f32, Height: N as f32 },
            DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
        // xorshift with a fixed seed (every run draws the same texture), Box-Muller for the bell curve
        let mut x: u32 = 0x9E37_79B9;
        let mut uniform = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; (x as f32 + 1.0) / (u32::MAX as f32 + 2.0) };
        let mut px = vec![0u8; (N * N * 4) as usize];
        for p in px.chunks_exact_mut(4) {
            let (u1, u2) = (uniform(), uniform());
            let g = (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos();
            let v = (128.0 + 32.0 * g).round().clamp(0.0, 255.0) as u8;
            p.copy_from_slice(&[v, v, v, 255]);
        }
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut off = POINT::default();
        let dc: ID2D1DeviceContext = interop.BeginDraw(None, &mut off)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: core::mem::ManuallyDrop::new(None),
        };
        let bmp = dc.CreateBitmap(D2D_SIZE_U { width: N, height: N }, Some(px.as_ptr() as _), N * 4, &props)?;
        dc.SetDpi(96.0, 96.0);
        let dest = D2D_RECT_F { left: off.x as f32, top: off.y as f32, right: off.x as f32 + N as f32, bottom: off.y as f32 + N as f32 };
        dc.DrawBitmap(&bmp, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
        interop.EndDraw()?;
        let tile = compositor.CreateSurfaceBrushWithSurface(&surface)?;
        tile.SetStretch(CompositionStretch::None)?;
        tile.SetHorizontalAlignmentRatio(0.0)?;
        tile.SetVerticalAlignmentRatio(0.0)?;
        Ok(tile)
    }
}

// The acrylic material on top of the host backdrop: keep the backdrop's colour, take
// brightness from the luminosity colour (Color blend). The tint goes on top.
fn acrylic_brush(compositor: &Compositor, lum: Color) -> Result<CompositionBrush> {
    let backdrop: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&HSTRING::from("backdrop"))?.cast()?;
    let graph = blend(BLEND_COLOR, &backdrop, &flood(lum)?.cast()?)?;
    let brush = compositor.CreateEffectFactory(&graph)?.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from("backdrop"), &compositor.CreateHostBackdropBrush()?)?;
    Ok(brush.cast()?)
}

// The tint layer carries the grain: an opaque tint colour with the noise added,
//   out = tint + k * (noise - mean)
// shown through the layer's opacity. The tint colour is far from 0 and 255, so the
// grain is never cut off, and being part of a grey layer it does not shift colours.
// (Tested and rejected: adding the grain to the material under the tint, where
// saturated colours have channels near 0 and lose the darker half of the grain; and a
// separate layer reading the card through a backdrop brush, which renders the host
// backdrop black.)
fn tint_brush(compositor: &Compositor, tint: Color, grain_k: f32, grain_mean: f32) -> Result<CompositionBrush> {
    let opaque = Color { A: 255, ..tint };
    if grain_k <= 0.0 { return Ok(compositor.CreateColorBrushWithColor(opaque)?.cast()?); }
    let noise: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&HSTRING::from("noise"))?.cast()?;
    let wrap = effect(windows::Win32::Graphics::Direct2D::CLSID_D2D1Border,
        vec![PropertyValue::CreateUInt32(BORDER_WRAP)?.cast()?, PropertyValue::CreateUInt32(BORDER_WRAP)?.cast()?], vec![noise]);
    // ArithmeticComposite: out = C1*A*B + C2*A + C3*B + C4, with A = source 0, B = source 1
    let coeffs = [0.0f32, 1.0, grain_k, -grain_k * grain_mean];
    let graph = effect(windows::Win32::Graphics::Direct2D::CLSID_D2D1ArithmeticComposite,
        vec![PropertyValue::CreateSingleArray(&coeffs)?.cast()?, PropertyValue::CreateBoolean(true)?.cast()?],
        vec![flood(opaque)?.cast()?, wrap.cast()?]);
    let brush = compositor.CreateEffectFactory(&graph)?.CreateBrush()?;
    brush.SetSourceParameter(&HSTRING::from("noise"), &noise_tile(compositor)?)?;
    Ok(brush.cast()?)
}

fn log(s: &str) { println!("{s}"); let _ = std::io::stdout().flush(); }
fn rw(r: &RECT) -> i32 { r.right - r.left }
fn rh(r: &RECT) -> i32 { r.bottom - r.top }
fn rs(r: &RECT) -> String { format!("[{},{} {}x{}]", r.left, r.top, rw(r), rh(r)) }

// ---------- capture of the main display ----------
struct Dup { dev: ID3D11Device, ctx: ID3D11DeviceContext, dup: IDXGIOutputDuplication, rect: RECT, staging: Option<ID3D11Texture2D>, last: Vec<u8> }

fn dup_primary(mon: RECT) -> Option<Dup> {
    unsafe {
        let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let mut j = 0;
            while let Ok(out) = adapter.EnumOutputs(j) {
                j += 1;
                let Ok(desc) = out.GetDesc() else { continue };
                if desc.DesktopCoordinates != mon { continue; }
                let (mut dev, mut ctx) = (None, None);
                D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).ok()?;
                let dev = dev?;
                let dup = out.cast::<IDXGIOutput1>().ok()?.DuplicateOutput(&dev).ok()?;
                let n = (rw(&mon) * rh(&mon) * 4) as usize;
                return Some(Dup { dev, ctx: ctx?, dup, rect: mon, staging: None, last: vec![0; n] });
            }
        }
        None
    }
}

// Grab the newest frame (drains any queued ones).
fn grab(d: &mut Dup) {
    unsafe {
        for _ in 0..6 {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            if d.dup.AcquireNextFrame(if d.staging.is_none() { 500 } else { 30 }, &mut info, &mut res).is_err() { return; }
            let tex: ID3D11Texture2D = res.unwrap().cast().unwrap();
            if d.staging.is_none() {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                desc.Usage = D3D11_USAGE_STAGING; desc.BindFlags = 0; desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32; desc.MiscFlags = 0;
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
        }
    }
}

fn region(d: &Dup, r: &RECT) -> Vec<u8> {
    let (w, h) = (rw(r) as usize, rh(r) as usize);
    let dw = rw(&d.rect) as usize;
    let mut buf = vec![0u8; w * h * 4];
    for y in 0..h {
        let s = ((r.top - d.rect.top) as usize + y) * dw * 4 + (r.left - d.rect.left) as usize * 4;
        buf[y * w * 4..(y + 1) * w * 4].copy_from_slice(&d.last[s..s + w * 4]);
    }
    buf
}

fn write_bmp(path: &str, w: i32, h: i32, buf: &[u8]) {
    let mut f = std::fs::File::create(path).unwrap();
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
    f.write_all(&hdr).unwrap();
    f.write_all(buf).unwrap();
}

// ---------- windows ----------
const STRIPES: u32 = 0xFFFF_FFFF;
static BG: AtomicU32 = AtomicU32::new(0x808080);

extern "system" fn bg_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_ERASEBKGND { return LRESULT(1); }
        if msg == WM_PAINT {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let c = BG.load(Ordering::SeqCst);
            if c == STRIPES {
                // black and white vertical stripes, 48 px, for measuring the blur
                let mut x = 0;
                let mut k = 0;
                while x < rc.right {
                    let b = CreateSolidBrush(COLORREF(if k % 2 == 0 { 0 } else { 0xFFFFFF }));
                    FillRect(hdc, &RECT { left: x, top: 0, right: x + 48, bottom: rc.bottom }, b);
                    let _ = DeleteObject(b.into());
                    x += 48;
                    k += 1;
                }
            } else {
                let b = CreateSolidBrush(COLORREF(c));
                FillRect(hdc, &rc, b);
                let _ = DeleteObject(b.into());
            }
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
// A framed window whose client area covers the whole window, so the DWM backdrop applies
extern "system" fn dwm_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCALCSIZE && wp.0 != 0 { return LRESULT(0); }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn pump(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    unsafe {
        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
            let now = Instant::now();
            if now >= end { break; }
            MsgWaitForMultipleObjects(None, false, ((end - now).as_millis() as u32).max(1), QS_ALLINPUT);
        }
    }
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } } }
}
fn send(i: &[INPUT]) { unsafe { SendInput(i, std::mem::size_of::<INPUT>() as i32); } }
fn open_qs() { send(&[key(VK_LWIN, false), key(VK_A, false), key(VK_A, true), key(VK_LWIN, true)]); }
fn close_qs() { send(&[key(VK_ESCAPE, false), key(VK_ESCAPE, true)]); }
fn click(x: i32, y: i32) {
    unsafe { let _ = SetCursorPos(x, y); }
    pump(30);
    let m = |f| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: f, time: 0, dwExtraInfo: 0 } } };
    send(&[m(MOUSEEVENTF_LEFTDOWN), m(MOUSEEVENTF_LEFTUP)]);
}

fn set_attr<T>(hwnd: HWND, attr: i32, v: &T) {
    unsafe { let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), v as *const T as _, std::mem::size_of::<T>() as u32); }
}

fn parse_argb(s: Option<&String>) -> Option<Color> {
    let v: Vec<u8> = s?.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    if v.len() == 4 { Some(Color { A: v[0], R: v[1], G: v[2], B: v[3] }) } else { None }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or("shots".into());
    std::fs::create_dir_all(&out).unwrap();
    let dark = args.get(2).map(|s| s != "light").unwrap_or(true);
    let use_acrylic = args.get(3).map(|s| s == "acrylic").unwrap_or(false);
    let (lum, tint) = if use_acrylic {
        // defaults: fitted to Quick Settings in experiment 4
        let (l, t) = if dark { (Color { A: 222, R: 42, G: 42, B: 42 }, Color { A: 153, R: 42, G: 42, B: 42 }) }
                     else { (Color { A: 225, R: 241, G: 241, B: 241 }, Color { A: 115, R: 241, G: 241, B: 241 }) };
        (parse_argb(args.get(4)).or(Some(l)), parse_argb(args.get(5)).unwrap_or(t))
    } else {
        (None, parse_argb(args.get(4)).unwrap_or(if dark { Color { A: 0x80, R: 0x20, G: 0x20, B: 0x20 } } else { Color { A: 0x80, R: 0xF3, G: 0xF3, B: 0xF3 } }))
    };
    // EXP4_GRAIN: how strongly the noise is added to the tint layer (k; 0 turns it off).
    // Defaults give Quick Settings' measured grain of about 1 level in each theme.
    // EXP4_GRAIN_MEAN: the noise texture's average, subtracted so the grain neither
    // brightens nor darkens the card.
    let grain: f32 = std::env::var("EXP4_GRAIN").ok().and_then(|v| v.parse().ok()).unwrap_or(if dark { 0.040 } else { 0.111 });
    let grain_mean: f32 = std::env::var("EXP4_GRAIN_MEAN").ok().and_then(|v| v.parse().ok()).unwrap_or(0.5);
    log(&format!("theme={} recipe={} tint={},{},{},{} luminosity={:?} grain={grain}", if dark { "dark" } else { "light" }, if use_acrylic { "acrylic" } else { "tint" },
        tint.A, tint.R, tint.G, tint.B, lum.map(|c| (c.A, c.R, c.G, c.B))));

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hmon, &mut mi);
        let (mon, work) = (mi.rcMonitor, mi.rcWork);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let s = dx as f32 / 96.0;
        log(&format!("main display {} work {} scale={s}", rs(&mon), rs(&work)));

        let hinst = GetModuleHandleW(None)?;
        let arrow = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(bg_proc), hInstance: hinst.into(), lpszClassName: w!("Exp4Bg"), hCursor: arrow, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst.into(), lpszClassName: w!("Exp4Card"), hCursor: arrow, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(dwm_proc), hInstance: hinst.into(), lpszClassName: w!("Exp4Dwm"), hCursor: arrow, hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..Default::default() });

        let bg = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("Exp4Bg"), w!("exp4 background"), WS_POPUP,
            work.left, work.top, rw(&work), rh(&work), None, None, Some(hinst.into()), None)?;
        let _ = ShowWindow(bg, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(bg);
        let mut d = dup_primary(mon).expect("capture of the main display failed");
        pump(600);
        let mut saved = POINT::default();
        let _ = GetCursorPos(&mut saved);

        // ---- where does Quick Settings appear? ----
        grab(&mut d);
        let base = d.last.clone();
        open_qs();
        pump(1200);
        grab(&mut d);
        let dw = rw(&mon) as usize;
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for y in (work.top - mon.top)..(work.bottom - mon.top) {
            for x in 0..rw(&mon) {
                let i = (y as usize * dw + x as usize) * 4;
                let dd = (0..3).map(|c| (base[i + c] as i32 - d.last[i + c] as i32).abs()).max().unwrap();
                if dd > 24 { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); }
            }
        }
        close_qs();
        pump(800);
        if x0 == i32::MAX { log("RESULT quick_settings_not_found"); return Ok(()); }
        let qs = RECT { left: mon.left + x0, top: mon.top + y0, right: mon.left + x1 + 1, bottom: mon.top + y1 + 1 };
        log(&format!("RESULT quick_settings_rect={}", rs(&qs)));

        // ---- our card ----
        let card_win = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE, w!("Exp4Card"), w!("exp4 card"), WS_POPUP,
            qs.left, qs.top, rw(&qs), rh(&qs), None, None, Some(hinst.into()), None)?;
        let (corner, none, on): (i32, u32, i32) = (1, 0xFFFFFFFE, 1);
        set_attr(card_win, 33, &corner); set_attr(card_win, 34, &none); set_attr(card_win, 17, &on); set_attr(card_win, 3, &on); set_attr(card_win, 13, &on);
        let _dq = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
        let compositor = Compositor::new()?;
        let target = compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(card_win, false)?;
        let size = Vector2 { X: rw(&qs) as f32, Y: rh(&qs) as f32 };
        let card = compositor.CreateContainerVisual()?;
        card.SetSize(size)?;
        let geom = compositor.CreateRoundedRectangleGeometry()?;
        geom.SetSize(size)?;
        geom.SetCornerRadius(Vector2 { X: 8.0 * s, Y: 8.0 * s })?;
        card.SetClip(&compositor.CreateGeometricClipWithGeometry(&geom)?)?;
        let material = compositor.CreateSpriteVisual()?;
        material.SetSize(size)?;
        if use_acrylic {
            material.SetBrush(&acrylic_brush(&compositor, lum.unwrap())?)?;
        } else {
            material.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
        }
        card.Children()?.InsertAtTop(&material)?;
        let tv = compositor.CreateSpriteVisual()?;
        tv.SetSize(size)?;
        tv.SetBrush(&tint_brush(&compositor, tint, grain, grain_mean)?)?;
        tv.SetOpacity(tint.A as f32 / 255.0)?;
        card.Children()?.InsertAtTop(&tv)?;
        target.SetRoot(&card)?;
        let _ = ShowWindow(card_win, SW_SHOWNOACTIVATE);

        // ---- the DWM acrylic window ----
        let dwm = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("Exp4Dwm"), w!("exp4 dwm acrylic"), WS_POPUP | WS_THICKFRAME | WS_CAPTION,
            qs.left, qs.top, rw(&qs), rh(&qs), None, None, Some(hinst.into()), None)?;
        let dark_mode: i32 = if dark { 1 } else { 0 };
        let transient: i32 = 3; // DWMSBT_TRANSIENTWINDOW
        let round: i32 = 2;
        set_attr(dwm, 20, &dark_mode); set_attr(dwm, 38, &transient); set_attr(dwm, 33, &round); set_attr(dwm, 3, &on);
        let _ = DwmExtendFrameIntoClientArea(dwm, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });

        let backgrounds: [(&str, u32); 9] = [
            ("black", 0x000000), ("gray25", 0x404040), ("gray50", 0x808080), ("gray75", 0xC0C0C0), ("white", 0xFFFFFF),
            ("red", 0x1E1EC8), ("green", 0x28A01E), ("blue", 0xC83C1E), ("stripes", STRIPES),
        ];
        for (name, c) in backgrounds {
            BG.store(c, Ordering::SeqCst);
            let _ = InvalidateRect(Some(bg), None, true);
            let _ = UpdateWindow(bg);
            pump(300);

            grab(&mut d);
            let bare = region(&d, &qs);
            let mut opened = false;
            // EXP4_SKIP_QS: keep earlier Quick Settings captures (e.g. from the other theme)
            let attempts = if std::env::var("EXP4_SKIP_QS").is_ok() { 0 } else { 3 };
            if attempts == 0 { opened = true; }
            for attempt in 0..attempts {
                open_qs();
                pump(1200);
                grab(&mut d);
                let now = region(&d, &qs);
                let changed = bare.chunks_exact(4).zip(now.chunks_exact(4)).filter(|(a, b)| (0..3).any(|c| (a[c] as i32 - b[c] as i32).abs() > 8)).count();
                if changed > now.len() / 4 / 2 {
                    write_bmp(&format!("{out}\\qs_{name}.bmp"), rw(&qs), rh(&qs), &now);
                    opened = true;
                }
                close_qs();
                pump(800);
                if opened { break; }
                log(&format!("{name}: Quick Settings did not open (attempt {})", attempt + 1));
            }
            if !opened { log(&format!("RESULT {name}: quick_settings_capture_failed")); }

            set_attr(card_win, 13, &0i32);
            pump(500);
            grab(&mut d);
            write_bmp(&format!("{out}\\card_{name}.bmp"), rw(&qs), rh(&qs), &region(&d, &qs));
            set_attr(card_win, 13, &on);
            pump(200);

            if attempts == 0 { continue; } // keep the earlier DWM captures too
            let _ = ShowWindow(dwm, SW_SHOW);
            pump(200);
            if name == "gray50" {
                grab(&mut d);
                write_bmp(&format!("{out}\\dwm-inactive_{name}.bmp"), rw(&qs), rh(&qs), &region(&d, &qs));
            }
            click((qs.left + qs.right) / 2, (qs.top + qs.bottom) / 2);
            pump(600);
            grab(&mut d);
            log(&format!("{name}: dwm_window_active={}", GetForegroundWindow() == dwm));
            write_bmp(&format!("{out}\\dwm_{name}.bmp"), rw(&qs), rh(&qs), &region(&d, &qs));
            let _ = ShowWindow(dwm, SW_HIDE);
            pump(200);
        }
        let _ = SetCursorPos(saved.x, saved.y);
        let _ = DestroyWindow(dwm);
        let _ = DestroyWindow(card_win);
        let _ = DestroyWindow(bg);
        pump(200);
        log("RESULT done");
    }
    Ok(())
}
