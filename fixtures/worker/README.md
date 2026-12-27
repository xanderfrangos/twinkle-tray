# Monitor-worker recordings

Recorded sessions of the JavaScript monitor worker (`src/Monitors.js`). The Rust worker (`tt-monitors`, plan phase 3) replays them: it gets the same messages, must make the same hardware calls in the same order, gets the recorded results back, and must send the same messages.

## Format

`<name>.json`:

```json
{
  "name": "real-startup-accurate",
  "description": "...",
  "source": "real hardware (3 DDC/CI monitors)",
  "args": ["--isdev=false", "--skiptest=true"],
  "env": {},
  "files": { "ddc-probe.lock": "..." },
  "events": [ {"in": {}}, {"call": {}}, {"out": {}} ]
}
```

- `args`: the worker's arguments after the script path. The runner adds `--apppath=` (the repository root) and `--datapath=` (a fresh empty folder).
- `files`: files to create in the data folder before the worker starts. Absent when there are none.
- `events`: everything that happened, in order.
  - `in`: a message sent to the worker.
  - `out`: a message the worker sent, including the first `ready`.
  - `call`: a call the worker made into a hardware module: `{ "module", "fn", "args", "result" }`, or `"error": { "message", "win32Code" }` when it threw (the message is the first line only; `win32Code` is `null` when the error had none). Async calls are marked `"async": true` and carry the awaited value.
- Values that JSON can't hold are tagged as in `fixtures/gen/load.cjs`: `{"$js": "undefined"}` for a call that returned nothing, `{"$js": "NaN"}`.

Calls recorded, and nothing else:

| Module | Functions |
|---|---|
| `@hensm/ddcci` | `getAllMonitors`, `_refresh`, `_getVCP`, `_setVCP`, `_getHighLevelBrightness`, `_setHighLevelBrightness`, `getCapabilitiesRaw`, `getMonitorInputs`, `_clearDisplayCache`, `_setLogLevel` |
| `win32-displayconfig` | `extractDisplayConfig` |
| `wmi-bridge` | `getMonitors`, `getBrightness`, `setBrightness` |
| `windows-hdr` | `getDisplays`, `setSDRBrightness` |
| `tt-windows-utils` | `DisplayBrightness.getBrightness`, `DisplayBrightness.setBrightness` |
| `studio-display-control` | `getDisplays` |

The JavaScript also called `usb.getDeviceList` on every refresh, for its second route to the 2026 Studio Display. Every recorded call returned `[]`, and the Rust worker doesn't make it (tt-studio-display knows that model), so those calls were removed from the recordings on 2026-12-27. A new recording needs the same: drop its `usb` calls.

The capabilities parser (`_parseCapabilitiesString`) is pure and not recorded; the Rust worker uses its own port of it.

Every session runs as if `WMIC.exe` were missing, because the Rust worker drops the WMIC fallback (plan section 5.3). The recorder stops if an Apple Studio Display is attached, so in every session `getDisplays` and `getDeviceList` return `[]`. The Rust worker does support Studio Displays (`tt-studio-display`); its tests in `crates/tt-monitors/tests/studio_display.rs` use a fake display instead of a recording, and `crates/tt-monitors/src/hardware.rs` lists the extra calls a display brings (`Display.getBrightness`, `Display.setBrightness`, `Device.controlTransfer`).

## Sessions

| Session | Source |
|---|---|
| `real-startup-accurate` | Real hardware: 3 DDC/CI monitors (Gigabyte GBT2729, LG GSM7707, Dell DELA0B8), no internal panel, HDR off |
| `real-fast-and-no-validation` | Real hardware, as above |
| `real-writes` | Real hardware, as above. Brightness and contrast of the Gigabyte go up by one and back |
| `real-settings-changes` | Real hardware, as above |
| `fake-laptop` | Fake: a laptop panel over WMI and one DDC/CI monitor; the lid closes |
| `fake-hdr` | Fake: one display with HDR on |
| `fake-errors` | Fake: missing VCP codes, transient I²C errors, unreadable capabilities, a null handle on the first scan |
| `fake-hot-plug` | Fake: a monitor swapped between refreshes |
| `fake-crash-evidence` | Fake: a leftover `ddc-probe.lock` |
| `fake-software-brightness` | Fake: the gamma-ramp fallback on a display without DDC/CI, then turned off |

The fakes (`fakes.cjs`) return the same shapes as the real modules and keep the same state the native DDC/CI addon keeps (handles, previous results, the capabilities cache), so the worker can't tell them apart.

## Re-recording

```powershell
node fixtures/worker/record.cjs
```

re-records the fake sessions; the result is identical every time. Add `--real` to re-record the real-hardware sessions too, or name sessions to record only those. Real sessions need the machine above; on another machine they record that machine's displays instead, which is fine but changes the files. They read the settings file in `%APPDATA%\twinkle-tray` as a template and replace `uuid` and `udpKey` with `"scrubbed"`.

Real sessions write to a monitor only by moving a value up by one and back within the session.

## Known non-determinism

- `ddc-unstable.json` and the diagnostics report's `ddcSafetyFallback.detectedAt` contain `Date.now()` when the worker finds crash evidence (`Monitors.js:362`). `fake-crash-evidence` therefore doesn't ask for a report.
- Real sessions record the monitors' current values, which change if someone changes brightness between recordings.
