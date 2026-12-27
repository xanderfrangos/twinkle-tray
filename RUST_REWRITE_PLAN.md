# Twinkle Tray: plan for a Rust rewrite

Based on v1.18.0-beta2 (commit `b29f744`), reviewed 2026-11-23.

Contents:

1. [Summary](#1-summary)
2. [What Twinkle Tray does today](#2-what-twinkle-tray-does-today)
3. [How it is built today](#3-how-it-is-built-today)
4. [Target architecture](#4-target-architecture)
5. [Porting the native modules](#5-porting-the-native-modules-srcmodules)
6. [Replacing the npm dependencies](#6-replacing-the-npm-dependencies)
7. [The flyout window](#7-the-flyout-window)
8. [Rewrite steps](#8-rewrite-steps)
9. [Additions that matter for a stable rebuild](#9-additions-that-matter-for-a-stable-rebuild)
10. [Behaviour that must not regress](#10-behaviour-that-must-not-regress)
11. [Existing bugs to decide on](#11-existing-bugs-to-decide-on)
12. [Risks and open questions](#12-risks-and-open-questions)
13. [Appendix: compatibility surfaces](#13-appendix-compatibility-surfaces)

---

## 1. Summary

The rewrite is planned as three swaps, each of which ships and can be rolled back on its own. It is not a single big-bang replacement.

| Swap | What changes | What stays |
|---|---|---|
| A | The C++ addons in `src/modules` become Rust crates. `node-ddcci` is also shipped to current users through a thin Node binding. | Electron app, `Monitors.js`, UI |
| B | `Monitors.js` and the four hardware modules become one Rust worker executable that speaks today's message protocol. | Electron main process, UI |
| C | The Electron main process becomes a Rust host (tray, hotkeys, settings, automation), and the React UI is redrawn in Rust with GPUI. | Settings files, identifiers and outside interfaces (section 13) |

Earlier drafts kept the React UI in WebView2 for swap C and left a Rust UI as an optional fourth swap. On 2026-12-24 the plan changed to a native Rust UI after the GPUI flyout experiment (section 4.5).

The main decisions, with reasons given in the sections named:

- **Keep the modules, port them to Rust.** Each module in `src/modules` becomes a crate of the same name and scope. Section 5 names an off-the-shelf alternative for each and says where it is the better choice (it is for two small pieces: WMI plumbing and the acrylic call).
- **Keep the monitor worker as a separate process.** DDC/CI calls can hang inside the graphics driver or take the process down. A thread cannot be cancelled in that state, a process can. The current code depends on this and the Rust version should too (section 4.2).
- **Redraw the UI in Rust with GPUI**, not React in WebView2. In the GPUI flyout experiment the panel was ready to show in about 0.2 s against 5.5 s for WebView2, used 61 MB in one process against 96 MB in six, and drew nothing while idle. It also removes WebView2 as a dependency and puts the whole app in one language. The cost is rewriting about 5,000 lines of JSX and SCSS, and depending on a young framework. Section 4.5 covers this.
- **Build the window shell directly on the `windows` crate, with GPUI drawing the windows**, not on Tauri. The flyout, raw input, power notifications, Store packaging and portable mode all need control that Tauri would have to be worked around to give (section 4.4).
- **The flyout is a window that never moves, with the backdrop and the slide drawn inside it.** That keeps it on one display and off the taskbar by construction, with real Acrylic or Mica. This is the research result in section 7. Six experiments have passed on this machine: the card never reached a real second display or the taskbar (experiment 1), the slide showed no skipped frames on 240 Hz and 60 Hz displays even with the app's main thread busy (experiment 3), a small effect graph matched the colour and grain of the real Quick Settings to within a few levels in dark and light mode (experiment 4), the real React panel ran inside the card in WebView2 (experiment 5), 200 scripted open-and-close cycles ended cleanly every time, including across a real Explorer restart (experiment 6), and a GPUI-drawn panel ran inside the same card with slide, drag, wheel, keys and the accessibility tree working (experiment 11). Five experiments are still open, and section 7 keeps two fallbacks.
- **Existing users must be able to update in place.** Settings files, monitor identifiers, the command line, the named pipe, the UDP protocol and the installer upgrade path are compatibility surfaces. They are listed in section 13 and tested in section 9.

**Where it stands (2026-12-24):** phase 1 is done and committed. The pure logic, the settings file and every message type are in Rust and checked against about 8,900 fixtures generated from the JavaScript; settings files from every era load and save exactly as the old app writes them. Phase 2 has started: the five hardware crates and the DDC/CI Node binding are written and give the same results as the C++ modules on a machine with three DDC/CI monitors. The binding is wired into the app behind a beta setting, off by default. Phase 3 has started: the monitor worker is ported to Rust, replays every recorded session of the JavaScript worker identically, and is wired into the app behind a second beta setting. Phase 4 is written: the rest of `electron.js` except its windows runs in a Rust host that is tested rule by rule against section 10 and survives a scripted soak, and runs headless on this machine. On 2026-12-24 the UI plan changed from React in WebView2 to GPUI (section 4.5), which reshapes phase 5 and removes phase 8. The CI workflow has not run on GitHub yet. Details in section 8.

---

## 2. What Twinkle Tray does today

### 2.1 Finding and controlling displays

- Detects displays through five sources and merges them into one list per display:
  - WMI (`WmiMonitorID`, `WmiMonitorBrightness`) for internal laptop panels.
  - Win32 display configuration (`QueryDisplayConfig`) for names, connectors and paths.
  - DDC/CI over the physical-monitor API for external monitors, with four validation modes: `fast`, `accurate` (reads the capabilities string), `no-validation` and `legacy`.
  - Apple Studio Display over USB.
  - HDR state and SDR white level per display.
- Brightness can be driven five ways, chosen per display:
  - a DDC/CI VCP code (0x10 by default, auto-detected alternatives such as 0x13 and 0x6B, or a user override);
  - the Windows "high-level" monitor brightness API;
  - WMI for the internal panel;
  - the Studio Display USB protocol;
  - a gamma ramp ("software" brightness), as a fallback or by choice.
- Other DDC/CI controls: contrast (0x12), volume (0x62), input source (0x60), power state (0xD6) and any custom VCP code.
- SDR brightness for HDR displays, optionally as the main slider.
- "Extend minimum brightness": below a breakpoint the hardware stays at 0 and a gamma ramp dims further.
- Turn displays off through the Windows monitor-off broadcast, DDC power state, or both.
- Per-display exclusions: hide a display, block all DDC/CI traffic to a display, skip re-applying brightness to a display.

### 2.2 The brightness pipeline

- Per-display min/max range ("normalization") with optional calibration points, applied both when writing and when reading back.
- Linked levels: one slider drives every display.
- Linked features: contrast or volume can follow brightness up to a chosen stop point.
- Writes are throttled per control, coalesced while a refresh is running, and protected from being overwritten by a stale read.
- Last known brightness per display is saved and re-applied at startup, after wake, after a hardware change and after idle.
- Stepped transitions between levels at five speeds.

### 2.3 Automation

- Time-of-day adjustments: fixed times or sun events (dawn, sunrise, noon, golden hour, sunset, dusk, night) from latitude and longitude, with offsets, per-display levels, and optional interpolation between events.
- Idle detection: dim to zero after a set time, optionally not while a fullscreen window is focused or media is playing; restore on return.
- Ambient light sensor: Windows sensors, Yoctopuce sensors, or a fake sensor for testing, mapped linearly from lux to brightness per display.
- App profiles: when a matching program has focus, apply brightness levels and an overlay mode; restore afterwards.
- Reactions to sleep, wake, lock, unlock, displays turning off, and display hot-plug.

### 2.4 Input

- Global hotkeys with a list of actions each: set, offset, cycle through values, turn displays off, refresh. Targets are brightness, SDR, contrast, volume, power state or any VCP code, on chosen displays or all.
- The keyboard's own brightness keys, read through raw HID input, with key-repeat handling.
- Scrolling over the tray icon changes brightness.
- A small on-screen overlay shows the new level after a hotkey, in Windows 10 and Windows 11 styles.

### 2.5 User interface

- **Flyout panel**: sliders per display, link toggle, turn-off button, settings button, feature sliders, input buttons, per-display power button, SDR slider, update banner. It matches Windows 10 or 11, light or dark, the accent colour, and the taskbar edge.
- **Overlay**: the same window in a compact mode.
- **Settings window**: General, Monitors, Features, Time, Hotkeys and profiles, Light sensor, Updates, and a hidden Debug page. Custom title bar, Mica on Windows 11 22H2 and later.
- **Intro window** on first run, with a short video.
- 38 languages, chosen from the system locale or by the user.
- Tray icon in three styles, light and dark, with the average brightness in the tooltip and a menu for pausing automation, applying profiles, refreshing and quitting.

### 2.6 Outside interfaces

- Command line: `--List`, `--MonitorNum`, `--MonitorID`, `--All`, `--Set`, `--Offset`, `--VCP`, `--Overlay`, `--Panel`, `--UseTime`. A second instance forwards these to the running one.
- A named pipe (`\\.\pipe\twinkle-tray\cmds`, always on) and an optional UDP server with a key, both taking JSON commands: `list`, `get`, `set`, `setvcp`, `checktime`, `refresh`.
- Update check against GitHub releases, with a beta branch, in-app download and install.
- Optional anonymous usage ping.
- Start with Windows (registry Run key, or a Store startup task).
- A diagnostics report and per-session log files.

### 2.7 Distribution

- NSIS installer (x64 and arm64), portable zip, and Microsoft Store packages (x64 and arm64) with the `Twinkle-Tray.exe` alias.
- Also installed through winget, Chocolatey and Scoop, which depend on the installer staying compatible.

---

## 3. How it is built today

| Part | Size | Role |
|---|---|---|
| `src/electron.js` | 6,650 lines | Main process: everything except hardware access and rendering |
| `src/Monitors.js` | 2,330 lines | Monitor worker, forked as a separate process |
| `src/components/*`, `src/css/*` | about 5,000 lines | React UI for the three windows |
| `src/*-preload.js` | 3 files | Glue between pages and the main process, with full Node access in the page |
| `src/modules/node-ddcci` | 1,440 lines C++ | DDC/CI and physical-monitor handles |
| `src/modules/win32-displayconfig` | 930 C++ and 680 JS | Display configuration, change events, refresh rate |
| `src/modules/wmi-bridge` | 415 lines C++ | WMI brightness for internal panels |
| `src/modules/windows-hdr` | 255 lines C++ | HDR state and SDR white level |
| `src/modules/tt-windows-utils` | 990 lines C++ in 7 files | Gamma ramps, brightness keys, power events, media status, startup task, window material, window helpers |
| `src/modules/acrylic` | 110 lines C++ | Acrylic blur for Windows 10 |
| `src/modules/windows-ambient-sensor` | 270 lines C++ | Windows light sensor |
| `src/modules/node-active-window` | 400 lines C++ | Foreground-window tracking |

Things about the current design that shape the plan:

- **The worker boundary is already a message protocol.** The main process and `Monitors.js` exchange 14 message types as plain objects (section 13.2). This is the cleanest place to cut.
- **The main process is single-threaded and leans on that.** Much of `electron.js` is ordering logic: refresh generations, held writes, busy flags, debounces. It is correct because only one thing runs at a time. The Rust design keeps that property on purpose (section 4.3).
- **The pages run with Node enabled** and with web security off. They call `require`, read `window.ipc` directly and load local files. The Rust UI replaces them, so none of this is carried over.
- **There is one automated test file** (`tests/volume-values.test.cjs`) and no test step in CI. The rewrite needs its own safety net (section 9).
- **Some code is dead.** The native panel animation, `killWhenIdle`, `forcedFocusID` and a few others do nothing today (section 11). They should not be ported.

---

## 4. Target architecture

### 4.1 Overview

```
twinkle-tray.exe  (host)
├─ UI thread ........ GPUI's message loop: the flyout, overlay, settings and intro
│                     windows, plus a hidden helper window for the tray, hotkeys,
│                     raw input, power and session notifications
├─ core thread ...... single-threaded async loop that owns all app state
├─ hook thread ...... low-level mouse hook (tray scroll, click-outside)
└─ I/O .............. named pipe, UDP, HTTP, log writer

twinkle-tray.exe --monitor-worker  (child process, below-normal priority)
└─ DDC/CI, WMI, display config, HDR, gamma ramps, Studio Display

twinkle-tray.exe --probe-wmi  (short-lived child, killed after 2 s)
```

One executable, started in different modes. That keeps the portable build to a single file and keeps the installer simple.

### 4.2 Process model

Keep the worker in its own process. Reasons, all taken from how the current code behaves:

- A DDC/CI call to a monitor that does not answer can block for seconds inside the driver. Nothing can interrupt it from the same process.
- A capabilities read on some monitors crashes the process. Today a sentinel file records which operation was running, and the next start downgrades to the `fast` method. This only works because the crash is contained.
- Handles go stale across sleep. Today the worker is simply restarted after every resume.

What the Rust worker adds:

- It is started inside a Windows job object with kill-on-close, so it can never outlive the host.
- The host puts a deadline on every request (60 s refresh and feature scan, 30 s light read and ready, 3 s single VCP read, as today). On a miss it terminates the worker and starts a new one.
- The protocol stays newline-delimited JSON over the child's stdin and stdout. JSON keeps it readable in logs and lets swap B run under Electron unchanged.
- The WMI probe stays a separate throwaway process with a 2 s limit.

### 4.3 The core: one owner of state

All application state lives on one thread, the core thread, running a single-threaded async runtime (`tokio` with a current-thread runtime and a `LocalSet`). Everything else talks to it through channels.

Why this shape:

- It is the closest match to how `electron.js` works, so the race handling ports as written: `await` a worker reply with a timeout, sleep, check a generation number, carry on.
- State is never shared between threads, so there are no locks in the app logic and no new class of race.
- `tokio` supplies timers, the child-process pipes, the named pipe, UDP and timeouts in one place.

Rules:

- The UI thread never blocks on the core, and the core never calls Win32 window functions. They exchange messages over channels. The UI side waits on its channel in GPUI's own task runner, so a message from the core wakes the UI thread like any other event; the helper window's messages use `PostMessage`.
- Nothing on the core thread blocks. Slow work goes to the worker process or to `spawn_blocking`.
- App logic is in a crate with `#![forbid(unsafe_code)]` and no Windows imports, so it builds and tests anywhere.
- The UI thread's own state must allow re-entry. Win32 calls such as `ShowWindow` and `SetForegroundWindow` send messages back into the window procedure before they return; hiding the active flyout delivers `WM_ACTIVATE` in the middle of the hide. A plain `RefCell` borrow held across such a call panics. Experiment 6 hit this at once; the fix is to post a message that arrives while the state is in use back to the queue and handle it after the current step [T]. GPUI adds a second case: its views are borrowed while GPUI handles an event, so show and hide requests from inside a view go to the helper window with `PostMessage` and run after GPUI has finished (experiment 11) [T].

### 4.4 The window shell

Build on the `windows` crate for Win32 and WinRT, with GPUI drawing the contents of the windows. Do not use Tauri.

| Need | Why a general framework gets in the way |
|---|---|
| The flyout (section 7) | Needs exact control of window styles, backdrop and clipping, and of where GPUI's drawing goes |
| Brightness keys | Needs `WM_INPUT` delivered to our own window procedure |
| Power, presence and session events | Needs `WM_POWERBROADCAST`, `WM_WTSSESSION_CHANGE`, `WM_DISPLAYCHANGE` on our window |
| Tray scroll and tray icon rectangle | Needs `Shell_NotifyIconGetRect` and our own hook |
| Store package, startup task, portable mode | Tauri's bundler does not produce MSIX and assumes its own layout |

GPUI owns the UI thread's message loop and the window procedures of the windows it draws. Everything else the shell needs (the tray icon, the popup menu, hotkeys, raw input, power and session notifications) lives on a hidden helper window created on the same thread. Windows delivers its messages through GPUI's loop like any other window's; experiment 11 ran the tray icon and a hotkey this way [T]. The flyout's composition tree (section 7.3) is attached to GPUI's flyout window by the shell, through a small patch to GPUI's renderer (section 4.5).

The cost is writing a small amount of shell code that Tauri would give for free: a tray icon, a popup menu, the helper window and the composition card. That is a few hundred lines and it is the part of the app we most need to control.

The Tauri team's standalone crates remain available for pieces we do not want to own. `tray-icon`, `muda` (menus) and `global-hotkey` can be used without Tauri. The plan writes these directly on Win32 because each is small and has app-specific needs, but they are a reasonable fallback.

### 4.5 The UI

**Decision (2026-12-24): all four windows are drawn natively with GPUI.** GPUI is the UI framework of the Zed editor, published on crates.io (version 0.3.0 at the time of writing). On Windows it draws with Direct3D 11 and DirectWrite. The React UI is not carried over; it stays the reference for how each window looks and behaves until the Rust UI replaces it.

Why, from experiment 11 (section 7.8), on the same machine as experiment 5:

| | GPUI | React in WebView2 |
|---|---|---|
| Ready to show | about 0.2 s (0.47 s on the first run) | 5.5 s |
| Private memory | 61 MB in one process | 96 MB in six WebView2 processes, plus the host |
| While idle | no redraws | not measured |

Also:

- No WebView2 dependency, so no bootstrapper, no missing-runtime case on Windows 10, and no browser process to keep warm or drop when idle.
- No bridge between page and host, no page bundler, no embedded web files, no input forwarding into a visual-hosted WebView2.
- The whole app is in one language, and the UI can be tested in Rust: GPUI has a test harness that drives views without a screen, and experiment 11 drove the real window with scripted messages.

What it costs:

- **The UI is rewritten, not reused.** About 5,000 lines of JSX and SCSS: the flyout panel and its feature sliders (about 1,200 lines of JSX), the settings window (about 2,100), the intro window, and the styles. Experiment 11 already draws the main panel. Every small behaviour of the React UI has to be found and kept, which is why the feature checklist (phase 0 step 6) must exist before the UI port starts.
- **The Windows 10 and 11 styles are drawn by hand.** Earlier drafts ruled native toolkits out for this reason. Experiment 11 drew the Windows 11 panel inside the real material; a person's side-by-side look against the React panel is still to do.
- **Controls GPUI does not provide.** GPUI has text layout, text input with IME support, scrolling, lists, focus and animated images, but few ready-made controls. The settings window needs text boxes, dropdowns, toggles, a hotkey recorder, time pickers, reorderable lists (today `react-beautiful-dnd`) and simple formatted text (today `markdown-to-jsx`). Either write them in `tt-ui`, or take them from a GPUI component library. Decide before the settings window is started (check G2 below).
- **A young framework.** GPUI is before 1.0 and changes between releases. Pin it with `=`, upgrade on purpose, and keep the renderer patch small.
- **A patched renderer.** The flyout needs GPUI's drawing inside the composition card, not straight on the window. A 60-line patch to `gpui_renderer_d3d11` lets the app take the swap chain (`experiments/flyout-gpui/gpui.patch`). Vendor the patched crate in the workspace, and offer the hook upstream.
- **A newer compiler.** GPUI 0.3.0 needs Rust 1.100. Settled in phase 5b: Rust 1.101 is stable, and the workspace pins it in `rust-toolchain.toml` (check G1). The experiment's `RUSTC_BOOTSTRAP` workaround is no longer needed.
- **More dependencies.** The experiment's lock file has 577 crates and three versions of the `windows` crate (0.57, 0.61 and 0.62). Our code keeps using only 0.62.2; the swap chain crosses between versions as a COM pointer. `cargo deny`, already planned for CI in phase 1, checks their licences and security advisories.

How it is built:

- **`tt-ui`** holds the views: panel, overlay, settings and intro. It has no Win32 code of its own; `tt-shell` creates the windows and the composition card.
- **The boundary with the core stays the UI messages** that `tt-host` already sends and receives (section 13.4): host-to-page events arrive as values on a channel and update a view model, and user actions go back as page-to-host messages. `tt-host` is tested against these, so nothing there changes. The messages are no longer a compatibility surface, so they can become typed structs one at a time later.
- **Translations:** the 38 JSON files in `src/localization` are used as they are, compiled into the executable. The host already loads them (phase 4); the UI looks strings up the same way `src/Translate.js` and `TranslateReact.js` do, with the same English fallback.
- **Theme and accent** reach the UI as one value (light or dark, Windows 10 or 11, accent colours, transparency on or off) instead of today's `body` attributes and CSS variables.
- **Fonts and icons:** Segoe UI Variable on Windows 11 and Segoe UI on Windows 10, Segoe Fluent Icons or Segoe MDL2 Assets for icons, all through DirectWrite.
- **Settings and intro** are ordinary GPUI windows with a custom title bar and GPUI's DWM Mica backdrop (`WindowBackgroundAppearance::MicaBackdrop`) on Windows 11 22H2 and later.
- **Accessibility:** GPUI exposes its elements to UI Automation through AccessKit. In experiment 11 the accessibility tree listed the sliders and buttons and could set a slider; a real screen reader is still to be tried (check G5).

Checks to run before the UI port depends on them:

| # | Check | Pass when |
|---|---|---|
| G1 | Build GPUI with stable Rust and without `RUSTC_BOOTSTRAP` | The workspace builds it with the same static C runtime and release settings as the rest. **Passed 2026-12-24** on Rust 1.101, for x64 and arm64 |
| G2 | Settings controls: text box, dropdown, toggle, hotkey recorder, time picker, reorderable list | Each works with mouse, keyboard and a screen reader; decide between our own and a component library. **Researched 2026-12-24:** `gpui-component` 1.1.0 (Apache-2.0, built on the published GPUI 0.3.0) has the text box, select, switch, time field and markdown view; the hotkey recorder and drag list would be ours. **Decided 2026-12-24:** use it, see phase 5d. **Changed 2026-12-25:** its select, switch, slider and time field looked like a web page's, so those are ours now, drawn as Windows 11's; its text box and markdown view stay |
| G3 | Right-to-left languages (Arabic, Hebrew, Persian, Kurdish) and complex scripts (Bengali, Hindi, Tamil, Thai) | Text shapes and reads in the right order, as it does in Chromium today. The React UI does not mirror its layout for these languages, so neither must the first Rust UI. **Passed 2026-12-24** for single lines (phase 5b) and wrapped paragraphs (phase 5d), apart from digits in brackets after Hebrew |
| G4 | Windows 10 (1809 and 22H2), arm64, 125% to 200% scaling, mixed DPI | The panel draws, slides and takes input on each |
| G5 | Narrator and NVDA on the panel and the settings window | Every control is reachable and named, and its value can be read and changed |
| G6 | Graphics device lost (driver update or GPU reset) while hidden and while open | The window recovers without restarting the app |
| G7 | The intro video | Decide between Media Foundation, an animated image (GPUI plays GIFs) or a still. **Recommended 2026-12-24:** a still first, Media Foundation later if the motion matters; an animated image of the 9 s, 800×600 video would need tens of megabytes of memory. **Done 2026-12-24:** four stills in turn, see phase 5d |

**Fallback:** if the settings window takes much longer than the flyout, it alone can be shown in an ordinary WebView2 window for a release or two. That brings back the page bridge, the embedded page files and the WebView2 check in the installer for one window, all of which would be thrown away later, so it is an escape hatch and not the plan. Experiment 5 showed the React pages work in WebView2 (section 7.8). WinUI 3 from Rust is still not practical, and other native Rust toolkits (Slint, egui, iced) were not tried.

### 4.6 Workspace layout

```
crates/
  tt-core/              pure logic, fixture-tested; no Windows imports, no unsafe
  tt-host/              the app's core: electron.js without windows (state, worker, refreshes, automation, events)
  tt-jsval/             JavaScript-like values shared by the worker and host ports
  tt-settings/          settings schema, defaults, migrations, atomic save
  tt-ddcci/             port of node-ddcci
  tt-displayconfig/     port of win32-displayconfig
  tt-wmi/               port of wmi-bridge
  tt-hdr/               port of windows-hdr
  tt-windows-utils/     port of tt-windows-utils (one module per .cc file)
  tt-acrylic/           port of acrylic
  tt-ambient-sensor/    port of windows-ambient-sensor
  tt-active-window/     port of node-active-window
  tt-studio-display/    replaces studio-display-control
  tt-mouse-hook/        replaces global-mouse-events
  tt-monitors/          port of Monitors.js (the worker's logic)
  tt-shell/             windows, tray, helper window, hotkeys, the flyout's composition card
  tt-ui/                GPUI views: panel, overlay, settings, intro
  tt-app/               the executable: wires everything together
  ttctl/                diagnostic command-line tool for the hardware crates
bindings/
  ddcci-node/           napi-rs binding so Electron can load tt-ddcci (swap A)
fixtures/               JSON fixtures generated from the JavaScript, and the generator
```

The workspace's `Cargo.toml` is at the repository root. The patched GPUI renderer goes in `vendor/gpui_renderer_d3d11` with its patch beside it. The React front-end stays in `src/` until phase 7 removes it.

Pin one version of the `windows` crate for the whole workspace (`0.62` at the time of writing). The flyout depends on composition APIs that are reported to move in later versions (section 7.5).

---

## 5. Porting the native modules (`src/modules`)

Each module becomes a crate with the same job. All of them use the `windows` crate for API bindings. Handles are wrapped in types that release them on drop, which replaces the manual ownership rules in the C++.

### 5.1 `node-ddcci` → `tt-ddcci`

The most important module and the one to port most literally.

Port:

- Enumeration: `EnumDisplayMonitors`, `GetPhysicalMonitorsFromHMONITOR`, `EnumDisplayDevices`, `QueryDisplayConfig`.
- The matching of physical-monitor handles to device keys, in its current order: unique description match, then `DISPLAY_DEVICE` enumeration order, then display-config index. Keep the "already claimed" checks.
- The four validation methods and the "try `fast` first" step inside `accurate`.
- Reuse of previous results and of still-working old handles across refreshes.
- The excluded-keys list, which must skip every probe for a blocked display.
- The transient-error retry (3 attempts, 50 ms apart, on the six I²C and DDC/CI error codes) and the capabilities retries (3 for length, 5 for the string, 100 ms apart).
- High-level brightness and contrast.
- `getVCP`, `setVCP`, `saveCurrentSettings`, `getMonitorInputs`, `clearDisplayCache`, log levels.
- The capabilities-string parser from `index.js`, including its tolerance for `vcp (`, nested groups and stray NUL bytes.

Design notes:

- One `PhysicalMonitor` type owns its handle and calls `DestroyPhysicalMonitor` on drop. The C++ comment "`handles` owns every handle, `physicalMonitorHandles` must never destroy its copy" becomes a type rule.
- Errors carry the Win32 code as a field, as the JS error does now, so callers classify without parsing text.
- A refresh builds a new table and swaps it in at the end, as `populateHandlesMapNormal` does.

Alternative considered: the `ddc-winapi` and `ddc-hi` crates, with `mccs-caps` for parsing. Not recommended. They cover the raw VCP calls but none of what makes this module valuable: handle-to-device matching, validation modes, handle reuse, exclusion, retries, the high-level API. They would be a dependency under a full rewrite of everything above them. `mccs-caps` is stricter than the current parser and would reject strings that work today.

### 5.2 `win32-displayconfig` → `tt-displayconfig`

The app uses three things: `extractDisplayConfig`, `addDisplayChangeListener`, and the refresh rate at a screen point.

Port:

- `QueryDisplayConfig` with all paths, plus target device names, and the `extractDisplayConfig` shaping from `index.js` (name, device path, in-use flag, output technology, rotation, scaling, source mode, signal info).
- The display-change listener: a hidden window on its own thread receiving `WM_DISPLAYCHANGE`.
- `VerticalRefreshRateContext`: the refresh rate for the display containing a point, cached until the next change. Its only caller is the flyout animation, so port it last: it is not needed if the recommended flyout in section 7 holds (experiment 3 found composition paces the slide by itself).

Leave out for now: `toggleEnabledDisplays`, `displayConfigForRestoration` and `restoreDisplayConfig`. The app does not call them. Port them later if a feature needs them.

Alternative considered: none worth using. This is thin and specific.

### 5.3 `wmi-bridge` → `tt-wmi`

Port the three calls: list monitors (`WmiMonitorID`), read brightness (`WmiMonitorBrightness`), set brightness (`WmiMonitorBrightnessMethods.WmiSetBrightness`), all in `ROOT\WMI`.

**Alternative recommended here: the `wmi` crate** for the COM plumbing. About 300 of this module's 415 lines are connection setup, security blankets, enumerators and VARIANT handling. The `wmi` crate does that with typed results and is widely used. `tt-wmi` stays as our crate with the same three functions and our own error handling; it just does not hand-write COM. Check that the version chosen supports method calls (`WmiSetBrightness`); if not, keep that one call on raw `IWbemServices::ExecMethod`.

Drop the WMIC fallback (`wmi-client`). `wmic.exe` is removed from current Windows 11 and the native path covers the same data. Keep `disableWMIC` as an accepted but ignored setting.

### 5.4 `windows-hdr` → `tt-hdr`

Port:

- `getDisplays`: per display path, the advanced-colour info (supported, enabled, active, limited by policy), SDR white level in nits, and the target name. Try `GET_ADVANCED_COLOR_INFO_2` first and fall back to the older call, as now.
- `setSDRBrightness`: the undocumented set call (`DISPLAYCONFIG_DEVICE_INFO_TYPE` value `0xFFFFFFEE`) with its hand-defined struct.

The struct for the undocumented call is not in the `windows` crate. Define it with `#[repr(C)]` and assert its size in a test.

Alternative considered: none exists.

### 5.5 `tt-windows-utils` → `tt-windows-utils`

One Rust module per C++ file.

| Module | Port | Notes |
|---|---|---|
| `display_brightness` | Gamma ramp read, build, set, verify, restore | Keep every constant: minimum level 20, driver-safe peak 70, reliable curve floor 60, 3 set attempts, verify tolerance 256. Keep the mid-tone read-back. The curve maths goes in a pure function with fixture tests. |
| `brightness_keys` | Raw input registration and HID report decoding | Consumer page 0x0C, usages 0x6F and 0x70. Keep the "held key device" rule that decides what counts as a release. |
| `power_events` | `RegisterPowerSettingNotification` and decoding | Same GUID list. In Rust the window procedure decodes the setting directly, so the pointer-passing in the current API goes away. |
| `media_status` | Playback status and info from the system media session manager | WinRT, called on a background thread. |
| `app_startup` | Store startup task enable and disable | WinRT `StartupTask`. Only works in the packaged build. |
| `window_material` | `DwmSetWindowAttribute` for backdrop, corners, dark mode, transitions | May be reshaped by section 7. |
| `window_utils` | Foreground window, fullscreen test | `setWindowPos`, `getWindowPos`, `getClientPos` and `getWindowLong` become direct calls inside `tt-shell` and need no wrapper. |

### 5.6 `acrylic` → `tt-acrylic`

One undocumented call, `SetWindowCompositionAttribute`, with accent states and a tint colour.

**Alternative that is equally good: the `window-vibrancy` crate**, which wraps the same call plus the Windows 11 backdrop attribute. Either works. Porting is about 60 lines, so the plan keeps our own crate to avoid a dependency whose defaults we would override. If section 7 chooses a backdrop built from composition visuals, this crate is only used on Windows 10.

### 5.7 `windows-ambient-sensor` → `tt-ambient-sensor`

Port `getAmbientLightSensors` and `getLuxValue` on WinRT `Windows.Devices.Sensors.LightSensor`.

Improvement to make while porting: subscribe to the sensor's `ReadingChanged` event with a report interval, and stop polling.

### 5.8 `node-active-window` → `tt-active-window`

Port:

- `SetWinEventHook` for foreground changes, on a thread with a message loop.
- Window title, process path, and the lookup that finds the real app behind `ApplicationFrameHost` for Store apps.

Leave out the icon extraction. The app does not use it.

Alternatives considered: `active-win-pos-rs` and `x-win`. Both poll or return a snapshot. The app needs change events and the Store-app lookup, so porting is the better fit.

### 5.9 `ttctl`

A small command-line tool over these crates: list displays, read and write a VCP code, dump a capabilities string, read HDR state, set a gamma level, read the light sensor. It has two uses. It is how each crate is tested on real hardware before anything depends on it, and it is something a user can run when reporting a detection problem.

---

## 6. Replacing the npm dependencies

| Today | In Rust | Notes |
|---|---|---|
| `electron` app, windows, tray, menu | `tt-shell` on `windows`, with `tt-ui` on GPUI | Sections 4.4 and 4.5 |
| `globalShortcut` | `RegisterHotKey` | Needs a parser for the saved accelerator strings (`Super+Shift+Up`, `num0`, `Plus`, …) |
| `powerMonitor` | `WM_POWERBROADCAST`, `WTSRegisterSessionNotification`, `GetLastInputInfo` | Suspend, resume, lock, unlock, idle time |
| `screen` | `EnumDisplayMonitors`, `GetDpiForMonitor`, `MONITORINFO` | |
| `nativeTheme`, `systemPreferences` | Registry reads plus `WM_SETTINGCHANGE` and `WM_DWMCOLORIZATIONCOLORCHANGED` | |
| `dialog`, `shell` | `MessageBoxW`, `IFileSaveDialog`, `ShellExecuteW` | |
| `requestSingleInstanceLock` | Named mutex, then the existing named pipe for forwarding | Section 13.3 |
| `global-mouse-events` | `tt-mouse-hook`: `WH_MOUSE_LL` on its own thread | The hook callback must return at once or Windows removes the hook |
| `windows-accent-colors` | WinRT `UISettings.GetColorValue` | |
| `native-reg` | `windows-registry` | |
| `color` | A few functions in `tt-core` | Lighten, darken, alpha, hex |
| `suncalc` | Port `getTimes` into `tt-core` | About 100 lines. Porting keeps results identical to today. |
| `studio-display-control`, `usb` | `tt-studio-display` on `hidapi` | The open-source `asdbctl` tool does this in Rust and is a reference. Verify on hardware. |
| `yoctolib-es2017` | HTTP requests to the Yoctopuce hub's REST interface | Verify the endpoint for the raw light value against a real hub |
| `wmi-client` | Dropped | Section 5.3 |
| `ga4-mp` | One HTTPS POST | Same measurement ID and payload |
| `fetch` (updates, geolocation) | WinHTTP (`tt-app/src/net.rs`) | Chosen in phase 5a over `ureq`/`reqwest`: it follows the system proxy and certificate store like Chromium did, and adds no crates |
| `dgram`, `net` | `tokio` UDP and named pipe | |
| `stackblur-canvas` | Dropped | Only for the fake-Mica path, which the composition material replaces (section 7.7) |
| `react`, `react-beautiful-dnd`, `markdown-to-jsx` | `tt-ui` on GPUI: views, a reorderable list, a small formatted-text view | Section 4.5, check G2 |
| PowerShell call to turn displays off | `SendNotifyMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER, 2)` | No child process |
| `notepad.exe` for the settings file | `ShellExecuteW` | |

---

## 7. The flyout window

This section comes from a separate research pass (Opus 5.5, extra-high effort) on one question: how to show a window on one display only, flush with the taskbar, with real Mica or Acrylic, that slides in without ever appearing on a neighbouring display. The unabridged report, with every source, was `RUST_FLYOUT_RESEARCH.md`. It and the experiments below (`experiments/`) were removed on 2026-12-27, once the shell and UI were built; both are in the git history (last at commit 1b4430c).

Evidence tags used below:

| Tag | Meaning |
|---|---|
| **[D]** | Microsoft documentation |
| **[S]** | Read in open-source code or issue trackers |
| **[T]** | Tested on this machine (build 26300.10075) |
| **[I]** | Inference, not verified |

**How far the evidence goes.** The recommendation came from documentation and other projects' code. Five experiments have since been run on this machine (results in 7.8). Experiment 1: the card slides and is clipped by the window, nothing is drawn on the taskbar or on the real display to the right, the material is live blur, and there is no flash. Experiment 3: the slide moves on every frame, with no skipped frames on the 240 Hz main display, and it keeps running while the app's main thread is busy. Experiment 4: a host backdrop plus one Color blend and a grey layer comes within 7 levels (of 255) of Quick Settings in dark mode and 1.7 in light mode, with the same faint grain. Experiment 5: the built React panel runs inside the card as a WebView2 visual, and mouse, wheel, keyboard, touch, cursor, focus, dismissal, the accessibility tree and scale changes all work. Experiment 6: 200 open-and-close cycles driven by real input ended in the right state every time. A real Explorer restart was also survived. Experiment 11: a panel drawn by GPUI runs inside the same card, with slide, drag, wheel, keys, linked levels and the accessibility tree working; this is now the plan (section 4.5), and experiment 5 is kept as the record for the WebView2 fallback. Experiments 2 and 7 to 10 are still open.

### 7.1 Recommendation

**Keep the window still, inside one monitor's work area, and draw the backdrop ourselves.**

- The flyout is one borderless window that never moves while it is animating. Its edges sit exactly on the work-area edges it touches: the taskbar's inner edge, and the side of the screen it slides in from.
- DWM draws nothing in it: no system backdrop, no DWM corners, no DWM border.
- Everything visible is a Windows.UI.Composition visual tree attached to the window:
  - the material, from `CreateHostBackdropBrush` (Acrylic) or `TryCreateBlurredWallpaperBackdropBrush` (Mica), plus tint and noise layers;
  - our own rounded-corner clip, border and shadow;
  - the content: GPUI's drawing, handed to the tree as a swap chain, so the panel is one visual in the same tree (experiment 11). Experiment 5 did the same with WebView2 in "visual hosting" mode.
- The slide is a composition animation on the card. The card starts beyond the window's edge and moves in.
- The window's own bounds clip the card. Since the window never leaves one monitor's work area, no pixel can reach another display or the taskbar. This holds by construction, in any monitor layout, and it does not depend on timing.
- The material is part of the card, so it slides with the content. DWM runs the animation off the UI thread [D], at the display's refresh rate, with no timers in the app.

This covers the stated goal directly. To enter from the right side of the display, the window's right edge is placed on the work area's right edge and the card starts past it. A display to the right shows nothing, because the window does not extend there.

An open-source project already builds a Windows 11 tray flyout this way from C#: `0x5bfa/DesktopFlyouts` [S].

**Why the system backdrop cannot be used for a slide**

- The DWM system backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`) is drawn "behind the entire window bounds" [D]. It cannot be partly revealed.
- Clipping the window with a region or per-pixel layering turns off DWM rounded corners [D].
- The one documented DWM clip, `DWMWA_BORDER_MARGINS`, rejected every non-zero value on this build [T]. It is documented as coming in a later update [D].
- So a DWM backdrop can only slide if the window moves or resizes. Moving it is what causes the bleed onto the next display. Resizing it every frame is janky.

**Why this is less custom than it sounds [I].** Acrylic and Mica do not move with the window. Each pixel shows a blur of what is behind that pixel. So "the backdrop slides in" and "the backdrop's visible edge follows the card" look the same. What has to be animated is the clip edge, and a composition tree gives that for free.

**Runner-up: real DWM backdrop on a still window, only the content slides.**

- A still window inside the work area with `DWMSBT_TRANSIENTWINDOW` (Acrylic), DWM corners, border and shadow. The content slides and fades inside it. The window appears by cloak and uncloak.
- Same confinement, least custom drawing.
- Trade-offs: the material appears all at once and does not slide; it turns solid when the window loses focus [D], which spoils the exit animation unless an unverified workaround holds; Windows 10 needs a separate path.
- Use this if experiments 1 to 5 fail on looks or effort.

### 7.2 Options compared

| Technique | Stays on one display while animating | Flush with taskbar | Material | Smoothness | Effort in Rust | Risk |
|---|---|---|---|---|---|---|
| **Still window, composition material, card slides** (recommended) | Yes, clipped by the window | Yes, the window edge is the taskbar edge | Very close: same sources as the system materials, our recipe, our corners and shadow | Best: DWM-driven, off the UI thread [D] | Medium to high | Medium |
| **Still window, DWM backdrop, content slides** (runner-up) | Yes | Yes | Exact, but appears at once and goes solid when inactive [D] | Good | Low to medium | Low |
| Grow the window from the taskbar edge each frame | Yes | Yes | Real, re-laid out every frame | Mediocre: app-thread pacing, resize cost, one-frame mismatches [I] | Low to medium | Medium |
| `SetWindowRgn` reveal | Yes | Yes | Loses DWM rounding [D], aliased edges | App-thread driven | Low | Medium to high |
| Layered window (`UpdateLayeredWindow`, opacity) | — | — | Cannot be rounded [D]; opacity already breaks the material in Electron | App-thread | Low | High |
| `DWMWA_BORDER_MARGINS` | Would be yes | Would be yes | Would keep DWM border and backdrop | Unknown | Low | Not usable today [T] |
| Move the window a short way (EarTrumpet, FluentFlyout) | **No**, bleeds once travel exceeds the gap plus taskbar thickness | Needs z-order tricks | Real | Jank reported [S] | Low | High |
| Window bands (how the real shell does it) | — | — | — | — | — | Not available to third-party apps [S] |
| Windows App SDK controllers, or WinUI 3 from Rust | Yes | Yes | Exact | Good | High | High: preview bindings, runtime dependency, and WebView2 cannot be placed in those visuals [D] |

**What other apps do**

- **Twinkle Tray today, Windows 11 style**: the window stays put and CSS slides the content, with a blurred wallpaper image standing in for Mica. This already avoids bleed. It is the recommended shape with a fake material.
- **EarTrumpet**: moves the window 25 px and briefly drops topmost so the taskbar covers the overlap. Its maintainer's proposed fix is to compose the animation and not move the window [S].
- **Windows Terminal quake mode**: reveals with a growing window region in a busy loop [S].
- **DesktopFlyouts**: the closest match. Still host window, composition translation from outside the clip, host-backdrop or blurred-wallpaper brush. Opening 267 ms with cubic-bezier (0.1, 0.9, 0.4, 1.0), closing 200 ms with (0.2, 0, 0.9, 0) [S].
- **The real Quick Settings**: lives in `ShellHost.exe` since 24H2 [S]. How it clips and which window band it uses are undocumented.

### 7.3 Recommended architecture

**Window**

- One host window, created at startup and reused. GPUI creates it as a pop-up window that is hidden, cannot be moved or resized, and has a transparent background; the shell then sets the styles below on it (experiment 11).
- Style `WS_POPUP`. Extended style `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`.
- No `WS_EX_NOACTIVATE` for the panel: it needs keyboard focus, and losing focus is how it is dismissed. The hotkey overlay uses a no-activate variant.
- DWM attributes: corners `DWMWCP_DONOTROUND`, border colour none, system backdrop none, `DWMWA_USE_HOSTBACKDROPBRUSH` on (Windows 11 22000 and later), transitions disabled, cloaked while hidden.
- Per-monitor-v2 DPI in the manifest.

**Geometry**, recomputed on every show and on `TaskbarCreated`, work-area changes and display changes:

1. Pick the monitor. A tray click uses the primary taskbar's monitor, because tray icons exist only there on Windows 10 and 11 [D]. A hotkey uses the monitor under the cursor.
2. Get the taskbar rectangle and edge: `SHAppBarMessage(ABM_GETTASKBARPOS)` for the primary, `Shell_SecondaryTrayWnd` windows for others. Work out the edge by comparing with the monitor rectangle.
3. The clip edge is the taskbar's inner edge: the work-area edge normally, or the taskbar's thickness in from the monitor edge when auto-hide is on.
4. The card at rest sits in the trailing corner, inset 12 DIP on Windows 11 and 0 on Windows 10.
5. The window rectangle is the card plus a shadow margin, extended to the clip edge on the taskbar side and to the work-area edge on the side the card enters from, then intersected with the work area.

Do not hard-code the taskbar thickness. It was 32 px on this machine with the small-taskbar option [T]. Handle all four edges on Windows 11 as well: top, left and right taskbars are rolling out in 2026 [D].

**Visual tree**

```
root (scale = dpi / 96)
└─ card (offset and opacity animated)
   ├─ shadow
   └─ clipped (rounded rectangle, radius 8)
      ├─ material (host backdrop or blurred wallpaper, then tint and noise; or a solid colour)
      ├─ content (GPUI's swap chain)
      └─ border (1 px stroke)
```

The shadow must be cast by a plain sprite placed behind the card. Do not wrap the card in a `LayerVisual` to cast it: on this machine that turned the whole card solid black, backdrop and content included [T].

**Hosting GPUI's drawing** (tested in experiment 11 [T]; code in `experiments/flyout-gpui`)

- Before the first window opens, the app gives the patched renderer a callback (`SWAP_CHAIN_HOST`). GPUI then creates no composition target of its own on the window and hands each new swap chain to the callback: once when the window opens, and again if the graphics device is lost.
- The shell wraps the swap chain with `ICompositorInterop::CreateCompositionSurfaceForSwapChain` and puts it on the content visual through a surface brush, with no stretch and aligned to the top left.
- GPUI draws the whole window, the size of the window. The panel view reports where its card is, and the shell sizes the card, clip, material and shadow to match. The content is a sibling of the card that slides with it, not a child of the clip, so GPUI's own rounding and clipping draw the panel's edge.
- GPUI clips children to plain rectangles, so a part of the panel that touches the card's rounded corner, such as the bar at the bottom, needs rounded corners of its own.
- Input needs no forwarding: GPUI's window receives mouse, wheel, keyboard and focus messages directly. Its hit testing must match where the card is drawn during and after the slide.
- The accessibility tree comes from GPUI through AccessKit, at the positions GPUI laid out.
- Esc and losing activation arrive at GPUI's window as usual. The view asks the shell to hide by posting to the helper window, so the hide runs after GPUI has finished with the event (section 4.3).

Experiment 5 hosted the React panel the same way with a WebView2 composition controller: `SetRootVisualTarget` on the content visual, bounds set to the card's resting rectangle, the host's own rasterization scale, and mouse, pointer and cursor forwarding through `SendMouseInput` and `SendPointerInput`. That code stays in `experiments/flyout-exp5` for the fallback in section 4.5.

**Show**

1. The window is already cloaked. Position it without activating.
2. Put the card fully beyond the clip edge.
3. Wait for one commit and GPUI's first frame, then uncloak.
4. Take foreground. A tray click or a hotkey grants the right to: `SetForegroundWindow` succeeded in all 200 cycles of experiment 6 [T].
5. Animate the offset over about 250 to 270 ms, with an optional 80 ms fade-in. Starting the animation only queues it: return to the message loop right after, before any other work. If the thread stays busy, the slide does not start until it is free (it waited the full 400 ms in experiment 3). Once started, the slide no longer needs the thread [T].

**Hide**

1. On losing activation, Esc, a second tray click, or a click in the shadow margin: run the reverse animation, about 150 to 200 ms.
2. When it completes: cloak, hide, and ignore re-open requests for 300 ms so the tray click that dismissed it does not reopen it.
3. Toggles (tray click, hotkey) act on the state: open when hidden, close when showing or shown, nothing while hiding. A second tray click works out by itself: pressing the mouse on the taskbar takes activation away first, so the hide is already running when the click arrives and the click is ignored. In experiment 6 the 300 ms rule never had to step in; keep it as a backstop [T].
4. A hide can interrupt the slide in. Start the reverse animation from the current position (an expression keyframe on `this.StartingValue`) and ignore completion events from the interrupted animation (a generation number) [T].

**Tray icon**

- On `TaskbarCreated`, add the icon again. If it still exists (the message also comes after some display changes without a real Explorer restart), `NIM_ADD` fails; fall back to `NIM_MODIFY` [T].
- Windows 11 puts a new app's icon in the hidden-icons overflow. `Shell_NotifyIconGetRect` then returns the position of the overflow button, not the icon, so anything that uses the icon's position (placing the flyout, tests) must check for that [T].

**Material**

- Default to the Acrylic recipe. Quick Settings uses acrylic, and Microsoft's guidance is acrylic for transient surfaces such as flyouts [D].
- Offer Mica as an option. The blurred-wallpaper brush replaces today's fake Mica: the wallpaper watcher, `mica.jpg` and the in-page blur go away.
- The fallbacks are ours to implement. Switch to a solid colour when transparency effects are off, energy saver is on, or high contrast is on [D]. Watch `UISettings.AdvancedEffectsEnabled`, colour changes and energy-saver changes.
- The host backdrop arrives already blurred [S], so no blur effect is needed. But a plain tint layer cannot match Quick Settings: Quick Settings keeps the backdrop's colour while replacing its brightness, which needs one Color blend effect (experiment 4) [T]. Tested recipe, from the bottom up:
  1. Host backdrop brush.
  2. Color blend with a flood colour (dark `#2A2A2A` at alpha 222; light `#F1F1F1` at alpha 225). It keeps the backdrop's hue and saturation and takes brightness from the flood. In composition the blend takes hue and saturation from source 0 and brightness from source 1, so the backdrop goes in source 0.
  3. A colour layer on top (dark `#2A2A2A` at 60% opacity; light `#F1F1F1` at 45%), which also carries the grain. Its brush is an ArithmeticComposite effect: the opaque colour plus `k × (noise − 0.5)`, with `k` = 0.040 dark and 0.111 light. The layer's opacity, not the colour's alpha, sets the 60% or 45%.
  4. The noise is a 256×256 tile of grey pixels in a bell curve around mid-grey (128 ± 32), drawn once into a composition drawing surface (`CompositionGraphicsDevice` from a Direct2D device) and repeated with a wrapping Border effect. This gives Quick Settings' grain: about 1 level, one pixel in size.
- Where the grain goes matters [T]. On the colour layer, it is the same on every colour and every channel, and the card's average colour does not move. Two other places were tried and rejected. Added to the material under the colour layer, saturated colours have channels near 0 and lose the darker half of the grain. As a separate layer that reads the card through a backdrop brush, the host backdrop shows black. Laying a grey noise layer over the card at low opacity pulls colours towards grey and, because composition blends in linear light, comes out three times too strong in dark mode.
- These values are fitted to this machine's Quick Settings (build 26300) and match it within 7 levels in dark mode and 1.7 in light. A Windows update may change Quick Settings, so keep the values in one place.
- The effect needs a small Rust type that describes Direct2D effects to composition (the `IGraphicsEffectD2D1Interop` interface). It is about 40 lines, in `experiments/flyout-exp4/src/main.rs`.

**Windows 10**

- The same window and visual tree work from version 1809.
- Material: a tinted solid by default. Optional: the undocumented accent state that enables host backdrop for Win32 windows (experiment 9), or today's whole-window acrylic with a content-only slide.

**Overlay**

- The same technique with a no-activate window. Its rectangle is small and well inside the work area, so confinement is trivial.

### 7.4 Code sketches

These use `windows = "0.62"`. They are untested sketches unless marked.

Window and DWM setup:

```rust
// UNTESTED SKETCH. Features: Win32_Foundation, Win32_UI_WindowsAndMessaging, Win32_Graphics_Dwm
fn dwm_set<T>(hwnd: HWND, attr: DWMWINDOWATTRIBUTE, v: &T) -> windows::core::Result<()> {
    unsafe { DwmSetWindowAttribute(hwnd, attr, v as *const T as _, std::mem::size_of::<T>() as u32) }
}
let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
let hwnd = unsafe { CreateWindowExW(ex, w!("TwinkleFlyout"), w!("Twinkle Tray Flyout"), WS_POPUP,
    0, 0, 1, 1, None, None, Some(hinst.into()), None)? };
dwm_set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_DONOTROUND)?;   // we draw our own corners
dwm_set(hwnd, DWMWA_BORDER_COLOR, &0xFFFF_FFFEu32)?;                   // DWMWA_COLOR_NONE
dwm_set(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_NONE)?;              // 22621+
dwm_set(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &BOOL(1))?;                 // 22000+
dwm_set(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &BOOL(1))?;
dwm_set(hwnd, DWMWA_CLOAK, &BOOL(1))?;                                 // hidden until first frame
```

Compositor and card (compiled in the proof of concept; rendering not verified):

```rust
// Features: Win32_System_WinRT, Win32_System_WinRT_Composition, System, UI_Composition, UI_Composition_Desktop
let _dq = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions {
    dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
    threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
let compositor = Compositor::new()?;
let target = unsafe { compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
let root = compositor.CreateContainerVisual()?;
target.SetRoot(&root)?;
let brush: CompositionBrush = if use_mica {
    compositor.TryCreateBlurredWallpaperBackdropBrush()?.cast()?   // Win11 22000+
} else {
    compositor.CreateHostBackdropBrush()?.cast()?                  // needs DWMWA_USE_HOSTBACKDROPBRUSH on Win32
};
let material = compositor.CreateSpriteVisual()?;
material.SetBrush(&brush)?; material.SetSize(card_size)?;
let tint = compositor.CreateSpriteVisual()?;   // first cut without an effect graph
tint.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 0x80, R: 0x20, G: 0x20, B: 0x20 })?)?;
tint.SetSize(card_size)?;
let geom = compositor.CreateRoundedRectangleGeometry()?;
geom.SetSize(card_size)?; geom.SetCornerRadius(Vector2 { X: 8.0 * scale, Y: 8.0 * scale })?;
let clipped = compositor.CreateContainerVisual()?;
clipped.SetSize(card_size)?;
clipped.SetClip(&compositor.CreateGeometricClipWithGeometry(&geom)?)?;
clipped.Children()?.InsertAtTop(&material)?;
clipped.Children()?.InsertAtTop(&tint)?;
// then the border ShapeVisual; GPUI's content visual sits beside `clipped` (section 7.3)
let card = compositor.CreateContainerVisual()?;
card.SetSize(card_size)?;
card.Children()?.InsertAtTop(&clipped)?;
root.Children()?.InsertAtTop(&card)?;
```

Enter animation with a completion callback:

```rust
// UNTESTED SKETCH
let ease = compositor.CreateCubicBezierEasingFunction(Vector2 { X: 0.1, Y: 0.9 }, Vector2 { X: 0.2, Y: 1.0 })?;
let slide = compositor.CreateVector3KeyFrameAnimation()?;
slide.InsertKeyFrame(0.0, offscreen_offset)?;          // card fully beyond the window edge it enters from
slide.InsertKeyFrameWithEasingFunction(1.0, rest_offset, &ease)?;
slide.SetDuration(TimeSpan { Duration: 267 * 10_000 })?;
let batch = compositor.CreateScopedBatch(CompositionBatchTypes::Animation)?;
card.StartAnimation(&HSTRING::from("Offset"), &slide)?;
batch.End()?;
batch.Completed(&TypedEventHandler::new(move |_, _| {
    unsafe { PostMessageW(Some(hwnd), WM_APP_ANIM_DONE, WPARAM(0), LPARAM(0)).ok(); }
    Ok(())
}))?;
```

Geometry, for a bottom taskbar (rotate the axis for other edges):

```rust
// UNTESTED SKETCH. Features: Win32_UI_Shell, Win32_Graphics_Gdi, Win32_UI_HiDpi
let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, ..Default::default() };
unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut abd) };
let tb = abd.rc;
let hmon = unsafe { MonitorFromRect(&tb, MONITOR_DEFAULTTOPRIMARY) };
let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
unsafe { GetMonitorInfoW(hmon, &mut mi).ok()? };
let (mon, work) = (mi.rcMonitor, mi.rcWork);
let autohide = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) } as u32 & ABS_AUTOHIDE != 0;
let (mut dx, mut dy) = (96, 96);
unsafe { GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy)? };
let s = dx as f32 / 96.0;
let clip_y = if autohide { mon.bottom - (tb.bottom - tb.top) } else { work.bottom }; // taskbar's inner edge
let gap = if is_win11 { (12.0 * s) as i32 } else { 0 };
let (cw, ch) = ((panel_w_dip * s) as i32, (panel_h_dip * s) as i32);
let card = RECT { right: work.right - gap, left: work.right - gap - cw, bottom: clip_y - gap, top: clip_y - gap - ch };
let m = (shadow_dip * s) as i32;
let win = RECT { left: (card.left - m).max(work.left), top: (card.top - m).max(work.top),
                 right: work.right,      // right edge == screen edge: the card can enter from the right
                 bottom: clip_y };       // bottom edge == taskbar edge
```

GPUI's drawing in the visual tree:

```rust
// TESTED in experiments/flyout-gpui with gpui 0.3.0 (renderer patched) and windows 0.62.2.
// Before gpui_platform::application().run(...):
let _ = gpui_renderer_d3d11::SWAP_CHAIN_HOST.set(host_swap_chain);

fn host_swap_chain(hwnd: HWND, swap_chain: &IDXGISwapChain1) {
    // Called on the UI thread when the window opens, and again after a lost device.
    let surface = unsafe { compositor.cast::<ICompositorInterop>()?.CreateCompositionSurfaceForSwapChain(swap_chain)? };
    let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
    brush.SetStretch(CompositionStretch::None)?;
    brush.SetHorizontalAlignmentRatio(0.0)?;
    brush.SetVerticalAlignmentRatio(0.0)?;
    content.SetBrush(&brush)?;                 // SpriteVisual beside the card, slides with it
}

// The window itself:
let options = WindowOptions {
    titlebar: None, focus: false, show: false, kind: WindowKind::PopUp,
    is_movable: false, is_resizable: false, is_minimizable: false,
    window_background: WindowBackgroundAppearance::Transparent,
    ..Default::default()
};
```

### 7.5 What this costs

- **GPUI needs a small renderer patch.** Without it GPUI puts its drawing straight on the window, where the card's material and clip cannot reach it. The patch is about 60 lines (section 4.5) and must be carried across GPUI upgrades until something like it is upstream.
- **The panel's look is ours too.** GPUI draws no Windows controls, so the sliders, buttons and text follow the Windows 11 and Windows 10 styles by hand. Experiment 11 drew the Windows 11 panel; Windows 10 is still to do.
- **The material recipe is ours.** Experiment 4 matched the colour and the grain by measurement in both themes.
- **The `windows` crate version matters.** The research found the composition APIs under `windows` 0.62, and reports that the crate's development branch moves them into separate crates that lack the backdrop brushes [S]. Pin `windows = "0.62"` for the whole workspace and check before upgrading.
- **Auto-hide taskbars stay awkward.** Keeping an auto-hide taskbar revealed while the flyout is open relies on an undocumented message [S]. Without it the taskbar may slide away once the flyout takes focus.

### 7.6 Fallback ladder

If the experiments show a step is not good enough, drop to the next. Every step keeps the flyout on one display.

1. Composition material, GPUI's drawing as a visual, the whole card slides. (Recommended; experiment 11.)
2. DWM Acrylic backdrop (`DWMSBT_TRANSIENTWINDOW`, set by the shell) on a still window, GPUI drawing straight on the window with no renderer patch, the content slides inside the window. (Runner-up.) Experiment 4 found this backdrop looks clearly different from Quick Settings: much lighter and more see-through (mid-grey 100 where Quick Settings is 45; bright red where it is dark red), and the app cannot change its recipe.
3. A still window with a solid background, the content sliding inside it. Needs nothing from DWM or composition, and is the safe baseline if the material misbehaves somewhere (remote desktop, a broken driver).

Earlier drafts had today's behaviour (a transparent still window with a CSS slide and a fake Mica image) as step 3. That needs the React UI in WebView2, so it is no longer on the ladder.

### 7.7 Changes to the rest of this plan if step 1 holds

- `tt-displayconfig` no longer needs the refresh-rate lookup. Composition paces the animation (confirmed in experiment 3).
- `tt-acrylic` is used only on Windows 10.
- The fake-Mica pipeline (`checkMicaWallpaper`, `mica-wallpaper-*` channels, `stackblur-canvas`) is removed for the flyout. The settings window uses the normal DWM Mica backdrop, which works well for an ordinary window.
- The GPUI panel has no show and hide transitions of its own. It only reports where its card is (experiment 11 does this).
- The GPUI panel paints no background of its own, so the card's material shows through. Today's React panel draws a dark fill (and the fake Mica image) because the window behind it is plain; experiment 5 showed that fill hides the material in the card.
- The `useNativeAnimation` setting has no meaning and is ignored.

### 7.8 Experiments, in priority order

The experiments' code (`experiments/`) was removed on 2026-12-27 and is in the git history, last at commit 1b4430c. The paths and commands below refer to it there.

Run these with the displays awake. With both physical monitors on, this machine has the exact problem layout: a display immediately to the right of the primary at x=2560.

| # | Experiment | Pass when |
|---|---|---|
| 1 | Composition card slides and stays clipped. Window's right edge at x=2560, slide from the right; repeat at the bottom against the taskbar. | No pixels on the next display or the taskbar in captures at 10 points during the animation. Material is visibly live blur. No flash on first frame. |
| 2 | Custom material when inactive and under fallbacks: activate another app mid-exit; toggle transparency, energy saver, high contrast. | Material stays live while inactive. Fallbacks switch within a frame. |
| 3 | Frame pacing on a high-refresh primary and a 60 Hz secondary, at mixed DPI. | One step per refresh, no hitch over one frame in 50 cycles, UI thread idle during the animation. |
| 4 | Material fidelity beside the real Quick Settings and beside a `DWMSBT_TRANSIENTWINDOW` window, light and dark. | A blind check cannot reliably tell them apart. Decides whether an effect graph is needed. |
| 5 | WebView2 visual hosting inside the card: transparent background, mouse, wheel, touch, focus, IME, cursor, keyboard, accessibility, DPI change. | The existing React panel is fully usable. |
| 6 | Show, hide, dismiss: tray click, foreground, dismiss on deactivate, toggle debounce, Esc, hotkey, Explorer restart. | No stuck or flickering state in 200 scripted cycles. |
| 7 | Taskbar matrix: four edges, small and normal, auto-hide, right-to-left language, monitors at negative coordinates, hotkey on a secondary monitor. | Card edge exactly at the clip edge, nothing over the taskbar, in every case. |
| 8 | Runner-up baseline: does the `WM_NCACTIVATE` trick keep a DWM backdrop live when inactive; does a region or layering break it. | Decides whether step 2 of the ladder is viable. |
| 9 | Windows 10 (1809, 21H2, 22H2): composition host with solid material; host backdrop through the undocumented accent state; whole-window acrylic. | Stable, no lag while open, correct fallbacks. |
| 10 | Odd environments: remote desktop, HDR, battery saver, virtual display drivers. | Material degrades to the solid colour without corruption. |
| 11 | GPUI in place of WebView2: the panel drawn by GPUI inside the card; slide, drag, wheel, keys, linked levels, show and hide cycles, idle cost, accessibility tree. | The panel is usable and starts and runs lighter than WebView2. Decides the UI framework (section 4.5). |

Experiments 1 to 5 decide between steps 1 and 2 of the ladder. They need no other part of the rewrite and should run during phases 1 and 2. Experiment 11 replaced WebView2 with GPUI in step 1; experiments 2 and 7 to 10 now run against the GPUI panel.

**Experiment 1 result: passed, including against a real second display (2026-11-25).**

The test is in `experiments/flyout-exp1`. It runs a still window with a composition card, slides the card in over 2 seconds and out over 1, and captures the screen through desktop duplication at 17 points. It first ran on a single 2880x1800 display at 175% scaling (a streaming virtual display; the physical monitors were off), on build 26300. On 2026-11-25 it was re-run with the physical displays on: a 2560x1440 primary at 100%, a 1920x1200 display directly to its right at x=2560, and a 3840x2160 display to its left. The window's right edge sat on x=2560 and the card slid in from the right.

| Real display to the right | Acrylic-style (host backdrop) | Mica-style (blurred wallpaper) |
|---|---|---|
| Pixels changed on the right-hand display, worst of 17 captures | 0 | 0 |
| Pixels changed just outside the window edge | 0 | 0 |
| Flash on first frames | 0 | 0 |
| Window moved | No | No |

Results from the first, single-display run:

| Check | Result |
|---|---|
| Window position during the animation | Never moved |
| First frames after uncloak | 0 changed pixels: no flash |
| Slide from the bottom: taskbar pixels changed | 0 at all 17 points, while the last row inside the window showed the card passing through |
| Slide from the right, window edge on the screen edge | Card visibly cut at the window edge |
| Slide from the right, with a solid test window standing in for the next display | 0 of 354,000 pixels changed at all 17 points |
| Host-backdrop material at rest | Live blur of what is behind: smooth (largest step between neighbouring pixels 2 of 255) and varied (range 112) |
| Blurred-wallpaper material at rest | Shows the blurred wallpaper and ignores windows behind, as Mica should |
| Material while the flyout is not the foreground window | Stayed live in every run |
| Rounded corners, content, sprite-cast shadow | All drawn; the shadow is cut at the taskbar line |

What this settles and what it does not:

- It confirms the core claim: the window clips everything, so the card, material and shadow cannot draw outside it.
- It answers one open question for this build: a raw host-backdrop brush is not tied to window activation.
- It found one fault in the original design: a `LayerVisual` wrapper for the shadow turns the card black. Section 7.3 is corrected.
- The real two-display check, the original goal, passed: the right-hand display was untouched during the whole slide.
- Frame pacing and the material are covered by experiments 3 and 4 below.

To re-run:

```powershell
cd experiments\flyout-exp1; cargo run -- right host shots sprite
```

The other variants replace `right` with `bottom` or `inset`, and `host` with `wall`. Look for `next_display_changed` in the output: it must be 0 on every line.

**Experiment 3 result (2026-11-25): passed.**

The test is in `experiments/flyout-exp3`. On each display, a still window sits on the display's right edge and the card slides in (267 ms) and out (200 ms). The easing is linear, so the card should move several pixels on every frame. A capture thread per display reads one row of pixels through desktop duplication for every frame Windows produces, with that frame's timestamp, and finds the card's edge in it. Each display got 25 cycles (50 slides) with the main thread idle, and 25 with the main thread spinning for 400 ms without handling messages from 5 ms after the slide started. A gap counts as a hitch when it is longer than 1.5 frames.

| Display | Refresh, scaling | Main thread idle | Main thread busy |
|---|---|---|---|
| Main, 2560x1440 | 240 Hz, 100% | 50 of 50 slides without a hitch; longest gap 1.2 frames | 50 of 50; longest gap 1.2 frames |
| Right, 1920x1200 | 59 Hz, 100% | 49 of 50; one gap of 2.1 frames (8.7 ms) | 50 of 50 |
| Left, 3840x2160 | 60 Hz, 150% | 48 of 50; 5 gaps, the longest 2.1 frames (8.7 ms) | 49 of 50; one gap of 1.6 frames |

What it showed:

- **The card moved on every frame.** On the main display a new position arrived every 4.17 ms (one 240 Hz refresh), about 5.6 px apart, with no position ever going backwards.
- **Windows produced frames for the 60 Hz displays at 240 Hz too.** The compositor runs at the fastest display's rate here, and a 60 Hz display shows every fourth frame. So each 60 Hz refresh got a new position, and the few gaps there (at most 8.7 ms) are shorter than one refresh of that display (16.7 ms), so they cannot be seen on it. On the 4K display the capture thread itself fell behind 7 times, which may explain some of those gaps.
- **Different scaling made no difference.** The 150% display behaved like the others.
- **The main thread is not needed once the slide has started.** Spinning it for 400 ms caused no hitches.
- **But the slide only starts when the thread returns to its message loop.** When the thread spun immediately after starting the slide, the slide waited the full 400 ms. Section 7.3 now says to return to the message loop straight after starting it.
- **The main thread stayed idle.** It used under 50 ms of processor time over 50 idle slides (the measurement is only accurate to 15.6 ms), so under 1 ms per slide.
- From the call that starts the slide to the first moved frame took 5 to 7 ms typically, 12 ms at most.

Limit: desktop duplication shows the frames Windows composes, not what the 60 Hz panels actually show. A slight unevenness from the 240 Hz and 60 Hz clocks drifting against each other could only be measured with a camera.

To re-run (about 2 minutes; slides on every display):

```powershell
cd experiments\flyout-exp3; cargo run --release -- 25 all
```

**Experiment 4 result (2026-11-25): colour and grain matched in both themes after fitting.**

The test is in `experiments/flyout-exp4`, with `analyze.py` for the measurements. A window covers the main display's work area with a test background. Over each background the test opens the real Quick Settings (Win+A), captures it and closes it. It then captures our card, and an ordinary window with the DWM acrylic backdrop, at the same spot. It compares a strip of Quick Settings that shows only material (between the tiles and the volume slider). Backgrounds: black, three greys, white, red, green, blue, and black-and-white stripes. Transparency on, build 26300. Dark mode first; then Windows was switched to light mode for the Quick Settings and DWM captures only, and back, and the card was tuned against those captures (the card does not depend on the theme).

What Quick Settings does in dark mode, measured:

- On grey backgrounds it barely changes: from black to white it only goes from 40.5 to 48.5 (of 255). It lets through only about 3% of the brightness behind it.
- On coloured backgrounds it keeps the colour: dark red (76, 31, 31) over red, dark blue (31, 40, 95) over blue.
- No plain colour layer can do both: the best possible fit is still off by 37 levels on colours. This is the acrylic recipe's signature, which keeps the background's colour but replaces its brightness.
- It has a faint grain: a spread of about 1 level in brightness, each pixel independent of its neighbour, in both themes.

| Recipe for the card | Greys, worst difference | Colours, worst difference |
|---|---|---|
| Host backdrop plus a 50% tint (the first sketch) | 98.5 | 39.5 |
| Color blend with first-guess values (`#2C2C2C`, luminosity 96%, tint 15%) | 2.5 | 82.5 |
| Fitted: Color blend at 87% plus a 60% grey layer (section 7.3) | **0.5** | **6.3** |
| For comparison: the DWM acrylic backdrop (`DWMSBT_TRANSIENTWINDOW`) | 97.5 | 125.5 |

Light mode: Quick Settings goes from 221 over black to 243 over white, so it lets through more of the background than in dark mode (about 9% against 3%), and it keeps the background's colour the same way.

| Light mode recipe | Greys, worst difference | Colours, worst difference |
|---|---|---|
| Dark-mode proportions with light colours (first guess) | 4.6 | 10.5 |
| Fitted: Color blend `#F1F1F1` at 88% plus a 45% layer of the same colour (section 7.3) | **1.3** | **1.5** |
| For comparison: the DWM acrylic backdrop | 86.4 | 105.5 |

What this settles:

- **An effect graph is needed**, but a small one: a single Color blend under a plain colour layer. Section 7.3 has the recipe.
- **The DWM acrylic backdrop does not look like Quick Settings** (fallback ladder step 2), in either theme. It is much more see-through, and the app cannot change it.
- **The grain matched too** (section 7.3 for how): a spread of 1.00 against Quick Settings' 1.02 in dark mode and 0.93 against 0.98 in light, pixel-sized like the original. Adding it changed the colour results by less than one level. Over saturated red, ours is a little stronger (1.0 against 0.75), which is invisible at normal contrast. `analyze.py --zoom` writes magnified, contrast-boosted crops to compare.
- **Not covered by the card:** the darker footer band of Quick Settings, which the page can draw itself.
- Over the stripes, Quick Settings lets a little more of the pattern through than our card (a swing of 6 levels against 2). The difference is too small to see in the captures and was not pursued.
- No blind check by a person yet. The side-by-side captures are written by `analyze.py --sheet`.

To re-run (about 1.5 minutes; it opens and closes Quick Settings nine times and clicks once inside its own window each time):

```powershell
cd experiments\flyout-exp4; cargo run --release -- shots dark acrylic
```

For light mode, switch Windows to light first and pass `light`; or capture Quick Settings once in light mode and tune the card later with `EXP4_SKIP_QS=1`, which keeps the earlier captures.

```powershell
python -I analyze.py shots 20 218 300 14 --sheet
```

The sample strip (`20 218 300 14`) fits this machine's Quick Settings layout. If the layout differs, check `side_gray50.png` and pick a plain strip.

**Experiment 6 result (2026-11-25): passed, including a real Explorer restart.**

The test is in `experiments/flyout-exp6`. It is a stand-in flyout (the composition card without the page) with a real tray icon and a global hotkey (Ctrl+Alt+Shift+F12), following the show and hide rules in section 7.3. A driver thread opens and closes it with real mouse and keyboard input, 200 cycles in eight ways, 25 each. After every cycle it checks that the flyout ended hidden and cloaked, was shown exactly once and hidden exactly once, and, while shown, was visible and the foreground window.

| Scenario | Clean cycles |
|---|---|
| Tray click to open, click another window to close | 25 of 25 |
| Tray click to open, Esc to close | 25 of 25 |
| Tray click to open, tray click again to close (must not reopen) | 25 of 25 |
| Hotkey to open, hotkey to close | 25 of 25 |
| Hotkey to open, click inside the card (must stay open), click away | 25 of 25 |
| Two tray clicks 80 ms apart | 25 of 25 |
| Tray click to open, hotkey 100 ms later, in the middle of the slide | 25 of 25 |
| `TaskbarCreated` sent, then tray click to open, Esc to close | 25 of 25 |

What it showed:

- **Taking foreground works** from a tray click and from the hotkey: refused 0 times in 200.
- **A second tray click closes the flyout and does not reopen it**, because the press on the taskbar starts the hide before the click arrives (see section 7.3, Hide).
- **Re-entry is real.** The first run crashed: hiding the flyout delivered "lost activation" in the middle of the hide code. After the fix (section 4.3), 100 messages were held and handled afterwards, one per hide while the flyout was active.
- From the tray click to the flyout fully shown: 361 ms median, 365 ms at most, of which 267 ms is the slide.
- The test icon started in the hidden-icons overflow, so clicks went to the overflow button. For the test its own entry under `HKCU\Control Panel\NotifyIconSettings` was set to show on the taskbar, and removed afterwards.

A second run of 48 cycles (6 per scenario) stopped the taskbar's Explorer process halfway through:

- **Windows did not start Explorer again by itself**, although `AutoRestartShell` is on. It seems to restart the shell only after a crash, not after the process is ended on purpose. After 20 seconds the test started it.
- **The new taskbar sent `TaskbarCreated`, and the icon was added again** at the same place. The flyout's window, hotkey and composition were unaffected.
- **All 24 cycles after the restart were clean**, as were the 24 before.
- **Start Explorer detached.** The first version of the test started Explorer as its own child, so Explorer inherited the test's output pipe and the command that ran the test never finished. The test now starts it through WMI (`Win32_Process.Create`). The app never needs to start Explorer; this matters only for tests and tools.
- Only the taskbar's Explorer process was stopped. On this machine folder windows run in a separate process (`SeparateProcess`), so they would have stayed open; where they share the process, they close.

Not covered:

- **The real panel.** Experiment 5 (WebView2) and experiment 11 (GPUI) both showed clicks in the panel keep the flyout active and clicking away delivers the deactivation, so the same results are expected; phase 5 re-runs this against the real GPUI panel.
- Clicking the desktop or the taskbar's empty space to dismiss. Section 10 keeps the mouse hook for cases where activation loss is not reported.

To re-run (about 4 minutes; it moves the pointer and clicks the tray area):

```powershell
cd experiments\flyout-exp6; cargo run --release -- 200
```

Add `--restart-explorer` to stop the taskbar's Explorer once halfway through. The taskbar is gone for about 20 seconds.

The test icon must be shown on the taskbar, not in the hidden-icons overflow; the test stops with a message if it is not.

**Experiment 5 result (2026-11-25): passed, except IME, which needs a person.** This is the WebView2 route, which the plan no longer takes (section 4.5). The results stay as the record for the settings-window fallback.

The test is in `experiments/flyout-exp5`. It loads the app's built panel (`build/index.html`, unchanged) into a WebView2 hosted as a visual inside the experiment 1 card. A small script, `panel-shim.js`, stands in for `panel-preload.js`: it carries the panel's `ipc` messages over `chrome.webview.postMessage` and answers with two test displays. That script is a first draft of the bridge in section 4.5. The test drives the panel with real Windows input (it moves the pointer, clicks, types and injects touch) and checks the result inside the page and in the messages the panel sends to the host. Same three-display layout as above, card entering from the right.

| Check | Result |
|---|---|
| Panel renders in the card | Yes, unchanged; no script errors |
| Transparent page pixels | Show the card material unchanged (0 of 17,228 pixels differ from the material alone) |
| Opaque page pixels | Exact (17,228 of 17,228 pure green in a test page) |
| Part-transparent page pixels | Blend with the material |
| Right-hand display during slide in and out, with the panel in the card | 0 pixels changed |
| Mouse drag on a brightness slider | 50 → 19 (target 20); the panel sent `update-brightness` to the host |
| Mouse wheel over a display row, 3 notches | 70 → 67 |
| Typing into the number box | `42` set the level to 42; Up arrow made it 43; both sent to the host |
| Arrow keys on a focused slider | 67 → 69, sent to the host |
| Esc | Reached the host (`AcceleratorKeyPressed`) and the page |
| Touch drag on a slider | 69 → 92 (target 90); the page saw a touch pointer |
| Cursor | I-beam over the number box and arrow elsewhere, on screen within 30 ms (see note) |
| Click in the card | Activates the flyout; focus goes to WebView2's child window in our process; no spurious deactivation |
| Click on another window | The flyout gets `WM_ACTIVATE` inactive and the page its `blur` event: the dismiss signal works |
| Accessibility tree, read from another thread as a screen reader does | Both sliders found, value read, bounds exactly where they are drawn |
| Rasterization scale changed from 1.0 to 1.5 and back | Page relayouted at once (`devicePixelRatio` 1.5, CSS width 356 → 238 → 356) |
| WebView2 start (environment and controller) | 5.2 s, every run, even with a fresh data folder (see note) |
| First panel load after that | 0.09 s |
| IME | Not tested: needs a person with an IME such as Japanese |

Notes:

- **Cursor.** Two runs missed the cursor check. Both times Windows had hidden the mouse pointer because the previous run had injected touch input, which Windows does after touch. The cursor path itself worked in every other run.
- **The 5-second start.** The time is spent inside WebView2's own `CreateCoreWebView2EnvironmentWithOptions` call, which does not return for 5.0 s, so it is not the test's waiting code. No WebView2 policies are set; two runtime versions (157 and 158) are installed. Not explained yet. It does not block the design, because the flyout's WebView2 is created at startup (section 4.5), but it should be checked on another machine and against Electron's start time.
- **The `.local` host name cost 2 s per load.** With a made-up `.local` name each page load waited 2.0 s for a network lookup. A `.example` name loads in 0.09 s. Section 4.5 is updated.
- **Setting a slider's value through the accessibility tree** changed the slider on screen but sent no brightness change. React does not notice a value set this way. This is the panel's code, not the hosting, so it most likely happens in the Electron app today too (not checked there). Keyboard arrows, which Narrator users normally use, do work. Listed in section 11.
- The panel draws its own dark background, so the material shows only around its edge. Section 7.7 now covers removing it.

To re-run (it moves the pointer and clicks inside its own windows for about 20 seconds):

```powershell
cd experiments\flyout-exp5; cargo run -- right shots
```

Use `inset` instead of `right` when there is no display to the right. It needs `build/` from the Parcel build.

**Experiment 11 result (2026-12-24): passed. GPUI is now the plan (section 4.5).**

The test is in `experiments/flyout-gpui`. It draws a copy of the panel with GPUI 0.3.0 inside the card from experiments 1 and 4, with made-up displays, so no monitor is touched. It has a tray icon and a hotkey on a helper window, as section 4.4 describes. The scripted run sends messages to its own window only: it never moves the pointer, types or takes focus. One PC, main display at 239 Hz, HDR on, 100% scaling.

| Check | Result |
|---|---|
| Ready to show | about 0.2 s (0.47 s on the first run); WebView2 took 5.5 s in experiment 5 |
| Private memory | 61 MB in one process; WebView2 used 96 MB in six processes, plus the host |
| Slide | Passed: the card moves on every frame and the text is in place at rest |
| Drag on a slider, also off the end of the slider | Passed |
| Mouse wheel, arrow keys and Home | Passed |
| Linked levels | Passed: one slider moves both displays |
| Show and hide | 15 cycles, none stuck |
| Idle, open and hidden | No redraws |
| Accessibility tree | Lists the sliders and buttons, and can set a slider |

Notes:

- **The renderer patch.** GPUI 0.3.0 puts its swap chain straight on the window. `gpui.patch` adds a hook that hands it to the app instead (section 7.3).
- **The newer compiler.** GPUI 0.3.0 needs Rust 1.100; the experiment makes 1.98.1 accept it with `RUSTC_BOOTSTRAP`. The workspace uses stable 1.101 instead (check G1 in section 4.5).
- **Rounded corners.** GPUI clips children to rectangles, so the bar at the bottom of the panel needs rounded corners of its own.

Not tested: Windows 10, other scaling, a real screen reader, touch, typing a level into the number, and losing the graphics device. Section 4.5 lists these as checks G4 to G6.

To re-run (the scripted run writes captures and `RESULT` lines):

```powershell
cd experiments\flyout-gpui; cargo run --release -- --test shots
```

### 7.9 Open questions from the research

- Whether a raw host-backdrop brush is tied to window activation. Answered for build 26300: it is not [T]. Still to check on Windows 11 22H2 and 24H2.
- Whether a DWM backdrop survives a window region, or layered opacity.
- Whether the `WM_NCACTIVATE` trick reliably keeps a DWM backdrop live.
- The exact tint, luminosity and noise values Windows uses for flyout acrylic. Answered by measurement for both themes, grain included (experiment 4, values in 7.3).
- How the real Quick Settings clips its slide.
- Host backdrop on Windows 10 Win32 windows depends on an undocumented call. Without it, reports say the brush renders black.
- Whether composition animations run at the native rate of a non-primary monitor with mixed refresh rates. Answered for this machine: Windows composes every display at the fastest display's rate (240 Hz here), so a 60 Hz display gets a fresh position on each of its refreshes [T].
- Material behaviour under HDR and remote desktop.
- When `DWMWA_BORDER_MARGINS` ships. If it does, a DWM-native clipped reveal may become possible and is worth re-testing.
- Why WebView2's environment creation takes exactly 5 seconds on this machine (experiment 5). Matters only for the settings-window fallback now.
- Whether IME composition and the candidate window work in visual hosting mode, and appear next to the text box. No longer needed for the flyout; for GPUI, IME is part of check G2. The controller bounds are set to the card's position for this, but it needs a person with an IME to check.

### 7.10 Main sources

- DWM window attributes: https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute
- System backdrop types: https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type
- Rounded corners and what disables them: https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-rounded-corners
- Acrylic guidance and fallbacks: https://learn.microsoft.com/en-us/windows/apps/design/style/acrylic
- `CreateHostBackdropBrush`: https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositor.createhostbackdropbrush
- `TryCreateBlurredWallpaperBackdropBrush`: https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositor.trycreateblurredwallpaperbackdropbrush
- Composition animations: https://learn.microsoft.com/en-us/windows/apps/develop/composition/composition-animation
- WebView2 windowed and visual hosting: https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/windowed-vs-visual-hosting
- `SHAppBarMessage`: https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shappbarmessage
- DesktopFlyouts: https://github.com/0x5bfa/DesktopFlyouts
- EarTrumpet issue on composing the animation: https://github.com/File-New-Project/EarTrumpet/issues/391
- Windows Terminal quake-mode reveal: https://github.com/microsoft/terminal/pull/9977
- wry visual-hosting pull request: https://github.com/tauri-apps/wry/pull/1762
- `webview2-com` composition controller: https://docs.rs/webview2-com/latest/webview2_com/Microsoft/Web/WebView2/Win32/struct.ICoreWebView2CompositionController.html
- Window bands: https://blog.adeltax.com/window-z-order-in-windows-10/
- GPUI on crates.io: https://crates.io/crates/gpui
- GPUI source, in the Zed repository: https://github.com/zed-industries/zed/tree/main/crates/gpui

---

## 8. Rewrite steps

Each phase ends with something that runs and a check that says it is done. Phases 1 to 3 change nothing a user can see.

### Phase 0: Safety net before any Rust

1. Add `npm test` and run it in CI.
2. Pull the pure logic out of `electron.js` and `Monitors.js` into plain modules that can be called from a script, without changing behaviour:
   - `normalizeBrightness` and `Utils.getCalibratedValue`
   - the extended-minimum split and the gamma slider mapping
   - `applyLinkedFeatures` scaling and `volume-utils`
   - time-of-day selection and interpolation
   - settings migrations in `readSettings`
   - command-line parsing in `Utils.processArgs`
   - locale mapping, taskbar registry parsing, accelerator strings
   - the capabilities-string parser
3. Write a script that runs each of these over a table of inputs and saves the results as JSON fixtures in `fixtures/`. These are the reference the Rust code is tested against.
4. Collect real data for fixtures: saved diagnostics reports, capabilities strings from GitHub issues, settings files from each era (before 1.15, before 1.16, 1.17, 1.18).
5. Record worker traffic: add an opt-in switch that logs every message between the main process and `Monitors.js` to a file. A few recorded sessions (startup, hot-plug, sleep and wake) become replay tests in phase 3.
6. Write the feature checklist from section 2 as a table with one row per behaviour. Every later phase ticks rows off. Since the UI is redrawn in GPUI rather than reused (section 4.5), the checklist also lists each visible behaviour of the panel, overlay, settings and intro windows: states, animations, keyboard use, wording, and what each control sends. It is needed before the UI port starts.

Done when: fixtures exist and CI runs the existing test.

**Status (2026-11-25):** steps 1 to 3 are done, step 2 differently from written above.

- `npm test` runs the existing tests, and the Rust workflow runs it in CI.
- The pure functions were **not** moved out of `electron.js`. The generator loads them straight from the sources with the parser the existing tests already use, and runs them with only their outside effects replaced. Nothing in `src/` changed, so the fixtures describe the shipping code exactly.
- `npm run fixtures` (`fixtures/generate.cjs`) rewrites every fixture. CI regenerates them and fails if they differ from the committed ones, so a change to the JavaScript can't leave the Rust tests checking old behaviour.
- Still open: step 4 (real data from users: diagnostics reports, capabilities strings and settings files from GitHub issues), step 5 (recording worker traffic, needed by phase 3) and step 6 (the feature checklist).

### Phase 1: Workspace and the pure logic

1. Create the Cargo workspace from section 4.6. Add `clippy`, `rustfmt`, `cargo-deny` and `cargo-nextest` to CI on `windows-2025`, building x64 and arm64.
2. `tt-protocol`: serde types for every worker message, pipe and UDP command, and UI channel (section 13).
3. `tt-settings`:
   - A struct with every key in `defaultSettings` and the seven keys the code reads but never declares (`linkedLevelsActive`, `reloadFlyout`, `disablePowerNotifications`, `disableThemeChanges`, `useTaskbarRegistry`, `idleTransitionSpeed`, `udpPort`).
   - Unknown keys are kept and written back, so a newer or older build does not lose data.
   - Every migration from `readSettings`.
   - Save to a temporary file and rename. Keep the previous file as `.bak`. Flush on quit.
4. `tt-core`: port the pure functions from phase 0, step 2. Test each against its fixture.

Done when: every fixture passes in Rust, and a settings file from each era loads and saves without losing a key.

**Status (2026-11-25): written; all tests, clippy and rustfmt pass locally. The CI workflow has not run on GitHub yet.**

| Crate | What it has | Checked against |
|---|---|---|
| `tt-settings` | Defaults in the old key order; every upgrade from `readSettings`, step for step; a typed view; atomic save | 20 sample files from before 1.15 to 1.18, including broken and oddly shaped ones: the saved file matches the old app's byte for byte. This machine's own settings file loads and saves without losing a key (run locally; real files hold private keys, so none is committed) |
| `tt-core` | Calibration and min/max, the gamma slider, the extended minimum range, feature and volume scaling, linked features, the schedule, sun times, command-line arguments, the language file, the taskbar registry value, hotkey accelerators | 13 fixtures, about 8,000 cases, including what `updateBrightness` sends for 960 slider moves. Sun times match to 0 ms |
| `tt-protocol` | Worker messages (14 to the worker, 7 back), the display record, pipe and UDP commands, the UI channels (44 from the pages, 27 to them) | 140 example messages read and write back as identical JSON; the channel lists match the names found in the sources |
| `tt-ddcci` | Only the capabilities-string parser; phase 2 adds the rest | 40 capabilities strings |

How the settings work, because it decides how safe an upgrade is:

- The file's own JSON stays the source of truth. A key nobody changed is written back exactly as read, and keys this build doesn't know are kept, so a user can go back to an older version or forward to a newer one without losing anything. The typed view reads values the way the old app did (`"5"` as 5, `1` as true) and never fails.
- Saving writes a temporary file, keeps the current file as `settings.json.bak`, then renames. A file that can't be read falls back to the `.bak` copy instead of the defaults.
- Two deliberate differences from the old app: a file starting with a byte-order mark loads (the old app reset every setting), and a `settingsVer` that isn't text skips the upgrades (the old app failed to start).

Found while porting:

- **Read JSON numbers exactly.** `serde_json`'s default number parser is off by one bit on some values (18.85 came back as 18.849999999999998). The workspace turns on its `float_roundtrip` feature; without it, settings and fixtures would drift.
- **Hotkey accelerators need a check against Electron.** Electron's parser is C++, so there is no fixture; the Rust rules were written from Electron's documentation. Two to confirm against `keyboard_util.cc` before phase 4: whether `Plus` and shifted characters add Shift, and whether `AltGr` adds a modifier.
- New JavaScript bugs, added to section 11.

Not checked yet: `cargo deny` (not installed here) and the arm64 build (target not installed here); CI does both.

**In parallel with phases 1 and 2: the flyout experiments.** Run experiments 1 to 5 from section 7.8 as a standalone prototype. They need nothing else from the rewrite, and their result decides which step of the fallback ladder (section 7.6) is the target. Done; experiment 11 later moved the panel from WebView2 to GPUI (section 4.5).

### Phase 2: Hardware crates (swap A)

1. Port in this order, each with `ttctl` commands and tested on real hardware before the next: `tt-ddcci`, `tt-displayconfig`, `tt-wmi`, `tt-hdr`, `tt-windows-utils::display_brightness`.
2. For each, write a comparison script that calls the existing `.node` module and the Rust crate on the same machine and diffs the output. Monitor identifiers must match exactly: `id`, `key`, and the three parts of `hwid`. Settings are keyed by these strings.
3. `bindings/ddcci-node`: a napi-rs binding that exports the same functions as `src/modules/node-ddcci/index.js`. Ship it in an Electron beta in place of the C++ addon, behind a setting that falls back to the old addon.
4. Port the main-process modules, which have no beta route and are tested through `ttctl` and unit tests: the rest of `tt-windows-utils`, `tt-acrylic`, `tt-ambient-sensor`, `tt-active-window`, `tt-mouse-hook`, `tt-studio-display`.

Done when: the comparison scripts show no differences on the test machines, and a beta with the Rust DDC/CI module has run for one release without new detection reports.

**Status (2026-11-25): steps 1 to 3 done on one machine; step 3's beta release and step 4 not started.**

**Status (2026-12-24): step 4 done, apart from `tt-acrylic`, which the composition material replaced (section 7).** Each crate ports its C++ or npm module, with unit tests for its pure parts and an example that was run on the test machine. The host gets them through `tt-app/src/platform.rs`; only Yoctopuce sensors (HTTP to the hub, section 6) still report unavailable.

| Crate | Ported from | Checked on the test machine | Not checked |
|---|---|---|---|
| `tt-active-window` | `node-active-window` (`ActiveWindow.cpp`): the foreground and title-change hooks, the title, the exe's description as `application`, the path, and the real app behind `ApplicationFrameHost.exe` | Real foreground changes reported; in the app, a profile matched Notepad | A Store app's frame (none was open). Port: it reports the current window as it subscribes, and each subscription has its own thread |
| `tt-windows-utils::media_status` | `windows_media_status.cc` | The manager starts; with no media session the status is "closed" | Any other status, and its events firing. Port: one watcher thread keeps the manager and caches the status (events plus a recheck every 5 s), so the once-a-second ask never waits |
| `tt-windows-utils::window_utils` | `getForegroundWindow` and `getWindowFullscreen` from `windows_window_utils.cc` | The answer with ordinary windows in front | A real fullscreen window (the rule has geometry tests). The other window helpers become direct calls in the shell |
| `tt-ambient-sensor` | `windows_ambient_sensor.cc`, on the same COM Sensor API (not WinRT, which has no sensor state and other ids) | No sensor here: an empty list and a null lux, as the C++ module gives here | Every call that reads a real sensor. Port: calls run on one worker thread in the multithreaded apartment, with a 1 s timeout |
| `tt-studio-display` | `studio-display-control` and the `usb` fallback, on HID feature reports through the `windows` crate (not `hidapi`); wired into `tt-monitors` as `Monitors.js` uses them | No Studio Display here: none found, and the worker makes the same two calls as before, so the 10 replays are unchanged | Every read and write on a real display, the serial number matching the one libusb read (saved settings use it), the XDR and the 2026 model. Writes go only to a device that is still an Apple Studio Display when it is opened |

Test machine: Windows 11, three external monitors over DDC/CI (Gigabyte GBT2729, LG GSM7707, Dell DELA0B8), no internal panel, HDR off.

| Crate | Ported from | `ttctl` | Comparison with the Node module |
|---|---|---|---|
| `tt-ddcci` | `ddcci.cc`, literally: matching order, validation methods, handle reuse, exclusion, retries | `ddcci monitors, list, get, set, caps, inputs, hl` (and `report`, since removed) | No differences in the monitor list, identifiers, capabilities strings, VCP reads, inputs, high-level reads, a second refresh reusing handles, fast detection with one display blocked, and the legacy method. A write (brightness 41 → 42 → 41) read back correctly |
| `tt-displayconfig` | `win32-displayconfig`: query, `extractDisplayConfig`, the change listener, the refresh-rate lookup | `displayconfig query, extract, refresh-rate, watch` | No differences in 26,255 values from `queryDisplayConfig` and 2,553 from `extractDisplayConfig` |
| `tt-hdr` | `windows-hdr` | `hdr displays, set-sdr` | No differences. The SDR write was only checked as refused: no display has HDR on |
| `tt-wmi` | `wmi-bridge`, on raw COM | `wmi monitors, get, set` | No differences. No display here reports brightness through WMI, so a successful set wasn't tried |
| `tt-windows-utils::display_brightness` | the gamma-ramp module, with every constant | `gamma get, set, ramp` | No differences. Each module set 95% on one display for about a second; the two ramps were identical in all 768 entries, and 100% restored the original ramp exactly. The curve maths also matches a fixture built by compiling the C++ functions unchanged (`fixtures/gen/gamma-curve.cjs`, needs MSVC) |

The comparison scripts were in `crates/ttctl/compare`. Each ran the same calls through the Node module and through `ttctl`, one after the other, and exited with 1 on any difference. They needed the C++ add-ons and were removed in the cleanup of 2026-12-27 (`RUST_CLEANUP.md`); they are in the git history.

Step 3, the binding: `bindings/ddcci-node` is a napi-rs addon with the same 14 exports as the C++ addon. `node crates/ttctl/compare/ddcci.cjs --binding` loads both addons into one Node process and runs the same sequence through each, including error objects and their `win32Code`: no differences. How it is wired into the app:

- **Setting:** `useRustDDCCI`, default off, shown as "Rust DDC/CI module (beta)" on the settings window's Debug page. Turning it on or off restarts the monitor worker with the other module and runs a full refresh.
- **Loading:** the host passes `TT_DDCCI_BACKEND` to the worker when it starts it. `node-ddcci/index.js` then loads `rust/ddcci_rs.node`, and falls back to the C++ addon if that file is missing or lacks an export. The worker logs which module it loaded, and the diagnostics report includes it (`ddcciBackend`, `ddcciBackendFallbackReason`).
- **Building:** `npm run rust-ddcci -- x64|arm64` builds the addon into the module folder. Every packaging script runs it first; electron-builder packages the file. CI installs Rust and builds it with `--required`, so a release can't ship without it. On a machine without Rust the script only warns, and the app uses the C++ addon. The C runtime is linked statically (`.cargo/config.toml`), so users don't need the Visual C++ redistributable.
- **Tested here:** the real `Monitors.js` worker, started once with each module on this machine's displays, gave identical results for a full refresh, the capabilities pass and a VCP read. With the Rust file hidden it loaded the C++ addon and said why. **Not tested:** the toggle and worker restart inside the running Electron app, and a packaged build (Electron isn't installed in this checkout).

Still to do for step 3: a beta release with the setting, and one release without new detection reports.

Design points that differ from the C++ on purpose:

- The physical-monitor handle is a type that destroys itself when nothing refers to it any more. The C++ rule that only one map may destroy a handle is gone.
- Log lines go to a callback (standard error by default), not standard output. In phase 3 the worker's standard output carries its messages.
- WMI instance names are decoded from UTF-16. The C++ converted them with the system code page and then read the bytes as UTF-8, which garbles non-ASCII names.

Found in the C++ and JavaScript (also in section 11):

- `windows-hdr.cc:241`: on Windows before 11 24H2, reading the HDR state works by setting the SDR white level, so a read writes to the display.
- `ddcci.cc:755`: the legacy method leaves `handleIsValid` uninitialized. On this machine the legacy method finds no monitors at all, in both versions, because it expects physical monitor `i` to be named `Monitor<i>`, and here they are `Monitor1` for index 0.
- `win32-displayconfig.cc:510` spells LVDS as "ldvs", and `Monitors.js:1262` relies on the misspelling. Kept.

Not covered yet: Windows 10, arm64 hardware, an internal panel (WMI), HDR on, a monitor that fails DDC/CI, display changes while running. Each needs another test machine or a person.

### Phase 3: The monitor worker (swap B)

1. `tt-monitors`: port `Monitors.js`. Keep the structure:
   - `getAllMonitors` with its fixed order of sources and the second Studio Display pass after DDC/CI.
   - Fast scan, then capabilities enrichment, with feature snapshots and their invalidation.
   - `readKnownBrightness` with its unreadable list.
   - Brightness VCP detection and the per-monitor overrides.
   - The VCP cache and `checkVCPWaitMS`.
   - The DDC sentinel file and `ddc-unstable.json`, same paths and format.
   - Method overrides (`disableWMI`, `disableWin32`, `disableAppleStudio`, `disableHighLevel`, `disableHDR`).
   - The software brightness fallback and gamma restore.
2. Put hardware access behind a trait so the worker can run against a fake set of monitors.
3. Add the `--monitor-worker` mode: read messages on stdin, write on stdout, logs on stderr.
4. Replay the sessions recorded in phase 0 against the worker with the fake backend, and compare replies.
5. Add a small adapter in `electron.js` that spawns the Rust worker in place of `fork('Monitors.js')`, behind a setting. Ship in a beta.

Done when: replay tests pass, and a beta running the Rust worker has gone one release with sleep, wake and hot-plug reports no worse than before.

**Status (2026-11-25): steps 1 to 5 written; replay tests pass; the beta release is still to come.**

- **`tt-monitors`** ports `Monitors.js` function by function, in the same order and with the same checks. `Monitors.js` relies on JavaScript's shared references (one brightness array sits in the VCP cache, the feature list and `brightnessValues` at once, so a write through one shows in the others) and on `undefined` fields vanishing from messages. Plain Rust structs would change what it reports, so the port runs on a small JavaScript-like value type (`jsval.rs`) that keeps both. Deliberate differences are marked "Port:" in the code: the WMIC fallback is gone (plan 5.3), and Apple Studio Displays came later, with `tt-studio-display` (phase 2 step 4).
- **Hardware behind one interface** (step 2): every call `Monitors.js` makes into a Node module is one `Hardware::call(module, function, args)`, with the module's own JSON shapes. `real.rs` sends each call to the phase 2 crate; `replay.rs` plays back a recording and checks the calls match.
- **`tt-monitor-worker.exe --monitor-worker`** (step 3): messages one per line on stdin and stdout, logs on stderr, below-normal priority, exits when stdin closes.
- **Recordings** (phase 0 step 5, done here): `fixtures/worker/record.cjs` runs the real `Monitors.js` with its hardware modules wrapped, and records every message in and out and every hardware call with its result. 10 sessions: 4 on this machine's monitors (start-up with each validation method, quick refreshes, brightness and contrast writes restored afterwards, settings changes such as blocking a display) and 6 on scripted hardware (a laptop panel over WMI, HDR on, DDC/CI errors and a null handle, hot-plug, crash evidence from a previous session, the gamma fallback). About 1 MB.
- **Replay** (step 4): `cargo test -p tt-monitors` feeds each session's messages to the Rust worker with the recorded hardware results. All 10 replay identically: the same hardware calls with the same arguments in the same order, and the same messages, except the two report fields that name the implementation.
- **Live, on this machine:** the real executable, started through the Electron adapter, ran the four real-hardware sessions' messages against this machine's monitors and sent the same messages as the JavaScript worker had in the recordings (`fixtures/worker/compare-live.cjs`). That includes the brightness and contrast writes, which it restored like the recordings did. It took 15 to 26 s per session where recording the JavaScript took 36 to 77 s; the two scripts pace messages similarly, but this is not a careful benchmark.
- **Electron** (step 5): setting `useRustMonitorWorker`, default off, "Rust monitor worker (beta)" on the Debug page. `src/monitor-worker/adapter.js` gives the exe the child-process surface `electron.js` uses, with 6 tests in `npm test`. If the exe is missing, fails to start or stops before it is ready, the app uses `Monitors.js` for the rest of the session without the failure dialog. Switching the setting restarts the worker. `npm run rust-worker` builds it; the packaging scripts and CI build it, and it is unpacked from the asar so it can run.

Found while doing this:

- **A phase 2 bug that only release builds show.** `tt-wmi` read each character of a monitor's name into 2 bytes, but WMI hands them over as 4-byte integers. The extra bytes overwrote the loop counter, and the optimized build looped forever. Debug builds happened to work, which is what the phase 2 comparisons had used. Fixed, and every phase 2 comparison script now also passes against release builds (`TTCTL=target/release/ttctl.exe`). Comparisons should use release builds from now on, since that is what ships.
- `getBrightnessDDC`'s fallback to the VCP cache can never work: it looks the cache up with the monitor object as the key and `"vcp_16"` instead of `"vcp_0x10"` (`Monitors.js:1688`). Ported as is.
- When DDC/CI is already loaded, `getDDCCI()` returns false, and the quick refresh re-scans only in that case (`Monitors.js:574`). Ported as is.

Not covered yet: the scan timeouts (80 s, 15 s, 8 s, 4 s) are modelled as checks at the points where the JavaScript could notice them, not as timers. No recording exercises them. Sleep, wake and real hot-plug need the app running, so they're left to the beta.

### Phase 4: Host core without windows

1. `tt-app` starts, takes the single-instance mutex, loads settings, starts logging, and runs the core loop.
2. Worker supervision: start, ready handshake, the 30 s stability timer, deadlines, crash recovery with 1 s pacing, restart after resume, deferral while Windows reports the user away, the job object.
3. The command queue: held writes while a refresh runs, newest-per-control coalescing, the "required before refresh" set, dropping writes for monitors that are gone.
4. The refresh pipeline: generations, the single queued-refresh slot, the capabilities scan and its timeout path, deferred feature writes, stale-read protection, the busy-flag ownership rules.
5. The brightness pipeline: `updateBrightness` with its redirects and per-type sends, throttles, gamma coalescing, linked levels, linked features, transitions, known-displays save and re-apply, the bad-display rules.
6. Automation: time of day, idle, light sensor, profiles.
7. Events: display change, metrics change, suspend, resume, lock, unlock, presence, internal-panel brightness, each with today's debounces and guards (section 10).
8. Outside interfaces: named pipe, UDP, command-line forwarding, `--List`.
9. Tests: drive the core with a fake worker and paused time. One test per rule in section 10.

At this point the app is usable from the command line and the pipe with no UI.

Done when: every rule in section 10 has a passing test, and the headless app survives a scripted soak of sleep, wake, hot-plug and lock cycles.

**Status (2026-11-25): steps 1 to 9 written; every section 10 rule outside the windows has a test; the scripted soak passes. Not run with real power events yet: those reach the host through phase 5's helper window.**

| Crate | What it has |
|---|---|
| `tt-host` | `electron.js` without its windows, ported function by function on a single-threaded tokio runtime: worker supervision and the held-write queue (`worker.rs`), refreshes and capabilities scans (`refresh.rs`), the brightness pipeline and gamma (`brightness.rs`), order, remaps, known displays and profiles (`displays.rs`), settings (`settings.rs`), start-up and quit (`lifecycle.rs`), hotkeys and brightness keys (`hotkeys.rs`), app profiles (`profiles.rs`), idle (`idle.rs`), time of day (`time_of_day.rs`), the light sensor (`light_sensor.rs`), power and display events (`events.rs`), the command line, pipe and UDP commands (`interfaces.rs`) and the windows' messages (`channels.rs`) |
| `tt-jsval` | The JavaScript-like value type, moved out of `tt-monitors` so the worker and host share it |
| `tt-app` | `twinkle-tray.exe`: the host, `--monitor-worker` and `--probe-wmi` in one executable; the worker in a kill-on-close job; the WMI probe; session logs in the old format; the single-instance lock with the second launch's command line handed to the first; the command pipe (current user only) and the UDP server; the user's idle time and time zone |

How it was checked:

- **Tests:** 140 in `tt-host`, on a fake worker and platform with paused time (`crates/tt-host/tests`). One or more per section 10 rule except those about windows (phase 5), each section 11 "Fix" item in these areas, and a soak (`tests/soak.rs`): 60 cycles of displays sleeping, suspend, resume with a display sometimes unplugged, slider input during the recovery, lock, a burst of display events, unlock and an occasional worker crash; after each cycle no busy flag, held write, queued refresh, block, scan or second worker is left. 31 more in `tt-app` (log rotation, the pipe's access list, UDP port fallback, the single-instance hand-off, the real worker and probe).
- **On this machine:** the headless host ran against the three DDC/CI monitors with a scratch settings folder: probe, worker, full refresh, capabilities scan, the time-of-day check, the command pipe, and a second launch with `--List` answered by the first instance. Read-only.
- **A review** of the lead's files against the JavaScript found and fixed 8 differences, the main one a capabilities scan that couldn't start leaving its slot taken, so no new scan ran.

Design points:

- **JavaScript's async order is kept on purpose.** Calling an async function runs it at once up to its first wait, so a held write flushed at the end of a refresh goes out before anything the caller sends next. `rt::spawn` and `rt::Promise` do the same; `rt::tick` stands in where a `.then` or `.finally` runs after the caller's code.
- **Everything outside the state goes through `Platform`** and its two parts, `AutomationPlatform` and `EventsPlatform`. Each method has a default that behaves as if the service were missing, which is how the headless host runs. Their doc comments say what tt-app and tt-shell must return.
- **Deliberate differences** are marked `Port:` in the code, and section 11 fixes `Fix (plan section 11):`. The core of the host is in `tt-host`, not `tt-core` as section 4.6 first said: `tt-core` stays the fixture-tested pure functions.

Fixed from section 11 in this phase: the worker send that could wait forever, the settings save not flushed at quit, the hotkey power-state code, the "Faster" transition speed, the pre-profile levels being overwritten, the light sensor's lux range, the UDP port setting, `reloadFlyout`/`recreateFlyout`, pipe and UDP `get` for features, the UDP key in the log, the client's arguments under `data`, and `set` on all displays ignoring `vcp`.

An audit after the phase 4 commit fixed, in the port: the Rust host running beside the installed app and both saving one settings file (it now refuses to start while the command pipe is served, unless `--user-data-dir` points elsewhere); a deleted settings file bringing back an old `.bak`, and a broken one being lost after two saves (it is now kept as `settings.corrupt.json`, and a broken file never replaces a good backup); closing the console skipping the quit steps; `--Overlay` rescheduling itself every 333 ms without a panel window; the schedule reading a clock fixed at start, so it missed clock changes; the app language following the regional format instead of the display language; `isWin11` written as true on Windows 10; a sun-time offset large enough to overflow; the background tick asking for a forced update check; the pre-1.16 known-displays reset never applied; and a missing laptop-panel level becoming 50%. In the Electron app's beta wiring: the fallback to Monitors.js only firing before "ready", which the worker sends before touching hardware (two stops now also fall back), and release builds not requiring the Rust parts. The section 11 rows marked "found in the audit" were fixed at the same time.

Not done: the Windows services automation needs beyond idle time and the time zone (foreground window, media status, light sensors, global hotkeys, raw input, geolocation) wait for phase 2 step 4 and phase 5, and report unavailable until then. (2026-12-24: all of them are in now, apart from Yoctopuce sensors.) The flyout and tray hooks are phase 5. The hosted app shares the Electron build's command pipe name, so it won't start while the Electron Twinkle Tray runs, except with a separate `--user-data-dir`.

### Phase 5: Shell and UI (swap C)

With the UI in GPUI (section 4.5) this is the largest phase: the UI is rewritten, not hosted. It is split so the parts that do not depend on the UI can start now, and so the flyout, the part users see most, comes first.

**5a. The shell, without windows.** None of this depends on GPUI, so it can start straight after phase 4, alongside the phase 2 step 4 crates (`tt-active-window`, `tt-ambient-sensor`, `tt-mouse-hook`, `tt-studio-display`), which the host needs for the automation that reports unavailable today.

1. Helper window for notifications: display change, power settings, session changes, raw input, taskbar-created. Until GPUI is in the workspace it runs its own message loop; afterwards it moves onto GPUI's UI thread (section 4.4).
2. Tray icon: the three icon sets in light and dark, tooltip with percentage, left click, the menu, re-creation when Explorer restarts, the icon rectangle for scroll detection.
3. Hotkeys: accelerator parser, `RegisterHotKey`, all action types, the 100 ms throttle; brightness keys with the 400 ms delay, 120 ms repeat and 10 s cap.
4. Theme and accent: registry reads, change notifications, the 2 s debounce. The result is one value for the UI (section 4.5).
5. Start with Windows: Run key for installed and portable, startup task for the Store build. Keep the Run value name `electron.app.Twinkle Tray`, so the on/off choice a user made in Task Manager carries over.
6. Updates, diagnostics report, usage ping, console and logging switches.

Done when: the host from phase 4 runs with real power, session and display events, the tray and hotkeys, and no windows, on Windows 10 and 11.

**Status (2026-12-24): steps 1 to 6 written; all tests, clippy and rustfmt pass. Run with `--dev` on Windows 11 only.**

- **New crates:** `tt-shell` (the helper window, tray, menu, hotkeys, raw input, power and session notifications, theme registry, Run key) and `tt-mouse-hook`. `tt-windows-utils` gained the power-events, brightness-keys and app-startup modules that replace the C++ add-ons.
- **The core:** the tray, theme, updates, start-up option, usage ping and report logic is in `tt-host` (`tray.rs`, `theme.rs`, `updates.rs`, `shell.rs`), behind a third platform part, `ShellPlatform`. The accent colours have a fixture from the `color` library.
- **Threads:** as in section 4.1, the main thread runs the helper window's loop and the core runs on its own thread, which owns all state. Settings cross between them as JSON once at start.
- **The executable is now a Windows (GUI) program**, so starting with Windows opens no console. `--dev` and `--console` attach to the terminal it was started from; `--show-console` opens one.
- **HTTP** uses WinHTTP (section 6). A downloaded installer only runs if its Authenticode signer matches the running app's; an unsigned dev build logs that and keeps the old size check.
- **Checked by hand:** the tray icon appears and has a rectangle; a colour change runs the 2 s accent update; a mouse move over the tray resumes the mouse hook; a second launch with `--List` prints through the first instance; closing the helper window runs the quit steps, removes the icon and ends the process.
- **Not checked yet:** Windows 10, real clicks on the tray and its menu, an Explorer restart, sleep, lock and display changes, signing out, the Store start-up task in a packaged build, and an update download end to end.
- **Known gaps:** the native tray menu is always light (Electron's followed dark mode; matching it needs undocumented uxtheme calls). `dark/fluent.ico` has no 20×20 image. The menu's window-only debug items, `nativeTheme`, and the portable build's `is_portable` wait for phases 5c and 6. Until the flyout exists, the host processes settings once after start-up, as the flyout's first `request-settings` did. The shell needs Windows 10 1703 or later.

**5b. GPUI checks.** Run checks G1 to G7 from section 4.5. G1 (stable Rust, no `RUSTC_BOOTSTRAP`) gates GPUI entering the workspace. G2 and G3 must pass before the settings window starts; G4 and G5 before the flyout ships. Bring the patched renderer into `vendor/` and `tt-ui` into the workspace once G1 passes.

**Status (2026-12-24): G1 passed and GPUI is in the workspace; G3 partly passed; G2 and G7 researched; G4 to G6 need other machines or a person.**

- **G1:** stable Rust 1.101 builds GPUI with the static C runtime, for x64 and arm64 (arm64 cross-compiled, not run). The workspace and both CI workflows pin 1.101.0, and `rust-version` is 1.100. The experiment's scripted test gives the same results on 1.101 as on 1.98.1.
- **In the workspace:** `vendor/gpui_renderer_d3d11` (the published crate plus `vendor/gpui_renderer_d3d11.patch`, through `[patch.crates-io]`) and `crates/tt-ui`, which has the theme value and `examples/text_check.rs` for G3. `cargo deny` passes: GPUI's crates use allowed licences. Fixing it needed `serde_json`, `serde` and `pin-project-lite` updated, because newer advisories hit the versions the lock file had.
- **G3, compared with the same strings in Edge, which uses today's engine.**
  - Single lines match Chromium in all nine languages tested: Arabic joins its letters, mixed Arabic or Hebrew with Latin text reads in the same order, and Bengali, Hindi, Tamil and Thai shape the same.
  - **Fails: wrapped right-to-left paragraphs put their lines in reverse order**, so a paragraph starts with its last line. This is GPUI issue 438, and its own tests expect it. The flyout's labels are single lines, but the settings window's descriptions wrap. Before 5d, either fix line wrapping in a vendored GPUI, or have `tt-ui` break those paragraphs into lines itself.
  - **Thai:** GPUI logs that it has no line-break data for Thai, which has no spaces between words, so wrapped Thai text may break in the wrong places. Single lines are fine. Check with a long Thai paragraph before 5d.
  - Not checked: typing and caret movement in right-to-left text boxes, and Arabic combining marks, which GPUI's tests say it places wrongly.
- **G2:** use `gpui-component` (pinned with `=`) for the text box, select, switch, time field and formatted text, and write the hotkey recorder and the reorderable list in `tt-ui` on GPUI's drag and drop. Decide after trying it: check its controls with Narrator, and what it adds to the executable's size.
- **G7:** a still image first; Media Foundation playback later if the motion matters. GPUI can play GIF and WebP, but decodes every frame into memory up front.
- **Not run:** G4 (Windows 10, 125% to 200% scaling, mixed DPI, arm64 hardware), G5 (Narrator and NVDA) and G6 (losing the graphics device). They need other machines, a person, or the Windows graphics tools.

**5c. The flyout and overlay in GPUI.**

1. Port the panel in `tt-ui`, starting from `experiments/flyout-gpui`: sliders per display, link toggle, turn-off and settings buttons, feature sliders (contrast, volume, power, input, custom VCP), the SDR slider, the update banner, Windows 10 and 11 styles, light and dark, the accent colour, translations.
2. Wire it to the host through the UI messages (section 13.4), replacing the made-up displays.
3. The flyout and overlay window, following section 7.3 at the ladder step chosen from the experiments. Then run experiments 2 and 6 to 10 against the real panel.
4. A screenshot comparison against the React panel in each theme and style, using the captures the experiment already writes.

Done when: the flyout and overlay rows of the feature checklist are ticked.

**Status (2026-12-24): steps 1 to 3 written, and the app runs with the GPUI flyout; the slide, the overlay and the screenshot comparison are not checked on screen yet.**

- **The checklist** (phase 0 step 6) now exists for the panel and overlay: `FEATURE_CHECKLIST.md`, 237 rows from the React code, each control with the message and payload it sends. Its Bug rows are new candidates for section 11; the Rust panel fixes C48, C35, C58, K8 and K16 and keeps the rest as today, marked with the row id. Its Rust column isn't ticked yet.
- **`tt-ui`:** the panel and both overlays, as a model with no window (`PanelModel`, 40 tests on the worker fixtures) under a thin GPUI view. It sends and takes the same messages as the React panel. `cargo run -p tt-ui --example panel` draws 16 scenes (Windows 10 and 11, light and dark, features, opaque, overlays) for comparing by eye.
- **`tt-shell::flyout`:** the window, composition card, Acrylic with grain (experiment 4's recipe), Mica, solid, the slide and its state machine (toggle, interrupt, the 300 ms guard), the overlay without activation, and placement for all four taskbar edges, auto-hide and the taskbar overrides, as pure functions with 21 tests. A slide that never reports its end is ended after 567 ms. The helper window now runs on GPUI's loop (`create_hosted`).
- **`tt-app`:** GPUI owns the main thread. The core sends the host events and the flyout's show, hide and overlay requests over a channel (`ui_link`); the UI thread mirrors the flyout's state for the core, so the core never waits on it. The panel's messages go to the core, except the window's own (`blur-panel`, `open-settings`). A click outside the open panel or overlay closes it, as the mouse hook did. Calls that move or resize the window run outside GPUI's updates, or GPUI misses them.
- **Ending the session:** GPUI exits the process 200 ms after its quit hooks start. The UI thread's hook holds the thread (still answering the core's calls) until the core has done its quit steps, for up to 5 s.
- **Checked by hand,** with the displays asleep: a posted tray click opens the flyout flush with the bottom-right of the main display's work area with the 7.3 window styles, a second click hides and cloaks it, a third opens it again with the core's refresh, and closing the helper window ends the app. `tt-shell`'s check program confirmed nothing is drawn outside the window, resizing while hidden, the overlay, Esc and losing focus.
- **Not checked yet:** the slide itself and the material on screen (Windows runs no composition animations while the displays are off), real clicks, wheel, drag and keyboard in the real panel, the overlay from a real hotkey, Windows 10, and step 4's side-by-side comparison with the React panel.
- **Changed from Electron:** `restartPanel` keeps GPUI's window and only resets the panel to hidden. The overlay can't be focused, even by a click. Opening the settings window waits for 5d.

**5d. The settings and intro windows in GPUI.**

1. The controls chosen in check G2.
2. Settings window: frameless with the custom title bar, Mica, min and max sizes, external links opened in the browser. Port page by page: General, Monitors, Features, Time, Hotkeys and profiles (with recording mode for hotkeys), Light sensor, Updates, and the hidden Debug page.
3. Intro window, with the video as decided in check G7.

If the settings window falls far behind the flyout, section 4.5 describes a WebView2 fallback for that window alone.

Done when: every row of the feature checklist is ticked on Windows 10 and Windows 11, x64 and arm64.

**Status (2026-12-24): steps 1 to 3 written, and the app opens both windows; typing, the hotkey recorder, drag and drop, the display cards with real displays, and Windows 10 are not checked on screen yet.**

- **Controls (G2):** `gpui-component` 1.1.0, pinned with `=`, for the text box, select, switch, time field, slider and formatted text. A trial build showed Windows' accessibility tree gets each control's role, value and state, and every one takes keyboard focus. It adds about 15 MB to the executable. Two of its dependencies use 0BSD and CC0-1.0, now in `deny.toml`'s allow list. The hotkey recorder (Electron accelerator names; Tab moves on instead of being trapped) and the reorderable list (drag, or Alt+Up and Alt+Down) are in `tt-ui`.
- **Wrapped text (G3):** `tt_ui::paragraph` breaks a paragraph into lines in reading order with ICU4X's dictionary segmenter, then draws each line as a single line, which GPUI already gets right. Hebrew, Arabic, Persian, Kurdish, English, Bengali, Hindi and Tamil match Edge line for line; Thai and Japanese match when both use the same font. Thai now breaks between words (the dictionaries add about 1 MB). GPUI also left kerning off on Windows, which moved line breaks; every window's root now turns it on (`tt_ui::text::kerning`). Not fixed: digits in brackets after Hebrew order differently from Chromium, even on one line.
- **Settings window** (`tt_ui::settings`): `SettingsModel` holds the state with no window, so each page's rules have unit tests fed from `fixtures/`. All eight pages are ported, one file each in `pages/`, with the checklist's row ids in comments. Fixed, as `// Fix (checklist …)`: SW14, SW23, SW48, ST8, ST10, SH13, SH19, SH28 (in the host's profile matching), SU7 and SX3. Everything else the checklist calls a bug is kept, for section 11.
- **Intro window** (`tt_ui::intro`): the video is four of its frames shown in turn, 2.3 s each (about 200 KB). A single still lost the drag of the icon onto the taskbar. Windows 11's border and corners are turned off on its see-through window, as Electron's had none. The card fades in but no longer grows, as GPUI can't scale an element.
- **App:** the panel's gear and the tray menu open the settings window (one at a time), host events reach it, and its links open in the browser (only `http`/`https` and the three named links). Only the settings window may start hotkey recording (MS15). Opening it sorts the time adjustments; closing it sends what is still waiting and stops hotkey recording. The intro opens at start when `userClosedIntro` is false, and its Close button saves the flag.
- **Checked in a run** with `--dev` and a scratch folder, clicking by posting messages to the app's windows: the intro shows on a first run and Close saves the flag; the gear opens the settings window with the saved settings and accent colour; a switch saves and restores; every page opens; the close button and quitting work. The displays were asleep, so the run found none.
- **Captures** of every page in the four styles come from `cargo run -p tt-ui --example settings` (and `settings_time`, `settings_hotkeys`, `settings_displays`, `settings_pages_general`, `intro`).

### Phase 6: Packaging and upgrade path

1. NSIS installer written by hand, same install directory (`%LocalAppData%\Programs\twinkle-tray`), same executable name (`Twinkle Tray.exe`), same silent switches, per-user.
2. **Upgrade from the Electron build.** The current updater downloads the first asset of a GitHub release and runs it, and the current uninstaller deletes app data. The new installer must remove the Electron files and uninstall entry without running that data-deleting step. Test this from at least three older versions.
3. Portable zip with settings in a `config` folder beside the executable.
4. MSIX for the Store: manifest with full trust, the startup task, the `Twinkle-Tray.exe` alias, same identity name and publisher; built with `makeappx` in CI for x64 and arm64.
5. No WebView2 check is needed: the UI does not use it. (If the settings-window fallback in section 4.5 is used, add the Evergreen bootstrapper and a message with a link in portable.)
6. Code signing for the installer and executable. An unsigned Rust build will meet SmartScreen with no reputation.
7. Check the winget, Chocolatey and Scoop manifests still install the new build.

Done when: a clean install, an upgrade from Electron and an uninstall all work for each package type, and settings survive the upgrade.

**Status (2026-12-25): done on one PC, for x64; arm64 packages build but haven't been installed.** `packaging/build.ps1` builds the packages into `dist/rust`, and `packaging/README.md` describes them. Decided: no code signing. The Store signs its package, and the GitHub builds stay unsigned.

| Step | State |
|---|---|
| 1. Installer | `packaging/nsis/installer.nsi`: a one-click, per-user NSIS installer (9.6 MB, against Electron's 88 MB). It keeps electron-builder's folder, exe name, uninstall entry (`5cfff8db-…`, winget's ProductCode), display name, uninstall strings and switches. The exe gets the app icon and the Electron exe's version details from `tt-app/build.rs`. |
| 2. Upgrade from Electron | The installer closes the app: a Rust app through its helper window, so it saves its settings, and anything else after 3 s, with plain Windows calls (no WMI or PowerShell). It then deletes the Electron files itself, never runs the Electron uninstaller, and takes over the uninstall entry. Going back to an Electron installer works too: that installer runs this uninstaller with `--updated`, which keeps the settings. Tested in Windows Sandbox (`packaging/sandbox/run.ps1`) from the real 1.14.8, 1.16.7, 1.17.2 and 1.18.0-beta2 installers. Each run started the Electron app, set a setting, ran the Rust installer as the Electron updater does (no switches, with Electron running), reinstalled over the running Rust app silently as winget does, and uninstalled: 33 of 33 checks each. Going back to 1.17.2 after a fresh install: 19 of 19. A test build with its own identifiers runs the same logic beside a real install (`packaging/test-local.ps1`, 31 checks). |
| 3. Portable | The `portable` feature: settings in `config\` beside the exe, other files in `%APPDATA%\twinkle-tray-portable`, as Electron's portable build did. The Electron portable build kept its settings in `resources\config`; they are copied across on first start. Checked in the Sandbox: unzipped over an Electron portable folder, it ran with the old settings and left the installed build's folder alone. |
| 4. Store | `packaging/appx`: same identity, publisher, application id, `app\` folder, startup task id (`SlackStartup`) and alias. MinVersion rises to 1809. Registered and run in the Sandbox: the alias, the startup task and the package's `twinkle-tray-appx` folder are right. Windows only installs unsigned packages that have a startup task or alias in developer mode, from the folder, so tests register the folder. |
| 5. WebView2 | Not needed. |
| 6. Signing | Not done, by decision. Instead, the update check compares the download's SHA-256 with the checksum GitHub publishes for the file. GitHub has one for every file uploaded since mid-2025. The Authenticode check only applies if a build is ever signed. |
| 7. Package managers | winget and Chocolatey (`brogers5/chocolatey-package-twinkle-tray`) run the installer with `/S` and the uninstall strings as written, so they need no change. **Scoop's manifest** (`ScoopInstaller/Extras`, `twinkle-tray.json`) unpacks electron-builder's inner `app-64.7z`, which the new installer doesn't have. Its `Expand-7zipArchive` step must go before the first Rust release reaches it. |

Found while testing, and not changed: a fresh Rust app writes no settings file until a setting changes. Electron wrote an empty `{}` file at start, which also held nothing until a change, so nothing depends on the difference.

Also in this phase:
- The tray icon now uses Electron's icon number (3). Windows remembers "show on the taskbar" by the exe path and that number, so a pinned icon stays pinned after the upgrade.
- The Rust CI build job packages both architectures and uploads the files. It hasn't run on GitHub yet.
- Not checked: installing the arm64 packages (no arm64 PC), Windows 10, and the Scoop manifest with 7-Zip.

### Phase 7: Beta, soak, release

1. Release on the existing `beta` branch setting. Electron stays on `master`.
2. Keep both builds reading and writing the same settings format until the Rust build is the default, so a user can go back.
3. Compare usage-ping counts and issue reports between the two for one or two beta rounds.
4. Promote to `master`. Keep the last Electron release available for one cycle.
5. Remove `src/electron.js`, `src/Monitors.js`, the React UI and its build, the C++ modules, the napi binding and the Electron build. Keep `src/localization`, which the Rust app reads.

### Phase 8: removed

Earlier drafts had an optional phase 8 that moved the UI to Rust after the first Rust release. With the UI in GPUI from the start (section 4.5), that work is in phase 5.

---

## 9. Additions that matter for a stable rebuild

These are not in the current app, or are there only informally. Each is cheap next to the cost of a regression in an app that controls people's screens.

### Safety

1. **Gamma ramps must never be left dark.** Today a ramp outlives a crash until Windows next resets it. Add:
   - a marker file written when the app first changes a ramp and removed on clean exit;
   - on start, if the marker exists, reset every display to an identity ramp before doing anything else;
   - the host restores ramps itself when the worker dies, as it does today on quit;
   - a panic hook that restores ramps before the process ends.
2. **Worker containment**: job object, deadlines, restart pacing, as in section 4.2.
3. **Crash reports**: a panic hook that writes the message and backtrace to the session log, and a minidump on hard crashes (`crash-handler` and `minidumper`). The diagnostics report includes the last one.
4. **Settings cannot be lost**: atomic save, a `.bak` copy, a flush on quit, unknown keys preserved. If the file does not parse, keep it aside as `settings.corrupt.json` and tell the user, where today it is silently replaced.

### Correctness

5. **Fixtures from the JavaScript** (phase 0) so the maths matches today's exactly.
6. **A fake monitor backend** so refresh, queueing and recovery logic is tested without hardware and with controlled time.
7. **Replay of recorded worker sessions**.
8. **One test per rule in section 10.** That list is the app's accumulated experience and it is the easiest thing to lose in a rewrite.
9. **Typed messages everywhere.** Every UI, worker, pipe and UDP message is a serde enum. Unknown or malformed input is rejected and logged in one place. This replaces checks like "non-finite levels become 0" scattered through the code.
10. **Unsafe code only in the hardware and shell crates**, each call wrapped in a safe function with the handle owned by a type. `tt-core`, `tt-settings` and `tt-protocol` forbid unsafe.

### Operations

11. **Threading rules written down and enforced**: GPUI, the helper window and all windows on the UI thread; WMI and WinRT calls on background threads with the right COM apartment; the mouse hook alone on its thread; state only on the core thread.
12. **A handle and memory soak test** in CI or before release: run refresh cycles for an hour against the fake backend and against one real monitor, and check handle and memory counts stay flat.
13. **A manual release checklist** for what cannot be automated: sleep and wake, lid close, dock and undock, remote desktop, fast user switching, lock screen, Explorer restart, taskbar on each edge, auto-hide, mixed DPI, HDR on and off.
14. **Log format and retention kept** (session files, three kept, 50 MB cap, same tags) so existing support habits still work.

### Security

15. **No page with Node access.** The UI is Rust in the same process, so there is no web page to lock down. Should the settings-window fallback in section 4.5 be used, that page gets no Node access and can only send the listed messages.
16. **Restrict the named pipe to the current user.** It is always on and has no key today.
17. **Stop logging the UDP key.**
18. **Verify updates before running them**: check the Authenticode signature of the downloaded installer matches the running app's publisher. Today only the file size is checked. (Phase 6: the GitHub builds stay unsigned, so the Rust app checks the file's SHA-256 against the checksum GitHub publishes for it, and the signature only when the running app is signed.)

### Things to keep because users rely on them

19. Every `disable*` and `use*Event` switch on the Debug page. They are how users work around drivers and docks.
20. The `--dev` mode with its separate `-dev` files, so a development build can run beside an installed one.

---

## 10. Behaviour that must not regress

Each line is a rule the current code enforces, usually added after a bug report. Each needs a test in phase 4.

**Worker lifecycle**

- Probe WMI in a throwaway process, killed after 2 s.
- Do not start the worker or touch displays while Windows reports the user away. If startup skipped it, start on the presence event.
- Restart the worker after every resume. Wait `wakeRestoreSeconds` (default 8 s) before the refresh that follows.
- The post-resume refresh waits at most 30 s for other work to clear. Recovery counts as done only if a refresh actually completed; otherwise unlock retries.
- Drop hardware events during resume recovery.
- Pace crash restarts by 1 s. Show the failure message once, and not again until a worker has stayed up 30 s.
- A deliberate stop never triggers crash recovery. A worker ended by a signal counts as exited.
- A new worker always gets a full inventory refresh, and its ready message clears a stale busy flag.

**Refresh and write ordering**

- Hold writes during a refresh or scan. Keep only the newest per control.
- Drop held writes for monitors that are gone.
- Before a queued refresh, send settings and cache flushes but not writes.
- A reading that began before an app write, or while one is queued, never overwrites the app's value.
- A generation counter discards superseded results.
- Only the refresh or scan that set a busy flag may clear it, and it always clears it.
- A stale sliders lock is cleared when the flyout opens.
- A scan timeout restarts the worker and keeps the fast results. A commit failure after a scan does not restart the worker.
- Feature writes made during a scan are deferred, replayed after it, and survive a superseding refresh.
- A single VCP read waits for the worker to be idle.
- A light read falls back to a quick refresh if a monitor is unreadable.

**Rate limits**

- Quick refresh at most every 5 s.
- Refreshes pause for twice `updateInterval` after user input.
- One throttle per control, each with its own timer.
- Gamma writes are coalesced.
- Hotkeys throttle at 100 ms. Brightness-key repeat is 120 ms and stops after 10 s.
- Raw input is registered only while a brightness-key hotkey exists or the settings window is recording.
- The mouse hook is paused when not needed.
- Theme changes debounce 2 s. Settings saves debounce 333 ms. Known-displays saves debounce 3 s.

**Re-apply guards**

- Ignore the first display-change event after startup.
- For 30 s after startup, re-apply current values, not saved ones.
- No automatic re-apply within 5 s of user input.
- Skip displays on the bad-display list (`monitor-rules.json` and `userSkipReapply`) during event-driven re-apply; release the block 800 ms late.
- Do not save known displays while idle.
- Re-apply twice on return from idle.
- Stop transitions when recently woke or away. "Recently woke" lasts 15 s.
- Cancel pending hardware timers when displays sleep.
- Ignore Windows brightness events for 500 ms after writing the internal panel.
- Brightness keys skip the internal panel.
- Attach event listeners 5 s after startup.

**Gamma**

- No ramps while HDR is active.
- Minimum ramp level 20.
- After Windows resets ramps, restore them, and treat only an exact return to 100 as a reset.
- Re-apply ramps after known brightness.
- On quit, stop the worker first, then restore ramps.
- Only undo ramps the app set.
- Floor tolerance of 4 hardware percent, and the pinned-floor set, for panels that read back above 0.

**Input checks**

- Reject non-finite levels.
- Volume is an integer from 0 to 65535. A reported maximum of 65535 with a current value of 100 or less is treated as 100.
- An empty cycle list must not leave a hotkey marked busy.

**Window and shell**

- Close the flyout on a click outside, detected by the mouse hook, because focus loss is not always reported.
- The "taskbar really hidden" check that compares monitor bounds with the work area.
- Optional tray re-creation and flyout reload after hardware events.
- The app keeps running with no windows open.

---

## 11. Existing bugs to decide on

A rewrite will either copy these or fix them. Decide each one deliberately. Recommended: fix all in the "fix" group during phase 4 and list them in the release notes.

**Fix**

| Bug | Where |
|---|---|
| Hotkey `powerState` reads 0xD6 but writes 0xD2 | `electron.js:1933`, `:2021` |
| Transition speed "Fast" saves `faster` but the code checks `fast` | `electron.js:3613` |
| UDP start reads `udpPort`, which is never set, so `udpPortStart` is ignored | `electron.js:1359` |
| Hardware-change path reads `reloadFlyout`, resume reads `recreateFlyout`, the UI sets only the first | `electron.js:5527`, `:5610` |
| Pipe and UDP `get` for contrast, volume and power state always returns -1 | `electron.js:6441` |
| The UDP key is written to the log on every message | `electron.js:6383` |
| A send can wait forever if the worker start was refused while Windows is idle | `electron.js:250` |
| A pending settings save is not flushed at quit | `electron.js:1255` |
| Switching between two brightness profiles overwrites the saved pre-profile levels | `electron.js:4392` |
| Light-sensor change detection uses the default lux range, not each display's | `light-sensor/sensors/*` |
| Profile overlay options are mislabelled in settings (fixed in the port) | `SettingsWindow.jsx:1920` |
| Settings are re-processed, including a registry write and tray rebuild, on every tray click (fixed in the port: they are only sent) | `electron.js:2358`, `:4986` |
| Setting a slider's value through the accessibility tree moves the slider but sends no brightness change (seen in experiment 5; most likely the same in Electron) | `Slider.jsx:87` |
| The bundled command-line client sends its arguments under `data`, but the host reads them from the top level. Only `list` works, because it takes none | `Utils.js:38`, `electron.js:6368` |
| Pipe and UDP `set` with `monitor: "all"` always sets brightness, whatever `vcp` says | `electron.js:6468` |
| The panel's `setVCP` handler uses variables that don't exist after sending, so it throws on every send | `panel-preload.js:426` |
| A settings file that starts with a byte-order mark resets every setting; a `settingsVer` that isn't text stops the app from starting (the Rust port already handles both) | `electron.js:1044`, `:1064` |
| On Windows before 11 24H2, reading a display's HDR state sets its SDR white level | `windows-hdr.cc:241` |
| The legacy DDC/CI method leaves `handleIsValid` uninitialized | `ddcci.cc:755` |
| WMI monitor names with non-ASCII characters come out garbled (the Rust port already decodes them correctly) | `wmi-bridge.cc:112` |
| The DDC/CI brightness fallback to the VCP cache can never match: wrong key and wrong code name | `Monitors.js:1688` |
| Going to sleep clears the two display-change timers but leaves them set, so later metrics-change re-applies skip themselves until another display change completes (found in phase 4; fixed in the port) | `electron.js:4169` |
| A display-change timer that ends resets `handleChangeTimeout2` even when a newer event replaced it, so resume and presence can no longer cancel the newer one (found in phase 4; fixed in the port) | `electron.js:5563` |
| A volume hotkey offset below 0 is sent as a negative value, which a DDC/CI u16 wraps to full volume (fixed in the port) | `electron.js:1944` |
| A worker that dies before it is ready leaves "starting" set, so no worker starts again until a resume, and every send waits for it forever (found in the audit; fixed in the port) | `electron.js:248`, `:368` |
| A write in the moment after quit can start a new worker, which could undo the gamma ramps quit just restored (found in the audit; fixed in the port) | `electron.js:248`, `:368` |
| Writing a linked feature cancels the transition that moved brightness, so it stops after one step (found in the audit; fixed in the port) | `electron.js:3285` |
| A full refresh asked for while the queued one runs is merged into it and then dropped, and the running refresh's result is discarded, so the display list stays stale (found in the audit; fixed in the port) | `electron.js:2720` |
| With idle dimming off, the short idle check starts at 3 minutes but "wakes" against the 5-minute setting, so brightness is re-applied every few seconds until 5 minutes (found in the audit; fixed in the port) | `electron.js:5741`, `:5783` |
| `--Set`/`--Offset` or pipe and UDP `set` with a value that isn't a number stores NaN as the brightness (found in the audit; fixed in the port) | `electron.js:6203`, `:2194` |
| Legacy `{ id, order }` display order entries without a number sort inconsistently (found in the audit; fixed in the port: they go last) | `electron.js:1018` |
| An attached 2026 Studio Display (product 0x1118, found by the `usb` fallback) makes `getStudioDisplay` throw, because the fallback's objects have no `getModelName`, so no Studio Display is found at all (found in phase 2 step 4; fixed in the port: it is named "Apple Studio Display") | `Monitors.js:1054` |

**Decide (behaviour change users may notice)**

Decided 2026-12-24: fix all of these, except brightness being sent only once a drag rests (C20), which stays as it is for now. Fixed in the port, each marked in the code and the checklist with its row id: the layout depending on display order (C13), the remap re-send lost while hidden (C25), linked levels moving hidden displays (C29), the SDR slider not following new data (C42), the lock leaving the wheel, keys and buttons working (C55), the overlay's row count (O12), the "aggressive" overlay minimising the settings window for the panel too (S7), and on the settings pages SG14, SG23, SF17, ST3, ST13, SH6 and SH7, SH21, SL8, SD4, SD11, SD20, IW8 and IW9. The right-hand taskbar placement (W15), the overlay's position (O13) and the Windows 10 overlay's acrylic (O11) don't happen in the port's design.


| Behaviour | Where |
|---|---|
| Time of day does not wrap: before the first event of the day, nothing applies (fixed in the port: the day's last event carries on from yesterday, and an animated schedule blends from it) | `electron.js:5863` |
| The metrics-change handler uses 7 s for its debounce and 3 s for its block from the same setting (fixed in the port: the block lasts as long as the debounce) | `electron.js:5668` |
| Studio Display is not counted in the tray percentage (fixed in the port) | `electron.js:4880` |

**Do not port (dead code)**

- The native panel animation path (`setWindowPos` is a stub).
- `killWhenIdle`, `forcedFocusID`, `shouldShowPanel`, the `ddcciModeTestResult` handler.
- The `debug.log` file, the `apply-last-known-monitors` and `force-refresh-monitors` channels.
- `toggleEnabledDisplays` and the display-config restore functions.
- The WMIC path.

---

## 12. Risks and open questions

| Risk | Why it matters | What reduces it |
|---|---|---|
| DDC/CI behaves differently in the port | Monitors and drivers are fragile, and matching handles to devices has no documented rule | Literal port, comparison scripts, the napi beta in phase 2 |
| Monitor identifiers change format | Every per-display setting is keyed by them | Byte-for-byte comparison in phase 2 |
| The upgrade from Electron loses settings | The old uninstaller deletes app data | Phase 6 step 2, tested from several old versions |
| The flyout does not look or move right | It is the face of the app; experiments 1, 3, 4, 5 and 11 passed | A person's side-by-side look before phase 5c; the screenshot comparison against the React panel; the fallback ladder in 7.6, whose last step is a solid background |
| The rewritten UI misses behaviour the React UI had | Nothing from the React UI is reused | The feature checklist (phase 0 step 6) before the port; the React UI as the reference while porting; screenshot comparisons |
| GPUI changes or stalls | It is before 1.0, and the whole UI depends on it | Pin the exact version; keep the renderer patch small and offer it upstream; keep app logic out of `tt-ui` so another renderer stays possible |
| GPUI needs a newer compiler than stable Rust | Release builds cannot use `RUSTC_BOOTSTRAP` | Check G1 gates GPUI entering the workspace; 5a needs no GPUI and can go first |
| GPUI gaps on Windows: right-to-left text, screen readers, Windows 10, arm64, a lost graphics device | Users in those groups lose the UI or parts of it | Checks G3 to G6 before the flyout ships |
| The `windows` crate moves the composition APIs | The flyout is built on them | Pin the version; check before upgrading |
| Timing logic changes subtly | Much of the stability logic is timing | Core tests with controlled time, replay tests |
| Studio Display and Yoctopuce cannot be tested without hardware | Small user groups, easy to break | Ask for beta testers with the hardware; keep `disableAppleStudio` |
| arm64 | Fewer testers | Build in CI from phase 1; test on a real device before release |
| Scope | 9,000 lines of JS logic plus 4,300 of C++, and now 5,000 of UI | The three swaps ship separately; phases 1 to 3 give value even if the shell is never replaced; phase 5 is split so the flyout comes before the settings window |

Open questions:

1. Answered 2026-12-24: the UI is all Rust, drawn with GPUI (section 4.5).
2. Is code signing available? It affects phase 6 and the update check in section 9.
3. Should the first Rust release keep exact settings compatibility both ways (so users can go back), or only forwards? The plan assumes both ways until the Rust build is the default.
4. Are the pipe and UDP protocols used by third parties in ways beyond the documented commands? If so they need the same care as the command line.

---

## 13. Appendix: compatibility surfaces

Things outside the code that existing installs, scripts and package managers depend on.

### 13.1 Files and names

| Item | Value today |
|---|---|
| Config directory, installed x64 | `%APPDATA%\twinkle-tray` |
| Config directory, arm64 | `%APPDATA%\twinkle-tray-arm64` |
| Config directory, Store | `%APPDATA%\twinkle-tray-appx` (virtualized by the package) |
| Config directory, portable | `config\` beside the app |
| Files | `settings.json`, `known-displays.json`, `mica.jpg`, `update.exe`, `ddc-unstable.json`, `ddc-probe.lock`, `logs\session-*.log` |
| Dev suffix | `-dev` on settings, known displays and logs |
| Settings format | Tab-indented JSON, whole object |
| Install directory | `%LocalAppData%\Programs\twinkle-tray` |
| Executable | `Twinkle Tray.exe` |
| Run key value | `electron.app.Twinkle Tray` under `HKCU\...\CurrentVersion\Run` (keep the name; the old uninstaller also removes it by this name) |
| App ID | `com.xanderfrangos.twinkle-tray` |
| Store identity | `38002AlexanderFrangos.TwinkleTray`, alias `Twinkle-Tray.exe` |
| Variant detection | By package name today (`twinkle-tray-appx`, `-portable`, `-arm64`). In Rust (`tt-app/src/variant.rs`), portable is the `portable` feature, the Store build is the one with a package identity, and arm64 comes from the build target. Each keeps its Electron folder |

### 13.2 Worker protocol

| Host → worker | Fields |
|---|---|
| `refreshMonitors` | `fullRefresh`, `generation` |
| `readKnownBrightness` | `requestId`, `readDDC`, `includeFeatures` |
| `enrichMonitorCapabilities` | `generation` |
| `brightness` | `brightness`, `id` (none for the internal panel) |
| `sdr` | `brightness`, `id` |
| `gamma` | `brightness` (20–100), `id` |
| `vcp` | `monitor` (hwid joined by `#`), `code`, `value` |
| `getVCP` | `monitor`, `code` |
| `flushvcp` | — |
| `settings` | whole settings object |
| `ddcBrightnessVCPs` | map of hwid[1] to code |
| `localization` | `GENERIC_DISPLAY_SINGLE` |
| `wmi-bridge-ok` | `value` |
| `getReport` | — |

| Worker → host | Fields |
|---|---|
| `ready` | — |
| `refreshMonitors` | `monitors`, `generation`, `canEnrichCapabilities` |
| `knownBrightness` | `brightness`, `unreadable`, `requestId` |
| `monitorsEnriched` | `monitors` or false, `generation`, `failed` |
| `getVCP::<monitor>::<code>` | `monitor`, `code`, `value` |
| `getReport` | `report` |

In Rust, give `getVCP` a request id like the others, and keep the old reply name only for the Electron adapter in phase 3.

### 13.3 Command line, pipe and UDP

- Arguments (case-insensitive): `--List`, `--MonitorNum=N`, `--MonitorID=…`, `--All`, `--Set=N`, `--Offset=N`, `--UseTime`, `--VCP=code:value`, `--Overlay`, `--Panel`, plus `--dev`, `--console`, `--show-console`.
- A second instance validates, prints `OK` or help, and exits; the first instance does the work.
- `--List` prints `MonitorNum`, `MonitorID`, `Name`, `Brightness`, `Type` per display.
- Pipe: `\\.\pipe\twinkle-tray\cmds`. UDP: base port 14715, then +13137, then +1603; localhost unless `udpRemote`.
- Message: JSON `{type, key, …}`; UDP requires the key. Commands: `list`, `get {monitor, property}`, `set` / `setvcp {monitor | "all", vcp, value, mode}`, `checktime`, `refresh`.

### 13.4 UI channels

The full list is in `src/electron.js` (`ipcMain.on` calls) and the three preload files: 44 page-to-host channels and about 25 host-to-page events. `tt-host` sends and receives them by name, with JSON payloads (phase 4). A typed `tt-protocol` crate was written in phase 1 but never wired in, and was removed in the cleanup of 2026-12-27 (`RUST_CLEANUP.md`). With the UI in GPUI (section 4.5) these are no longer something outside code depends on: they stay as the boundary between `tt-host` and `tt-ui` to start with, and can become typed messages one at a time.

### 13.5 Outside services

| Service | Address |
|---|---|
| Update check | `https://api.github.com/repos/xanderfrangos/twinkle-tray/releases` |
| Geolocation | `https://geo.twinkletray.com/` (headers `X-Geo-Lat`, `X-Geo-Long`) |
| Usage ping | Google Analytics 4 Measurement Protocol, same measurement ID |
| Light sensor hub | User-supplied Yoctopuce hub URL |
