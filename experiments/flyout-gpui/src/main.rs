// The Twinkle Tray flyout drawn by GPUI instead of WebView2, inside the acrylic
// card from the flyout experiments. Displays are made up; no monitor is touched.
//
// usage: flyout-gpui            open the flyout; it also gets a tray icon.
//                               Esc or a click elsewhere hides it, the tray icon or
//                               Ctrl+Alt+Shift+F11 brings it back, right-click quits.
//        flyout-gpui --test <outdir>
//                               scripted run that writes captures and RESULT lines. It
//                               sends messages to the test's window only: it never moves
//                               the pointer, types, or takes focus.
#![allow(clippy::too_many_arguments)]
mod capture;
mod card;
mod material;
mod panel;
mod test;

use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, point, px, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

use card::Phase;

pub const WM_ANIM_DONE: u32 = WM_APP + 1;
pub const WM_HIDE: u32 = WM_APP + 2;
pub const WM_SHOW: u32 = WM_APP + 3;
const WM_TRAY: u32 = WM_APP + 4;

pub static HELPER: AtomicIsize = AtomicIsize::new(0);
pub static FLYOUT: AtomicIsize = AtomicIsize::new(0);
pub static PHASE: AtomicU8 = AtomicU8::new(0);

thread_local! {
    static STATE: Cell<Phase> = const { Cell::new(Phase::Hidden) };
    static HIDE_STARTED: Cell<Option<Instant>> = const { Cell::new(None) };
    static TESTING: Cell<bool> = const { Cell::new(false) };
}

/// Sends the helper window a request; it runs after GPUI has finished with the current event.
pub fn post(msg: u32) {
    unsafe { PostMessageW(Some(HWND(HELPER.load(Ordering::SeqCst) as _)), msg, WPARAM(0), LPARAM(0)).ok(); }
}

fn set_state(phase: Phase) {
    STATE.set(phase);
    PHASE.store(phase as u8, Ordering::SeqCst);
}

fn show() {
    if STATE.get() != Phase::Hidden { return; }
    // The tray click that dismissed the flyout must not bring it back
    if HIDE_STARTED.get().is_some_and(|t| t.elapsed() < Duration::from_millis(300)) { return; }
    let hwnd = HWND(FLYOUT.load(Ordering::SeqCst) as _);
    set_state(Phase::Showing);
    unsafe {
        if TESTING.get() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
    }
    card::cloak(hwnd, false);
    card::slide_in();
}

fn hide() {
    if !matches!(STATE.get(), Phase::Showing | Phase::Shown) { return; }
    set_state(Phase::Hiding);
    HIDE_STARTED.set(Some(Instant::now()));
    card::slide_out();
}

fn slide_ended(generation: usize) {
    if !card::is_current(generation) { return; } // an interrupted slide
    match STATE.get() {
        Phase::Showing => set_state(Phase::Shown),
        Phase::Hiding => {
            let hwnd = HWND(FLYOUT.load(Ordering::SeqCst) as _);
            card::cloak(hwnd, true);
            unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
            set_state(Phase::Hidden);
        }
        _ => {}
    }
}

fn tray(hwnd: HWND, add: bool) {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP, uCallbackMessage: WM_TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(), ..Default::default()
        };
        for (to, from) in data.szTip.iter_mut().zip("GPUI flyout test".encode_utf16()) { *to = from; }
        let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &data);
    }
}

extern "system" fn helper_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let toggle = || if STATE.get() == Phase::Hidden { show() } else { hide() };
    match msg {
        WM_ANIM_DONE => slide_ended(wp.0),
        WM_SHOW => show(),
        WM_HIDE => hide(),
        WM_HOTKEY => toggle(),
        WM_TRAY if lp.0 as u32 == WM_LBUTTONUP => toggle(),
        WM_TRAY if lp.0 as u32 == WM_RBUTTONUP => { tray(hwnd, false); std::process::exit(0) }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn helper_window() -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(helper_proc), hInstance: instance.into(), lpszClassName: w!("GpuiFlyoutHelper"), ..Default::default() });
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("GpuiFlyoutHelper"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(instance.into()), None)?;
        HELPER.store(hwnd.0 as isize, Ordering::SeqCst);
        Ok(hwnd)
    }
}

fn theme() -> panel::Theme {
    let mut value = 0u32;
    let mut len = 4u32;
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut value as *mut _ as _), Some(&mut len));
    }
    let dark = match std::env::var("THEME").as_deref() { Ok("light") => false, Ok("dark") => true, _ => value == 0 };
    let accent = UISettings::new()
        .and_then(|s| s.GetColorValue(if dark { UIColorType::AccentLight2 } else { UIColorType::AccentDark1 }))
        .map(|c| u32::from_be_bytes([0, c.R, c.G, c.B]))
        .unwrap_or(0x60cdff);
    panel::Theme { dark, accent }
}

fn main() {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    let test_out = args.iter().position(|a| a == "--test").map(|i| args.get(i + 1).cloned().unwrap_or("shots".into()));
    unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    let _ = gpui_renderer_d3d11::SWAP_CHAIN_HOST.set(card::host_swap_chain);

    gpui_platform::application().run(move |cx| {
        let helper = helper_window().expect("helper window");
        TESTING.set(test_out.is_some());

        // Bottom right of the main display's work area
        let (work, scale) = unsafe {
            let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let (mut x, mut y) = (96, 96);
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            (info.rcWork, x as f32 / 96.0)
        };
        let (w, h) = (panel::CARD_WIDTH + 2.0 * panel::MARGIN, 330.0);
        let rect = RECT {
            left: work.right - (w * scale).round() as i32, top: work.bottom - (h * scale).round() as i32,
            right: work.right, bottom: work.bottom,
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(rect.left as f32 / scale), px(rect.top as f32 / scale)), size: size(px(w), px(h)),
            })),
            titlebar: None, focus: false, show: false, kind: WindowKind::PopUp,
            is_movable: false, is_resizable: false, is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            inactive_frame_interval: None,
            ..Default::default()
        };
        let theme = theme();
        let dark = theme.dark;
        cx.spawn(async move |cx| {
            let handle = cx.update(|cx| cx.open_window(options, move |window, cx| {
                let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window).unwrap().as_raw() else { unreachable!() };
                let hwnd = HWND(raw.hwnd.get() as _);
                FLYOUT.store(hwnd.0 as isize, Ordering::SeqCst);
                card::Card::attach(hwnd, helper, rect, scale, dark).expect("composition card");
                cx.new(|cx| panel::Panel::new(theme, window, cx))
            })).await.expect("window");
            println!("RESULT ready_to_show_ms={:.0}", started.elapsed().as_secs_f64() * 1000.0);
            match test_out {
                Some(out) => test::run(out, rect, scale, handle, cx).await,
                None => {
                    tray(helper, true);
                    unsafe { let _ = RegisterHotKey(Some(helper), 1, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_F11.0 as u32); }
                    post(WM_SHOW);
                }
            }
        }).detach();
    });
}
