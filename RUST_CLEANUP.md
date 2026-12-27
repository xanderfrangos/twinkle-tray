# Code the Rust port can shed

A sweep of `crates/` (2026-12-27) for code ported from Electron that the Rust app no longer needs. Every item was checked with a search for callers or readers. Line counts are rough.

Groups 1, 2 and 3 are done; group 4 is open. Groups 5 and 6 list what stays.

---

## Done (2026-12-27): groups 1 and 2

About 3,400 lines of Rust and 2,300 lines of fixtures removed. All 563 tests pass and clippy is clean. A dev run (`--dev`, separate settings folder) started, found the displays and read them over DDC/CI.

**Whole pieces:**

- the `tt-protocol` crate, with its fixtures and fixture generator
- the typed settings view in `tt-settings` (`schema.rs` and its helpers)

**Fake Mica, and the unused Mica card:**

- the wallpaper hook, its 100 ms timer after accent changes, and its once-a-minute call
- the flyout's `Material::Mica`

**Electron window steps in the host and app:**

- **Removed outright:**
  - the taskbar position from the registry (`tt-core/src/taskbar.rs` and its fixture)
  - Electron's native theme switch (and `determine_theme`)
  - `Platform::settings_processed`
  - the flyout restart (`restart_panel`)
  - the overlay's "still focused" re-check
  - `apply_native_brightness_keys`
  - the `panel-unsleep` message
  - the worker's `--apppath` and `--skiptest` arguments
- **Simplified:**
  - `toggle_tray` takes no parameters now
  - a change of style sends `theme-settings` once instead of three times
- **Start-up:** settings are now processed once, when the flyout asks for them. The host used to process them a second time. (The log doesn't record this step, so this is from the code, not the dev run.)

**Worker:** the WMIC fallback, the lazy loading of the gamma module, and the backend fields in the report.

**UI:**

- the three panel messages the host never sent
- the close-hook scaffolding
- `Palette.border`
- the gpui-component colours for controls we draw ourselves
- the shared display helpers and accent reader, now written once
- `Panel::card`, `SettingsWindow::look` and the delayed send in the settings window

**Settings and menu items that did nothing:**

- **Debug toggles removed:**
  - "Rust DDC/CI module"
  - "Rust monitor worker"
  - "Last test result"
  - "Restart app on wake", and its relaunch path
  - "Reload flyout panel"
  - "Show console window"
  - "Use Taskbar Registry"
- **Tray DEBUG items removed:**
  - RESTART PANEL, MINIMIZE PANEL, HIDE PANEL
  - OPACITY 0, OPACITY 1
  - REMOVE ACRYLIC, LAST ACTIVE WIN
- **"Monitors thread failed" dialog:** removed. It never showed; the error is still logged.

The settings keys stay in `settings.json`, so files still round-trip.

**Small fixes:**

- The app profile ignore list names `Twinkle Tray.exe` and `twinkle-tray.exe`, not `electron.exe`.
- The upgrade steps settings loading records are now written to the log.
- The `[node-ddcci]` log prefix is now `[ddcci]`.
- Stale "phase 5c/5d" notes are updated.

## Held back from groups 1 and 2

- **`bindings/ddcci-node`, the `tt-monitor-worker` exe, and tt-ddcci's `save_current_settings` / `set_high_level_contrast`:** the Electron build on this branch still uses them. `npm run build` and `.github/workflows/ci.yml` build both with `--required`. Remove them together with the Electron build steps.
- **Worker message fields `clearCache`, the `requestId` echo, and `monitorsEnriched.failed`:** the replay tests compare the worker against recordings of the JavaScript worker (`fixtures/worker`), which contain them. Removing them means editing those recordings.
- **`Flyout::toggle` / `hide` and the 300 ms reopen guard (tt-shell):** first check what a tray click does while the flyout is open. The app's toggle reopens the flyout unless it's the overlay, so the guard may need wiring in rather than deleting.
- **tt-shell's `create` / `MessageLoop`:** the shell's integration tests run on them.
- **The centre `Anchor` arms in `panel.rs`:** GPUI's `Anchor` has eight cases and the match must cover them.

**Found while cleaning:** the flyout card's edge colours in tt-shell (`card.rs`) are Windows 11's in every style. The panel's Windows 10 edge colours (`#434343` dark, `#aaaaaa` light) were never passed to it.

---

## 3. Simpler replacements

### Done (2026-12-27)

About 1,200 lines of Rust removed (1,419 out, 244 in), plus the comparison scripts and the 156 KB accent fixture. All 560 tests pass and clippy is clean. A dev run with `--show-console` opened a console window and found the displays. Its start-up refreshes matched the run before the change.

- **Accent colours:** the copy of the `color` npm library is gone, along with its 156 KB fixture and generator. Only `accent` and `medium` are still computed. Before deleting the fixture, both, and the palette, were checked against all 500+ recorded JavaScript cases: every one matched.
- **Display-change events:**
  - `UxdDisplayChangeMessage` is now handled by the shell's helper window. The separate listener thread and window in tt-displayconfig are gone.
  - The start-up skip went with them. The old listener reported once as it started, and the host skipped the first change to hide that.
  - ttctl's `displayconfig watch` and `refresh-rate` commands went too, with the refresh-rate lookup only they used.
  - The Chromium screen events stay: the flyout uses them to move when the work area changes.
- **Windows build number:** one reader (`desktop::windows_build`, from `RtlGetVersion`) instead of three. The Windows 7/8 check before reading the accent palette is gone.
- **`--show-console`:** opens a console in the same process (`AllocConsole`) instead of relaunching through `conhost cmd /c`.
- **Worker process:**
  - an exit now reports `killed` instead of Node's `SIGTERM` signal string
  - `exit_code` and `signal_code` became one `exited()`
  - the unused `pid()` is gone
- **ttctl:** the comparison scripts against the C++ add-ons and the `report` command are removed. The live worker comparison keeps its diff helper, now `fixtures/worker/diff.cjs`.
- **UI examples:** the style list, displays, theme, colours and text now live in one place, `examples/support/scene.rs`. `text_check` used the shared capture until it was removed with the other research files.

### Kept, with reasons

- **`tt-ui/src/json.rs`:** replacing it would make tt-ui depend on tt-settings to save about 50 lines. The two also differ: different signatures, and how "inf" and "nan" are read.
- **The worker's deferred "Channel closed" error:** the host recovers the worker on an error event. Without it, a worker whose input broke but which didn't exit would not be recovered.

### Done, second batch (2026-12-27)

About 800 lines of Rust removed (1,341 out, 554 in; most of the new lines are the rewritten tt-displayconfig), plus 480 lines of recordings. All 558 tests pass and clippy is clean. A dev run found the same four displays as before.

- **tt-displayconfig:** cut from 880 lines to about 460.
  - It now returns only the seven fields the worker reads.
  - The raw struct bytes, mode and signal types, `queryDisplayConfig` and ttctl's `query` command are gone.
  - Before and after, `ttctl displayconfig extract` gave identical values for all 12 display paths on this machine.
- **Studio Display "usb" route:**
  - tt-studio-display lists the 2026 model with the other two. The worker uses one route for all three.
  - The fallback code in the worker, `usb_call` in `real.rs`, and the libusb request constants are gone.
  - Each worker recording lost its `usb.getDeviceList` calls (480 lines, all of which had returned `[]`). `fixtures/worker/README.md` says so.
  - One small change for the 2026 model: setting its brightness now drops the fraction of the nits, as the other two models always did. The old route rounded it (a difference of at most 1 in 60,000).

---

## 4. Big structural leftovers (optional)

These copy how JavaScript and Node run, so the port could follow `electron.js` line by line. They work, and the tests lean on them. Replacing them is a refactor, not a deletion.

- **JavaScript async rules** (`tt-host/src/rt.rs`, ~273 lines):
  - promises compared by identity
  - Node's timer rounding
  - `while` polling loops
  - "run until the first await"
  
  The worker queue depends on the last one.
- **Node's `EventEmitter` and `ChildProcess` shapes:** `emitter.rs` and `platform.rs`, ~200 lines, ~41 `on`/`once`/`emit` sites. Worker replies are matched by event name rather than one reply channel per request.
- **JavaScript-style dynamic values:**
  - `tt-jsval` (541 lines) and about 820 uses in tt-host, with truthiness and loose equality.
  - Copies of a few JavaScript exceptions and bugs: the `--vcp=` quote replacement that writes "undefined", a NaN sort comparator.
- **Host ↔ UI messages are still Electron IPC:** channel-name strings with JSON. Plan 13.4 says these "can become typed messages one at a time". `tt-protocol` was the start of that but was never wired in; see group 1.
- **The worker talks to hardware through Node module names:**
  - `Hardware::call("@hensm/ddcci" | "usb" | "win32-displayconfig", …)`.
  - `real.rs` (555 lines) turns typed results back into Node shapes, with about 20 JavaScript error texts.
  - The replay tests use 1.1 MB of recordings from the JavaScript worker. They're good regression tests, but they lock in the JavaScript's order of hardware calls.
- **CI's "Fixtures match the JavaScript" step** regenerates fixtures from `src/*.js`. It breaks once the Electron `src/` folder is deleted. Freeze the fixtures, or drop the step at that point.
- **`experiments/`:** removed on 2026-12-27, with `RUST_FLYOUT_RESEARCH.md`, the GPUI text checks (`text_check`, `paragraph_check`) and the live worker comparison (`fixtures/worker/compare-live.cjs`). They're in the git history.

---

## 5. Copies of Chromium's look (keep unless you decide otherwise)

These copy browser layout rules so the Rust windows match the Electron ones: margin collapsing, Chromium's line height, browser default heading sizes, Chromium time-input keys and kerning.

Three of them only serve the screenshot match or debug text, so they could go:

- **Scroll bar room** (`settings/window.rs:745-752`): right padding grows from 20 to 30 px when the page scrolls, as Chromium's scroll bar took room, so the content shifts sideways.
- **1 px offsets for Electron's window border** (`settings/window.rs:697-702`): the border no longer exists.
- **JavaScript value-to-text rules on the Debug page** (`debug.rs:54-90`): shows "undefined" and "[object Object]", and booleans as blank.

---

## 6. Looks like Electron, but keep

- **Electron hotkey strings** (`parse_electron`, `BrightnessUp`/`BrightnessDown`): the settings file stores them.
- **Kept so upgrades from Electron work:**
  - the Run value `electron.app.Twinkle Tray`, so a startup choice made in Task Manager survives
  - `TRAY_ID = 3`, so a pinned tray icon stays pinned
  - the config folders and the copy from an old portable folder
  - the version block in `build.rs`
  - the check for a running Electron app's pipe
- **Used by outside scripts and tests:** the pipe and UDP commands with their reply format, and `--user-data-dir`.
- **Still protect against driver hangs and crashes:** the worker process and the WMI probe process, plus `ddc-probe.lock` and `ddc-unstable.json`.
- **`useElectronEvents`:** still switches on real display events. Only the name is Electron-ish.
- **`skip_first_mon_change`:** pairs with the start-up report in tt-displayconfig. Remove both together, or neither.
- **The tray re-create** (`recreate_tray`, `reloadTray`): a real delete-and-add of the icon. The shell also re-adds it when Explorer restarts.
- **The panel's start-up requests:** the host doesn't push state when a window is created.
- **The 111 ms delay before `open-settings` and `sleep-displays`:** probably lets the hide start first. Keep it unless tested.
- **Visible-only sends in the panel** (`model.rs`): Electron dropped messages while the page was hidden. Removing the check is a small behaviour change, not a cleanup.
