// Experiment 5: the real Twinkle Tray panel (build/index.html) hosted as a WebView2
// visual inside the sliding composition card from experiment 1.
//
// Checks, each printed as a RESULT line:
//   transparency  - transparent page pixels show the card material; opaque ones are exact
//   load          - time from Navigate to the panel's first height report
//   clip          - with a page in the card, nothing is drawn outside the window
//   activation    - a click in the card activates the flyout and never deactivates it
//   cursor        - the page's cursor (I-beam over a text box) reaches the screen
//   mouse         - dragging a brightness slider changes the level and reaches the host
//   wheel         - the mouse wheel over a display row changes its level
//   keyboard      - typing into the number box, arrow keys, Esc reaching the host
//   touch         - an injected touch drag on a slider
//   uia           - the accessibility tree: sliders visible, their bounds, setting a value
//   dpi           - changing the rasterization scale relayouts the page
//   deactivate    - clicking another window sends the flyout its dismiss signal
//
// usage: flyout-exp5 <right|inset> <outdir>
//   right = window on the screen's right edge (use with a real display to the right)
//   inset = window 400 px in, with a test window standing in for the next display
//
// This moves the real mouse pointer and clicks, types and touches inside its own
// windows. Typing is skipped unless the flyout is the foreground window.
// Needs build/ from the Parcel build. After a run, Windows may keep the mouse
// pointer hidden (it does that after touch input) until the mouse really moves;
// a run started in that state reports the cursor check as false.
#![allow(non_snake_case, clippy::all)]
use std::cell::RefCell;
use std::io::Write;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::Value;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::*;
use windows::core::Result;
const WM_MOUSELEAVE_: u32 = 0x02A3;
use windows::Foundation::TimeSpan;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::*;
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

// ---------- desktop duplication (same as experiment 1) ----------
struct Dup {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    rect: RECT,
    staging: Option<ID3D11Texture2D>,
    last: Vec<u8>,
    valid: bool,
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
                if D3D11CreateDevice(&adapter, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)).is_err() { continue; }
                let dev = dev.unwrap();
                let Ok(o1) = out.cast::<IDXGIOutput1>() else { continue };
                if let Ok(dup) = o1.DuplicateOutput(&dev) {
                    log(&format!("output rect={}", rs(&r)));
                    let n = (rw(&r) * rh(&r) * 4) as usize;
                    v.push(Dup { dev, ctx: ctx.unwrap(), dup, rect: r, staging: None, last: vec![0; n], valid: false });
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
        if d.dup.AcquireNextFrame(timeout_ms, &mut info, &mut res).is_err() { return false; }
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
        true
    }
}

fn grab_all(dups: &mut [Dup], timeout_ms: u32) -> u32 {
    let mut n = 0;
    for d in dups.iter_mut() { if dup_grab(d, timeout_ms) { n += 1; } }
    n
}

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

// ---------- shared state for the flyout's window procedure ----------
#[derive(Default)]
struct St {
    comp: Option<ICoreWebView2CompositionController>,
    ctrl: Option<ICoreWebView2Controller>,
    card: (i32, i32),
    card_size: (i32, i32),
    capture: bool,
    tracking: bool,
    cursor: HCURSOR,
    cursor_id: u32,
    msgs: Vec<String>,
    activations: Vec<String>,
    getobject: u32,
    mouse_fwd: u32,
    wheel_fwd: u32,
    pointer_fwd: u32,
    pointer_err: u32,
    accel: Vec<String>,
    nav_done: u32,
    hwnd: HWND,
}

thread_local! {
    static ST: RefCell<St> = RefCell::new(St::default());
}
fn st<R>(f: impl FnOnce(&mut St) -> R) -> R { ST.with(|s| f(&mut s.borrow_mut())) }

fn loword(v: usize) -> u32 { (v & 0xFFFF) as u32 }
fn hiword(v: usize) -> u32 { ((v >> 16) & 0xFFFF) as u32 }
fn lp_point(lp: LPARAM) -> POINT { POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 } }

fn in_card(p: POINT) -> bool {
    st(|s| p.x >= s.card.0 && p.y >= s.card.1 && p.x < s.card.0 + s.card_size.0 && p.y < s.card.1 + s.card_size.1)
}

unsafe fn forward_pointer(hwnd: HWND, msg: u32, wp: WPARAM) -> bool {
    let id = loword(wp.0);
    let mut ptype = POINTER_INPUT_TYPE::default();
    if GetPointerType(id, &mut ptype).is_err() || ptype == PT_MOUSE { return false; }
    let Some(comp) = st(|s| s.comp.clone()) else { return false };
    let Ok(env) = (|| -> Result<ICoreWebView2Environment3> {
        let wv = comp.cast::<ICoreWebView2Controller>()?.CoreWebView2()?;
        let wv2: ICoreWebView2_2 = wv.cast()?;
        wv2.Environment()?.cast()
    })() else { return false };
    let r = (|| -> Result<()> {
        let pi = env.CreateCoreWebView2PointerInfo()?;
        let mut info = POINTER_INFO::default();
        let mut touch = POINTER_TOUCH_INFO::default();
        if ptype == PT_TOUCH {
            GetPointerTouchInfo(id, &mut touch)?;
            info = touch.pointerInfo;
        } else {
            GetPointerInfo(id, &mut info)?;
        }
        let card = st(|s| s.card);
        let to_wv = |p: POINT| -> POINT {
            let mut q = p;
            let _ = ScreenToClient(hwnd, &mut q);
            POINT { x: q.x - card.0, y: q.y - card.1 }
        };
        let rect_to_wv = |r: RECT| -> RECT {
            let a = to_wv(POINT { x: r.left, y: r.top });
            let b = to_wv(POINT { x: r.right, y: r.bottom });
            RECT { left: a.x, top: a.y, right: b.x, bottom: b.y }
        };
        pi.SetPointerKind(ptype.0 as u32)?;
        pi.SetPointerId(id)?;
        pi.SetFrameId(info.frameId)?;
        pi.SetPointerFlags(info.pointerFlags.0 as u32)?;
        let mut dev = RECT::default();
        let mut disp = RECT::default();
        if GetPointerDeviceRects(info.sourceDevice, &mut dev, &mut disp).is_ok() {
            pi.SetPointerDeviceRect(dev)?;
            pi.SetDisplayRect(disp)?;
        }
        pi.SetPixelLocation(to_wv(info.ptPixelLocation))?;
        pi.SetHimetricLocation(info.ptHimetricLocation)?;
        pi.SetPixelLocationRaw(to_wv(info.ptPixelLocationRaw))?;
        pi.SetHimetricLocationRaw(info.ptHimetricLocationRaw)?;
        pi.SetTime(info.dwTime)?;
        pi.SetHistoryCount(info.historyCount)?;
        pi.SetInputData(info.InputData)?;
        pi.SetKeyStates(info.dwKeyStates)?;
        pi.SetPerformanceCount(info.PerformanceCount)?;
        pi.SetButtonChangeKind(info.ButtonChangeType.0)?;
        if ptype == PT_TOUCH {
            pi.SetTouchFlags(touch.touchFlags)?;
            pi.SetTouchMask(touch.touchMask)?;
            pi.SetTouchContact(rect_to_wv(touch.rcContact))?;
            pi.SetTouchContactRaw(rect_to_wv(touch.rcContactRaw))?;
            pi.SetTouchOrientation(touch.orientation)?;
            pi.SetTouchPressure(touch.pressure)?;
        }
        comp.SendPointerInput(COREWEBVIEW2_POINTER_EVENT_KIND(msg as i32), &pi)?;
        Ok(())
    })();
    match r {
        Ok(()) => st(|s| s.pointer_fwd += 1),
        Err(e) => { st(|s| s.pointer_err += 1); log(&format!("pointer forward error {:?}", e.code())); }
    }
    true
}

extern "system" fn fly_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP
            | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_MOUSELEAVE_ => {
                let Some(comp) = st(|s| s.comp.clone()) else { return DefWindowProcW(hwnd, msg, wp, lp) };
                let mut p = lp_point(lp);
                let wheel = msg == WM_MOUSEWHEEL || msg == WM_MOUSEHWHEEL;
                if wheel { let _ = ScreenToClient(hwnd, &mut p); }
                let captured = st(|s| s.capture);
                if msg != WM_MOUSELEAVE_ && !captured && !in_card(p) { return DefWindowProcW(hwnd, msg, wp, lp); }
                if msg == WM_MOUSEMOVE && !st(|s| s.tracking) {
                    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut tme);
                    st(|s| s.tracking = true);
                }
                if msg == WM_MOUSELEAVE_ { st(|s| s.tracking = false); }
                if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN { SetCapture(hwnd); st(|s| s.capture = true); }
                if msg == WM_LBUTTONUP || msg == WM_RBUTTONUP || msg == WM_MBUTTONUP { let _ = ReleaseCapture(); st(|s| s.capture = false); }
                let card = st(|s| s.card);
                let pt = if msg == WM_MOUSELEAVE_ { POINT::default() } else { POINT { x: p.x - card.0, y: p.y - card.1 } };
                let data = if wheel { hiword(wp.0) as i16 as i32 as u32 } else { 0 };
                let keys = COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS(loword(wp.0) as i32);
                match comp.SendMouseInput(COREWEBVIEW2_MOUSE_EVENT_KIND(msg as i32), keys, data, pt) {
                    Ok(()) => st(|s| if wheel { s.wheel_fwd += 1 } else { s.mouse_fwd += 1 }),
                    Err(e) => log(&format!("SendMouseInput {msg:#x} error {:?}", e.code())),
                }
                return LRESULT(0);
            }
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERENTER | WM_POINTERLEAVE | WM_POINTERACTIVATE => {
                if forward_pointer(hwnd, msg, wp) {
                    if msg == WM_POINTERACTIVATE { return LRESULT(PA_ACTIVATE as isize); }
                    return LRESULT(0);
                }
            }
            WM_SETCURSOR => {
                if loword(lp.0 as usize) == HTCLIENT {
                    let c = st(|s| s.cursor);
                    if !c.is_invalid() { SetCursor(Some(c)); return LRESULT(1); }
                }
            }
            WM_GETOBJECT => {
                st(|s| s.getobject += 1);
                if lp.0 as i32 == UiaRootObjectId {
                    let prov = st(|s| s.comp.clone()).and_then(|c| c.cast::<ICoreWebView2CompositionController2>().ok())
                        .and_then(|c2| c2.AutomationProvider().ok())
                        .and_then(|u| u.cast::<IRawElementProviderSimple>().ok());
                    if let Some(p) = prov { return UiaReturnRawElementProvider(hwnd, wp, lp, &p); }
                }
            }
            WM_ACTIVATE => {
                let state = match loword(wp.0) { 0 => "inactive", 1 => "active", 2 => "click-active", _ => "?" };
                st(|s| s.activations.push(state.to_string()));
            }
            WM_MOVE | WM_WINDOWPOSCHANGED => {
                if let Some(c) = st(|s| s.ctrl.clone()) { let _ = c.NotifyParentWindowPositionChanged(); }
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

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
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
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

fn wait_until(ms: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if f() { return true; }
        pump(5);
    }
    f()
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

// ---------- WebView2 helpers ----------
fn exec(wv: &ICoreWebView2, js: &str) -> Value {
    let (tx, rx) = mpsc::channel();
    let wv2 = wv.clone();
    let code = HSTRING::from(js);
    let r = ExecuteScriptCompletedHandler::wait_for_async_operation(
        Box::new(move |h| unsafe { wv2.ExecuteScript(PCWSTR(code.as_ptr()), &h).map_err(webview2_com::Error::WindowsError) }),
        Box::new(move |hr, result| { hr?; let _ = tx.send(result); Ok(()) }),
    );
    if let Err(e) = r { log(&format!("exec error {e:?}")); return Value::Null; }
    let s = rx.try_recv().unwrap_or_default();
    let v: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
    if let Value::String(inner) = &v { serde_json::from_str(inner).unwrap_or(v.clone()) } else { v }
}

fn post(wv: &ICoreWebView2, ch: &str, data: Value) {
    let m = serde_json::json!({ "ch": ch, "data": data }).to_string();
    let h = HSTRING::from(m);
    unsafe { let _ = wv.PostWebMessageAsJson(PCWSTR(h.as_ptr())); }
}

fn msgs_since(n: usize) -> Vec<String> { st(|s| s.msgs[n.min(s.msgs.len())..].to_vec()) }
fn msg_count() -> usize { st(|s| s.msgs.len()) }

// ---------- input helpers (real OS input) ----------
fn send(inputs: &[INPUT]) { unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32); } }
fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}
fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } } }
}
fn move_to(x: i32, y: i32) { unsafe { let _ = SetCursorPos(x, y); } pump(30); }
fn click_at(x: i32, y: i32) {
    move_to(x, y);
    send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0)]);
    pump(40);
    send(&[mouse(MOUSEEVENTF_LEFTUP, 0)]);
    pump(120);
}
fn drag(from: (i32, i32), to: (i32, i32), steps: i32) {
    move_to(from.0, from.1);
    send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0)]);
    pump(60);
    for i in 1..=steps {
        move_to(from.0 + (to.0 - from.0) * i / steps, from.1 + (to.1 - from.1) * i / steps);
        pump(15);
    }
    send(&[mouse(MOUSEEVENTF_LEFTUP, 0)]);
    pump(150);
}
fn tap_key(vk: VIRTUAL_KEY) { send(&[key(vk, false), key(vk, true)]); pump(60); }

fn touch_info(x: i32, y: i32, flags: POINTER_FLAGS) -> POINTER_TOUCH_INFO {
    let mut t = POINTER_TOUCH_INFO::default();
    t.pointerInfo.pointerType = PT_TOUCH;
    t.pointerInfo.pointerId = 0;
    t.pointerInfo.ptPixelLocation = POINT { x, y };
    t.pointerInfo.pointerFlags = flags;
    t.touchFlags = 0; // TOUCH_FLAG_NONE
    t.touchMask = 0x1 | 0x2 | 0x4; // CONTACTAREA | ORIENTATION | PRESSURE
    t.rcContact = RECT { left: x - 2, top: y - 2, right: x + 2, bottom: y + 2 };
    t.orientation = 90;
    t.pressure = 32000;
    t
}
fn touch_drag(from: (i32, i32), to: (i32, i32), steps: i32) -> bool {
    unsafe {
        let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let upd = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        if let Err(e) = InjectTouchInput(&[touch_info(from.0, from.1, down)]) { log(&format!("touch inject down error {:?}", e.code())); return false; }
        pump(60);
        for i in 1..=steps {
            let p = (from.0 + (to.0 - from.0) * i / steps, from.1 + (to.1 - from.1) * i / steps);
            let _ = InjectTouchInput(&[touch_info(p.0, p.1, upd)]);
            pump(20);
        }
        let _ = InjectTouchInput(&[touch_info(to.0, to.1, POINTER_FLAG_UP)]);
        pump(200);
        true
    }
}

// ---------- the card ----------
struct Card {
    panel: ContainerVisual,
    caster: SpriteVisual,
    card: ContainerVisual,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    host: ContainerVisual,
    geom: CompositionRoundedRectangleGeometry,
}
impl Card {
    fn resize(&self, w: i32, h: i32, s: f32) -> Result<()> {
        let size = Vector2 { X: w as f32, Y: h as f32 };
        for v in [&self.panel.cast::<Visual>()?, &self.card.cast()?, &self.backdrop.cast()?, &self.tint.cast()?, &self.host.cast()?] { v.SetSize(size)?; }
        self.caster.SetSize(Vector2 { X: size.X - 16.0 * s, Y: size.Y - 16.0 * s })?;
        self.geom.SetSize(size)?;
        Ok(())
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).cloned().unwrap_or("inset".into());
    let out = args.get(2).cloned().unwrap_or("shots".into());
    std::fs::create_dir_all(&out).unwrap();
    let out = std::fs::canonicalize(&out).unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let inset = mode == "inset";
    let crate_dir = env!("CARGO_MANIFEST_DIR");
    let repo = std::path::Path::new(crate_dir).join("..").join("..");
    let build_dir = std::fs::canonicalize(repo.join("build")).expect("build/ missing: run the parcel build first").to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let en_json = std::fs::read_to_string(repo.join("src").join("localization").join("en.json")).unwrap_or("{}".into());
    let shim = include_str!("../panel-shim.js").replace("__LOCALIZATION__", &en_json);

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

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
        let nb = others.iter().find(|r| r.left == mon.right && r.top < work.bottom && r.bottom > work.top).cloned();
        log(&format!("primary dpi={dx} scale={s} neighbour_right={}", nb.as_ref().map(rs).unwrap_or("none".into())));

        let edge_x = if inset { work.right - 400 } else { work.right };
        let (ww, wh) = (px(420.0), px(600.0));
        let win = {
            let top = (work.top + (rh(&work) - wh) / 2).max(work.top);
            RECT { left: edge_x - ww, top, right: edge_x, bottom: top + wh }
        };
        let gap = px(12.0);
        let mut cw = px(356.0);
        let mut ch = px(300.0);
        let rest_of = |cw: i32| (ww - cw - gap, px(24.0));
        let mut rest = rest_of(cw);
        let start_of = |rest: (i32, i32)| (ww + px(60.0), rest.1);
        log(&format!("window {}", rs(&win)));

        let stripes_rect = isect(&RECT { left: win.left - px(120.0), top: win.top - px(60.0), right: edge_x, bottom: win.bottom + px(60.0) }, &work);
        let sentinel_rect = if inset {
            Some(isect(&RECT { left: edge_x, top: win.top - 100, right: edge_x + 300, bottom: win.bottom + 100 }, &work))
        } else {
            nb.as_ref().map(|n| isect(&RECT { left: n.left, top: win.top - 100, right: n.left + 300, bottom: win.bottom + 100 }, n))
        };
        let view = RECT { left: win.left - px(40.0), top: win.top, right: if sentinel_rect.is_some() { edge_x + 200 } else { edge_x }, bottom: win.bottom };

        // ---- helper windows ----
        let hinst = GetModuleHandleW(None)?;
        let arrow = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(stripes_proc), hInstance: hinst.into(), lpszClassName: w!("Exp5Stripes"), hCursor: arrow, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst.into(), lpszClassName: w!("Exp5Sentinel"), hCursor: arrow, hbrBackground: CreateSolidBrush(COLORREF(0x00FF00FF)), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst.into(), lpszClassName: w!("Exp5Other"), hCursor: arrow, hbrBackground: CreateSolidBrush(COLORREF(0x00404040)), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(fly_proc), hInstance: hinst.into(), lpszClassName: w!("Exp5Fly"), hCursor: arrow, ..Default::default() });
        let helper_ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
        let stripes = CreateWindowExW(helper_ex, w!("Exp5Stripes"), w!("exp5 stripes"), WS_POPUP,
            stripes_rect.left, stripes_rect.top, rw(&stripes_rect), rh(&stripes_rect), None, None, Some(hinst.into()), None)?;
        let _ = ShowWindow(stripes, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(stripes);
        let sentinel = match &sentinel_rect {
            Some(r) => {
                let h = CreateWindowExW(helper_ex, w!("Exp5Sentinel"), w!("exp5 sentinel"), WS_POPUP, r.left, r.top, rw(r), rh(r), None, None, Some(hinst.into()), None)?;
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                Some(h)
            }
            None => None,
        };
        // an ordinary window that stands in for "another app"; clicking it must dismiss the flyout
        let other_rect = RECT { left: stripes_rect.left - px(260.0), top: win.top + px(40.0), right: stripes_rect.left - px(20.0), bottom: win.top + px(200.0) };
        let other = CreateWindowExW(WS_EX_TOPMOST, w!("Exp5Other"), w!("exp5 other app"), WS_POPUP | WS_BORDER,
            other_rect.left, other_rect.top, rw(&other_rect), rh(&other_rect), None, None, Some(hinst.into()), None)?;
        let _ = ShowWindow(other, SW_SHOWNOACTIVATE);

        let mut dups = dup_init_all();
        pump(500);
        grab_all(&mut dups, 500);
        pump(150);
        grab_all(&mut dups, 100);
        log(&format!("capture outputs={} valid={}", dups.len(), dups.iter().filter(|d| d.valid).count()));
        let base_nb = sentinel_rect.as_ref().map(|r| region(&dups, r));

        // ---- the flyout window ----
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = CreateWindowExW(ex, w!("Exp5Fly"), w!("exp5 flyout"), WS_POPUP, win.left, win.top, ww, wh, None, None, Some(hinst.into()), None)?;
        let (corner, none, on): (i32, u32, i32) = (1, 0xFFFFFFFE, 1);
        set_attr(hwnd, 33, &corner); set_attr(hwnd, 34, &none); set_attr(hwnd, 17, &on); set_attr(hwnd, 3, &on); set_attr(hwnd, 13, &on);

        let _dq = CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?;
        let compositor = Compositor::new()?;
        let target = compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)?;
        let root = compositor.CreateContainerVisual()?;
        root.SetSize(Vector2 { X: ww as f32, Y: wh as f32 })?;
        target.SetRoot(&root)?;

        let c = Card {
            panel: compositor.CreateContainerVisual()?,
            caster: compositor.CreateSpriteVisual()?,
            card: compositor.CreateContainerVisual()?,
            backdrop: compositor.CreateSpriteVisual()?,
            tint: compositor.CreateSpriteVisual()?,
            host: compositor.CreateContainerVisual()?,
            geom: compositor.CreateRoundedRectangleGeometry()?,
        };
        c.backdrop.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
        c.tint.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0x99, R: 0x20, G: 0x20, B: 0x20 })?)?;
        c.geom.SetCornerRadius(Vector2 { X: 8.0 * s, Y: 8.0 * s })?;
        c.card.SetClip(&compositor.CreateGeometricClipWithGeometry(&c.geom)?)?;
        c.card.Children()?.InsertAtTop(&c.backdrop)?;
        c.card.Children()?.InsertAtTop(&c.tint)?;
        c.card.Children()?.InsertAtTop(&c.host)?;
        let sh = compositor.CreateDropShadow()?;
        sh.SetBlurRadius(24.0 * s)?;
        sh.SetOpacity(0.5)?;
        sh.SetOffset(Vector3 { X: 0.0, Y: 8.0 * s, Z: 0.0 })?;
        c.caster.SetOffset(Vector3 { X: 8.0 * s, Y: 8.0 * s, Z: 0.0 })?;
        c.caster.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0xFF, R: 0, G: 0, B: 0 })?)?;
        c.caster.SetShadow(&sh)?;
        c.panel.Children()?.InsertAtTop(&c.caster)?;
        c.panel.Children()?.InsertAtTop(&c.card)?;
        root.Children()?.InsertAtTop(&c.panel)?;
        c.resize(cw, ch, s)?;
        let set_offset = |p: (i32, i32)| c.panel.SetOffset(Vector3 { X: p.0 as f32, Y: p.1 as f32, Z: 0.0 });
        set_offset(rest)?;

        // ---- WebView2 in visual hosting mode ----
        let t_env = Instant::now();
        let data_dir = HSTRING::from(format!("{out}\\wv2data"));
        let (tx, rx) = mpsc::channel();
        // Wait with our own PeekMessage pump rather than webview2-com's blocking GetMessage pump
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| { hr?; let _ = tx.send(env.unwrap()); Ok(()) }));
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), PCWSTR(data_dir.as_ptr()), None, &handler)?;
        let mut env_opt = None;
        let t_call = t_env.elapsed().as_millis();
        wait_until(30000, || { if let Ok(e) = rx.try_recv() { env_opt = Some(e); } env_opt.is_some() });
        let env: ICoreWebView2Environment = env_opt.expect("environment");
        let env_ms = t_env.elapsed().as_millis();
        log(&format!("environment call_returned_ms={t_call} completed_ms={env_ms}"));
        let env3: ICoreWebView2Environment3 = env.cast()?;
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2CompositionControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |h| env3.CreateCoreWebView2CompositionController(hwnd, &h).map_err(webview2_com::Error::WindowsError)),
            Box::new(move |hr, cc| { hr?; let _ = tx.send(cc.unwrap()); Ok(()) }),
        ).expect("composition controller");
        let comp: ICoreWebView2CompositionController = rx.recv().unwrap();
        log(&format!("RESULT webview_created_ms={} (environment {env_ms})", t_env.elapsed().as_millis()));
        let ctrl: ICoreWebView2Controller = comp.cast()?;
        let ctrl3: ICoreWebView2Controller3 = comp.cast()?;
        ctrl3.SetShouldDetectMonitorScaleChanges(false)?;
        ctrl3.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
        ctrl3.SetRasterizationScale(s as f64)?;
        comp.cast::<ICoreWebView2Controller2>()?.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 0, R: 0, G: 0, B: 0 })?;
        let set_bounds = |rest: (i32, i32), cw: i32, ch: i32| ctrl.SetBounds(RECT { left: rest.0, top: rest.1, right: rest.0 + cw, bottom: rest.1 + ch });
        set_bounds(rest, cw, ch)?;
        comp.SetRootVisualTarget(&c.host.cast::<IUnknown>()?)?;
        ctrl.SetIsVisible(true)?;
        st(|x| { x.comp = Some(comp.clone()); x.ctrl = Some(ctrl.clone()); x.card = rest; x.card_size = (cw, ch); x.hwnd = hwnd; });

        let mut tok = 0i64;
        comp.add_CursorChanged(&CursorChangedEventHandler::create(Box::new(|sender, _| {
            if let Some(cc) = sender {
                let mut h = HCURSOR::default();
                let mut id = 0u32;
                let _ = cc.SystemCursorId(&mut id);
                // Prefer the shared system cursor when the page uses a standard one
                if id != 0 { if let Ok(sys) = unsafe { LoadCursorW(None, PCWSTR(id as usize as *const u16)) } { h = sys; } }
                if h.is_invalid() { let _ = cc.Cursor(&mut h); }
                st(|s| { s.cursor = h; s.cursor_id = id; });
                // WM_SETCURSOR only comes when the pointer moves, so apply the
                // new cursor now if the pointer is over the flyout.
                let fly = st(|s| s.hwnd);
                let mut p = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut p);
                    let under = WindowFromPoint(p);
                    if !h.is_invalid() && (under == fly || GetAncestor(under, GA_ROOT) == fly) { SetCursor(Some(h)); }
                }
            }
            Ok(())
        })), &mut tok)?;
        ctrl.add_AcceleratorKeyPressed(&AcceleratorKeyPressedEventHandler::create(Box::new(|_, args| {
            if let Some(a) = args {
                let mut vk = 0u32;
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                let _ = a.VirtualKey(&mut vk);
                let _ = a.KeyEventKind(&mut kind);
                st(|s| s.accel.push(format!("vk={vk} kind={}", kind.0)));
            }
            Ok(())
        })), &mut tok)?;
        let wv = ctrl.CoreWebView2()?;
        wv.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(|_, args| {
            if let Some(a) = args {
                let mut p = PWSTR::null();
                if a.TryGetWebMessageAsString(&mut p).is_ok() {
                    let m = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as _));
                    if m.contains("page-error") { log(&format!("page: {m}")); }
                    st(|s| s.msgs.push(m));
                }
            }
            Ok(())
        })), &mut tok)?;
        wv.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(|_, _| { st(|s| s.nav_done += 1); Ok(()) })), &mut tok)?;
        let shim_h = HSTRING::from(shim);
        let wv_s = wv.clone();
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
            Box::new(move |h| wv_s.AddScriptToExecuteOnDocumentCreated(PCWSTR(shim_h.as_ptr()), &h).map_err(webview2_com::Error::WindowsError)),
            Box::new(|hr, _| hr),
        ).expect("add script");
        wv.cast::<ICoreWebView2_3>()?.SetVirtualHostNameToFolderMapping(w!("tt-panel.example"), &HSTRING::from(build_dir.as_str()), COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW)?;

        // ---- A: transparency, with a plain test page ----
        let page = r#"<html><body style="margin:0;background:transparent">
<div style="position:absolute;left:0;top:0;width:50vw;height:50vh;background:#00ff00"></div>
<div style="position:absolute;left:0;top:50vh;width:50vw;height:50vh;background:rgba(255,0,0,0.5)"></div>
</body></html>"#;
        wv.NavigateToString(&HSTRING::from(page))?;
        wait_until(5000, || st(|s| s.nav_done) >= 1);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        pump(400);
        let off: i32 = 0;
        set_attr(hwnd, 13, &off);
        pump(500);
        let card_screen = |rest: (i32, i32), cw: i32, ch: i32| RECT { left: win.left + rest.0, top: win.top + rest.1, right: win.left + rest.0 + cw, bottom: win.top + rest.1 + ch };
        let quad = |r: &RECT, qx: i32, qy: i32| {
            let (hw, hh) = (rw(r) / 2, rh(r) / 2);
            let m = px(16.0);
            RECT { left: r.left + qx * hw + m, top: r.top + qy * hh + m, right: r.left + (qx + 1) * hw - m, bottom: r.top + (qy + 1) * hh - m }
        };
        {
            let cr = card_screen(rest, cw, ch);
            grab_all(&mut dups, 100);
            pump(100);
            grab_all(&mut dups, 100);
            let with_page: Vec<Vec<u8>> = (0..4).map(|i| region(&dups, &quad(&cr, i % 2, i / 2))).collect();
            write_bmp(&format!("{out}\\a_transparency.bmp"), rw(&view), rh(&view), &region(&dups, &view));
            ctrl.SetIsVisible(false)?;
            pump(400);
            grab_all(&mut dups, 100);
            pump(100);
            grab_all(&mut dups, 100);
            let bare: Vec<Vec<u8>> = (0..4).map(|i| region(&dups, &quad(&cr, i % 2, i / 2))).collect();
            ctrl.SetIsVisible(true)?;
            pump(300);
            let green = with_page[0].chunks_exact(4).filter(|p| p[1] > 250 && p[0] < 5 && p[2] < 5).count();
            let clear_diff = diff(&with_page[1], &bare[1], 3);
            let clear_diff2 = diff(&with_page[3], &bare[3], 3);
            // half-transparent red over the material: red rises well above the material
            // but is not pure red, and green and blue do not rise
            let (mut ok, mut n) = (0usize, 0usize);
            for (p, q) in with_page[2].chunks_exact(4).zip(bare[2].chunks_exact(4)) {
                n += 1;
                if p[2] as i32 > q[2] as i32 + 40 && p[2] < 250 && p[1] <= q[1] + 3 && p[0] <= q[0] + 3 { ok += 1; }
            }
            let mid = with_page[2].len() / 8 * 4;
            log(&format!("half_red sample bgra with_page={:?} bare={:?}", &with_page[2][mid..mid + 4], &bare[2][mid..mid + 4]));
            log(&format!("RESULT transparency opaque_green={}/{} clear_top_right_changed={}/{} clear_bottom_right_changed={}/{} half_red_blended={}/{}",
                green, with_page[0].len() / 4, clear_diff, with_page[1].len() / 4, clear_diff2, with_page[3].len() / 4, ok, n));
        }

        // ---- B: the real panel ----
        set_offset(start_of(rest))?;
        let n0 = msg_count();
        let navs = st(|s| s.nav_done);
        let t_nav = Instant::now();
        wv.Navigate(w!("https://tt-panel.example/index.html"))?;
        let got_nav = wait_until(8000, || st(|s| s.nav_done) > navs);
        let nav_ms = t_nav.elapsed().as_millis();
        let got_height = wait_until(8000, || msgs_since(n0).iter().any(|m| m.contains("\"panel-height\"") && !m.contains("\"data\":0")));
        let height_ms = t_nav.elapsed().as_millis();
        pump(500); // monitors arrive, init flips after 333 ms
        let info = exec(&wv, "JSON.stringify({ h: (document.getElementById('panel')||{}).offsetHeight, w: innerWidth, dpr: devicePixelRatio, sliders: document.querySelectorAll('input.range').length })");
        if std::env::var("EXP5_DEBUG").is_ok() {
            for m in msgs_since(n0) { log(&format!("msg {}", &m[..m.len().min(300)])); }
            log(&format!("dom {}", exec(&wv, "JSON.stringify({ href: location.href, root: (document.getElementById('root')||{}).innerHTML?.slice(0,400), scripts: [...document.scripts].map(s => s.src), ttPost: typeof window.ttPost, ipc: typeof window.ipc, webview: typeof (window.chrome && window.chrome.webview) })")));
        }
        log(&format!("RESULT load navigation_completed={got_nav} nav_ms={nav_ms} first_height={got_height} height_ms={height_ms} page={info}"));
        let panel_h = info["h"].as_f64().unwrap_or(300.0);
        ch = ((panel_h as f32) * s).round() as i32;
        cw = px(356.0);
        rest = rest_of(cw);
        c.resize(cw, ch, s)?;
        set_bounds(rest, cw, ch)?;
        st(|x| { x.card = rest; x.card_size = (cw, ch); });
        set_offset(start_of(rest))?;
        pump(300);

        // enter animation with captures against the stand-in / next display
        let anim = compositor.CreateVector3KeyFrameAnimation()?;
        let st_off = start_of(rest);
        anim.InsertKeyFrame(0.0, Vector3 { X: st_off.0 as f32, Y: st_off.1 as f32, Z: 0.0 })?;
        let ease = compositor.CreateCubicBezierEasingFunction(Vector2 { X: 0.1, Y: 0.9 }, Vector2 { X: 0.2, Y: 1.0 })?;
        anim.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: rest.0 as f32, Y: rest.1 as f32, Z: 0.0 }, &ease)?;
        anim.SetDuration(TimeSpan { Duration: 1500 * 10_000 })?;
        c.panel.StartAnimation(&HSTRING::from("Offset"), &anim)?;
        let t0 = Instant::now();
        let mut worst_nb = 0usize;
        for i in 1..=8u64 {
            while t0.elapsed() < Duration::from_millis(i * 200) { pump(4); }
            grab_all(&mut dups, 20);
            if let (Some(r), Some(b)) = (&sentinel_rect, &base_nb) { worst_nb = worst_nb.max(diff(&region(&dups, r), b, 2)); }
            if i == 2 { write_bmp(&format!("{out}\\b_enter.bmp"), rw(&view), rh(&view), &region(&dups, &view)); }
        }
        pump(300);
        grab_all(&mut dups, 50);
        pump(100);
        grab_all(&mut dups, 50);
        write_bmp(&format!("{out}\\b_rest.bmp"), rw(&view), rh(&view), &region(&dups, &view));
        let mut wr = RECT::default();
        let _ = GetWindowRect(hwnd, &mut wr);
        log(&format!("RESULT clip next_display_changed={} window_moved={}", if sentinel_rect.is_some() { worst_nb as i64 } else { -1 },
            wr.left != win.left || wr.top != win.top || wr.right != win.right || wr.bottom != win.bottom));

        // positions of the panel's controls, in screen pixels
        let layout_js = "JSON.stringify((() => { const r = e => { if(!e) return null; const b = e.getBoundingClientRect(); return [b.left,b.top,b.width,b.height] }; return { ranges: [...document.querySelectorAll('input.range')].map(e => ({ r: r(e), v: +e.value })), nums: [...document.querySelectorAll('input.val')].map(e => ({ r: r(e), v: +e.value })), items: [...document.querySelectorAll('.monitor-item')].map(r), title: r(document.querySelector('.titlebar .title')), w: innerWidth, dpr: devicePixelRatio, focus: document.hasFocus(), active: document.activeElement ? (document.activeElement.className || document.activeElement.tagName) : null } })())";
        let lay = exec(&wv, layout_js);
        log(&format!("layout {lay}"));
        let cr = card_screen(rest, cw, ch);
        let to_screen = |r: &Value, fx: f64, fy: f64| -> (i32, i32) {
            let a = r.as_array().cloned().unwrap_or_default();
            let g = |i: usize| a.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0);
            ((cr.left as f64 + (g(0) + g(2) * fx) * s as f64).round() as i32, (cr.top as f64 + (g(1) + g(3) * fy) * s as f64).round() as i32)
        };
        let value = |which: &str, i: usize| -> f64 { exec(&wv, &format!("+document.querySelectorAll('{which}')[{i}].value")).as_f64().unwrap_or(-1.0) };
        let brightness_msgs = |n: usize| -> Vec<String> { msgs_since(n).into_iter().filter(|m| m.contains("update-brightness")).collect() };
        let mut saved_cursor = POINT::default();
        let _ = GetCursorPos(&mut saved_cursor);

        // T1 activation by a click on the title
        let acts0 = st(|s| s.activations.len());
        let title = to_screen(&lay["title"], 0.5, 0.5);
        click_at(title.0, title.1);
        pump(200);
        let fg = GetForegroundWindow();
        let mut gti = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let _ = GetGUIThreadInfo(0, &mut gti);
        let mut cls = [0u16; 128];
        let n = GetClassNameW(gti.hwndFocus, &mut cls);
        let mut focus_pid = 0u32;
        GetWindowThreadProcessId(gti.hwndFocus, Some(&mut focus_pid));
        let focus_parent_is_flyout = gti.hwndFocus == hwnd || GetAncestor(gti.hwndFocus, GA_ROOT) == hwnd;
        let has_focus = exec(&wv, "document.hasFocus()");
        log(&format!("RESULT activation foreground_is_flyout={} focus_window_class={} focus_in_flyout_tree={} focus_pid_is_ours={} page_hasFocus={} activations={:?}",
            fg == hwnd, String::from_utf16_lossy(&cls[..n as usize]), focus_parent_is_flyout, focus_pid == std::process::id(), has_focus, st(|s| s.activations[acts0..].to_vec())));
        let is_fg = || GetForegroundWindow() == hwnd;

        // T2 cursor over the number box, then over the title
        let num0 = to_screen(&lay["nums"][0]["r"], 0.5, 0.5);
        let ibeam = LoadCursorW(None, IDC_IBEAM)?;
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        let screen_is = |c: HCURSOR| { let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() }; let _ = GetCursorInfo(&mut ci); ci.hCursor == c };
        let tc = Instant::now();
        move_to(num0.0, num0.1);
        let screen_ibeam = wait_until(1500, || screen_is(ibeam));
        let ibeam_ms = tc.elapsed().as_millis();
        let _ = GetCursorInfo(&mut ci);
        let id_text = st(|s| s.cursor_id);
        {
            let under = WindowFromPoint(POINT { x: num0.0, y: num0.1 });
            let mut cls = [0u16; 128];
            let n = GetClassNameW(under, &mut cls);
            let mut pid = 0u32;
            GetWindowThreadProcessId(under, Some(&mut pid));
            let mut wr2 = RECT::default();
            let _ = GetWindowRect(under, &mut wr2);
            log(&format!("cursor debug screen={:?} ibeam={:?} arrow={:?} ours={:?} flags={:?} under_class={} under_rect={} under_is_flyout={} under_pid_ours={}",
                ci.hCursor.0, ibeam.0, arrow.0, st(|s| s.cursor.0), ci.flags, String::from_utf16_lossy(&cls[..n as usize]), rs(&wr2), under == hwnd, pid == std::process::id()));
        }
        let tc = Instant::now();
        move_to(title.0, title.1);
        let screen_arrow = wait_until(1500, || screen_is(arrow));
        let starting = LoadCursorW(None, IDC_APPSTARTING)?;
        log(&format!("cursor note screen_is_app_starting={} screen_is_ibeam={} screen_is_arrow={}", screen_is(starting), screen_is(ibeam), screen_is(arrow)));
        log(&format!("RESULT cursor over_text_box_cursor_id={id_text} (ibeam=32513) screen_shows_ibeam={screen_ibeam} within_ms={ibeam_ms} over_title_cursor_id={} screen_shows_arrow={screen_arrow} within_ms={}",
            st(|s| s.cursor_id), tc.elapsed().as_millis()));

        // T3 mouse drag on slider 1 to about 20
        let m0 = msg_count();
        let fwd0 = st(|s| s.mouse_fwd);
        let r0 = &lay["ranges"][0]["r"];
        let v0 = lay["ranges"][0]["v"].as_f64().unwrap_or(0.0);
        drag(to_screen(r0, v0 / 100.0, 0.5), to_screen(r0, 0.2, 0.5), 12);
        pump(300);
        let v_after = value("input.range", 0);
        let bm = brightness_msgs(m0);
        log(&format!("RESULT mouse slider1 before={v0} after={v_after} (want about 20) update_brightness_msgs={} last={} mouse_msgs_forwarded={}",
            bm.len(), bm.last().cloned().unwrap_or_default(), st(|s| s.mouse_fwd) - fwd0));

        // T4 wheel over display 2's row: 3 notches down
        let item1 = to_screen(&lay["items"][1], 0.3, 0.3);
        move_to(item1.0, item1.1);
        let w0 = value("input.range", 1);
        let m0 = msg_count();
        let wf0 = st(|s| s.wheel_fwd);
        for _ in 0..3 { send(&[mouse(MOUSEEVENTF_WHEEL, -120)]); pump(120); }
        pump(300);
        let w1 = value("input.range", 1);
        let wheel_events = msgs_since(m0).iter().filter(|m| m.contains("\"wheel\"")).count();
        log(&format!("RESULT wheel slider2 before={w0} after={w1} (want before-3) page_wheel_events={wheel_events} wheel_msgs_reaching_host={}", st(|s| s.wheel_fwd) - wf0));

        // T5 keyboard: number box of display 1
        click_at(num0.0, num0.1);
        pump(150);
        if is_fg() {
            let m0 = msg_count();
            send(&[key(VK_CONTROL, false), key(VK_A, false), key(VK_A, true), key(VK_CONTROL, true)]);
            pump(80);
            tap_key(VK_4);
            tap_key(VK_2);
            pump(250);
            let typed = value("input.range", 0);
            tap_key(VK_UP);
            pump(250);
            let up = value("input.range", 0);
            let keys = msgs_since(m0).iter().filter(|m| m.contains("keydown")).count();
            let bm = brightness_msgs(m0);
            log(&format!("RESULT keyboard typed_42_level={typed} after_arrow_up={up} page_keydowns={keys} update_brightness_msgs={} last={}",
                bm.len(), bm.last().cloned().unwrap_or_default()));
            // arrow keys on the brightness slider itself (how keyboard and screen-reader users move it)
            let _ = exec(&wv, "document.querySelectorAll('input.range')[1].focus()");
            pump(100);
            let k0 = value("input.range", 1);
            let m0 = msg_count();
            if is_fg() { tap_key(VK_RIGHT); tap_key(VK_RIGHT); }
            pump(250);
            let k1 = value("input.range", 1);
            let bm = brightness_msgs(m0);
            log(&format!("RESULT keyboard_slider2 before={k0} after_two_right_arrows={k1} update_brightness_msgs={} last={}", bm.len(), bm.last().cloned().unwrap_or_default()));
            let a0 = st(|s| s.accel.len());
            let m0 = msg_count();
            if is_fg() { tap_key(VK_ESCAPE); }
            pump(200);
            let esc_page = msgs_since(m0).iter().any(|m| m.contains("Escape"));
            log(&format!("RESULT esc host_accelerator_events={:?} page_saw_escape={esc_page} still_foreground={}", st(|s| s.accel[a0..].to_vec()), is_fg()));
        } else {
            log("RESULT keyboard skipped: flyout is not the foreground window, so typing could go to another app");
        }

        // T6 touch drag on slider 2 to about 90
        let lay2 = exec(&wv, layout_js);
        let r1 = &lay2["ranges"][1]["r"];
        let tv0 = lay2["ranges"][1]["v"].as_f64().unwrap_or(0.0);
        let init_ok = InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE).is_ok();
        let m0 = msg_count();
        let pf0 = st(|s| s.pointer_fwd);
        let injected = init_ok && touch_drag(to_screen(r1, tv0 / 100.0, 0.5), to_screen(r1, 0.9, 0.5), 12);
        pump(300);
        let tv1 = value("input.range", 1);
        let touch_down = msgs_since(m0).iter().any(|m| m.contains("\"pointerType\":\"touch\""));
        log(&format!("RESULT touch init={init_ok} injected={injected} slider2 before={tv0} after={tv1} (want about 90) page_saw_touch_pointer={touch_down} pointer_msgs_forwarded={} errors={}",
            st(|s| s.pointer_fwd) - pf0, st(|s| s.pointer_err)));

        // T7 accessibility tree from another thread (as a screen reader would, out of our UI thread)
        let go0 = st(|s| s.getobject);
        let hwnd_raw = hwnd.0 as isize;
        let uia = std::thread::spawn(move || -> String {
            let r = (|| -> Result<String> {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                let el = auto.ElementFromHandle(HWND(hwnd_raw as *mut _))?;
                let cond = auto.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_SliderControlTypeId.0))?;
                let found = el.FindAll(TreeScope_Descendants, &cond)?;
                let n = found.Length()?;
                let mut out = format!("sliders={n}");
                if n > 0 {
                    let first = found.GetElement(0)?;
                    let br = first.CurrentBoundingRectangle()?;
                    out += &format!(" slider1_bounds={}", rs(&br));
                    let rv: IUIAutomationRangeValuePattern = first.GetCurrentPatternAs(UIA_RangeValuePatternId)?;
                    out += &format!(" slider1_value={}", rv.CurrentValue()?);
                    match rv.SetValue(25.0) { Ok(()) => out += " set_25=ok", Err(e) => out += &format!(" set_25_error={:?}", e.code()) }
                }
                let any = auto.CreateTrueCondition()?;
                out += &format!(" all_descendants={}", el.FindAll(TreeScope_Descendants, &any)?.Length()?);
                Ok(out)
            })();
            r.unwrap_or_else(|e| format!("error {:?} {}", e.code(), e.message()))
        });
        let m0 = msg_count();
        while !uia.is_finished() { pump(10); }
        let uia_out = uia.join().unwrap_or_default();
        pump(400);
        let after_uia = value("input.range", 0);
        let lay3 = exec(&wv, layout_js);
        let exp = { let a = to_screen(&lay3["ranges"][0]["r"], 0.0, 0.0); let b = to_screen(&lay3["ranges"][0]["r"], 1.0, 1.0); RECT { left: a.0, top: a.1, right: b.0, bottom: b.1 } };
        let page_inputs = msgs_since(m0).iter().filter(|m| m.contains("\"input\"")).count();
        log(&format!("RESULT uia {uia_out} expected_slider1_bounds={} slider1_after_set={after_uia} page_input_events={page_inputs} update_brightness_msgs={} wm_getobject_calls={}",
            rs(&exp), brightness_msgs(m0).len(), st(|s| s.getobject) - go0));

        // T8 DPI change: the host sets a new rasterization scale, as it would on WM_DPICHANGED
        let m0 = msg_count();
        let other_scale = if s > 1.2 { 1.0 } else { 1.5 };
        ctrl3.SetRasterizationScale(other_scale)?;
        pump(500);
        let at1 = exec(&wv, "JSON.stringify({ w: innerWidth, dpr: devicePixelRatio })");
        ctrl3.SetRasterizationScale(s as f64)?;
        pump(500);
        let back = exec(&wv, "JSON.stringify({ w: innerWidth, dpr: devicePixelRatio })");
        log(&format!("RESULT dpi at_scale_{other_scale}={at1} back_at_{s}={back} resize_events={}", msgs_since(m0).iter().filter(|m| m.contains("resize")).count()));

        // T9 deactivation: click the other window
        let acts0 = st(|s| s.activations.len());
        let m0 = msg_count();
        click_at((other_rect.left + other_rect.right) / 2, (other_rect.top + other_rect.bottom) / 2);
        pump(300);
        let blur = msgs_since(m0).iter().any(|m| m.contains("window-blur"));
        log(&format!("RESULT deactivate activations={:?} page_window_blur={blur} foreground_is_other={}", st(|s| s.activations[acts0..].to_vec()), GetForegroundWindow() == other));
        let _ = SetCursorPos(saved_cursor.x, saved_cursor.y);

        // exit animation
        let anim = compositor.CreateVector3KeyFrameAnimation()?;
        anim.InsertKeyFrame(0.0, Vector3 { X: rest.0 as f32, Y: rest.1 as f32, Z: 0.0 })?;
        anim.InsertKeyFrame(1.0, Vector3 { X: st_off.0 as f32, Y: st_off.1 as f32, Z: 0.0 })?;
        anim.SetDuration(TimeSpan { Duration: 600 * 10_000 })?;
        c.panel.StartAnimation(&HSTRING::from("Offset"), &anim)?;
        let t1 = Instant::now();
        let mut worst_nb_out = 0usize;
        while t1.elapsed() < Duration::from_millis(700) {
            pump(60);
            grab_all(&mut dups, 10);
            if let (Some(r), Some(b)) = (&sentinel_rect, &base_nb) { worst_nb_out = worst_nb_out.max(diff(&region(&dups, r), b, 2)); }
        }
        log(&format!("RESULT exit next_display_changed={}", if sentinel_rect.is_some() { worst_nb_out as i64 } else { -1 }));
        log("RESULT ime not_tested (needs a person with an IME, e.g. Japanese)");
        let errs: Vec<String> = st(|s| s.msgs.iter().filter(|m| m.contains("page-error")).cloned().collect());
        log(&format!("RESULT page_errors={}", errs.len()));

        let _ = ctrl.Close();
        st(|x| { x.comp = None; x.ctrl = None; });
        let _ = DestroyWindow(hwnd);
        let _ = DestroyWindow(other);
        if let Some(h) = sentinel { let _ = DestroyWindow(h); }
        let _ = DestroyWindow(stripes);
        pump(200);
    }
    Ok(())
}
