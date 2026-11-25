// Experiment 6: showing, hiding and dismissing the flyout, driven by real input.
//
// A stand-in flyout (the composition card from experiment 1, without the page) with
// a real tray icon and a global hotkey (Ctrl+Alt+Shift+F12), following the show and
// hide rules in RUST_REWRITE_PLAN.md section 7.3:
//   show   - position, card below the clip edge, uncloak, take foreground, slide in
//   hide   - on deactivation, Esc, a second tray click or the hotkey: slide out, then
//            cloak and hide; ignore open requests for 300 ms after a hide starts
//   TaskbarCreated (Explorer restarted) - add the tray icon again
//
// A driver thread runs scripted cycles with real mouse and keyboard input and checks,
// after each, that the flyout is in the expected state and was not shown twice.
//
// usage: flyout-exp6 [cycles] [--restart-explorer]
//   --restart-explorer also restarts the taskbar's Explorer process once mid-run. The
//   taskbar disappears for about 20 seconds. File Explorer windows survive only when
//   they run in a separate process ("Launch folder windows in a separate process").
#![allow(non_snake_case, clippy::all)]
use std::cell::RefCell;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::*;
use windows::core::Result;
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Color;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

fn log(s: &str) { println!("{s}"); let _ = std::io::stdout().flush(); }
fn rw(r: &RECT) -> i32 { r.right - r.left }
fn rh(r: &RECT) -> i32 { r.bottom - r.top }
fn rs(r: &RECT) -> String { format!("[{},{} {}x{}]", r.left, r.top, rw(r), rh(r)) }

const WM_TRAY: u32 = WM_APP + 1;
const WM_ANIM_DONE: u32 = WM_APP + 2;
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const HOTKEY_ID: i32 = 1;
const DEBOUNCE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, PartialEq, Debug)]
enum State { Hidden, Showing, Shown, Hiding }

// What the driver thread can see
#[derive(Default)]
struct Shared {
    state: u8, // 0 hidden, 1 showing, 2 shown, 3 hiding
    shows: u32,
    hides: u32,
    ignored_open: u32,
    foreground_refused: u32,
    tray_readded: u32,
    events: Vec<String>,
}

struct App {
    hwnd: HWND,
    compositor: Compositor,
    _target: windows::UI::Composition::Desktop::DesktopWindowTarget,
    panel: ContainerVisual,
    state: State,
    gen: u64,
    last_hide_start: Option<Instant>,
    t0: Instant,
    rest: (f32, f32),
    start: (f32, f32),
    shared: Arc<Mutex<Shared>>,
    taskbar_created: u32,
}

thread_local! { static APP: RefCell<Option<App>> = RefCell::new(None); }
// Win32 calls such as ShowWindow and SetForegroundWindow send messages back into the
// window procedure before they return (hiding the active window sends WM_ACTIVATE).
// When that happens the app state is already in use, so the message is posted again
// and handled once the current step has finished. Returns false when deferred.
const WM_DEFERRED: u32 = WM_APP + 3;
fn with_app(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, f: impl FnOnce(&mut App)) -> bool {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut g) => { if let Some(app) = g.as_mut() { f(app); } true }
        Err(_) => {
            // WM_ACTIVATE cannot simply be re-posted; carry it as a private message
            let (m, w) = if msg == WM_ACTIVATE { (WM_DEFERRED, wp) } else { (msg, wp) };
            unsafe { let _ = PostMessageW(Some(hwnd), m, w, lp); }
            DEFERRED.with(|d| *d.borrow_mut() += 1);
            false
        }
    })
}
thread_local! { static DEFERRED: RefCell<u32> = RefCell::new(0); }

impl App {
    fn publish(&self, ev: &str) {
        let mut s = self.shared.lock().unwrap();
        s.state = match self.state { State::Hidden => 0, State::Showing => 1, State::Shown => 2, State::Hiding => 3 };
        if !ev.is_empty() { s.events.push(format!("{:>7.0}ms {ev}", self.t0.elapsed().as_secs_f64() * 1000.0)); }
    }

    fn slide(&mut self, to: (f32, f32), ms: i64, from_current: bool, from: (f32, f32)) {
        self.gen += 1;
        let gen = self.gen;
        let hwnd = self.hwnd.0 as isize;
        let c = &self.compositor;
        let r = (|| -> Result<()> {
            let a = c.CreateVector3KeyFrameAnimation()?;
            if from_current {
                a.InsertExpressionKeyFrame(0.0, &HSTRING::from("this.StartingValue"))?;
            } else {
                a.InsertKeyFrame(0.0, Vector3 { X: from.0, Y: from.1, Z: 0.0 })?;
            }
            let ease = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.1, Y: 0.9 }, Vector2 { X: 0.2, Y: 1.0 })?;
            a.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: to.0, Y: to.1, Z: 0.0 }, &ease)?;
            a.SetDuration(TimeSpan { Duration: ms * 10_000 })?;
            let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
            self.panel.StartAnimation(&HSTRING::from("Offset"), &a)?;
            batch.End()?;
            batch.Completed(&TypedEventHandler::new(move |_, _| {
                unsafe { let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_ANIM_DONE, WPARAM(gen as usize), LPARAM(0)); }
                Ok(())
            }))?;
            Ok(())
        })();
        if let Err(e) = r { log(&format!("animation error {:?}", e.code())); }
    }

    fn show(&mut self, why: &str) {
        match self.state {
            State::Hidden => {}
            _ => { self.publish(&format!("show({why}) ignored: state {:?}", self.state)); return; }
        }
        if let Some(t) = self.last_hide_start {
            if t.elapsed() < DEBOUNCE {
                self.shared.lock().unwrap().ignored_open += 1;
                self.publish(&format!("show({why}) ignored: {} ms after a hide started", t.elapsed().as_millis()));
                return;
            }
        }
        unsafe {
            let _ = self.panel.SetOffset(Vector3 { X: self.start.0, Y: self.start.1, Z: 0.0 });
            let off: i32 = 0;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CLOAK, &off as *const _ as _, 4);
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            if !SetForegroundWindow(self.hwnd).as_bool() || GetForegroundWindow() != self.hwnd {
                self.shared.lock().unwrap().foreground_refused += 1;
                self.publish(&format!("show({why}): foreground refused"));
            }
        }
        self.state = State::Showing;
        self.shared.lock().unwrap().shows += 1;
        self.publish(&format!("show({why})"));
        self.slide(self.rest, 267, false, self.start);
    }

    fn hide(&mut self, why: &str) {
        match self.state {
            State::Showing | State::Shown => {}
            _ => { self.publish(&format!("hide({why}) ignored: state {:?}", self.state)); return; }
        }
        self.state = State::Hiding;
        self.last_hide_start = Some(Instant::now());
        self.shared.lock().unwrap().hides += 1;
        self.publish(&format!("hide({why})"));
        self.slide(self.start, 200, true, (0.0, 0.0));
    }

    fn toggle(&mut self, why: &str) {
        match self.state {
            State::Hidden => self.show(why),
            State::Showing | State::Shown => self.hide(why),
            State::Hiding => self.publish(&format!("toggle({why}) ignored: already hiding")),
        }
    }

    fn anim_done(&mut self, gen: u64) {
        if gen != self.gen { return; } // an interrupted animation
        match self.state {
            State::Showing => { self.state = State::Shown; self.publish("shown"); }
            State::Hiding => {
                unsafe {
                    let on: i32 = 1;
                    let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CLOAK, &on as *const _ as _, 4);
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.state = State::Hidden;
                self.publish("hidden");
            }
            _ => {}
        }
    }
}

fn add_tray(hwnd: HWND) -> bool {
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd, uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY,
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            ..Default::default()
        };
        let tip: Vec<u16> = "flyout-exp6".encode_utf16().collect();
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        // NIM_ADD fails if the icon is still there (TaskbarCreated without a real restart,
        // e.g. after a DPI change); then update it instead
        let ok = Shell_NotifyIconW(NIM_ADD, &nid).as_bool() || Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool();
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        ok
    }
}
fn remove_tray(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}
fn tray_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let id = NOTIFYICONIDENTIFIER { cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: hwnd, uID: 1, ..Default::default() };
        Shell_NotifyIconGetRect(&id).ok()
    }
}

static mut TASKBAR_CREATED: u32 = 0;

extern "system" fn fly_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == TASKBAR_CREATED && msg != 0 {
            let ok = add_tray(hwnd);
            with_app(hwnd, msg, wp, lp, |a| { a.taskbar_created += 1; a.shared.lock().unwrap().tray_readded += ok as u32; a.publish(&format!("TaskbarCreated: tray icon added again ok={ok}")); });
            return LRESULT(0);
        }
        match msg {
            WM_TRAY => {
                let ev = (lp.0 & 0xFFFF) as u32;
                if ev == NIN_SELECT || ev == NIN_KEYSELECT { with_app(hwnd, msg, wp, lp, |a| a.toggle("tray")); }
                return LRESULT(0);
            }
            WM_HOTKEY => { with_app(hwnd, msg, wp, lp, |a| a.toggle("hotkey")); return LRESULT(0); }
            WM_ANIM_DONE => { with_app(hwnd, msg, wp, lp, |a| a.anim_done(wp.0 as u64)); return LRESULT(0); }
            WM_ACTIVATE | WM_DEFERRED => {
                if (wp.0 & 0xFFFF) == 0 { with_app(hwnd, msg, wp, lp, |a| a.hide("deactivated")); }
                if msg == WM_DEFERRED { return LRESULT(0); }
            }
            WM_KEYDOWN => {
                if wp.0 as u16 == VK_ESCAPE.0 { with_app(hwnd, msg, wp, lp, |a| a.hide("esc")); return LRESULT(0); }
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_ACTIVATE as isize),
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
extern "system" fn plain_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

// ---------- driver (runs on its own thread, uses real input) ----------
fn send(i: &[INPUT]) { unsafe { SendInput(i, std::mem::size_of::<INPUT>() as i32); } }
fn mouse(f: MOUSE_EVENT_FLAGS) -> INPUT { INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: f, time: 0, dwExtraInfo: 0 } } } }
fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } } }
}
fn sleep(ms: u64) { std::thread::sleep(Duration::from_millis(ms)); }
fn click(p: (i32, i32)) { unsafe { let _ = SetCursorPos(p.0, p.1); } sleep(30); send(&[mouse(MOUSEEVENTF_LEFTDOWN)]); sleep(40); send(&[mouse(MOUSEEVENTF_LEFTUP)]); }
fn hotkey() { send(&[key(VK_CONTROL, false), key(VK_MENU, false), key(VK_SHIFT, false), key(VK_F12, false), key(VK_F12, true), key(VK_SHIFT, true), key(VK_MENU, true), key(VK_CONTROL, true)]); }
fn esc() { send(&[key(VK_ESCAPE, false), key(VK_ESCAPE, true)]); }

struct Driver { shared: Arc<Mutex<Shared>>, fly: isize, tray: (i32, i32), inside: (i32, i32), other: (i32, i32) }
impl Driver {
    fn state(&self) -> u8 { self.shared.lock().unwrap().state }
    fn wait_state(&self, want: u8, ms: u64) -> Option<u128> {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) { if self.state() == want { return Some(t.elapsed().as_millis()); } sleep(5); }
        None
    }
    fn counts(&self) -> (u32, u32) { let s = self.shared.lock().unwrap(); (s.shows, s.hides) }
    fn window_check(&self) -> String {
        unsafe {
            let h = HWND(self.fly as *mut _);
            let visible = IsWindowVisible(h).as_bool();
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            let fg = GetForegroundWindow() == h;
            match self.state() {
                0 if visible || cloaked == 0 => format!("hidden but visible={visible} cloaked={cloaked}"),
                2 if !visible || cloaked != 0 => format!("shown but visible={visible} cloaked={cloaked}"),
                2 if !fg => "shown but not the foreground window".into(),
                _ => String::new(),
            }
        }
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let cycles: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(200);
    let restart_explorer = args.iter().any(|a| a == "--restart-explorer");
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        TASKBAR_CREATED = RegisterWindowMessageW(w!("TaskbarCreated"));
        let hinst = GetModuleHandleW(None)?;
        let arrow = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(fly_proc), hInstance: hinst.into(), lpszClassName: w!("Exp6Fly"), hCursor: arrow, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(plain_proc), hInstance: hinst.into(), lpszClassName: w!("Exp6Other"), hCursor: arrow, hbrBackground: CreateSolidBrush(COLORREF(0x00505050)), ..Default::default() });

        // geometry: bottom-right of the primary work area, as Quick Settings
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hmon, &mut mi);
        let work = mi.rcWork;
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let s = dx as f32 / 96.0;
        let px = |d: f32| (d * s).round() as i32;
        let (ww, wh) = (px(380.0), px(340.0));
        let win = RECT { left: work.right - ww, top: work.bottom - wh, right: work.right, bottom: work.bottom };
        let (cw, ch) = (px(356.0), px(300.0));
        let rest = ((ww - cw - px(12.0)) as f32, (wh - ch - px(12.0)) as f32);
        let start = (rest.0, (wh + px(8.0)) as f32);
        log(&format!("work area {} flyout window {}", rs(&work), rs(&win)));

        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP, w!("Exp6Fly"), w!("exp6 flyout"), WS_POPUP,
            win.left, win.top, ww, wh, None, None, Some(hinst.into()), None)?;
        let (corner, none, on): (i32, u32, i32) = (1, 0xFFFFFFFE, 1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(33), &corner as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(34), &none as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &on as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &on as *const _ as _, 4);

        let _dq = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
        let compositor = Compositor::new()?;
        let target = compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)?;
        let root = compositor.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let size = Vector2 { X: cw as f32, Y: ch as f32 };
        let panel = compositor.CreateContainerVisual()?;
        panel.SetSize(size)?;
        let card = compositor.CreateSpriteVisual()?;
        card.SetSize(size)?;
        card.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
        let tint = compositor.CreateSpriteVisual()?;
        tint.SetSize(size)?;
        tint.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 200, R: 42, G: 42, B: 42 })?)?;
        let geom = compositor.CreateRoundedRectangleGeometry()?;
        geom.SetSize(size)?;
        geom.SetCornerRadius(Vector2 { X: 8.0 * s, Y: 8.0 * s })?;
        panel.SetClip(&compositor.CreateGeometricClipWithGeometry(&geom)?)?;
        panel.Children()?.InsertAtTop(&card)?;
        panel.Children()?.InsertAtTop(&tint)?;
        root.Children()?.InsertAtTop(&panel)?;
        panel.SetOffset(Vector3 { X: start.0, Y: start.1, Z: 0.0 })?;

        let tray_ok = add_tray(hwnd);
        let hk_ok = RegisterHotKey(Some(hwnd), HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_F12.0 as u32).is_ok();
        let other = CreateWindowExW(WINDOW_EX_STYLE(0), w!("Exp6Other"), w!("exp6 other app"), WS_POPUP | WS_BORDER | WS_VISIBLE,
            work.left + px(60.0), work.top + px(60.0), px(280.0), px(160.0), None, None, Some(hinst.into()), None)?;

        let shared = Arc::new(Mutex::new(Shared::default()));
        APP.with(|a| *a.borrow_mut() = Some(App {
            hwnd, compositor: compositor.clone(), _target: target, panel: panel.clone(), state: State::Hidden, gen: 0,
            last_hide_start: None, t0: Instant::now(), rest, start, shared: shared.clone(), taskbar_created: 0,
        }));

        // let Explorer place the icon
        let mut msg = MSG::default();
        let pump = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            let mut msg = MSG::default();
            loop {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
                let now = Instant::now();
                if now >= end { break; }
                MsgWaitForMultipleObjects(None, false, ((end - now).as_millis() as u32).max(1), QS_ALLINPUT);
            }
        };
        pump(800);
        let tr = tray_rect(hwnd);
        log(&format!("tray_icon_added={tray_ok} hotkey_registered={hk_ok} tray_icon_rect={}", tr.as_ref().map(rs).unwrap_or("unknown".into())));
        let tray_visible = tr.map(|r| r.top >= work.bottom && rw(&r) > 0 && rw(&r) < 100).unwrap_or(false);
        if !tray_visible {
            log("RESULT tray icon is not on the taskbar (probably in the hidden-icons overflow); stopping");
            remove_tray(hwnd);
            return Ok(());
        }
        let tr = tr.unwrap();
        let mut saved = POINT::default();
        let _ = GetCursorPos(&mut saved);

        let drv = Driver {
            shared: shared.clone(), fly: hwnd.0 as isize,
            tray: ((tr.left + tr.right) / 2, (tr.top + tr.bottom) / 2),
            inside: (win.left + rest.0 as i32 + cw / 2, win.top + rest.1 as i32 + ch / 2),
            other: (work.left + px(200.0), work.top + px(140.0)),
        };
        let fly_raw = hwnd.0 as isize;
        let driver = std::thread::spawn(move || -> Vec<String> {
            let scenarios = ["tray-open/click-away", "tray-open/esc", "tray-open/tray-close", "hotkey-open/hotkey-close",
                             "hotkey-open/click-inside/click-away", "tray-double-click", "tray-open/hotkey-mid-slide", "taskbar-created/tray-open/esc"];
            let mut fails = Vec::new();
            let mut latencies: Vec<u128> = Vec::new();
            let mut per: Vec<(usize, usize)> = vec![(0, 0); scenarios.len()];
            let mut drv = drv;
            let mut restart_line: Option<String> = None;
            let mut after_restart = (0usize, 0usize);
            for c in 0..cycles {
                let k = c % scenarios.len();
                if restart_explorer && c == cycles / 2 {
                    // A real Explorer restart. Only the taskbar's process is stopped (folder
                    // windows in a separate Explorer process survive); Windows starts the shell
                    // again by itself (AutoRestartShell), which sends TaskbarCreated.
                    let readded0 = drv.shared.lock().unwrap().tray_readded;
                    let mut pid = 0u32;
                    unsafe {
                        if let Ok(tray_wnd) = FindWindowW(w!("Shell_TrayWnd"), None) { GetWindowThreadProcessId(tray_wnd, Some(&mut pid)); }
                    }
                    let t = Instant::now();
                    let killed = pid != 0 && std::process::Command::new("taskkill").args(["/f", "/pid", &pid.to_string()]).output().map(|o| o.status.success()).unwrap_or(false);
                    // wait for the new taskbar and for our icon to be added again
                    let mut back = None;
                    let mut readded = None;
                    while t.elapsed() < Duration::from_secs(20) {
                        let tb = unsafe { FindWindowW(w!("Shell_TrayWnd"), None).ok() };
                        let mut np = 0u32;
                        if let Some(h) = tb { unsafe { GetWindowThreadProcessId(h, Some(&mut np)); } }
                        if back.is_none() && np != 0 && np != pid { back = Some(t.elapsed().as_millis()); }
                        if readded.is_none() && drv.shared.lock().unwrap().tray_readded > readded0 { readded = Some(t.elapsed().as_millis()); }
                        if back.is_some() && readded.is_some() { break; }
                        sleep(50);
                    }
                    if back.is_none() {
                        // Windows does not restart a shell that was stopped on purpose (tested), so
                        // start it. Through WMI, not as our child: a child would inherit this test's
                        // output pipe and keep whatever started the test waiting for ever (tested).
                        let _ = std::process::Command::new("powershell").args(["-NoProfile", "-Command",
                            "Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='explorer.exe'} | Out-Null"])
                            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
                        sleep(5000);
                    }
                    sleep(2500); // let the taskbar finish laying out its icons
                    let new_rect = unsafe { tray_rect(HWND(fly_raw as *mut _)) };
                    if let Some(r) = new_rect { drv.tray = ((r.left + r.right) / 2, (r.top + r.bottom) / 2); }
                    let line = format!("RESULT explorer restart: shell_pid={pid} stopped={killed} taskbar_back_after_ms={:?} tray_icon_added_again_after_ms={:?} icon_rect_now={}",
                        back, readded, new_rect.as_ref().map(rs).unwrap_or("unknown".into()));
                    log(&line);
                    restart_line = Some(line);
                }
                let (s0, h0) = drv.counts();
                let mut err = String::new();
                let open_by_tray = |d: &Driver| -> Option<u128> { let t = Instant::now(); click(d.tray); d.wait_state(2, 1500).map(|_| t.elapsed().as_millis()) };
                match k {
                    0 => { match open_by_tray(&drv) { Some(l) => latencies.push(l), None => err = "did not open".into() }
                           click(drv.other); if drv.wait_state(0, 1500).is_none() { err += " did not close on click-away"; } }
                    1 => { if open_by_tray(&drv).is_none() { err = "did not open".into(); }
                           esc(); if drv.wait_state(0, 1500).is_none() { err += " did not close on Esc"; } }
                    2 => { if open_by_tray(&drv).is_none() { err = "did not open".into(); }
                           click(drv.tray); if drv.wait_state(0, 1500).is_none() { err += " did not close on second tray click"; }
                           sleep(500); if drv.state() != 0 { err += " reopened after the second tray click"; } }
                    3 => { hotkey(); if drv.wait_state(2, 1500).is_none() { err = "did not open by hotkey".into(); }
                           hotkey(); if drv.wait_state(0, 1500).is_none() { err += " did not close by hotkey"; } }
                    4 => { hotkey(); if drv.wait_state(2, 1500).is_none() { err = "did not open by hotkey".into(); }
                           click(drv.inside); sleep(300); if drv.state() != 2 { err += " closed on a click inside"; }
                           click(drv.other); if drv.wait_state(0, 1500).is_none() { err += " did not close on click-away"; } }
                    5 => { click(drv.tray); sleep(80); click(drv.tray);
                           if drv.wait_state(0, 2000).is_none() { err = "not hidden after a double click".into(); } }
                    6 => { click(drv.tray); sleep(100); hotkey(); if drv.wait_state(0, 1500).is_none() { err = "did not close by hotkey mid-slide".into(); } }
                    _ => { unsafe { let _ = PostMessageW(Some(HWND(fly_raw as *mut _)), TASKBAR_CREATED, WPARAM(0), LPARAM(0)); } sleep(300);
                           if open_by_tray(&drv).is_none() { err = "did not open after TaskbarCreated".into(); }
                           esc(); if drv.wait_state(0, 1500).is_none() { err += " did not close on Esc"; } }
                }
                sleep(450);
                let (s1, h1) = drv.counts();
                let shows = s1 - s0;
                if shows != 1 { err += &format!(" shown {shows} times"); }
                if h1 - h0 != shows { err += &format!(" hides {} != shows {shows}", h1 - h0); }
                if drv.state() != 0 { err += &format!(" ended in state {}", drv.state()); }
                let wc = drv.window_check();
                if !wc.is_empty() { err += &format!(" {wc}"); }
                per[k].0 += 1;
                if restart_line.is_some() { after_restart.0 += 1; if err.is_empty() { after_restart.1 += 1; } }
                if err.is_empty() { per[k].1 += 1; } else { fails.push(format!("cycle {c} {}: {}", scenarios[k], err.trim())); }
                sleep(150);
            }
            latencies.sort();
            let mut out = vec![];
            for (k, (n, ok)) in per.iter().enumerate() { out.push(format!("RESULT {:<38} {ok}/{n} clean", scenarios[k])); }
            if !latencies.is_empty() {
                out.push(format!("RESULT tray click to fully shown: median {} ms, max {} ms", latencies[latencies.len() / 2], latencies.last().unwrap()));
            }
            if let Some(l) = restart_line { out.push(l); out.push(format!("RESULT cycles after the Explorer restart: {}/{} clean", after_restart.1, after_restart.0)); }
            out.extend(fails.into_iter().take(30));
            out
        });

        while !driver.is_finished() {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
            MsgWaitForMultipleObjects(None, false, 20, QS_ALLINPUT);
        }
        let results = driver.join().unwrap_or_default();
        let _ = SetCursorPos(saved.x, saved.y);
        let sh = shared.lock().unwrap();
        log(&format!("RESULT totals: shows={} hides={} open_requests_ignored_by_debounce={} foreground_refused={} tray_icon_readded={} messages_deferred_for_reentry={}",
            sh.shows, sh.hides, sh.ignored_open, sh.foreground_refused, sh.tray_readded, DEFERRED.with(|d| *d.borrow())));
        for r in &results { log(r); }
        if std::env::var("EXP6_EVENTS").is_ok() { for e in sh.events.iter() { log(e); } }
        drop(sh);
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
        remove_tray(hwnd);
        let _ = DestroyWindow(other);
        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}
