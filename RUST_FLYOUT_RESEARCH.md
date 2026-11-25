# Twinkle Tray Rust rewrite: building a Windows 11 Quick-Settings-style flyout

**Evidence tags used throughout**

| Tag | Meaning |
|---|---|
| **[D]** | Microsoft documentation |
| **[S]** | Read in open-source code or issue trackers (by me or by research sub-agents, with file paths) |
| **[T]** | Tested on this machine |
| **[I]** | My inference; not verified |

**About the test on this machine.**
- I built a throwaway Rust proof of concept offline against the cached `windows` 0.62.2 crate. It is at `C:\Users\xander\AppData\Local\Temp\claude\f5c98c4e4d867b2f\f1493e87-8304-4183-be48-330043a1775e\scratchpad\flyout-poc\src\main.rs`. The scratchpad can be cleared, so copy the file if you want to keep it.
  - It compiles.
  - **The visual results are unusable.** All displays were asleep: the user had been idle about 27 minutes, DWM was composing about 1 frame per second, and DXGI desktop duplication timed out. I draw no visual conclusions from it.
  - Non-visual results are reported where they appear.
- This machine has exactly the problem layout: `DISPLAY3` sits immediately to the right of the primary display at x=2560, and secondary monitors have no taskbar. That makes it a good place to run the first experiment in section 5.

---

## 1. Executive summary

**Recommendation: keep the window still, inside the work area, and draw the backdrop yourself.**
- The flyout is a still, borderless `WS_POPUP` window (`WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`).
- The whole window sits inside the target monitor's work area. Its taskbar-side edge lies exactly on the taskbar's inner edge.
- Nothing in it is drawn by DWM: no system backdrop, no DWM corners, no DWM border.
- Everything visible is a **Windows.UI.Composition** visual tree hosted through `ICompositorDesktopInterop::CreateDesktopWindowTarget`:
  - the material: `Compositor::CreateHostBackdropBrush` (Acrylic) or `TryCreateBlurredWallpaperBackdropBrush` (Mica), plus tint, luminosity and noise;
  - rounded-corner clip, border and drop shadow;
  - the content: either WebView2 in visual-hosting mode, or a native renderer drawing into a composition surface.
- The slide is a composition `Offset` animation on the card. The card starts outside the window's taskbar-side edge.
- The HWND bounds clip it. Because the window never leaves one monitor's work area, **no pixel can reach a neighbouring display or the taskbar, by construction**.
- The material is part of the card, so it slides in with the content instead of appearing fully formed. DWM runs the animation, independent of the UI thread [D].
- An open-source reference already builds a Win11-style tray flyout this way, from a different stack: 0x5bfa/DesktopFlyouts (C# / UWP / WinUI). It uses a `WS_EX_NOREDIRECTIONBITMAP` host, a window region, composition `Translation` animation, and `CreateHostBackdropBrush` / `TryCreateBlurredWallpaperBackdropBrush` [S].

**Why the backdrop can't simply be DWM's.**
- The DWM system backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`) is drawn "behind the entire window bounds" [D].
- It cannot be partly revealed. A window region or per-pixel layering also turns off DWM rounding [D].
- The only documented DWM clip, `DWMWA_BORDER_MARGINS`, rejected every non-zero value on build 26300.10075 [T].
- So a DWM backdrop can be made to slide only by moving or resizing the window. Moving it causes the bleed you are trying to avoid. Resizing it is technique C below.

**Runner-up: real DWM backdrop on a window that never moves, with only the content animated.**
- A still window inside the work area, with a real DWM backdrop: `DWMSBT_TRANSIENTWINDOW` (Acrylic), plus DWM rounded corners, border and shadow.
- Only the content slides and fades inside it.
- The window appears with cloak, then uncloak. Optionally, the window can be grown from the taskbar edge (technique C).
- It confines to one display and never overlaps the taskbar, with the least custom rendering.
- The trade-offs:
  - The material appears all at once; it doesn't slide.
  - The backdrop goes solid when the window is inactive [D], so the exit animation needs a `WM_NCACTIVATE` workaround (unverified).
  - Windows 10 needs a different code path.
- Choose this if the composition-material experiments in section 5 fail on fidelity or effort.

**Windows 10.** Use the same composition architecture. The material falls back to a tinted solid, or to the undocumented `SetWindowCompositionAttribute` route.
- `DWMWA_USE_HOSTBACKDROPBRUSH` is documented only from Windows 11 22000 [D].
- The Windows 10 route to host-backdrop for a Win32 window is the undocumented `SetWindowCompositionAttribute` accent state 5 [S, third-party].
- Today's Electron Windows 10 path, whole-window `ACCENT_ENABLE_ACRYLICBLURBEHIND`, still works as a no-slide fallback.

---

## 2. Comparison table

The four goals are: confine to one display, flush with the taskbar, material fidelity, and smoothness.

| Technique | One display during animation | Flush with taskbar, no overlap | Mica/Acrylic fidelity | Smoothness | Rust complexity | Risk |
|---|---|---|---|---|---|---|
| **A1** Still window, DWM system backdrop, only content animates | **Yes**: the window never moves | **Yes** | Exact system material, corners, shadow. But it appears at once and goes solid when inactive [D]. | Content: good (DWM if composition, Chromium if CSS) | Low–Med | Low |
| **A2 / D** Still `NOREDIRECTIONBITMAP` window, composition-built material, card slides (**recommended**) | **Yes**: clipped by the HWND | **Yes**: the HWND edge is the taskbar edge | Very close. It uses the same host-backdrop / blurred-wallpaper sources as WinUI acrylic/Mica, but the recipe is yours. Corners, border and shadow are yours. | Best: DWM-driven, independent of the UI thread [D] | Med–High: composition and effects from Rust | Medium (see section 5) |
| **B1** `SetWindowRgn` reveal (Windows Terminal quake style) | Yes, if the window is in place | Yes | Kills DWM rounding [D] and probably the shadow [I]. Aliased edges. Unknown whether it keeps the DWM backdrop [I]. | App-thread driven. Terminal busy-loops the UI thread [S]. | Low | Med–High |
| **B2** `WS_EX_LAYERED` / `UpdateLayeredWindow` | Depends on movement | — | Per-pixel layered windows can't be rounded [D]. Electron's `setOpacity` (layered alpha) breaks `backgroundMaterial` (your own observation). | App-thread | Low | High |
| **B3** `DWMWA_BORDER_MARGINS` (40), animated | Would be yes | Would be yes | Would keep DWM border and backdrop [D] | Unknown | Low | **Not usable**: `E_INVALIDARG` for every non-zero value on 26300.10075 [T]; documented as "upcoming" [D] |
| **B4** DWM cloak (`DWMWA_CLOAK`) | Not a clip; used for flash-free show and hide | — | — | — | Low | Low (a helper, not a technique) |
| **C** Grow the window from the taskbar edge (`SetWindowPos` each frame) | **Yes**: the rect stays inside the work area | Yes | Real DWM material, re-laid out every frame | Mediocre: app-thread pacing; resize cost (worst with windowed WebView2); one-frame mismatch between window and content [I]. window-vibrancy documents acrylic lag on resize [S]. | Low–Med | Medium |
| **E** Move the HWND a short distance (EarTrumpet, FluentFlyout) | **No**: bleeds whenever travel exceeds gap + taskbar thickness | Relies on z-order tricks (EarTrumpet drops topmost and brings the taskbar to the front) [S] | Real (SWCA / DWM) | Jank reported (EarTrumpet #391, #1139) [S] | Low | High (fails goal 1) |
| **F** Window bands (`CreateWindowInBand`) | — | Would allow "behind the taskbar" | — | — | — | **Not available**: third parties get only `ZBID_DEFAULT`/`DESKTOP`/`UIACCESS` [S, ADeltaX] |
| **D′** WinAppSDK `MicaController` / `DesktopAcrylicController`, or WinUI 3 via `windows-reactor` | Yes, if the window is in place | Yes | Exact system controllers | Good | High: runtime dependency, bindings | High. `windows-reactor` is a preview with no tool-window/HWND access and doubtful Windows 10 support [S]. WebView2 can't target Microsoft.UI.Composition visuals [D]. |

---

## 3. Techniques in detail

### 3.0 How the Electron app does it today (from reading the repo)

**Panel window** (`src/electron.js`, `createPanel`, around line 3942)
- Created with `frame:false, transparent:true, type:"toolbar", skipTaskbar:true, resizable:false`.
- `alwaysOnTop` is set to `'modal-panel'` (or `'screen-saver'` for the "aggressive" overlay) only while shown (`setAlwaysOnTop`, around line 4165).

**Position** (`repositionPanel`, around lines 4238–4343)
- Taskbar edge and gap are inferred from Electron `display.bounds` versus `workArea` of the display that holds the tray icon (`getPrimaryDisplay`).
- When auto-hide is on, the edge and height are read from the `StuckRects3` registry blob instead (around line 2468).
- `overrideTaskbarPosition` and `overrideTaskbarGap` settings can override them.

**Windows 11 path** (default; `useNativeAnimation` is false)
- The window stays put. `src/css/panel.scss` (lines 77–108) slides `.window-base` with `translateY(120px)` plus an opacity transition. The window bounds clip the content.
- The "Mica" is fake: a blurred wallpaper image painted in the page and offset by the window position (`panel.js` `updateMica`; `panel-preload.js` `mica-wallpaper`). The shadow is CSS inside a 24 px padding.
- Net effect: this already avoids bleed, and the material slides with the content. It is technique A2 with a fake material.

**Windows 10 "native animation" path**
- `SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND)` (`src/modules/acrylic/acrylic.cc`).
- `doAnimationStep` (around line 4614) calls `SetWindowPos(..., SWP_NOSENDCHANGING)` on main-process timers, growing the height from a bottom anchor (technique C), and fades with `setOpacity`.

**Hiding**
- `setOpacity(0)`, then `minimize()` after 100 ms (`startHidePanel`).
- The `blur` event triggers `showPanel(false)`.

**Native DWM helper** (`src/modules/tt-windows-utils/windows_window_material.cc`)
- Sets DWM attributes 20, 33 and 38.
- Electron `backgroundMaterial:"mica"` is used only on the settings window (around line 5130).

### 3.1 Technique A: still HWND, animate the content

**Does the DWM system backdrop fill the whole HWND regardless of content? Yes.**
- `DWMSBT_MAINWINDOW`, `DWMSBT_TRANSIENTWINDOW` and `DWMSBT_TABBEDWINDOW` each "Draw the backdrop material … behind the entire window bounds" [D].
- To see it behind the client area you extend the frame (`DwmExtendFrameIntoClientArea` with −1) and leave the client transparent; `WS_EX_NOREDIRECTIONBITMAP` gives a transparent client for free.
- **Consequence:** with A1 the material, corners, border and shadow sit at their final position while the content slides in.

**Ways around it**
1. **Accept it (A1).** Cloak, uncloak and fade the content. This is simple and real-material.
2. **Draw your own material (A2 / D)**, so it is just a visual. Recommended; see 3.4.
3. **Change the window's shape every frame:**
   - region (B1): loses DWM rounding [D];
   - border margins (B3): not available [T];
   - size (C).
4. **Key observation [I].** Acrylic and Mica are position-invariant. Each screen pixel shows a blur of whatever is behind that pixel, or of the wallpaper there. So "the backdrop slides" and "the backdrop's visible extent follows the moving edge" look identical. What you must animate is the **clip edge**, not the backdrop's position; noise texture alignment is the only difference. This is why technique D only needs the card's clip to move with it.

**Content-animation sub-options**

| Content stack | How it slides | Notes |
|---|---|---|
| WebView2, windowed hosting (wry/tao/Tauri) | CSS transform inside the webview (as today) | The webview child HWND can't be moved by a composition tree. Material in a composition visual under it would run on a different clock from the CSS animation, so sync is hard [I]. |
| WebView2, visual hosting (`ICoreWebView2CompositionController::SetRootVisualTarget`) | The webview's visual is inside your Windows.UI.Composition tree, so one composition `Offset` animation moves content and material together | The host must forward mouse, pointer and cursor input [D]. Not in wry yet: PR #1762 is open [S]. Possible today with `webview2-com` directly [S]. |
| Native renderer | Render into a composition surface (`ICompositorInterop::CreateGraphicsDevice` or `CreateCompositionSurfaceForSwapChain`, both present in `windows` 0.62.2 [T]) and animate that visual | You own text, input and accessibility. |

### 3.2 Technique B: shaping the HWND

**`SetWindowRgn`**
- [D] Windows with "Window regions" (or "Per-pixel alpha layering") "cannot ever be rounded, even if they call the opt-in API".
- [S] Windows Terminal quake mode reveals the window with a growing `SetWindowRgn` on the XAML island **child** HWND, in a busy loop that blocks the UI thread. Its PR #9977 tried the same on the root HWND and got "xaml content to shift to the left, and … a black bar".
- [S] PowerToys Command Palette and DesktopFlyouts use a region only to make the area outside card + shadow click-through. They draw their own corners and shadow.
- **Not verified:** whether the DWM system backdrop survives a region. My GDI capture couldn't tell, because the displays were asleep.

**`WS_EX_LAYERED`**
- Per-pixel layering (`UpdateLayeredWindow`) is in the "cannot be rounded" list [D].
- You observed that Electron's `setOpacity` (`SetLayeredWindowAttributes` alpha) breaks `backgroundMaterial`.
- Avoid both on a window that uses a DWM backdrop.

**`DWMWA_BORDER_MARGINS` (40)**
- [D] "Non-zero border margins forces the window to have a border … Window contents covered by or outside the border are clipped. This value will be supported in an upcoming update to Windows 11 build 26100."
- [T] On 26300.10075 (26H2), every non-zero value returned `E_INVALIDARG`. That covers `WS_POPUP`, `WS_POPUP|WS_THICKFRAME`, `WS_OVERLAPPEDWINDOW` and `NOREDIRECTIONBITMAP`, with both 16- and 32-byte structs. All zeros returned `S_OK`.
- Worth re-testing later: if it ships, animating it could give a DWM-native clipped reveal that keeps the system border and backdrop.

**`DWMWA_CLOAK` (13)**
- [D] "Cloaks the window such that it is not visible to the user. The window is still composed by DWM."
- Use it to prepare the first frame before showing, and to hide without a flash. EarTrumpet and PowerToys Command Palette both do this [S].

**`DWMWA_TRANSITIONS_FORCEDISABLED` (3)**
- Disables DWM's own show/hide transitions [D].

**DWM thumbnails (`DwmRegisterThumbnail`)**
- Not investigated in depth.
- [I] Thumbnails are app-thread driven and add a second window. I see no advantage over D.

### 3.3 Technique C: grow the window instead of moving it

- **How it works:** pin the taskbar-side edge to the work-area edge. Each frame, call `SetWindowPos` to enlarge the window away from the taskbar, while the content (anchored at its far edge) is offset to look like a slide.
  - The rect never leaves the work area, so it never bleeds.
  - This is what the Electron Windows 10 path does.
- **Costs:**
  - One `SetWindowPos` per frame from the app thread, not vsync-locked. Electron throttles its timers to the refresh rate.
  - A full DWM backdrop re-layout every frame.
  - Windowed WebView2 resizes are slow, and edges show while resizing (WebViewFeedback #196 [S]).
  - The new window size and the content offset are committed separately, so they can desync for a frame [I].
  - window-vibrancy documents that acrylic has "bad performance when resizing/dragging the window on Windows 10 v1903+ and Windows 11 build 22000" [S].
- **Where it fits:** acceptable for the runner-up if the slide is short (around 80 px, as today) and content is in DirectComposition, not a windowed webview.

### 3.4 Technique D: build the backdrop with composition (recommended)

**Building blocks** (all in `windows` 0.62.2, verified by grep [T])

| API | Feature flag | Notes |
|---|---|---|
| `ICompositorDesktopInterop::CreateDesktopWindowTarget(hwnd, is_topmost)` | `Win32_System_WinRT_Composition` | |
| `windows::UI::Composition::Desktop::DesktopWindowTarget` | `UI_Composition_Desktop` | Windows 10 1803+ |
| `CreateDispatcherQueueController` | `Win32_System_WinRT` + `System` | Needed on the UI thread |
| `Compositor::CreateHostBackdropBrush()` | | [D] "samples from the area behind the visual, before the window is drawn"; Windows 10 15063+ |
| `DWMWA_USE_HOSTBACKDROPBRUSH` (17) | | [D] "Enables a non-UWP window to use host backdrop brushes … supported starting with Windows 11 Build 22000" |
| `Compositor::TryCreateBlurredWallpaperBackdropBrush()` | | [D] "draws a blurred version of the current desktop wallpaper that would be seen directly behind the current visual"; Windows 11 22000+ (UniversalApiContract v14). This is Mica's source, and it replaces today's fake-Mica image. |
| `CreateRoundedRectangleGeometry` + `CreateGeometricClipWithGeometry` | | Rounded clip (Windows 10 1809+) |
| `CreateDropShadow` / `LayerVisual` | | Shadow |
| `CompositionSpriteShape` | | 1 px border |
| `CreateVector3KeyFrameAnimation`, `CreateCubicBezierEasingFunction`, `CreateScopedBatch` | | Animations and completion |
| `IGraphicsEffect` (`Graphics_Effects`) + `IGraphicsEffectD2D1Interop` (`Win32_System_WinRT_Graphics_Direct2D`) | | Effect graph for tint, luminosity and noise, implemented yourself with `#[implement]`. Win2D isn't available [S]. |

**Is the host backdrop already blurred?**
- [S, third-party] Win32Acrylic says "for security reasons the HostbackdropBrush has a certain blur amount itself".
- [S] The Windows Community Toolkit AcrylicBrush documents its blur amount as "ignored when using HostBackdrop source".
- [I] So acrylic needs tint, luminosity and noise layers but probably no `GaussianBlurEffect`. A first version can be plain sprite layers (backdrop, then a semi-transparent tint, then a noise surface) with no effect graph at all.

**Fallbacks you must implement yourself**

Documented triggers [D]:
- Acrylic is solid when *Transparency effects* is off, when Battery Saver is on, and on low-end hardware.
- Background acrylic is also solid "When an app window on desktop deactivates".
- Mica has the same triggers plus deactivation and "Windows version is below 22000".

How DesktopFlyouts detects them [S]: `UISettings.AdvancedEffectsEnabled`, `PowerManager.EnergySaverStatus`, high contrast, and `CompositionCapabilities`.
- [I] A raw host-backdrop brush is probably *not* tied to window activation; that behaviour comes from XAML's brush logic. If so, you can keep the material during the exit animation, unlike a DWM backdrop. **Verify this.**

**What the composition target allows**
- [D, via sub-agent from the DirectComposition docs] At most one topmost and one non-topmost composition target per HWND. Child HWNDs render between them.
- This matters when mixing with toolkits that take a slot. For example, gpui uses the non-topmost DirectComposition slot [S], so your material couldn't sit under its content [I].

**WinAppSDK alternative (D′)**
- `MicaController` / `DesktopAcrylicController` provide the exact system recipe and `SystemBackdropConfiguration.IsInputActive`, which can be pinned to true.
- PowerToys Command Palette forwards activation to them [S].
- From Rust this needs Windows App Runtime bootstrapping and generated bindings.
- `windows-reactor` 0.100 (a preview, "public APIs may change") is framework-dependent on `Microsoft.WindowsAppRuntime.2`. Its bootstrapper calls the OS `TryCreatePackageDependency`, which is Windows 11 only [D].
  - It is linked as a `raw-dylib` import, so the exe may not load at all on Windows 10 [S/I].
  - It exposes Mica/MicaAlt/Acrylic backdrops but no tool-window style or public HWND [S].
- WebView2 visual hosting can't target `Microsoft.UI.Composition` visuals [D].
- **Not recommended.**

### 3.5 Technique E: how the real shell and the open-source flyouts do it

**Real Windows 11 Quick Settings**
- Moved from ShellExperienceHost to **ShellHost.exe** (window class `ControlCenterWindow`) in 24H2 [S, NVDA PR #16370].
- Explorer invokes shell flyouts through `IExperienceManager::ShowFlyout(anchor rect)` [S, ExplorerPatcher].
- **Band and clipping mechanism: undocumented.**
  - Windows 10 system flyouts live in `ZBID_IMMERSIVE_NOTIFICATION`.
  - Start lives in `ZBID_IMMERSIVE_MOGO`; the taskbar is moved into MOGO while Start is open [S, ADeltaX].
  - Third parties can't use those bands; `SetWindowBand` "will never work" [S].
- [I] Visually, Quick Settings behaves like technique D: content clipped at the taskbar line, staying on the taskbar's monitor.

**EarTrumpet** (WPF)
- `AllowsTransparency` (layered) window plus `WS_EX_TOOLWINDOW`, DWM-cloaked while hidden.
- Material: SWCA `ACCENT_ENABLE_ACRYLICBLURBEHIND`, turned off while hidden.
- Position: `ABM_GETTASKBARPOS`, with a 12 DIP gap on Windows 11.
- Animation: **moves the window** 25 DIP over 130 ms with an opacity fade. During the entrance it sets `Topmost=false` and `SetForegroundWindow(Shell_TrayWnd)` so the taskbar covers the overlap, then restores topmost.
- [I] It avoids bleed only because 25 DIP is smaller than the gap plus the taskbar thickness.
- The maintainer's own proposed fix in #391: "use DirectComposition to compose an animation and not move the window".
- Dismiss: on `Deactivated`, with a 300 ms debounce against the tray click reopening it.
- `dev` adds per-taskbar monitor selection and a second DPI pass [S].

**Windows Terminal quake mode**
- Region reveal on the island child HWND (see 3.2).
- Sized to `rcWork` minus 1 px per side, so the borders don't "hang onto adjacent monitors" (issue #10201) [S].

**ModernFlyouts** (archived)
- Uses `CreateWindowInBand`, which for a normal process yields `ZBID_DESKTOP` anyway.
- WPF child `HwndSource` with `WS_EX_NOREDIRECTIONBITMAP`.
- Content `TranslateTransform` inside a still window; no real backdrop.
- Issue #641: the transparent margin blocks clicks [S].

**FluentFlyout** (WPF + MicaWPF)
- `DWMWA_SYSTEMBACKDROP_TYPE`, `WS_EX_NOACTIVATE`; moves the window 20 px.
- Issue #161: Mica shows inconsistently on no-activate windows [S].

**DesktopFlyouts** (0x5bfa)
- The closest match to the recommendation. Window: `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`, `WS_POPUP`.
- Host covers the monitor, with `SetWindowRgn` set to flyout + shadow. Anchored via `Shell_NotifyIconGetRect`, then `MonitorFromRect`, then `rcWork`.
- Composition `Translation.Y` animation from fully outside the clip:
  - opening: 267 ms, cubic-bezier (0.1, 0.9, 0.4, 1.0);
  - closing: 200 ms, (0.2, 0, 0.9, 0).
- Material: `DWMWA_USE_HOSTBACKDROPBRUSH` plus host-backdrop brush effects, or blurred-wallpaper for Mica.
- Keeps an auto-hide taskbar shown by posting an undocumented `WM_USER+0xF6` to the taskbar window ("found in 26300") [S].

### 3.6 Technique F: taskbar interaction

**Monitor**
- For a tray click, the flyout belongs on the primary taskbar's monitor.
- Notification icons and Quick Settings exist only on the primary taskbar on both Windows 10 and Windows 11; Windows 11 added only the clock and Notification Center on secondary taskbars [D: KB5065789; R].
- For a hotkey, use the monitor under the cursor or the foreground window's monitor.

**Taskbar rect and edge**

| Source | Notes |
|---|---|
| `SHAppBarMessage(ABM_GETTASKBARPOS)` | Primary only; only `cbSize` is read [D]. `uEdge` is filled in practice but undocumented [S]. Cross-check `rc` against `rcMonitor`. Matched `GetWindowRect(Shell_TrayWnd)` exactly here: `[0,1408,2560,1440]`, edge 3 [T, sub-agent]. |
| Secondary taskbars | `FindWindowEx(NULL, prev, "Shell_SecondaryTrayWnd")`, then `MonitorFromWindow`. With auto-hide, prefer `ABM_GETAUTOHIDEBAREX(edge, rcMonitor)` [D/S]. |
| `rcWork` | Also excludes other appbars, and equals `rcMonitor` for auto-hide. Use it as the clip edge, but take edge and thickness from the taskbar rect. |
| Thickness | Varies: this machine's taskbar is 32 px because of the new small-taskbar option [T, sub-agent]. Don't hard-code it. |
| Windows 11 edges | Top, left and right are rolling out in 2026 (Insider 26220.9022; KB5120998, August 2026, gradual). Auto-hide isn't supported in those positions; all taskbars share one edge [D, per sub-agent]. Handle all four edges on Windows 11 too. |

**Tray icon rect**
- `Shell_NotifyIconGetRect` behaviour for overflow icons is undocumented and inconsistent.
- New Windows 11 icons usually land in the overflow.
- Prefer anchoring to the taskbar's trailing corner, as Quick Settings does. Use the `NOTIFYICON_VERSION_4` anchor in `wParam` only to choose the monitor and side [D/S].

**Auto-hide**
- Detect with `ABM_GETSTATE & ABS_AUTOHIDE`.
- The hidden bar leaves a 2 px strip [S, Chromium].
- When opened from a tray click the taskbar is visible, so leave its full thickness. It may then slide away when the flyout takes focus.
- Keeping it revealed needs the undocumented message DesktopFlyouts uses.

**Z-order**
- "Neither in front of nor behind the taskbar" is achieved by **never overlapping the taskbar rect**. Then z-order relative to the taskbar is irrelevant, and a plain `HWND_TOPMOST` is fine.
- Inserting below `Shell_TrayWnd` is transient: activation re-raises you, and the taskbar re-raises itself [D/S].
- UIAccess bands need signing plus a Program Files install, and Microsoft says not to use them "just to appear above other applications" [D].

**Foreground**
- A tray click (`NIN_SELECT`) grants foreground rights. This is long-standing practice [R], not formally documented.
- `WM_HOTKEY` grants them [Chen].
- Dismiss on `WM_ACTIVATE(WA_INACTIVE)`, with an `EVENT_SYSTEM_FOREGROUND` fallback. Debounce reopening for about 300 ms (EarTrumpet).

### 3.7 Technique G: Rust GUI stack (condensed from sub-agent research [S] plus my reading)

| Stack | Transparency / backdrop | Fit for this flyout |
|---|---|---|
| **Raw `windows` 0.62 + Windows.UI.Composition (+ `webview2-com` CompositionController, or a native renderer)** | Everything under your control | **Best fit for the recommendation.** Pin `windows = "0.62"`: master 0.100 restructures features, and the new focused crate `windows-composition` has no backdrop or effect brushes [S]. |
| **Tauri v2 / tao 0.37 / wry 0.57 + window-vibrancy 0.8** | Transparency via `DwmEnableBlurBehindWindow` or `no_redirection_bitmap`. `Effect::Mica/Acrylic/Tabbed` map to `DWMSBT_*`; Windows 10 SWCA acrylic. | wry is **windowed** WebView2 only; composition hosting is PR #1762, open. `skip_taskbar` uses `ITaskbarList::DeleteTab`, not `WS_EX_TOOLWINDOW`, so set that via the HWND [S]. Good for the runner-up (A1 with CSS slide). |
| **winit 0.30 + wgpu** | `with_system_backdrop(BackdropType)`, `with_corner_preference`, `with_undecorated_shadow` | wgpu DX12 `DxgiFromHwnd` "does not support transparency"; use `DxgiFromVisual` or your own visual. You build all widgets [S]. |
| **gpui (Zed)** | DXGI composition swapchain + DirectComposition, `NOREDIRECTIONBITMAP`, Mica/MicaAlt from 22621, `PopUp = TOOLWINDOW|TOPMOST` | Pre-1.0, a git dependency; takes the non-topmost DirectComposition slot [S]. |
| **Slint** | No backdrop API (#4121) | Open DX12 black-transparency bug #13572 [S]. |
| **egui / iced** | No backdrop | wgpu alpha caveats [S]. |
| **Dioxus desktop** | Tauri's limitations on older tao/wry | — |
| **windows-reactor (WinUI 3)** | Mica/MicaAlt/Acrylic | Preview; no tool-window or HWND; Windows 10 doubtful [S]. |
| **Xilem, Blitz, Freya** | — | Too early [S]. |

### 3.8 Technique H: edge cases

**Mixed DPI**
- The window lives on one monitor, so it has one DPI.
- Compute physical size from `GetDpiForMonitor(MDT_EFFECTIVE_DPI)` of the target monitor before showing, and set the root visual scale to dpi/96.
- After `SetWindowPos`, re-check the DPI (EarTrumpet's two-pass) and ignore the rect suggested by `WM_DPICHANGED`.
- For WebView2 visual hosting, set its rasterization scale.

**Mixed refresh rates**
- Composition animations "run … independent of the UI thread" [D].
- Windows 10 2004 fixed mixed-Hz DWM stutter [R].
- [I] The animation is sampled at the refresh rate of the window's monitor. Verify with experiment 1.

**Monitors left, right, above or below; RTL**
- Confinement is by construction.
- For RTL, the tray sits at the left end of the taskbar. Measure the `TrayNotifyWnd` child or the icon anchor rather than inferring from the locale [S/I].

**Fullscreen apps**
- `SHQueryUserNotificationState` (`QUNS_RUNNING_D3D_FULL_SCREEN`, `QUNS_BUSY`) can be polled when showing [D].
- A monitor-sized host would need the `NonRudeHWND` property [Chen]. That is one reason to size the host to the card rather than the monitor.

**HDR, Remote Desktop**
- Material fidelity is unknown. See the open questions.

**Windows 10**
- `DesktopWindowTarget` from 1803 and geometric clip from 1809 work.
- Host backdrop for Win32 is undocumented (accent state 5).
- SWCA `ACCENT_ENABLE_ACRYLICBLURBEHIND` has the documented move/resize lag (window-vibrancy, EarTrumpet #349/#782) [S].

**Transparency off, energy saver, high contrast**
- Switch to the solid fallback colour [D].
- [I] With DWM `DWMSBT_*` this is automatic; with technique D you implement it.

**Inactive window**
- DWM Mica and Acrylic go solid when the window deactivates [D].
- Workaround claimed in wezterm PR #7848: answer `WM_NCACTIVATE` with `DefWindowProc(hwnd, WM_NCACTIVATE, TRUE, -1)` [S, unverified].
- [I] Technique D sidesteps this.

---

## 4. Recommended architecture for the Twinkle Tray flyout

**Window**
- One host window, created at startup and kept, never destroyed per show.
- Class style: none special. Style `WS_POPUP`; ex-style `WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST`.
- No `WS_EX_NOACTIVATE`: the panel needs keyboard focus and activation-based dismissal. A no-activate variant is only for the hotkey OSD.
- DWM attributes:
  - `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_DONOTROUND`
  - `DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE`
  - `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_NONE`
  - `DWMWA_USE_HOSTBACKDROPBRUSH = TRUE` (22000+)
  - `DWMWA_TRANSITIONS_FORCEDISABLED = TRUE`
  - `DWMWA_CLOAK = TRUE` while hidden
- Process manifest: per-monitor-v2 DPI.

**Geometry** (recompute on every show; also listen for `TaskbarCreated`, `WM_SETTINGCHANGE(SPI_SETWORKAREA)` and `WM_DISPLAYCHANGE`)
1. Pick the monitor: the primary taskbar for a tray click, or the cursor's monitor for a hotkey. Get `rcMonitor` and `rcWork`.
2. Taskbar rect and edge for that monitor:
   - primary: `ABM_GETTASKBARPOS`;
   - secondary: `Shell_SecondaryTrayWnd`.
   - Derive the edge by comparing the rect with `rcMonitor`.
3. Clip edge (the inner edge of the taskbar):
   - normally the matching `rcWork` edge;
   - if auto-hide is on, the taskbar's docked thickness measured in from the monitor edge.
4. Card rect at rest:
   - placed in the trailing corner: right end for a bottom/top taskbar in LTR, left end in RTL;
   - inset by the Windows 11 gap (12 DIP on Windows 11, 0 on Windows 10) from the clip edge and the side edge;
   - size is the panel size in DIP × scale.
5. Host window rect: the card rect expanded by the shadow margin on the three non-taskbar sides, extended on the taskbar side to exactly the clip edge, then intersected with `rcWork` (and so with `rcMonitor`).
   - Every pixel the window can draw is therefore inside the work area of one monitor.
6. Optional: `SetWindowRgn` on the host equal to the window rect minus nothing, purely as a hit-test shape. You draw your own corners, so a region costs nothing visually. Or handle clicks in the shadow margin as "dismiss".

**Visual tree** (Windows.UI.Composition, on the UI thread, which has a `DispatcherQueueController`)

```
root (ContainerVisual, Scale = dpi/96)
└─ card (ContainerVisual; Offset animated; Opacity animated)
   ├─ shadow (SpriteVisual + DropShadow, or a LayerVisual wrapping the clipped card)
   └─ clipped (ContainerVisual; Clip = CompositionGeometricClip(rounded rect r=8))
      ├─ material (SpriteVisual; brush = HostBackdrop [Acrylic] or BlurredWallpaper [Mica],
      │            fed through the tint/luminosity/noise effect graph; or solid fallback colour)
      ├─ content (WebView2 root visual target, OR CompositionDrawingSurface/swapchain surface)
      └─ border (ShapeVisual: rounded-rect stroke, 1 px, theme stroke colour)
```

**Show**
1. Already cloaked.
2. `SetWindowPos(HWND_TOPMOST, rect, SWP_NOACTIVATE | SWP_SHOWWINDOW)`.
3. Set card `Offset` so the card is fully beyond the clip edge.
4. Wait one commit: a `CompositionCommitBatch`, or the first WebView2 `NavigationCompleted` / paint.
5. Uncloak.
6. `SetForegroundWindow` (rights come from `NIN_SELECT` or `WM_HOTKEY`).
7. Start the enter animation:
   - `Offset` over about 250–270 ms with cubic-bezier (0.1, 0.9, 0.2, 1.0);
   - optional `Opacity` from 0 to 1 over the first 80 ms.

**Hide**
1. On `WM_ACTIVATE(WA_INACTIVE)`, Esc, a second tray click, or a click in the margin: start the reverse animation (about 150–200 ms, ease-in).
2. In the `CompositionScopedBatch::Completed` handler: cloak, `ShowWindow(SW_HIDE)`, and start a 300 ms reopen debounce.
3. Keep the material "active" during exit: own brush, no activation coupling [I].

**Animation clock**
- Composition runs it, so it follows the monitor's refresh rate without app timers.
- [I] The Electron `findVerticalRefreshRateForDisplayPoint` logic becomes unnecessary.

**Material choice**
- Quick Settings uses acrylic, and Microsoft's guidance is "Use background acrylic for transient UI elements … flyouts" [D]. So default to the HostBackdrop acrylic recipe.
- Offer Mica (`TryCreateBlurredWallpaperBackdropBrush`) as an option. It is cheaper, and the brush natively replaces today's fake wallpaper-image Mica.
- Watch `UISettings.AdvancedEffectsEnabled`, `ColorValuesChanged`, `PowerManager.EnergySaverStatusChanged` and high contrast, and swap to the solid fallback colour.

**Windows 10**
- The same window and visual tree (1809+).
- Material:
  - default: a tinted solid;
  - optional: undocumented SWCA accent state 5 to enable host backdrop (experiment 7);
  - or: whole-window SWCA `ACCENT_ENABLE_ACRYLICBLURBEHIND` with content-only slide (today's look).
- Gate the `DWMWA_*` 22000+ attributes by build.

### Code sketches (`windows = "0.62"`; untested, except where marked "compiled in PoC")

**Window and DWM setup**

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

**Compositor and card** (compiled in PoC; renders unverified)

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
// content visual (WebView2 target or drawing surface) goes here, then the border ShapeVisual
let card = compositor.CreateContainerVisual()?;
card.SetSize(card_size)?;
card.Children()?.InsertAtTop(&clipped)?;
root.Children()?.InsertAtTop(&card)?;
```

**Enter animation with completion**

```rust
// UNTESTED SKETCH
let ease = compositor.CreateCubicBezierEasingFunction(Vector2 { X: 0.1, Y: 0.9 }, Vector2 { X: 0.2, Y: 1.0 })?;
let slide = compositor.CreateVector3KeyFrameAnimation()?;
slide.InsertKeyFrame(0.0, offscreen_offset)?;          // card fully beyond the taskbar-side window edge
slide.InsertKeyFrameWithEasingFunction(1.0, rest_offset, &ease)?;
slide.SetDuration(TimeSpan { Duration: 267 * 10_000 })?;
let batch = compositor.CreateScopedBatch(CompositionBatchTypes::Animation)?;
card.StartAnimation(&HSTRING::from("Offset"), &slide)?;
batch.End()?;
batch.Completed(&TypedEventHandler::new(move |_, _| { unsafe { PostMessageW(Some(hwnd), WM_APP_ANIM_DONE, WPARAM(0), LPARAM(0)).ok(); } Ok(()) }))?;
```

**Geometry** (bottom-taskbar case; rotate the axis for the other edges)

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
// edge: compare tb to mon (tb.top > mon.top && tb.bottom == mon.bottom => BOTTOM, etc.)
let clip_y = if autohide { mon.bottom - (tb.bottom - tb.top) } else { work.bottom }; // taskbar's inner edge
let gap = if is_win11 { (12.0 * s) as i32 } else { 0 };
let (cw, ch) = ((panel_w_dip * s) as i32, (panel_h_dip * s) as i32);
let card = RECT { right: work.right - gap, left: work.right - gap - cw, bottom: clip_y - gap, top: clip_y - gap - ch };
let m = (shadow_dip * s) as i32;
let win = RECT { left: (card.left - m).max(work.left), top: (card.top - m).max(work.top),
                 right: (card.right + m).min(work.right), bottom: clip_y };   // bottom edge == taskbar edge
// SetWindowPos(hwnd, Some(HWND_TOPMOST), win.left, win.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW) while cloaked
```

**Dismissal**

```rust
// UNTESTED SKETCH, inside the WndProc
WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => {
    if matches!(state, State::Open | State::Opening) { begin_close(); } // reverse animation; hide on batch completion
    LRESULT(0)
}
WM_APP_ANIM_DONE if state == State::Closing => {
    dwm_set(hwnd, DWMWA_CLOAK, &BOOL(1)).ok();
    unsafe { ShowWindow(hwnd, SW_HIDE) };
    reopen_blocked_until = Instant::now() + Duration::from_millis(300);
    LRESULT(0)
}
```

**WebView2 visual hosting, if keeping the React UI**

```rust
// UNTESTED SKETCH using the `webview2-com` crate (not wry). Exact helper names may differ.
let env3: ICoreWebView2Environment3 = env.cast()?;
// env3.CreateCoreWebView2CompositionController(hwnd, &handler) -> ICoreWebView2CompositionController
comp_ctrl.SetRootVisualTarget(&webview_container /* windows::UI::Composition::ContainerVisual */)?;
comp_ctrl.cast::<ICoreWebView2Controller2>()?
    .SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 0, R: 0, G: 0, B: 0 })?;   // alpha must be 0 or 255 [D]
// Forward WM_MOUSEMOVE/LBUTTONDOWN/... via comp_ctrl.SendMouseInput(kind, vkeys, data, POINT);
// pen/touch via SendPointerInput; update the cursor on CursorChanged / WM_SETCURSOR.
```

---

## 5. Proof-of-concept experiments, in priority order

The first experiment can start from the PoC source named in the introduction. Run all of them with the displays **awake**.

1. **Composition card slides and stays clipped.**
   - Proves: a `NOREDIRECTIONBITMAP` `WS_POPUP` host renders a HostBackdrop card and a BlurredWallpaper card that slide in from the window edge with nothing drawn outside the HWND.
   - Setup: put the window's right edge exactly at x=2560 (`DISPLAY3` is to the right) and slide from the right. Repeat at the bottom against the taskbar.
   - Pass: zero pixels on `DISPLAY3` or the taskbar in desktop-duplication captures of both outputs at 10 points during the animation. The material is visibly blurred live content. No first-frame flash with cloak, then uncloak.
2. **Inactive and fallback behaviour of the custom material.**
   - Activate another app during the exit animation; toggle transparency effects; toggle energy saver; toggle high contrast.
   - Pass: the material stays live while inactive, so the exit looks like Quick Settings; the fallbacks switch to solid colours within one frame of the event.
3. **Frame pacing.**
   - Measure with PresentMon or DWM timing on the 240 Hz primary and a 60 Hz secondary (flyout opened on each), and at mixed DPI (100%/150%).
   - Pass: one animation step per refresh, no hitches over 1 frame across 50 open/close cycles, UI-thread CPU near zero during the animation.
4. **Fidelity of the material.**
   - Compare side by side with real Quick Settings, and with a `DWMSBT_TRANSIENTWINDOW` window, light and dark, over busy content.
   - Pass: a blind check can't reliably tell them apart. Then decide whether the effect graph (`IGraphicsEffectD2D1Interop` from Rust) is needed or plain layers are enough.
5. **WebView2 visual hosting** (`webview2-com`, inside the card).
   - Check: transparent background over the material, mouse/wheel/touch, focus, IME, cursor, keyboard navigation, UIA accessibility tree, DPI change, slide via `Offset`.
   - Pass: the existing React panel is fully usable. Skip this experiment if going native.
6. **Show, hide and dismiss lifecycle.**
   - Tray click via `NIN_SELECT`; foreground acquisition; dismiss on deactivate; tray-click toggle debounce; Esc; hotkey path; Explorer restart (`TaskbarCreated`).
   - Pass: no stuck or flicker states in 200 scripted cycles.
7. **Taskbar geometry matrix.**
   - Bottom, top, left, right taskbars (Windows 10, and Windows 11 with the 2026 positions if available); small and normal taskbar; auto-hide; RTL language; negative-coordinate monitors; flyout invoked by hotkey on a secondary monitor.
   - Pass: the card edge is exactly at the clip edge, with nothing over the taskbar, in every case.
8. **Runner-up baseline (A1 / C) for comparison.**
   - `DWMSBT_TRANSIENTWINDOW` with the `WM_NCACTIVATE(TRUE, -1)` trick: does it keep the material while inactive?
   - `SetWindowRgn` on that window: does the backdrop survive, and what happens to corners and shadow?
   - `SetLayeredWindowAttributes`: does the material break?
   - A grow animation at refresh rate.
   - Pass/fail decides whether A1 is a viable fallback.
9. **Windows 10 (1809, 21H2, 22H2).**
   - Composition host with a solid material; SWCA accent 5 plus host backdrop; whole-window SWCA acrylic.
   - Pass: stable, no lag while the flyout is open, correct fallbacks.
10. **Odd environments.** RDP session, HDR on, battery saver, virtual display drivers (this machine has Sunshine and SudoMaker virtual adapters).
   - Pass: the material degrades to the solid colour without visual corruption.

---

## 6. Open questions

- **All visual behaviour on this machine is untested.** The displays were asleep (DWM about 1 fps; DXGI `AcquireNextFrame` returned `DXGI_ERROR_WAIT_TIMEOUT`). The PoC compiled and ran, but no conclusions were drawn from its captures. GDI BitBlt captures in that state showed the DWM-backdrop window as a rounded, shadowed solid grey and did not show composition content; I treat this as an artefact of the sleeping display.
- **Is a raw host-backdrop brush tied to window activation?** Inference says no (activation fallback is XAML's behaviour). Not verified.
- **Does a DWM system backdrop survive `SetWindowRgn`?** The docs only say rounding is lost.
- **Do DWM backdrops survive `LWA_ALPHA` layering?** Only your Electron observation is available.
- **Does the `WM_NCACTIVATE(TRUE, -1)` trick reliably keep DWM Mica/Acrylic "active"?** It comes from wezterm PR #7848 and FluentFlyout #161; untested.
- **When will `DWMWA_BORDER_MARGINS` ship?** It is rejected on 26300.10075 [T]. Might it clip the backdrop with DWM-quality anti-aliasing?
- **Exact Windows 11 acrylic recipe constants** (tint, luminosity, noise) that DWM uses for `DWMSBT_TRANSIENTWINDOW` and that Quick Settings uses. WinUI's open recipe is the best proxy [I].
- **How the real Quick Settings clips its slide, and which band it uses.** Undocumented; the 24H2 move to ShellHost is reported [S].
- **Host backdrop on Windows 10 Win32 windows.** It relies on undocumented SWCA accent state 5 (third-party reports only). MS Q&A threads report black output from `CreateHostBackdropBrush` without it.
- **Does a composition animation run at the native refresh rate of a non-primary monitor** with mixed refresh rates? Inference, plus the reported Windows 10 2004 fix.
- **Material behaviour under HDR and under RDP.**
- **`windows-reactor` on Windows 10.** Its raw-dylib import of a Windows 11-only API may prevent the exe from loading at all; that is inference from source.
- **`windows` crate future.** crates.io still has 0.62.2. Master 0.100 drops the `UI_Composition*` features in favour of focused crates without backdrop brushes [S]. Expect to pin 0.62 or generate bindings with `windows-bindgen`.
- **Undocumented auto-hide handling.** Keeping an auto-hide taskbar revealed needs `WM_USER+0xF6` to `Shell_TrayWnd`, as DesktopFlyouts does on 26300 [S]; it is fragile. `ABM_GETTASKBARPOS` geometry while hidden is undocumented.
- **Windows 11 top/left/right taskbar rollout (KB5120998) state on users' machines.** Comes from sub-agent research; I did not re-verify each source.

---

## 7. Sources

**Microsoft documentation**
- DWMWINDOWATTRIBUTE (`USE_HOSTBACKDROPBRUSH`, `CLOAK`, `SYSTEMBACKDROP_TYPE`, `REDIRECTIONBITMAP_ALPHA`, `BORDER_MARGINS`): https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute
- DWM_SYSTEMBACKDROP_TYPE ("behind the entire window bounds"): https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type
- Rounded corners (regions and per-pixel layering cannot be rounded): https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-rounded-corners
- Acrylic material (transient-surface guidance; fallbacks): https://learn.microsoft.com/en-us/windows/apps/design/style/acrylic
- Mica material (samples wallpaper once; inactive fallback): https://learn.microsoft.com/en-us/windows/apps/design/style/mica
- `Compositor.CreateHostBackdropBrush`: https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositor.createhostbackdropbrush
- `Compositor.TryCreateBlurredWallpaperBackdropBrush`: https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.compositor.trycreateblurredwallpaperbackdropbrush
- Composition animations ("independent of the UI thread"): https://learn.microsoft.com/en-us/windows/apps/develop/composition/composition-animation
- `DesktopWindowTarget`: https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.desktop.desktopwindowtarget
- `IDCompositionDevice::CreateTargetForHwnd` (two targets per HWND): https://learn.microsoft.com/en-us/windows/win32/api/dcomp/nf-dcomp-idcompositiondevice-createtargetforhwnd
- WebView2 windowed vs visual hosting: https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/windowed-vs-visual-hosting
- `ICoreWebView2Controller2` (DefaultBackgroundColor): https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2controller2
- `TryCreatePackageDependency` (Windows 11 minimum): https://learn.microsoft.com/en-us/windows/win32/api/appmodel/nf-appmodel-trycreatepackagedependency
- SHAppBarMessage and the ABM_* messages:
  - https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shappbarmessage
  - https://learn.microsoft.com/en-us/windows/win32/shell/abm-gettaskbarpos
  - https://learn.microsoft.com/en-us/windows/win32/shell/abm-getautohidebarex
- `Shell_NotifyIconGetRect`: https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyicongetrect
- `SHQueryUserNotificationState`: https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shqueryusernotificationstate
- `SetForegroundWindow`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow
- `SetWindowPos`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos
- `CalculatePopupWindowPosition`: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-calculatepopupwindowposition
- UIAccess security considerations: https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-securityoverview
- KB5065789 (Notification Center on secondary monitors): https://support.microsoft.com/help/5065789
- KB5120998 (taskbar positions): https://support.microsoft.com/en-us/help/5120998
- Insider Beta 26220.9022: https://learn.microsoft.com/en-us/windows-insider/release-notes/beta/preview-build-26220-9022
- Raymond Chen, The Old New Thing:
  - https://devblogs.microsoft.com/oldnewthing/20250522-00/?p=111211
  - https://devblogs.microsoft.com/oldnewthing/20230502-00/?p=108131
  - https://devblogs.microsoft.com/oldnewthing/20110310-00/?p=11253

**Open-source code and issues**
- EarTrumpet:
  - https://github.com/File-New-Project/EarTrumpet/blob/master/EarTrumpet/UI/Views/FlyoutWindow.xaml.cs
  - …/UI/Helpers/WindowAnimationLibrary.cs
  - …/Interop/Helpers/WindowsTaskbar.cs (dev)
  - …/Interop/Helpers/AccentPolicyLibrary.cs
  - Issues: https://github.com/File-New-Project/EarTrumpet/issues/391 , /1611 , /1852
- Windows Terminal:
  - https://github.com/microsoft/terminal/blob/main/src/cascadia/WindowsTerminal/IslandWindow.cpp
  - https://github.com/microsoft/terminal/pull/9977
  - https://github.com/microsoft/terminal/issues/10201
- DesktopFlyouts:
  - https://github.com/0x5bfa/DesktopFlyouts (src/DesktopFlyouts.Shared/XamlIslandHostWindow.cs, DesktopFlyout.Layout.cs, DesktopFlyout.Transitions.cs, Interop/TaskbarFlyoutVisibilityLease.cs)
  - https://github.com/0x5bfa/DesktopFlyouts/blob/main/src/DesktopFlyouts.Uwp/DesktopFlyoutBackdropBrush.cs
- ModernFlyouts:
  - https://github.com/ModernFlyouts-Community/ModernFlyouts (ModernFlyouts.Core/Interop/BandWindow.cs)
  - Issue: https://github.com/ModernFlyouts-Community/ModernFlyouts/issues/641
- FluentFlyout:
  - https://github.com/unchihugo/FluentFlyout
  - Issue: https://github.com/unchihugo/FluentFlyout/issues/161
- PowerToys Command Palette: https://github.com/microsoft/PowerToys/blob/main/src/modules/cmdpal/Microsoft.CmdPal.UI/MainWindow.xaml.cs
- window-vibrancy: https://github.com/tauri-apps/window-vibrancy/blob/dev/src/windows.rs
- wry:
  - https://raw.githubusercontent.com/tauri-apps/wry/dev/src/webview2/mod.rs
  - https://github.com/tauri-apps/wry/pull/1762
- tao: https://raw.githubusercontent.com/tauri-apps/tao/dev/src/platform_impl/windows/window.rs
- winit:
  - https://docs.rs/winit/0.30.13/winit/platform/windows/trait.WindowAttributesExtWindows.html
  - https://docs.rs/winit/0.30.13/winit/platform/windows/enum.BackdropType.html
- wgpu `Dx12SwapchainKind`: https://wgpu.rs/doc/wgpu_types/enum.Dx12SwapchainKind.html
- Slint: https://github.com/slint-ui/slint/issues/4121 , https://github.com/slint-ui/slint/issues/13572
- gpui: https://github.com/zed-industries/zed/tree/main/crates/gpui_windows/src
- windows-rs:
  - https://github.com/microsoft/windows-rs
  - https://github.com/microsoft/windows-rs/pull/4479 (windows-reactor)
  - https://github.com/microsoft/windows-app-rs (archived)
- webview2-com: https://docs.rs/webview2-com/latest/webview2_com/Microsoft/Web/WebView2/Win32/struct.ICoreWebView2CompositionController.html
- wezterm PR #7848 (`WM_NCACTIVATE` trick): https://github.com/wezterm/wezterm/pull/7848
- Win32Acrylic (Windows 10 host backdrop via SWCA accent 5; host backdrop pre-blurred): https://github.com/ALTaleX531/Win32Acrylic
- Microsoft Q&A, Win32 host backdrop on Windows 10: https://learn.microsoft.com/en-us/answers/a/152907
- Community Toolkit AcrylicBrush: https://learn.microsoft.com/en-us/windows/communitytoolkit/brushes/acrylicbrush
- ExplorerPatcher: https://github.com/valinet/ExplorerPatcher/blob/master/ExplorerPatcher/ImmersiveFlyouts.c
- ADeltaX on window bands: https://blog.adeltax.com/window-z-order-in-windows-10/
- NVDA PR #16370 (Quick Settings in ShellHost): https://github.com/nvaccess/nvda/pull/16370
- Chromium taskbar handling: https://raw.githubusercontent.com/chromium/chromium/main/chrome/browser/ui/views/chrome_views_delegate_win.cc
- TranslucentTB: https://github.com/TranslucentTB/TranslucentTB/blob/develop/TranslucentTB/taskbar/taskbarattributeworker.cpp
- Windows 10 2004 mixed-refresh fix (reports):
  - https://www.notebookcheck.net/Windows-10-2004-20H1-finally-gets-multi-monitor-refresh-rates-right.454143.0.html
  - https://blurbusters.com/new-windows-update-fixes-mixed-hz-multimonitor/

**Local files**
- Twinkle Tray today:
  - `G:\Projects\twinkle-tray\src\electron.js` (`createPanel` around line 3942; `repositionPanel` around 4238; `showPanel`/animation around 4490–4673; `tryVibrancy` around 2533; `StuckRects3` around 2468)
  - `G:\Projects\twinkle-tray\src\css\panel.scss` (lines 77–108)
  - `G:\Projects\twinkle-tray\src\panel.js`
  - `G:\Projects\twinkle-tray\src\panel-preload.js`
  - `G:\Projects\twinkle-tray\src\modules\acrylic\acrylic.cc`
  - `G:\Projects\twinkle-tray\src\modules\tt-windows-utils\windows_window_material.cc`
- PoC: `C:\Users\xander\AppData\Local\Temp\claude\f5c98c4e4d867b2f\f1493e87-8304-4183-be48-330043a1775e\scratchpad\flyout-poc\` (Cargo.toml, src\main.rs; builds offline against the cached windows 0.62.2)