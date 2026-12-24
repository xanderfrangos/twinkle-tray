# Twinkle Tray feature checklist

This is the feature checklist from `RUST_REWRITE_PLAN.md`, phase 0 step 6. It has one row per behaviour of the current Electron app. Each later phase ticks the rows it ports.

**Status (2026-12-24):** the flyout panel and the hotkey overlay are written, for phase 5c. The other areas have headings only and are still to be written.

## How to use it

- **Rust** column: `☐` means not ported yet. Change it to `☑` once the Rust app does the same thing and someone has checked it. For a row marked "Dropped", tick it once the replacement exists, or once it is clear that nothing replaces it.
- **Where** gives `file:line` in the current JavaScript, so anyone can check the row. `electron.js` means `src/electron.js`. `BrightnessPanel.jsx`, `Slider.jsx`, `DDCCISliders.jsx` and `HDRSliders.jsx` are in `src/components`. `panel.js` and `panel-preload.js` are in `src`. The `.scss` files are in `src/css`.
- **Messages.** "Sends `name` payload" is a page-to-host message (`ipcRenderer.send`, received by `ipcMain.on` in `electron.js`). "On `name`" is a host-to-page event (`sendToAllWindows` or `mainWindow.webContents.send`). The Rust panel must send the same messages with the same payloads, because `tt-host` already implements the host side (plan section 13.4). Payloads are written as JavaScript values.
- Words used in **Notes**:
  - **Dropped:** an Electron workaround that the Rust design does not need. The reason follows.
  - **Changed:** the Rust design does it differently on purpose, usually following plan section 7.3.
  - **Bug:** looks wrong today. Decide whether to copy it or fix it, and add it to plan section 11 when that is decided.
  - **Dead:** code that never runs, or has no visible effect.
  - **Check:** worked out from the code but not seen in the running app. Confirm by hand.

## Data the panel reads

To make the rows below shorter, here is the data they refer to.

- **A monitor** (one value in the `monitors-updated` object, keyed by `monitor.key`) has these fields that the panel uses:
  - `key`, `id`, `name`, `hwid` (an array; `hwid[1]` is the key into feature settings)
  - `type`: `"wmi"`, `"ddcci"`, `"studio-display"`, `"software"` or `"none"`
  - `brightness` (0 to 100, may be fractional), `brightnessType` (the DDC/CI brightness VCP code, or false)
  - `order`, `features`, `hdr` (`"active"`, `"supported"` or `"unsupported"`), `sdrLevel`, `gammaBrightness`
- **`features`** maps a VCP code string such as `"0x12"` to `[current, maximum]`. Input source `"0x60"` is `[current, [list of input codes]]`.
- **"Adjustable"** means `type !== "none"`, or the display uses the gamma slider (`monitor.util.js:19-29`). "Uses the gamma slider" means `settings.gammaAsMainSliderDisplays[key]` is set, HDR is not active and `gammaBrightness >= 0`.
- **Settings the panel reads:**
  - display list: `linkedLevelsActive`, `hideDisplays`, `names`, `remaps`, `updateInterval`, `scrollFlyoutAmount` (default 2)
  - buttons: `sleepAction` (default `"ps"`), `ddcPowerOffValue` (default 5)
  - features: `monitorFeatures[hwid[1]][vcp]`, `monitorFeaturesSettings[hwid[1]][vcp]` (`linked`, `min`, `max`, `maxRawValue`, `iconType`, `icon`, `iconText`)
  - HDR and gamma: `hdrDisplays`, `sdrAsMainSliderDisplays`, `gammaAsMainSliderDisplays`
  - look: `theme`, `isWin11`, `enableSunValley`, `useNativeAnimation`, `useAcrylic` (through `theme-settings`), `isDev`

---

## 1. Flyout panel

### 1.1 Window and placement

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| W1 | One panel window is created at startup and reused. It is frameless, transparent, has no taskbar button, cannot be resized and has the title "Twinkle Tray Flyout". | `electron.js:4033-4077` | ☐ | Changed: the window styles are in plan 7.3 (Window). |
| W2 | The window starts with the sliders locked (`startLocked = true` at startup), so the first draw shows "Detecting displays…". | `electron.js:4785`, `:4067-4073`; `panel-preload.js:452` | ☐ | The lock arrives in the `jsVars` start argument, then through `sliders-locked`. |
| W3 | Panel size: 356 DIP wide on Windows 10. On Windows 11 it is 380 DIP wide and the height gets 24 DIP extra, for the 12 DIP margin around the card. | `electron.js:962-968`, `:3937-3944` | ☐ | The height comes from the content (W4). |
| W4 | The page measures `#panel` after every render and sends `panel-height` with the height in CSS pixels, if it changed. The host then resizes and repositions the window if it is visible and not animating. | `BrightnessPanel.jsx:254-260`; `panel-preload.js:136-138`; `electron.js:3937-3944` | ☐ | Dropped: GPUI lays out the view and the shell sizes the card from it (plan 7.3, Hosting). No height round trip. |
| W5 | The host sends `request-height` on every open. The page answers with `panel-height`. After every `display-mode`, the page also sends `panel-height` 99 ms later. | `electron.js:5107`; `panel-preload.js:158-169`, `:242-249` | ☐ | Dropped: same reason as W4. |
| W6 | `panel-height` is ignored while the overlay is showing. | `electron.js:3938` | ☐ | Dropped: same reason as W4. |
| W7 | The panel goes on the display that holds the tray icon. If the tray rectangle matches no display, it goes on the display at (0,0), or failing that on a display with x or y at 0. | `electron.js:4299-4321` | ☐ | Changed: plan 7.3 Geometry step 1 uses the primary taskbar's monitor for a tray click and the monitor under the cursor for a hotkey. |
| W8 | Taskbar edge: LEFT if the work area starts right of the display, TOP if it starts below it, RIGHT if it is narrower, otherwise BOTTOM. The gap is the difference in width (LEFT, RIGHT) or height (TOP, BOTTOM). | `electron.js:4341-4360` | ☐ | Changed: plan 7.3 reads the taskbar rectangle with `SHAppBarMessage`. |
| W9 | If taskbar auto-hide is on (read from the `StuckRects3` registry value), the edge comes from the registry. The gap is the taskbar height for TOP and BOTTOM. | `electron.js:4362-4368`, `:2557-2570` | ☐ | |
| W10 | `settings.overrideTaskbarPosition` (`"BOTTOM"`, `"TOP"`, `"LEFT"`, `"RIGHT"`, any case) replaces the edge. A number in `settings.overrideTaskbarGap` replaces the gap. | `electron.js:4370-4380` | ☐ | No UI sets these. They come from the settings file. |
| W11 | The host sends `taskbar` `{ position, gap }` on every reposition. The page puts `position` on `#root` as `data-position`, which picks the slide direction on Windows 10 (S12). | `electron.js:4385-4387`; `panel-preload.js:237-239` | ☐ | |
| W12 | Placement with a LEFT taskbar: x = display left + gap, y = display top + work-area height − panel height (bottom-left corner). | `electron.js:4397-4403` | ☐ | |
| W13 | Placement with a TOP taskbar: x = display left + work-area width − panel width, y = display top + gap (top-right corner, under the taskbar). | `electron.js:4404-4410` | ☐ | |
| W14 | Placement with a BOTTOM taskbar: x is right-aligned, y = display top + display height − panel height − gap (bottom-right corner, on top of the taskbar). | `electron.js:4419-4426` | ☐ | |
| W15 | Placement with a RIGHT taskbar: the same code as BOTTOM. The panel's right edge meets the taskbar, but y is also raised by the gap, which here is the taskbar's width. | `electron.js:4419-4426` | ☐ | Bug: with a right taskbar the panel floats one taskbar-width above the bottom edge. Check. |
| W16 | "Taskbar really hidden" check: the work area equals the display bounds. This handles per-monitor auto-hide mods such as Windhawk. With a BOTTOM taskbar it picks a separate branch that uses work-area height. | `electron.js:4390-4418` | ☐ | Kept in plan section 10. When the taskbar really is hidden, both branches give the same y, so the special branch changes nothing. |
| W17 | After positioning, the host saves the window's y as `panelSize.base` and sends `panel-position` with `[x, y]`. It also sends `panel-position` on every window move and resize, on `dom-ready` and on show. | `electron.js:4427-4430`, `:4128-4140`, `:4148`, `:4627` | ☐ | Dropped: the page only uses it to line up the fake-Mica wallpaper (T13). |
| W18 | When the overlay is showing (`canReposition` false), repositioning only resizes the window to the panel size and does not move it. | `electron.js:4332-4338` | ☐ | |
| W19 | Windows 11 layout: the card sits 12 DIP in from the window's top and left and is 24 DIP narrower than the window. It has an 8 px corner radius, a 1 px inner border (`#41414144` light, `#c5c5c528` dark) and a drop shadow `0 5px 6px` at 40% (45% dark). Padding is 20 px, with none at the bottom. | `panel.scss:488-528` | ☐ | Changed: in Rust the shell draws the shadow, clip and border (plan 7.3, Visual tree). |
| W20 | Windows 10 layout: the card fills the window with no margin and square corners. A 0.5 px inset border in `--tray-border` is drawn on the sides that do not touch the taskbar. Padding is 15 px, with none at the bottom. | `panel.scss:23-66` | ☐ | |
| W21 | DPI: Electron places the window in DIPs, and CSS pixels equal DIPs (`zoomFactor` 1.0). Fonts, paddings and icons all scale with the display's scale factor. | `electron.js:4066`, `:4398-4425` | ☐ | Changed: per-monitor-v2 DPI in the manifest (plan 7.3). Check G4 covers 125% to 200% and mixed DPI. |
| W22 | The window is created at (0,0) on the primary display and moved to the tray's display on every show. | `electron.js:4037-4041`, `:4589` | ☐ | Check with mixed DPI: the first show moves the window between displays with different scale factors. |
| W23 | The panel window is recreated (`restartPanel`) when the display order, Windows style or acrylic/Mica setting changes. It is also recreated after a hardware change if `reloadFlyout` is set, after resume if `recreateFlyout` is set, and from the debug tray menu. | `electron.js:1459-1490`, `:1568-1570`, `:4281-4297`, `:5618-5620`, `:5700`, `:4957` | ☐ | Dropped: GPUI redraws from the view model, so these settings must just apply live. The `reloadFlyout`/`recreateFlyout` mismatch is in plan section 11. |
| W24 | The window has `backgroundThrottling` (unless `disableThrottling`). The page process runs at below-normal priority while hidden and above-normal while shown. It asks for garbage collection 2 s after the panel closes. | `electron.js:4061`; `panel-preload.js:7`, `:39`, `:53`, `:196` | ☐ | Dropped: there is no page process. |
| W25 | Each show calls `setSkipTaskbar(false)` and then `setSkipTaskbar(true)`. | `electron.js:5109-5110` | ☐ | Dropped: Electron workaround. |

### 1.2 Show and hide

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| S1 | A left click on the tray icon calls `toggleTray(true)`. | `electron.js:4865` | ☐ | |
| S2 | If the panel window does not exist yet, a tray click creates it. It opens once it is ready: hide first, then open 33 ms later. | `electron.js:5064-5067`, `:4096-4115` | ☐ | |
| S3 | If the overlay is showing, a tray click closes the overlay and does not open the panel. `display-mode` `"normal"` follows 300 ms later. | `electron.js:5088-5097` | ☐ | |
| S4 | Before opening, the host does a light brightness read (at most once every 5 s, `tryEagerUpdate(false)`). It reads the theme registry and processes settings, then sends `settings-updated`, `update-colors`, and `latest-version` if an update is known. | `electron.js:5074-5082`, `:4992-5003`, `:2449-2452` | ☐ | Plan section 11 already lists re-processing settings on every tray click as a bug. |
| S5 | Open sequence (host): update the fake-Mica wallpaper, send `display-mode` `"normal"`, call `showPanel(true)`, set the state to `"visible"`, focus, send `request-height`, then send `tray-clicked`. | `electron.js:5098-5108` | ☐ | |
| S6 | `showPanel(true)`: cancel a pending hide, restore the window (it was minimised), reposition, turn on always-on-top, focus, resume the mouse hook, set opacity 1, show, send `panel-position`, then send `playPanelAnimation`. | `electron.js:4581-4629` | ☐ | Changed: plan 7.3 Show (cloaked, position without activating, wait for first frame, uncloak, take foreground). |
| S7 | Always-on-top uses level `'modal-panel'`. If the current overlay type is `"aggressive"`, it uses `'screen-saver'` and minimises the settings window if it is open. This also applies to the panel, not only the overlay. | `electron.js:4256-4271`, `:4620` | ☐ | Bug: opening the panel while a profile with the "aggressive" overlay type is active minimises the settings window. Probably accidental. |
| S8 | The page on `tray-clicked`: clears `data-sleep`, marks the panel visible (`body[data-visible]`, `#root[data-visible]`, `window.showPanel = true`), fires `sleepUpdated` `false` so the sliders render, and blurs whichever control had focus. | `panel-preload.js:189-192`, `:35-76` | ☐ | Nothing gets focus when the panel opens (see K12). |
| S9 | On `playPanelAnimation` the page sets `#root[data-visible]` to true, which starts the CSS slide-in. On `closePanelAnimation` it sets it to false. | `panel-preload.js:326-333`; `electron.js:4628`, `:4640` | ☐ | Dropped: CSS slide animation. The shell animates the card (plan 7.3, Show). |
| S10 | Slide-in timing: opacity 0.2 s, transform 0.5 s with `cubic-bezier(0.075, 0.82, 0.165, 1)` (ease-out-circ), background colour 0.85 s. | `panel.scss:87-92` | ☐ | Changed: plan 7.3 uses about 250 to 270 ms, with an optional 80 ms fade. |
| S11 | Windows 11 slide-in: always 220 px in from the right, whatever the taskbar edge. | `panel.scss:502`, `:87-92` | ☐ | Dead: the Windows 11 rules for each taskbar edge are nested inside `> .window-base` and never match (`panel.scss:565-575`). Changed: plan 7.3 slides in from the taskbar's clip edge. |
| S12 | Windows 10 slide-in: 120 px from the taskbar side (up from BOTTOM, down from TOP, from the left for LEFT, from the right for RIGHT). | `panel.scss:84`, `:94-106` | ☐ | Applies when acrylic is off, transparency is off, or native animation is off. That is the default. |
| S13 | With "native animation" and acrylic both on, on Windows 10 with transparency on, the CSS slide is off. The host runs a window-size animation (0.35 s, 80 DIP, ease-out) instead, but its `setWindowPos` is an empty stub and the window is already at opacity 1, so the panel just appears. | `electron.js:87`, `:4598-4605`, `:4675-4764`; `vars.scss:108-112` | ☐ | Dead (plan section 11). Changed: one composition animation for every style. |
| S14 | `prefers-reduced-motion: reduce` turns off all panel transitions. | `panel.scss:70-74` | ☐ | Rust should respect the Windows "Animation effects" setting the same way. |
| S15 | Losing focus closes the panel. The window's `blur` event sends `panelBlur` and calls `showPanel(false)`. Not while DevTools is open, and not while the overlay is showing. | `electron.js:4118-4126` | ☐ | |
| S16 | Esc anywhere in the panel sends `blur-panel`. The host calls `mainWindow.blur()`, which closes the panel through S15. | `panel.js:52-56`; `electron.js:3952-3954` | ☐ | Changed: the GPUI view asks the shell to hide by posting to the helper window (plan 7.3). |
| S17 | A mouse press outside the panel's screen rectangle, seen by the global mouse hook, closes the panel (`panelBlur` and `showPanel(false)`) or the overlay. This catches cases where `blur` is not reported. | `electron.js:871-890` | ☐ | Kept in plan section 10. The mouse hook runs only while it is resumed (S6), and not at all if `disableMouseEvents` is set. |
| S18 | `showPanel(false)`: turn off always-on-top, stop any animation, send `display-mode` `"normal"`, set the state to `"hidden"`, send `closePanelAnimation`, remove Windows 10 acrylic, pause the mouse hook, then hide. | `electron.js:4630-4647` | ☐ | |
| S19 | Hiding is instant. The window goes to opacity 0 at once and is minimised 100 ms later. The card snaps back with no animation, because the hidden state has 0 s transitions. | `electron.js:4660-4672`; `panel.scss:36` | ☐ | Changed: plan 7.3 Hide runs a reverse slide of about 150 to 200 ms, then cloaks. |
| S20 | `startHidePanel` is called when `mainWindow.isVisible` is truthy. That is the function itself, so it is always true. | `electron.js:4646` | ☐ | Bug (harmless): a missing `()`. |
| S21 | The page on `panelBlur`: marks the panel hidden, fires `sleepUpdated` `true` and blurs focus. | `panel-preload.js:194-197`, `:52-62` | ☐ | |
| S22 | While hidden, the panel renders an empty `<div>` in place of the displays (`state.sleeping`). A mouse move over the tray icon (at most every 500 ms) sends `panel-unsleep`, which renders the sliders again so the next open is quick. The same mouse move also starts a light brightness read. | `BrightnessPanel.jsx:168-170`, `:434`; `electron.js:4868-4884`; `panel-preload.js:199-203` | ☐ | Dropped: the GPUI view stays built. Keep the light read on tray hover (`tryEagerUpdate(false)`). |
| S23 | When any CSS transition ends inside `#root` while the panel is hidden, the page sends `panel-hidden` and sets `data-sleep`. The host sends `display-mode` `"normal"`, sets the state to `"hidden"`, and closes the window if `killWhenIdle` is set. | `panel.js:48-50`; `panel-preload.js:144-156`; `electron.js:3946-3950` | ☐ | Dropped: the hide transition lasts 0 s, so this fires only when some other transition ends. `showPanel(false)` has already done the same work. `killWhenIdle` is dead (plan section 11). |
| S24 | Reopen guard: Electron has none. `toggleTray` always opens the panel and never checks whether it is already open. A second tray click gets past this only because the press on the taskbar takes focus away first. | `electron.js:5062-5112` | ☐ | Changed: plan 7.3 Hide steps 2 and 3. Ignore open requests for 300 ms after a hide, and make toggles act on the state. Check whether a second tray click reopens the Electron panel today. |
| S25 | `--panel` on the command line, or passed by a second launch, opens the panel unless it is already visible. | `electron.js:6328-6331` | ☐ | |
| S26 | No hotkey opens the panel today. Hotkeys only show the overlay. | `electron.js:2123-2127` | ☐ | The hotkey open in plan 7.3 is new. Decide whether a hotkey action for it is wanted. |
| S27 | Windows 10 acrylic: 500 ms after the panel becomes visible (if native animation is off and the panel is still visible), the page sends `show-acrylic`. The host applies acrylic, or blur, tinted with the theme or accent colour, then sends `set-acrylic-show`. The page sets `body[data-acrylic-show]`, which makes the background transparent so the acrylic shows through. | `panel-preload.js:44-50`, `:335-337`; `electron.js:3956-3968`; `vars.scss:100-106` | ☐ | Dropped: round trip for an Electron acrylic call. Changed: the material is part of the visual tree from the first frame (plan 7.3, Material). |
| S28 | `show-acrylic` picks the light tint from `nativeTheme.themeSource`, but the native-animation path picks it from `SystemUsesLightTheme`. | `electron.js:3961`, `:4603` | ☐ | Bug (minor): two sources for the same choice. |

### 1.3 Panel contents

#### Layout and display list

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C1 | Order of parts. Windows 10: title bar at the top, then displays, then the update banner. Windows 11: displays, then the update banner, then the title bar as a footer at the bottom (CSS `order: 100`). | `BrightnessPanel.jsx:407-476`; `panel.scss:530-563` | ☐ | |
| C2 | The title bar shows `PANEL_TITLE` on the left and the buttons on the right: link levels, turn off displays, settings. Windows 10: title 14.5 px, icons 22 px, 20 px apart, 20 px margin below. Windows 11 footer: 20 px padding, icons 18 px, a darker backdrop (`brightness(0.97)` light, `0.85` dark) and a 1 px top line at 14%. | `BrightnessPanel.jsx:409-433`; `panel.scss:115-150`, `:530-563` | ☐ | Plan 7.3: the footer touches the rounded corner, so the footer needs rounded corners too. |
| C3 | Title bar buttons are at 70% opacity, and 100% on hover. | `panel.scss:132-144` | ☐ | |
| C4 | Displays that count: adjustable displays, plus displays with HDR active, minus those hidden in `hideDisplays`. That count (`numMonitors`) decides the link button and the empty state. | `BrightnessPanel.jsx:37-43` | ☐ | |
| C5 | A display gets a slider if it is `wmi`, `studio-display` or `software`, or `ddcci` with a `brightnessType`, or HDR active, or uses the gamma slider. | `BrightnessPanel.jsx:317` | ☐ | A `ddcci` display without `brightnessType` counts in C4 but shows nothing. So the link button can appear with only one slider visible. |
| C6 | Order: by `monitor.order` (set from `settings.order` by the host). Displays without one go last (999). Ties keep the order of the monitors object. | `BrightnessPanel.jsx:287-291`; `electron.js:2252-2260` | ☐ | |
| C7 | Hidden displays (`settings.hideDisplays[key] === true`) and displays that are not adjustable and have no active HDR render as an empty `<div>`. | `BrightnessPanel.jsx:314-315` | ☐ | C4 uses `state.hideDisplays`, but rendering uses `window.settings.hideDisplays`. Both come from the same `settings-updated`. |
| C8 | Display name: the rename in `settings.names[monitor.id]` if it is not empty, otherwise `monitor.name`. | `utils/BrightnessPanel/getMonitorName.js:1-7`; `BrightnessPanel.jsx:149` | ☐ | The settings window uses a different `getMonitorName` (`components/utilts/monitor.util.js:1-7`) that adds the real name in brackets. The panel does not. |
| C9 | Display icon: a laptop glyph `E770` for `wmi`, a monitor glyph `E7F4` for everything else. 22 px, 10 px right margin. | `Slider.jsx:31`; `BrightnessPanel.jsx:364`, `:383`; `slider.scss:150-155` | ☐ | |
| C10 | Simple layout (used when C12 is false): one block per display with the name row (icon, name, power button) and a brightness slider. Block height 73 px, with no gap between blocks (`.monitor-item { margin: 0 !important }`, and the blocks aren't siblings). | `BrightnessPanel.jsx:373-377`; `Slider.jsx:78-93`; `panel.scss:232-239`; `slider.scss:133-137` | ☐ | |
| C11 | Extended layout: per display, a name row (18 px below it), then a brightness row with a sun glyph `E706`, then the feature rows (C30 to C37), then the SDR row. Rows are 34 px high with a 22 px icon, 18 px gap and 16 px value text. | `BrightnessPanel.jsx:379-398`; `panel.scss:393-428` | ☐ | |
| C12 | The extended layout is used for **all** displays if any display in the list has a feature enabled in settings that is not brightness (`0x10`, `0x13`) or power (`0xD6`) and not linked. Whether the display reports that feature does not matter. | `BrightnessPanel.jsx:292-311` | ☐ | So one display with contrast turned on switches every display to the extended layout, some with only a brightness row. |
| C13 | A display with HDR sliders (C40) also switches to the extended layout. The flag is set during the loop, so it also affects every display after it in the order, but not those before it. | `BrightnessPanel.jsx:336-342`, `:357` | ☐ | Bug: the layout depends on display order. Probably accidental. |
| C14 | `hasFeatures` and `featureCount` are worked out but have no effect, because `hasFeatures` starts as true. | `BrightnessPanel.jsx:319-335` | ☐ | Dead. |
| C15 | Between two extended blocks there is a `:before` spacer, 1 px high with a 10 px top margin. It has no colour, so it is only space. | `panel.scss:460-471` | ☐ | Check: it looks like a divider line that lost its colour. |

#### Brightness sliders

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C16 | Each brightness slider runs from 0 to 100. Its value is `monitor.brightness`, clamped to 0..100. With no value it starts at 50. | `BrightnessPanel.jsx:375`, `:392`; `Slider.jsx:39-61` | ☐ | |
| C17 | The slider is a bar (with the filled part in the accent colour) plus a number box with the value rounded to a whole number. The number box is 52 px wide, in 22 px text (16 px in feature rows). | `Slider.jsx:85-91`; `monitor.util.js:12-15`; `slider.scss:5-107` | ☐ | |
| C18 | Moving a brightness slider updates the panel at once and sends `pause-updates` (no payload) on every change. The host then holds back incoming monitor updates for twice `updateInterval`. | `BrightnessPanel.jsx:67-93`; `panel-preload.js:140-142`; `electron.js:3262-3265` | ☐ | |
| C19 | Brightness is sent in batches. Every `updateInterval` ms (default 500; the settings offer 100, 250, 500, 1000, 2000) the panel sends `update-brightness` `{ index: monitor.id, level: brightness }` for each display the user changed since the last send, if it is adjustable. Only changed displays are sent, so opening the panel never writes old values back. | `BrightnessPanel.jsx:175-197`, `:202-207`; `panel-preload.js:87-93`; `electron.js:3874-3882` | ☐ | `index` holds the monitor **id**, not an index. `level` may be fractional. |
| C20 | The batch timer is set up again on every change to the monitors, so a steady drag keeps pushing the send back. In effect brightness goes out once the slider has rested for `updateInterval`. | `BrightnessPanel.jsx:202-207` | ☐ | Check: compare this with how dragging feels today before choosing between a steady interval and a trailing send. |
| C21 | Nothing is sent until 333 ms after the first `monitors-updated`. | `BrightnessPanel.jsx:112`, `:177` | ☐ | |
| C22 | `update-brightness` is only sent while the panel is visible (`window.showPanel`). | `panel-preload.js:88` | ☐ | |
| C23 | If `updateInterval` is 999, each change is sent at once. | `BrightnessPanel.jsx:80`, `:90` | ☐ | Dead: the settings never offer 999. |
| C24 | For 1 s after the user's last input on a display, incoming `monitors-updated` data does not move that display's slider. The user's level is kept in its place. | `BrightnessPanel.jsx:57-64`, `:96-104` | ☐ | |
| C25 | When the min/max remap of a display changes in `settings-updated`, the panel marks that display changed so its level is sent again with the new limits. Other settings changes send nothing. | `BrightnessPanel.jsx:116-140`, `:160` | ☐ | Bug: if the panel is hidden, C22 drops the send, so the re-send only happens while the panel is open. |
| C26 | If the slider's `min` or `max` prop changes, it calls `fireChange` straight away rather than as a callback. | `Slider.jsx:71-75` | ☐ | Dead: the panel always passes 0 and 100. |

#### Link levels

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C27 | The link button (glyph `E71B`, tooltip `PANEL_BUTTON_LINK_LEVELS`) shows only when more than one display counts (C4). When linked it is drawn in `--system-accent-medium` at full opacity. | `BrightnessPanel.jsx:412-421`; `panel.scss:140-143` | ☐ | |
| C28 | Clicking it flips `linkedLevelsActive` in the panel at once and sends `send-settings` `{ newSettings: { linkedLevelsActive: <new value> }, sendUpdate: true }`. The `settings-updated` that follows sets the state from the host. A brightness hotkey can also turn linking off (`hotkeysBreakLinkedLevels`), and the panel follows that. | `BrightnessPanel.jsx:49-55`, `:145`; `panel-preload.js:125-130`; `electron.js:2489-2496`, `:2097-2101` | ☐ | |
| C29 | When linked, the panel shows one slider named `GENERIC_ALL_DISPLAYS`. It shows the level and icon of the **last** display (in object order) that would get a slider. There are no feature rows, power buttons or SDR rows. Moving it sets every display in the list to the same level, including hidden ones, and sends `update-brightness` for each adjustable one. If no display qualifies, it shows `GENERIC_NO_COMPATIBLE_DISPLAYS`. | `BrightnessPanel.jsx:269-284`, `:70-80`, `:184` | ☐ | Bug: hidden displays are moved too, and the slider can show a hidden display's level. Probably accidental. |

#### Feature rows (extended layout only)

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C30 | A feature row appears when the display reports the feature (`monitor.features[vcp]` is set), the user enabled it (`settings.monitorFeatures[hwid[1]][vcp]`) and it is not linked to brightness (`monitorFeaturesSettings[...][vcp].linked`). Brightness (`0x10`, `0x13`) and power (`0xD6`) never get a row. | `DDCCISliders.jsx:72-82` | ☐ | Linked features follow the brightness slider in the host, so the panel hides them. |
| C31 | Rows come in the order of the keys in `monitor.features`, the order the worker filled them in. | `DDCCISliders.jsx:74` | ☐ | |
| C32 | Contrast (`0x12`): glyph `E793`, slider 0 to 100. The value is the raw value as a percent of the range set by the feature's Min/Max settings (`unscaleFeature`). Each change sends `set-vcp` `{ monitor: monitor.id, code: 18, value: scaleFeature(level), raw: true }` at once, with no batching. | `DDCCISliders.jsx:84-91`, `:144-153`; `feature-utils.js:13-37`; `panel-preload.js:422-425`; `electron.js:3980-3985` | ☐ | `code` is a number (`parseInt("0x12")`). The host rejects raw values outside 0 to 65535. |
| C33 | Volume (`0x62`): glyph `E767`. The value comes from `unscaleVolume`, which uses `maxRawValue` and the "65535 but really 100" rule. Each change sends `set-volume` `{ monitor: monitor.id, value: scaleVolume(level) }` at once. | `DDCCISliders.jsx:92-99`, `:11-12`; `volume-utils.js:1-41`; `panel-preload.js:455-459`; `electron.js:3974-3978` | ☐ | The host drops values that are not whole numbers from 0 to 65535. |
| C34 | Input source (`0x60`): glyph `E839`, then one button per input code the display reports. The current input's button is disabled and drawn at 50% opacity. Clicking another sends `set-vcp` `{ monitor: monitor.id, code: 96, value: <input code>, raw: false }` and marks that button current. Row height 60 px, buttons wrap with 3 px gaps. | `DDCCISliders.jsx:65-68`, `:100-111`; `panel.scss:415-417`; `common.scss:1-26`, `:28-50` | ☐ | |
| C35 | Input names are fixed English text for codes 1 to 18 (VGA-1 … HDMI-2, including "Component video (YPrPb/YCrCb) 1"). Any other code gives a button with no label. | `DDCCISliders.jsx:44-63`, `:107` | ☐ | Bug: codes above 18 (for example USB-C, often `0x1B`) show as empty buttons. They are also not translated. |
| C36 | Custom VCP code (any other enabled code): slider 0 to 100 (`unscaleFeature`). The icon is the user's Windows glyph (`iconType: "windows"`, `icon` hex), or text (`iconType: "text"`, `iconText`, 13 px, at least 22 px wide), or glyph `E897`. Each change sends `set-vcp` `{ monitor: monitor.id, code: parseInt(vcp), value: scaleFeature(level), raw: true }`. | `DDCCISliders.jsx:112-130`; `panel.scss:222-230` | ☐ | |
| C37 | Feature sliders follow new data from the host, except one the user moved in the last 1 s. | `DDCCISliders.jsx:24-42` | ☐ | |
| C38 | `set-vcp` and `set-volume` are only sent while the panel is visible. | `panel-preload.js:423`, `:456` | ☐ | |
| C39 | After sending `set-vcp`, the page's handler uses variables that do not exist and throws every time. The message is still sent. | `panel-preload.js:426-428` | ☐ | Bug: already in plan section 11. Do not port. |

#### SDR slider and HDR displays

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C40 | A display gets an SDR row if HDR is active on it, or it is listed in `settings.hdrDisplays`, unless it is listed in `settings.sdrAsMainSliderDisplays`. The row is labelled with the text "SDR" (12.5 px) and comes last in the block. | `BrightnessPanel.jsx:336-342`, `:396`; `HDRSliders.jsx:11-17`; `panel.scss:425-427` | ☐ | "SDR" is not translated. |
| C41 | The SDR slider starts at `monitor.sdrLevel` (0 to 100; the host works it out from nits as `(nits − 80) / 4`). Each change sends `set-sdr-brightness` `{ monitor: monitor.id, value: parseInt(level) }` at once. This is sent even while the panel is hidden. | `HDRSliders.jsx:7`, `:15`, `:26-28`; `electron.js:3986-3989`; `Monitors.js:1222` | ☐ | |
| C42 | The SDR slider keeps the first value it saw. Later `monitors-updated` data does not move it. | `HDRSliders.jsx:7` | ☐ | Bug: a hotkey or another window changing SDR brightness leaves the panel's value out of date until the panel is rebuilt. |
| C43 | A display with HDR active and `type: "none"` (and no gamma slider) shows the name row and the SDR row only, with no brightness slider. This is true in both layouts. | `BrightnessPanel.jsx:354-371`, `:388-394` | ☐ | A `"none"` display with HDR only "supported" is not shown at all (C7). |

#### Power button

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C44 | The power button shows on a display's name row when the user enabled power state (`monitorFeatures[hwid[1]]["0xD6"]`) and either the display reports `0xD6` or there are custom settings for `0xD6`. It shows a power glyph `E7E8` (16 px, always MDL2) and a label. 14 px text at 70% opacity, 100% on hover. | `BrightnessPanel.jsx:347-352`; `panel.scss:429-457` | ☐ | |
| C45 | The label is `PANEL_LABEL_TURN_ON` when `features["0xD6"][0] >= 4` (the display is off), otherwise `PANEL_LABEL_TURN_OFF`. | `BrightnessPanel.jsx:350` | ☐ | The host turns the display on for any value above 1 (C46). So with a value of 2 or 3 the label says "Power off" but clicking turns it on. |
| C46 | Clicking sends `sleep-display` with `hwid.join("#")` (a string). The host reads `0xD6`. If it is above 1 it writes 1 (on). Otherwise it writes 4, 5 or both, following `ddcPowerOffValue` (4, 5 or 6). | `BrightnessPanel.jsx:343-346`; `electron.js:3973`, `:3818-3852` | ☐ | |
| C47 | After clicking, the page flips the stored `0xD6` value (to 1, or to `ddcPowerOffValue`) without re-rendering. The label changes on the next render. | `BrightnessPanel.jsx:345` | ☐ | |
| C48 | If power state is enabled with custom settings but the display does not report `0xD6`, the label code reads `features["0xD6"][0]` from nothing and throws. The panel has no error boundary, so the whole panel goes blank. | `BrightnessPanel.jsx:349-350`; `panel.js:7` | ☐ | Bug. `SafeRender.jsx` exists but only the settings window uses it. |

#### Buttons in the title bar

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C49 | The turn-off-displays button (glyph `F71D`, tooltip `PANEL_BUTTON_TURN_OFF_DISPLAYS`) shows unless `settings.sleepAction` is `"none"`. It also shows before settings arrive. | `BrightnessPanel.jsx:422-430` | ☐ | |
| C50 | Clicking it closes the panel (marks it hidden, sends `blur-panel`), then 111 ms later sends `sleep-displays` (no payload). The host runs `sleepDisplays(settings.sleepAction, 1000)`: DDC/CI power off for `"ddcci"`/`"ps_ddcci"`, and the Windows monitor-off message for `"ps"`/`"ps_ddcci"`, after 1 s. | `panel-preload.js:171-177`; `electron.js:3972`, `:3795-3812` | ☐ | The 111 ms gives the panel time to close first. |
| C51 | The settings button (glyph `E713`, tooltip `GENERIC_SETTINGS`) is always shown. Clicking it closes the panel (marks it hidden, sends `blur-panel`), then 111 ms later sends `open-settings` (no payload). | `BrightnessPanel.jsx:431`; `panel-preload.js:117-123`; `electron.js:3907` | ☐ | |

#### Empty, locked and loading states

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C52 | No displays to show, with the sliders locked: `GENERIC_DETECTING_DISPLAYS` ("Detecting displays…"), centred, with 15 px padding below. | `BrightnessPanel.jsx:263-266` | ☐ | |
| C53 | No displays to show, not locked: `GENERIC_NO_COMPATIBLE_DISPLAYS` (a long sentence that mentions DDC/CI), left-aligned, with 13 px margins. | `BrightnessPanel.jsx:267`; `slider.scss:128-131` | ☐ | |
| C54 | Sliders locked (`sliders-locked` `true`, during startup, full refreshes and the capabilities scans after them): every slider bar is dimmed to 35% and does not take clicks. The fade takes 0.2 s after a 0.05 s delay. | `BrightnessPanel.jsx:199`, `:408`; `slider.scss:158-167`; `electron.js:2648-2656` | ☐ | |
| C55 | The lock only blocks mouse presses on the bar. The wheel still works (its handler is on the row, not the bar), the keyboard still works, and input buttons and the power button are not dimmed. The number box sits inside `.input--range`, so it is dimmed and takes no clicks. | `slider.scss:164-167`; `Slider.jsx:83` | ☐ | Bug or decide: probably accidental. Decide whether the Rust lock blocks all input. |
| C56 | The lock state is read at start from the `jsVars` start argument, asked for with `get-sliders-locked` (the host answers with `sliders-locked`), and checked again after the listener is added. | `panel-preload.js:252-257`, `:452`; `panel.js:60`; `BrightnessPanel.jsx:233-235`; `electron.js:3903-3905` | ☐ | Plan section 10: a stale lock is cleared when the flyout opens (`electron.js:5014-5024`). |
| C57 | Before localization arrives every label is an empty string: the title, the tooltips and the empty-state messages. | `Translate.js:24-32`; `BrightnessPanel.jsx:34` | ☐ | Decide: in Rust the strings are compiled in, so they can be there from the first frame. |

#### Update banner

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| C58 | When `latest-version` has `show: true`, a banner appears below the displays. It has an accent-colour background and white text, 15 px padding, and reaches the card's edges. On the left, at 80% opacity: `PANEL_UPDATE_AVAILABLE` followed by the version in brackets. On the right: an `GENERIC_INSTALL` link and a dismiss glyph `EF2C` with tooltip `GENERIC_DISMISS`. | `BrightnessPanel.jsx:435-451`; `panel.scss:157-203`; `panel-preload.js:282-287` | ☐ | Bug (minor): JSX drops the space, so it reads "New version available(v1.17.0)". |
| C59 | Install sends `get-update` with the whole `latestVersion` object (`version`, `downloadURL`, `filesize`, `changelog`, `show`, `error`), then `clear-update` with the version string. The host starts the download and sends `latest-version` with `downloading: true`. `clear-update` sets `show: false` and sends `latest-version` again. | `panel-preload.js:179-182`; `electron.js:3932-3935`, `:5397-5403`, `:5524-5527` | ☐ | |
| C60 | Dismiss sends `ignore-update` with the version string. The host saves it as `dismissedUpdate` (that version is not offered again), sets `show: false` and sends `latest-version`. | `panel-preload.js:184-186`; `electron.js:5518-5522`, `:5382` | ☐ | |
| C61 | While `downloading` is true and `show` is false, the banner shows a progress bar (5 px high, at most 320 px wide, white fill on 20% white) and the percent on the right as "N%". | `BrightnessPanel.jsx:452-465`; `panel.scss:205-220` | ☐ | |
| C62 | `updateProgress` carries a whole percent (0 to 100). The host sends it about every 1% of the file, and at the start and end. The panel listens for it only in non-Store builds. | `electron.js:5424-5431`; `panel-preload.js:290-296`; `BrightnessPanel.jsx:229-231` | ☐ | |
| C63 | If the download fails, the host sends `show: true, downloading: false` and the banner comes back. If running the installer fails it also sets `error: true`, which the panel ignores. When the installer starts, the app quits. | `electron.js:5450-5455`, `:5502-5508` | ☐ | Decide: show the error. |
| C64 | The host sends `latest-version` on every panel open if an update is known. | `electron.js:5081` | ☐ | |
| C65 | The banner is hidden in overlay mode. | `panel.scss:347`, `:592-594` | ☐ | |

### 1.4 Keyboard and mouse

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| K1 | Mouse wheel over a slider's row (the name row and the bar) moves it by `scrollFlyoutAmount` (default 2) per wheel event. Wheel up raises it, wheel down lowers it. It is clamped to 0..100 and goes through the same path as a drag (C18 to C20). | `Slider.jsx:14-17`, `:83`; `BrightnessPanel.jsx:281`, `:375`, `:392` | ☐ | |
| K2 | The wheel step is per event and ignores the size of `deltaY`. A precision touchpad fires many small events, so it moves the slider very fast. | `Slider.jsx:16` | ☐ | Decide: in Rust, add up the delta per notch (120). |
| K3 | In the extended layout, the name row is a separate block with no slider, so the wheel does nothing there. Feature and SDR rows take the wheel too. | `BrightnessPanel.jsx:381-387`; `DDCCISliders.jsx:89`, `:97`, `:127`; `HDRSliders.jsx:15` | ☐ | |
| K4 | `Slider` has a `scrolling={false}` prop to turn the wheel off. The panel never passes it. | `Slider.jsx:15` | ☐ | Dead. |
| K5 | Dragging the bar, or clicking on it, moves the value continuously in whole steps of 1. | `Slider.jsx:87` | ☐ | |
| K6 | With the bar focused: Left/Down −1, Right/Up +1, PageDown/PageUp ∓10, Home 0, End 100. Changes take the same path as dragging. | `Slider.jsx:87` | ☐ | These are Chromium's defaults for `<input type="range">`. Check PageUp/PageDown. |
| K7 | The number box next to each bar can be typed into. Up/Down step it by 1, and it is clamped to 0..100. | `Slider.jsx:90`, `:9-12`, `:39-49` | ☐ | |
| K8 | Clearing the number box (empty text) counts as 0 and sets the display to 0. | `Slider.jsx:9-12`, `:42` | ☐ | Bug: one backspace too many sends the display to 0% brightness. |
| K9 | Tab order follows the page: for each display, the bar then the number box, then the feature bars and number boxes, then the input buttons, then the SDR bar and number box. Enter and Space press an input button. | `BrightnessPanel.jsx:313-402`; `DDCCISliders.jsx:107` | ☐ | |
| K10 | The title bar buttons, the power button and the banner's Install and dismiss links are `div`s or `a`s without `href`. They cannot be reached with Tab and do nothing with the keyboard. | `BrightnessPanel.jsx:414-431`, `:350`, `:444-449` | ☐ | Decide: make them focusable in Rust (needed for check G5). |
| K11 | There is no visible focus ring on bars or number boxes (`outline: none`). | `slider.scss:49-51`, `:91` | ☐ | Decide: show one in Rust. |
| K12 | Opening or closing the panel blurs whichever control had focus. Nothing is focused when it opens, so the arrow keys do nothing until Tab or a click. | `panel-preload.js:73-75` | ☐ | |
| K13 | Esc closes the panel (S16). | `panel.js:52-56` | ☐ | |
| K14 | Hovering over a bar's thumb: Windows 10 turns it the text colour. Windows 11 grows it 1.3 times and thins its ring from 4 px to 2 px over 0.15 s. | `slider.scss:39-43`, `:225-233` | ☐ | |
| K15 | Text in the panel cannot be selected. | `panel.scss:15`, `:119` | ☐ | |
| K16 | Setting a bar's value through the accessibility tree moves it but sends no brightness. | `Slider.jsx:87` | ☐ | Bug: already in plan section 11. |

### 1.5 Theme

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| T1 | Light or dark: `settings.theme` if it is `"dark"` or `"light"`. Otherwise it follows the **system** (taskbar) theme, `SystemUsesLightTheme`, not the apps theme. | `panel-preload.js:305-309`; `electron.js:2525-2552`, `:2292-2300` | ☐ | |
| T2 | Windows 11 style: `settings.isWin11`, from `windowsStyle` (`"system"` means build 22000 or later, or `"win10"` or `"win11"`). It is set on `body[data-is-win11]` when settings arrive. | `electron.js:99`, `:1467-1479`; `panel-preload.js:111` | ☐ | |
| T3 | Windows 10 colours: background `#e4e4e4` light or `#1f1f1f` dark, text black or white, border `#aaaaaa` or `#434343`, slider track 42% black or white. | `vars.scss:5-75` | ☐ | |
| T4 | Windows 11 colours: background `#f2f2f2` light or `#242424` dark, track `#868686` or `#9b9b9b`, thumb ring `#ffffff` or `#414141`. | `vars.scss:176-220` | ☐ | |
| T5 | Accent: `update-colors` sets CSS variables from `accent.hex`, `lighter`, `light`, `medium`, `mediumDark`, `transparent`, `dark` and `accentDark1..3.hex`, `accentLight1..3.hex`. It is sent at page start (`request-colors`), on every open, and 2 s after the system accent changes. | `panel-preload.js:82-84`, `:219-234`, `:408-411`; `electron.js:3869-3872`, `:5080`, `:5555-5561`, `:2590-2622` | ☐ | Changed: plan 4.5 has theme and accent arrive as one value. |
| T6 | Windows 10 slider: thumb 8 × 24 px with rounded ends in the accent colour, track 2 px, filled part 2 px in `--system-accent-medium`. | `slider.scss:5-84` | ☐ | |
| T7 | Windows 11 slider: thumb a 10 px circle with a 4 px ring and a small shadow, in `accentDark1` (light) or `accentLight2` (dark). Track 4 px with rounded ends. The filled part is 4 px in the same accent. | `slider.scss:179-260` | ☐ | The light and dark choice here uses `prefers-color-scheme`, which follows `nativeTheme.themeSource` (`electron.js:1369`), the same decision as T1. |
| T8 | Accent on the taskbar (`ColorPrevalence`, forced off if the user picked light or dark): the panel uses dark-theme text and tracks on an accent background. That is `accentDark1` on Windows 10 with transparency, or `accentDark2` on Windows 11 or without transparency. | `panel-preload.js:312`; `electron.js:2543-2547`; `vars.scss:129-171` | ☐ | |
| T9 | Transparency: `body[data-transparent]` is true only when Windows transparency is on and `useAcrylic` is on. When it is false the background is solid. | `panel-preload.js:310`; `vars.scss:79-83` | ☐ | Changed: plan 7.3 also falls back to solid for energy saver and high contrast. |
| T10 | Windows 10 acrylic (`useAcrylic` on, labelled "Acrylic Blur"): a real acrylic backdrop, tinted `#DBDBDBDD`/`#292929DD`, or the accent `dark` + `D0` with accent on the taskbar. It is applied after the panel opens (S27). The background is opaque until then. | `electron.js:3956-3968`, `:2624-`; `vars.scss:85-106` | ☐ | |
| T11 | On Windows 11 the host never applies acrylic (`tryVibrancy` always turns it off when `isWin11`). | `electron.js:2627-2630`, `:4108-4111` | ☐ | |
| T12 | Windows 11 "Mica Blur" (the same `useAcrylic` setting, under another name): a fake Mica. The host copies the desktop wallpaper (`TranscodedWallpaper`) and the page blurs it (StackBlur, radius 30 × scale, on a canvas 500 × scale px wide). The result goes back as JPEG (`mica-wallpaper-data`), is saved as `mica.jpg`, and is shown behind the content: blended as colour at 90% (light) or 53% (dark), plus a noise tile at 1.7%. | `panel-preload.js:339-405`; `electron.js:6385-6445`; `BrightnessPanel.jsx:467-474`; `mica.scss:1-39`; `panel.scss:676-685` | ☐ | Dropped: plan 7.3 Material replaces it with the blurred-wallpaper brush and the acrylic recipe. Its messages are `get-mica-wallpaper`, `mica-wallpaper`, `mica-wallpaper-create`, `mica-wallpaper-data` and `mica-wallpaper-same`. |
| T13 | The fake Mica image is shifted by the window position (+12 DIP on Windows 11) so it lines up with the desktop. This is redone on every `panel-position` and on open. | `panel.js:9-18`; `panel-preload.js:51`, `:299-302` | ☐ | Dropped: same reason as T12. |
| T14 | The fake Mica layer is hidden when not Windows 11, or when transparency is off. CSS also checks `data-use-mica` and `data-native-mica`, but the panel never sets them. | `mica.scss:47-51` | ☐ | Dead: those two attributes. |
| T15 | Fonts: Segoe UI Variable Text with Segoe UI as a fallback. Icons: Segoe MDL2 Assets. With `enableSunValley` on (default) and Segoe Fluent Icons installed, icons use Fluent Icons. With Segoe UI Variable installed, the title is Variable Small at 300 weight and 13.5 px, and display names 14.5 px. | `panel.scss:29`, `:129`, `:359-389`; `panel-preload.js:95-115`; `slider.scss:170-176` | ☐ | Plan 4.5: Segoe UI Variable on Windows 11 and Segoe UI on Windows 10, through DirectWrite. |
| T16 | Font and Windows 11 detection runs only when settings arrive after React has started. The first `settings-updated` (asked for at `DOMContentLoaded`) can come too early. The one React asks for on mount then does it. | `panel-preload.js:96`, `:268`, `:408-411`; `BrightnessPanel.jsx:238-241` | ☐ | Dropped: start-up order of the page. |
| T17 | High contrast: the panel turns off Windows forced colours (`forced-color-adjust: none`), so it ignores high contrast completely. | `vars.scss:223-226` | ☐ | Changed: plan 7.3 Material switches to a solid colour when high contrast is on. Decide which colours to use. |
| T18 | `theme-settings` carries `SystemUsesLightTheme`, `EnableTransparency`, `UseAcrylic`, `ColorPrevalence` and `AppsUseLightTheme`. It is sent on every registry read (page start, every open), and when the theme, Windows style or acrylic setting changes. The page also sets `body[data-use-native-animation]`. | `panel-preload.js:305-323`; `electron.js:2525-2552`, `:1369-1370`, `:1476`, `:1483` | ☐ | If reading it fails, the page falls back to dark, opaque, not coloured. |
| T19 | Background colour changes fade over 0.5 s, border and text colours over 0.2 s, so a theme change while the panel is open is animated. | `panel.scss:36` | ☐ | |
| T20 | `#panel` gets `data-theme` from `settings.theme`, but no style reads it. Styles read `body[data-theme]`. | `BrightnessPanel.jsx:408` | ☐ | Dead. |
| T21 | Unused styles: `.feature-row.large` and `.input--range[data-height="short"]`. The panel never uses them. | `panel.scss:473-483`; `slider.scss:109-120` | ☐ | Dead. |

### 1.6 Wording

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| L1 | Strings are looked up in the chosen language. If a string is missing or empty there, the English one is used. If that is missing too, the result is an empty string. | `Translate.js:24-32` | ☐ | Plan 4.5: the Rust UI does the same lookup. |
| L2 | The page asks for strings with `request-localization` three times: in `panel.js`, again 200 ms later, and when React mounts. The host answers each with `localization-updated` `{ desired, default, languages, detected }`. It also sends that when the language changes and when the language list loads. | `panel.js:61-64`; `BrightnessPanel.jsx:240`; `electron.js:2447`, `:2402`, `:2438` | ☐ | Dropped: the repeats work around start-up order. The strings are compiled into the Rust executable. |
| L3 | `PANEL_TITLE` ("Adjust Brightness"): the title bar. Hidden in overlay mode. | `BrightnessPanel.jsx:410` | ☐ | |
| L4 | `PANEL_BUTTON_LINK_LEVELS` ("Link levels"), `PANEL_BUTTON_TURN_OFF_DISPLAYS` ("Turn off displays"), `GENERIC_SETTINGS` ("Settings"): tooltips of the three title bar buttons. | `BrightnessPanel.jsx:415`, `:425`, `:431` | ☐ | Tooltips only. The buttons are glyphs. These need to become accessible names in Rust. |
| L5 | `GENERIC_ALL_DISPLAYS` ("All Displays"): the name of the linked slider. | `BrightnessPanel.jsx:281` | ☐ | |
| L6 | `GENERIC_DETECTING_DISPLAYS` ("Detecting displays…") and `GENERIC_NO_COMPATIBLE_DISPLAYS`: the empty states (C52, C53). | `BrightnessPanel.jsx:265`, `:267`, `:284` | ☐ | |
| L7 | `PANEL_LABEL_TURN_ON` ("Power on") and `PANEL_LABEL_TURN_OFF` ("Power off"): the power button. | `BrightnessPanel.jsx:350` | ☐ | |
| L8 | `PANEL_UPDATE_AVAILABLE` ("New version available"), `GENERIC_INSTALL` ("Install"), `GENERIC_DISMISS` ("Dismiss", a tooltip): the update banner. | `BrightnessPanel.jsx:440-448` | ☐ | |
| L9 | Not translated: input source names (C35), "SDR" (C40), the version string from the GitHub tag (for example "v1.17.0"), and display names from the hardware. | `DDCCISliders.jsx:44-63`; `HDRSliders.jsx:14` | ☐ | |
| L10 | Numbers: slider values are rounded to whole numbers with no "%" and no locale formatting (always 0 to 9 digits). Download progress is a whole number followed by "%". | `monitor.util.js:12-15`; `Slider.jsx:87-90`; `BrightnessPanel.jsx:463` | ☐ | The bar has a `data-percent` attribute that no style uses. |
| L11 | The layout is never mirrored for right-to-left languages. | `panel.scss` (no `dir` rules) | ☐ | Plan check G3: the first Rust UI does not mirror either. |

---

## 2. Hotkey overlay

The overlay is the panel window in a compact mode, with `#root[data-mode="overlay"]`.

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| O1 | It shows after a hotkey action that targets brightness, if the panel is not visible. Hotkeys for SDR, contrast, volume, power or other VCP codes do not show it. | `electron.js:2090-2102`, `:2123-2127` | ☐ | |
| O2 | It shows after the mouse wheel is turned over the tray icon (global mouse hook, `scrollShortcut` on by default), if the panel is not visible. Each wheel step changes every display by the wheel delta × `scrollShortcutAmount` (default 2), reversed if `invertScroll` is on. It also holds back monitor updates and keeps the mouse hook running for 10 s. | `electron.js:843-867`, `:916-923` | ☐ | The tray rectangle is refreshed on tray mouse move (`electron.js:4872-4873`). |
| O3 | It shows on `--overlay` from the command line or a second launch, if the panel is not visible. | `electron.js:6323-6326` | ☐ | |
| O4 | Overlay type: the active profile's `overlayType`, unless that is missing or `"normal"`, in which case `settings.defaultOverlayType` (default `"safe"`). `"disabled"` never shows the overlay. | `electron.js:4247-4254`, `:2139`, `:2151` | ☐ | Settings labels: "Disable overlay", "Most compatible", "Forced on". |
| O5 | It stays for 3000 ms after the last trigger. Each new trigger starts the 3 s again. | `electron.js:2138-2148` | ☐ | |
| O6 | Moving a slider in the overlay sends `update-brightness`. While the overlay timer runs, the host starts the 3 s again. | `electron.js:3874-3882` | ☐ | |
| O7 | When the time is up it hides even if the overlay has focus. A branch that keeps it open while focused exists, but every caller passes `force = true`. | `electron.js:2221-2230` | ☐ | Dead: the `force = false` branch. |
| O8 | No focus steal: shown with `showInactive`. A `blur` while the overlay shows does nothing (`canReposition` is false). | `electron.js:2156`, `:4120` | ☐ | Changed: plan 7.3 uses a no-activate window for the overlay. Check: clicking the overlay today activates it. |
| O9 | `"safe"` puts the overlay always-on-top at level `'modal-panel'`. `"aggressive"` uses `'screen-saver'` and minimises the settings window if it is open. | `electron.js:4256-4271`, `:2158` | ☐ | |
| O10 | Show sequence: cancel a pending hide, show without focus, turn on always-on-top, send `display-mode` `"overlay"`, set the state to `"overlay"`, stop repositioning, on Windows 10 with acrylic apply a near-clear blur (`#26262601`), then `toggleTray(true, true)`. That sends `display-mode` `"overlay"`, `request-height` (ignored) and `tray-clicked`. Then the host sets the bounds, sends `display-mode` `"overlay"` again 66 ms later, and sets opacity 1 after another 33 ms. | `electron.js:2150-2219`, `:5103-5108` | ☐ | Dropped: the repeated `display-mode` and the timed opacity are flicker workarounds ("Dumb stuff to prevent UI flicker"). |
| O11 | `tray-clicked` in overlay mode marks the page visible, so 500 ms later it sends `show-acrylic`. On Windows 10 with acrylic, the host then replaces the overlay's near-clear blur with the panel's acrylic. | `panel-preload.js:44-50`; `electron.js:3956-3968` | ☐ | Bug: probably accidental. |
| O12 | Number of rows: displays of type `ddcci`, `studio-display`, `wmi` or `software`, or that use the gamma slider, and are not hidden. It is 1 when linked. | `electron.js:2161-2168` | ☐ | Bug: this differs from the panel's rules (C4, C5). HDR-only displays are not counted, and `ddcci` displays without `brightnessType` are. So the overlay can be the wrong height for its rows. |
| O13 | Windows 11 position: 216 DIP wide, 50 + 28 × rows DIP high, centred across the primary display's work area, with its bottom at the work-area bottom. A gap is added only if auto-hide is on and the taskbar is really hidden, or from `overrideTaskbarGap`. | `electron.js:2176-2200` | ☐ | Bug (minor): it uses work-area width and height without the work-area origin, so with a left or top taskbar it is off-centre or too high. |
| O14 | Windows 10 position: 26 + 40 × rows DIP wide, 138 DIP high, at (50, 60) on the primary display, plus the taskbar width if the taskbar is on the left. | `electron.js:2201-2210` | ☐ | |
| O15 | It is always on the primary display, whichever display the hotkey or cursor is on. | `electron.js:2179`, `:2204-2209` | ☐ | Changed: plan 7.3 Geometry step 1 uses the monitor under the cursor for a hotkey. Decide whether the overlay follows. |
| O16 | Windows 11 look: the same card with rounded corners and a lighter shadow (`0 5px 5px` at 18%, 36% dark), padding 12 × 15 px. No title bar and no banner. One 28 px row per display: the icon (15 px), the bar with the thumb hidden, and the value (13 px, 32 px wide). No names and no power buttons. | `panel.scss:580-594`, `:631-672` | ☐ | |
| O17 | Windows 11, extended layout: only the brightness row of each display is shown (sun icon 16 px). Name rows, feature rows and the SDR row are hidden, and so are the spacers. | `panel.scss:600-629` | ☐ | A display with only an SDR row (C43) shows as an empty 28 px row. |
| O18 | Windows 11 animation: slides up from 220 px below and fades in, with the same timing as the panel (S10). | `panel.scss:582-583`, `:87-92` | ☐ | Changed: one composition animation. |
| O19 | Windows 10 look: vertical bars, 40 px apart, on near-black (`rgba(19,19,19,0.95)`) whatever the theme. The bars are 11 px wide with a square white thumb, a `#6a6a6a` track and an accent fill. The value is in white below each bar. No names, icons, title bar, banner, feature icons or power button, and only the first feature row (brightness). | `panel.scss:244-356` | ☐ | |
| O20 | Windows 10 has no animation for the overlay (`transition: none`). | `panel.scss:288` | ☐ | |
| O21 | When linked, the overlay shows the single linked slider, with no name. | `BrightnessPanel.jsx:269-284`; `electron.js:2166-2168` | ☐ | |
| O22 | The overlay's sliders move with `monitors-updated` while it is shown, for example when the hotkey is pressed again. They can be dragged or wheeled. | `electron.js:2093`; `Slider.jsx:66-70` | ☐ | |
| O23 | Hide: clear the timer, turn off always-on-top, allow repositioning again, send `panelBlur`, call `showPanel(false)`, send `display-mode` `"normal"`, pause the mouse hook, resize the window to 0 × 0, and remove the Windows 10 acrylic. | `electron.js:2221-2250` | ☐ | |
| O24 | A mouse press anywhere outside the overlay closes it at once (mouse hook). | `electron.js:871-879` | ☐ | |
| O25 | A tray click while the overlay shows closes it (S3). | `electron.js:5088-5097` | ☐ | |
| O26 | If the panel window is gone when the overlay should hide, the host tries again 333 ms later. | `electron.js:2222-2225` | ☐ | |

---

## 3. Message reference for the panel and overlay

The rows above describe when each message is sent. These rows are the list to check the Rust panel against. Payloads are what the page sends or receives today.

### 3.1 Page to host

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| M1 | `request-settings` (none): answered with `settings-updated` and a theme read (`theme-settings`). Sent at `DOMContentLoaded` and when React mounts. | `panel-preload.js:132-134`, `:408-411`; `BrightnessPanel.jsx:238`; `electron.js:2506-2509` | ☐ | |
| M2 | `request-monitors` (none): answered with `monitors-updated`. Sent when React mounts. | `panel-preload.js:78-80`; `BrightnessPanel.jsx:239`; `electron.js:3884-3887` | ☐ | |
| M3 | `request-colors` (none): answered with `update-colors` and a theme read. Sent at `DOMContentLoaded`. | `panel-preload.js:82-84`; `electron.js:3869-3872` | ☐ | |
| M4 | `request-localization` (none): answered with `localization-updated`. | L2 | ☐ | |
| M5 | `get-sliders-locked` (none): answered with `sliders-locked`. | C56 | ☐ | |
| M6 | `update-brightness` `{ index: <monitor id>, level: <0..100> }` | C19 | ☐ | |
| M7 | `pause-updates` (none) | C18 | ☐ | |
| M8 | `send-settings` `{ newSettings: { linkedLevelsActive }, sendUpdate: true }` | C28 | ☐ | The only setting the panel writes. |
| M9 | `set-vcp` `{ monitor: <monitor id>, code: <number>, value: <number>, raw: <bool> }` | C32, C34, C36 | ☐ | |
| M10 | `set-volume` `{ monitor: <monitor id>, value: <0..65535> }` | C33 | ☐ | |
| M11 | `set-sdr-brightness` `{ monitor: <monitor id>, value: <whole number> }` | C41 | ☐ | |
| M12 | `sleep-display` `"<hwid parts joined by #>"` | C46 | ☐ | |
| M13 | `sleep-displays` (none) | C50 | ☐ | |
| M14 | `open-settings` (none) | C51 | ☐ | |
| M15 | `blur-panel` (none) | S16, C50, C51 | ☐ | Changed: the Rust view asks the shell to hide directly. |
| M16 | `get-update` `<latestVersion object>`, then `clear-update` `"<version>"` | C59 | ☐ | |
| M17 | `ignore-update` `"<version>"` | C60 | ☐ | |
| M18 | `log` `<value>`, one message per argument of every `console.log` and `console.error`. Shown in DevTools only when `isDev` is on. | `panel-preload.js:9-17`, `:260-266`; `electron.js:3918` | ☐ | Dropped: Rust logs directly. |
| M19 | `panel-height` `<number>` | W4, W5 | ☐ | Dropped. |
| M20 | `panel-hidden` (none) | S23 | ☐ | Dropped. |
| M21 | `show-acrylic` (none) | S27 | ☐ | Dropped. |
| M22 | `get-mica-wallpaper`, `mica-wallpaper-data` `"<JPEG data URL>"`, `mica-wallpaper-same` | T12 | ☐ | Dropped. |
| M23 | `full-refresh` `true`: sent only in answer to `force-refresh-monitors`, which the host never sends. | `panel-preload.js:213-216`; `electron.js:3889-3895` | ☐ | Dead (plan section 11). |

### 3.2 Host to page

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| M24 | `monitors-updated` `<monitors object>`: replaces the display list (keeping sliders in use, C24). Sent after every refresh, read and hotkey, on request, and on `dom-ready`. | `panel-preload.js:206-212`; `BrightnessPanel.jsx:96-113`; `electron.js:4144`, `:3885`, `:5042` | ☐ | |
| M25 | `settings-updated` `<settings object>`: replaces the settings, the link state, the names, hidden displays and remaps (C25), and re-runs font detection. | `panel-preload.js:260-272`; `BrightnessPanel.jsx:143-161`; `electron.js:1587`, `:2451` | ☐ | |
| M26 | `localization-updated` `{ desired, default, … }` | L2 | ☐ | |
| M27 | `theme-settings` `{ SystemUsesLightTheme, EnableTransparency, UseAcrylic, ColorPrevalence, … }` | T18 | ☐ | Changed: one theme value (plan 4.5). |
| M28 | `update-colors` `<accent colours>` | T5 | ☐ | Changed: same reason as M27. |
| M29 | `latest-version` `{ version, downloadURL, filesize, changelog, show, error, downloading }` | C58 to C64 | ☐ | |
| M30 | `updateProgress` `<0..100>` | C62 | ☐ | |
| M31 | `sliders-locked` `<bool>` | C54 to C56 | ☐ | |
| M32 | `display-mode` `"normal"` or `"overlay"` | O10, S5, S18 | ☐ | |
| M33 | `tray-clicked` (none) | S8 | ☐ | |
| M34 | `panelBlur` (none) | S15, S21, O23 | ☐ | |
| M35 | `panel-unsleep` (none) | S22 | ☐ | Dropped. |
| M36 | `playPanelAnimation`, `closePanelAnimation` (none) | S9 | ☐ | Dropped. |
| M37 | `request-height` (none) | W5 | ☐ | Dropped. |
| M38 | `taskbar` `{ position, gap }` | W11 | ☐ | Only used for the CSS slide direction. Changed: the shell knows the edge. |
| M39 | `panel-position` `[x, y]` | W17, T13 | ☐ | Dropped. |
| M40 | `set-acrylic-show` (none) | S27 | ☐ | Dropped. |
| M41 | `mica-wallpaper` `{ path, size }`, `mica-wallpaper-create` `{ path, size }` | T12 | ☐ | Dropped. |
| M42 | `force-refresh-monitors` (none): the page clears its list and sends `full-refresh`. The host never sends it. | `panel-preload.js:213-216` | ☐ | Dead. |

### 3.3 Other dead code in the panel

| # | Behaviour | Where (file:line) | Rust | Notes |
|---|---|---|---|---|
| D1 | Demo mode: an `enableDemoMode` event fills in two made-up displays. Nothing fires it, and it sends `monitorsUpdated` without data, so it would show nothing anyway. | `panel.js:20-46` | ☐ | Dead. Experiment `flyout-gpui` already has made-up displays for testing. |
| D2 | `panel.js` sets the global `allMonitors = {}` after starting React, which throws away the preload's latest snapshot before the first render reads it. `request-monitors` fills it in again. | `panel.js:58`; `BrightnessPanel.jsx:14` | ☐ | Dead in effect. |
| D3 | `updateInterval` 999 (C23), `Slider` `scrolling` (K4), the `force = false` overlay branch (O7), `hasFeatures` (C14), `shouldShowPanel` (`electron.js:3236-3239`, never set), `killWhenIdle` (S23), the native animation (S13). | see rows | ☐ | Dead. |

---

## 4. Settings window

To be written.

## 5. Intro window

To be written.

## 6. Tray icon and menu

To be written.

## 7. Hardware: finding and controlling displays

To be written.

## 8. The brightness pipeline

To be written.

## 9. Automation: time of day, idle, profiles and the light sensor

To be written.

## 10. Input: hotkeys, brightness keys and the tray scroll

To be written.

## 11. Outside interfaces: command line, pipe and UDP

To be written.

## 12. Distribution: startup, updates and packaging

To be written.
