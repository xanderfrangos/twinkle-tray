# Apple Pro Display XDR — Recommended Settings Guide

A concise setup guide for configuring **Twinkle Tray (Apple Display edition)** on Windows with an **Apple Pro Display XDR**.

---

## How the Pro Display XDR Works in This App

Understanding what the Pro Display XDR exposes on Windows explains almost every setting below:

| Capability | Pro Display XDR Support | Details |
| :--- | :--- | :--- |
| **Brightness control** | **USB HID** (`Studio Display`) + **HDR/XDR Boost** | Native USB HID backlight (`4–500 nits` in SDR), Windows HDR SDR white level (`80–480 nits`), and optional **XDR Brightness** (`480–1,000 nits` sustained in Windows HDR via `DwmpSDRToHDRBoost` with built-in hardware-safe downward slew protection). |
| **DDC/CI features** | **Not supported** | No VCP codes (Contrast, Volume, Inputs, or Hardware Power State `0xD6`). |
| **Ambient Light Sensor** | **Dual USB HID (Front & Rear)** | Built-in front and rear lux/color-temp sensors read directly via the **Apple Display** light sensor integration. |
| **Software Gamma Dimming** | **SDR only** | Supported for **Extend Minimum Brightness** in SDR mode; automatically disabled by Windows when **HDR** is active. |

> **First check:** Under **General → Troubleshooting → Enabled monitor detection methods**, make sure **Apple Studio Displays**, **Win32-DisplayConfig**, and **HDR** remain **On**. Under **Monitor Settings → All Displays**, your Pro Display XDR should report **Communication Method: Studio Display**.

---

## Quick-Reference Settings Checklist

| Settings Page | Setting | Recommended Value |
| :--- | :--- | :--- |
| **General** | Launch at startup | **On** |
| **General** | Apply brightness at startup | **Off** if using Light Sensor; **On** if manual |
| **Monitor Settings** | Brightness update rate | **Ludicrous** (`100 ms`) |
| **Monitor Settings** | Extend Minimum Brightness | **Off** *(supported in SDR; see below)* |
| **Monitor Settings** | Gamma Ramp Replaces Primary Slider | **Off** |
| **Monitor Settings** | SDR Replaces Primary Slider | **On** if you run Windows HDR full-time *(required so main slider, hotkeys, and Light Sensor drive HDR/XDR instead of the ignored USB slider)*; **Off** for SDR-only use |
| **Monitor Settings** | XDR Brightness (Unlock > 480 nits) | **On** (`1000 nits` default) if running Windows HDR and wanting sustained brightness past Windows' 480-nit cap |
| **DDC/CI Features** | Check Current Values | **Off** *(unless you have a second DDC/CI monitor)* |
| **DDC/CI Features** | Power State Signal | **Power off (5)** *(default — ignored by Pro Display XDR)* |
| **Hotkeys & Shortcuts** | Turn Off Displays action | **Software signal (default)** |
| **Hotkeys & Shortcuts** | Tray icon scroll shortcut | **On** (`2–5%` per scroll notch) |
| **Light Sensor** | Sensor type | **Apple Display** |
| **Light Sensor** | Dual-sensor selection | **Max (Front & Rear — default)** |
| **Light Sensor** | Sensor polling interval | **`5–10` seconds** |

---

## Detailed Recommendations

### 1. Monitor Settings

#### Brightness update rate → **Ludicrous (`100 ms`)**
- **Recommended:** **Ludicrous** (or **Fast (`250 ms`)** if you also drive slower DDC/CI monitors alongside the XDR).
- **Why:** Traditional DDC/CI monitors communicate over a slow I2C bus and can flicker or lag if updated too rapidly. The Pro Display XDR uses fast **USB HID** transfers serialized with an internal per-device lock, and its backlight smooths transitions cleanly. **Ludicrous** (`100 ms` / 10 updates per second) makes dragging sliders, scrolling the tray icon, and turning a keyboard knob feel snappy and macOS-like without overloading USB.

#### Extend Minimum Brightness → **Off** *(Supported in SDR, unavailable in HDR)*
- **Does the Pro Display XDR support it?** **Yes** — this app explicitly supports **Extend Minimum Brightness** on `studio-display` panels in SDR mode. It pins the hardware backlight at `0%` below your chosen slider breakpoint (default `20%`) and dims further in software using the Windows gamma ramp.
- **Why you should usually leave it Off:**
  1. The Pro Display XDR's native `0%` hardware floor is already **`4 nits`** (much dimmer than standard desktop monitors).
  2. Software gamma dimming crushes shadow detail and reduces effective contrast/bit depth on a reference display.
  3. **HDR limitation:** Windows ignores gamma ramps whenever **HDR is active**, so the setting is automatically bypassed in HDR mode (*"Not available while HDR is on"*).
- **When to turn it On:** Only if you work in SDR mode in a pitch-black room and find `0%` (`4 nits`) too bright. If enabled, lower the breakpoint to **`10%–15%`** so most of the slider stays pure hardware dimming.

#### Gamma Ramp Replaces Primary Slider → **Off**
- Keep **Off**. Your Pro Display XDR has full native hardware brightness control over USB HID.

#### SDR Replaces Primary Slider → **Depends on Windows HDR usage**
- **If you mostly use SDR (Windows HDR Off):** Leave **Off**. The main slider directly drives the Pro Display XDR hardware backlight.
- **If you keep Windows HDR On for desktop use:** Turn **On** so the main brightness slider and hotkeys control Windows' **SDR content brightness** while HDR is active.

#### Normalize Brightness → **0 – 100** *(Optional cap)*
- Leave at **0–100** for full `4–500 nit` range.
- If you want to match a dimmer secondary monitor—or cap desk glare so `100%` never exceeds a comfortable level (e.g., `80%`)—adjust **Min/Max** here.

---

### 2. DDC/CI Features

Because the Pro Display XDR does **not** use DDC/CI, the **DDC/CI Features** tab will display *"Brightness is available for this Studio Display from the brightness panel. DDC/CI features are not supported."*

#### Power State Signal → **Leave at default (`Power off (5)`)**
- This setting only controls the DDC/CI VCP `0xD6` command (`4` = Standby, `5` = Power off, `6` = Both).
- It has **no effect** on the Pro Display XDR. Leave it at **Power off (5)** unless you have a separate non-Apple DDC/CI monitor that specifically needs Standby (`4`) or Most compatible (`4 & 5`).

#### Check Current Values → **Off**
- This toggle only polls DDC/CI monitors. Apple display brightness is read over USB HID automatically, so you only need this **On** if you have a secondary DDC/CI monitor whose brightness you also change using its physical OSD buttons.

---

### 3. Turn Off Displays Action (`Hotkeys & Shortcuts`)

#### Turn Off Displays action → **Software signal (default)**
- **Use Software signal**, not Hardware signal.
- **Why:**
  - **Software signal** tells Windows to power down displays via `SC_MONITORPOWER`. When the GPU drops the DisplayPort/Thunderbolt video signal, the Pro Display XDR enters its native low-power sleep state and wakes automatically on mouse or keyboard input.
  - **Hardware signal (DDC/CI only)** sends DDC/CI VCP `0xD6`, which the Pro Display XDR ignores.
  - Only use **Hardware & software signal** if you have a *second* non-Apple DDC/CI monitor that won't sleep properly from Windows' software signal alone.

---

### 4. Hotkeys & Keychron Keyboard Knob Setup (`Hotkeys & Shortcuts`)

Twinkle Tray listens directly for Windows Raw Input **USB HID Consumer Control** brightness keys (`0x006F` Brightness Increment → `BrightnessUp` and `0x0070` Brightness Decrement → `BrightnessDown`), as well as standard keyboard shortcuts.

#### Option A: Native Brightness Keys (`BrightnessUp` / `BrightnessDown`)
Works with Apple keyboards, Keychron keyboards in Mac/VIA brightness mode, or any keyboard sending standard HID Brightness Up/Down keys:

1. Go to **Hotkeys & Shortcuts → Hotkeys** and click **+ Add Hotkey**.
2. Click **"Press keys here"** and press your **Brightness Up** key — it should record **`BrightnessUp`** with a green checkmark.
3. Configure **Action #1**:
   - **Displays:** Check **Apple Pro Display XDR** (or **All Displays**).
   - **Action:** `Adjust value`
   - **Action Target:** `Brightness`
   - **Value:** `5` *(or `6` to mimic macOS's ~16 steps; `10` for faster jumps)*
4. Click **+ Add Hotkey** again, click **"Press keys here"**, and press **Brightness Down** — it should record **`BrightnessDown`**.
5. Configure **Action #1**:
   - **Displays:** Check **Apple Pro Display XDR** (or **All Displays**).
   - **Action:** `Adjust value`
   - **Action Target:** `Brightness`
   - **Value:** `-5` *(matching the Up step with a minus sign)*

> **No native brightness keys on your board?** Use any comfortable combo (such as `Alt+PageUp` / `Alt+PageDown` or `Ctrl+Alt+Up` / `Ctrl+Alt+Down`) with the exact same `Adjust value` actions.

#### Option B: Mapping to a Keychron Keyboard Knob (Keychron Launcher / VIA)
Most Keychron knob keyboards (Q / V / K Pro / K Max / HE / Lemokey series) support remapping the rotary encoder directly in **[Keychron Launcher](https://launcher.keychron.com)** (or [usevia.app](https://usevia.app)) with no background software required.

> **Pro tip — Keep Volume on the main knob:** Map brightness to your **`Fn` layer** (typically **Layer 3** on Keychron keyboards in Windows mode) so turning the knob normally still controls Volume, while holding **`Fn` + turning the knob** adjusts your Pro Display XDR brightness! *(Or map it on **Layer 2** if you want the knob dedicated to brightness all the time.)*

1. Open **Keychron Launcher** (Chrome/Edge) and connect your keyboard.
2. Select your Windows layer (**Layer 2** for direct knob control, or **Layer 3** for `Fn` + Knob).
3. Click the **Knob / Encoder** slot and assign:
   - **Clockwise (CW):** **Media → `Bright.+` / `Brightness Up`** *(or **Special → Any** → `KC_BRIU`)*
   - **Counter-Clockwise (CCW):** **Media → `Bright.-` / `Brightness Down`** *(or **Special → Any** → `KC_BRID`)*
   - **Knob Press (optional):** Keep **Mute**, or bind a shortcut to **Turn off displays** or a **Set value** preset (e.g., `50%`).
4. Return to Twinkle Tray **Hotkeys & Shortcuts → Hotkeys**:
   - Click **+ Add Hotkey** → click **"Press keys here"** → rotate the knob one click **clockwise** (`BrightnessUp`) → set **Action:** `Adjust value`, **Target:** `Brightness`, **Value:** `5`.
   - Click **+ Add Hotkey** → click **"Press keys here"** → rotate the knob one click **counter-clockwise** (`BrightnessDown`) → set **Action:** `Adjust value`, **Target:** `Brightness`, **Value:** `-5`.

> **Tuning tip:** Twinkle Tray throttles individual hotkeys at `100 ms` (`10` steps/sec) to prevent queue buildup. Setting the step value to **`4` or `5`** feels smooth and accurate on a standard 24-detent Keychron knob.
>
> **Fallback if your Keychron firmware doesn't emit `KC_BRIU`/`KC_BRID` on Windows:** In Keychron Launcher / VIA (**Special → Any**), map CW/CCW to an unused combo like `LCTL(LALT(KC_F13))` and `LCTL(LALT(KC_F14))` (or `LALT(KC_PGUP)` / `LALT(KC_PGDN)`), then record those shortcuts in Twinkle Tray.

---

### 5. Light Sensor (Auto-Brightness)

Once the Apple Display ALS enhancement is active in your build:

1. Open **Light Sensor** in Settings and toggle **Enable feature** to **On**.
2. **Sensor type:** Select **`Apple Display`**.
   - Reads the Pro Display XDR's built-in USB HID ambient light sensors directly—no Windows Sensor driver or external hardware needed.
   - *(Do not select `Windows Ambient`, `Yocto`, or `Fake`.)*
3. **Dual-sensor selection:** Select **`Max (Front & Rear — default)`**.
   - The Pro Display XDR has both a **front** sensor and a **rear** sensor behind the lattice enclosure. **Max** matches Apple's native behavior: it uses whichever sensor sees the brighter unshadowed room light so your silhouette doesn't falsely dim the screen when a window is behind the display.
   - **When to change it:**
     - **`Front Sensor Only`** — if a bright window or lamp directly behind the monitor makes the screen stay too bright.
     - **`Rear Sensor Only`** — if a monitor light bar or overhead desk lamp shines onto the front bezel and tricks the front sensor.
     - **`Average (Front & Rear)`** — if you want a softer blend of front and rear ambient readings.
4. **Sensor polling interval (seconds):** Set to **`5`–`10`** seconds.
   - Fast enough to track room light changes smoothly without jittering every time you lean forward.
5. **Monitor settings (Lux range):**
   - Check the box next to **Apple Pro Display XDR**.
   - Verify the live **`Current Reading`** (and individual **Front** / **Rear** Lux + Kelvin readings) in the settings pane, then pick a Lux range that matches your room:

| Room Environment | `0% at` (Min Lux) | `100% at` (Max Lux) | Notes |
| :--- | :---: | :---: | :--- |
| **Standard home office (recommended starting point)** | `5` | `250–300` | Matches defaults; comfortable in dim evenings and bright afternoons. |
| **Dim / color-critical room** | `2` | `150–200` | Keeps more usable slider range in controlled low-light studios. |
| **Very bright / sunlit room** | `10` | `400–500` | Prevents the XDR from ramping to full `500 nits` too early. |

> **Avoid conflicts:** If **Light Sensor** is enabled, leave **Time Adjustments → Animate between times** **Off** (and **General → Apply brightness at startup** **Off**) so scheduled transitions don't fight the ambient light sensor. **Idle Detection** works fine alongside the Light Sensor.

---

### 6. Windows 11 XDR Brightness (`> 480 nits`) & Empirical Hardware Validation

When **Windows HDR** is active, the Pro Display XDR ignores USB HID brightness commands (`4–500 nits`) and renders the desktop using Windows' HDR10 PQ pipeline. Out of the box, Windows clamps desktop SDR content brightness at **`480 nits`** (`DISPLAYCONFIG_DEVICE_INFO_SET_SDR_WHITE_LEVEL = 6000` — passing `> 6000` returns kernel error `ERROR_INVALID_PARAMETER (87)` on Windows 11).

#### How Twinkle Tray Unlocks XDR Brightness Safely (`750 nits` Default, Up to `1,000 nits`)
1. **Monitor Settings → SDR Replaces Primary Slider:** Turn **On** for the Pro Display XDR so the main flyout slider, hotkeys, Keychron knob, and Apple Ambient Light Sensor drive HDR/XDR brightness seamlessly.
2. **Monitor Settings → XDR Brightness (Unlock > 480 nits):** Turn **On** — defaults out of the box to **`750 nits`** (the empirically verified rock-solid ceiling, **+56% brighter** than Windows' `480-nit` SDR limit). Configurable from `520–1,000 nits`, with an inline stability warning if set above **`750 nits`**.
3. **Piecewise Slider Scale:**
   - **`0% – 60%`** → **`80 – 480 nits`** (standard Windows HDR SDR range, synced with Windows Settings).
   - **`60% – 100%`** → **`480 – maxNits`** (`750 nits` default; **XDR Boost zone**, marked with a notch at `60%`, an amber/gold XDR highlight, and a live nit badge).
4. **Automatic Bidirectional Slew-Rate, USB Contention, & Auto-Restore Protection:**
   - Above `480 nits`, Twinkle Tray uses `dwmapi.dll` ordinal `#171` (`DwmpSDRToHDRBoost`) with a continuous 30 Hz target-tracking slew-rate limiter (`+150 nits/s` up, `-100 nits/s` down), plus a `180 ms` direction-reversal damper so rapidly scrubbing a slider back and forth cannot oscillate the backlight power rail.
   - Standard `80–480 nit` SDR transitions remain instant.
   - Redundant USB HID brightness writes/reads are suppressed while Windows HDR is active, and **all Apple USB HID polling (`PID 0x9243`, including Ambient Light Sensor)** automatically pauses for the entire time XDR Boost is active (`> 480 nits`, plus a `2.5s` settle window after returning `≤ 480 nits`) so WinUSB control transfers never collide with high-power backlight operation.
   - Matching macOS Auto-Brightness, Ambient Light Sensors map `minLux..maxLux` onto the safe `0–60%` (`80–480 nit`) SDR ceiling when XDR Brightness is enabled, never auto-boost into `> 480 nits`, and respect manual XDR overrides until brightness returns `≤ 60%`.
   - Startup, wake/resume, and hardware reconnect auto-restores cap to `≤ 480 nits` (and display metrics refreshes never auto-re-apply `> 750 nits`) so a display can never enter a post-reset crash loop.

#### Native HDR10 `1,600 nits` Peak Highlights vs. Desktop SDR Boost
- **Native HDR10 Peak (`1,600 nits`) is Safe and Automatic:** Windows reports `MaxLuminance = 1,600 nits` from the Pro Display XDR's EDID (`DXGI IDXGIOutput6::GetDesc1()`). Native HDR10 videos, photos, and games can automatically reach **`1,600 nits`** on small specular highlights (low Average Picture Level / APL — e.g., sun, fire, reflections) directly through the monitor's own HDR10 PQ tone-mapper.
- Twinkle Tray's `750-nit` default ceiling **does not restrict** native HDR10 peak highlights — it only bounds **full-screen SDR desktop boost** (`DwmpSDRToHDRBoost`), where large white/bright desktop UI areas drive high full-screen backlight power across all 6K LED zones simultaneously.

#### Why `750 nits` Is the Default Safe Ceiling (Empirical Root-Cause Findings)
Tested directly on **Apple Pro Display XDR (`APPAE2D`, USB `VID_05AC&PID_9243`, WinUSB / `libwdi`)**, **Windows 11 26H2**, **NVIDIA RTX 4090**, connected via **Belkin Charge and Sync Cable (CAZ001, DisplayPort + USB-A → USB-C)** with Keychron Q-series keyboard (`VID_3434&PID_D028`) and Logitech BRIO (`VID_046D&PID_085E`) attached to the rear USB hub (`PID_9139`):

- **EDID HDR Static Metadata reported to Windows:** `MaxLuminance = 1,600 nits`, `MaxFullFrameLuminance = 507 nits`, `MinLuminance = 0.0002 nits`.
- **Two distinct controller-reset failure modes observed above `750 nits`:**
  1. **Fast downward transitions (`≥ -233 nits/s` from `≥ 760 nits`):** Triggered Windows Kernel-PnP **Event ID `1010` (surprise removal)** **~0.44–0.47s after the drop finished**, cascading across the monitor's internal controller (`USB HID PID_9243` → hub peripherals → `DISPLAY\APPAE2D` → `USB Hub PID_9139`). Solved by the `-100 nits/s` downward slew limiter.
  2. **Sustained `1,000 nits` when thermally warm / under desktop + USB hub load:** While `1,000 nits` passed two `60s` soaks in cool morning testing (Light & Dark Mode), repeated afternoon/evening real-world sessions at **`1,000 nits`** triggered internal controller resets (`Event 1010`) **8.4–9.5 seconds after reaching `1,000 nits` even while completely idle** (zero brightness changes, zero USB HID polling). By contrast, **`750 nits`** passed **100% of all tests** across cold and warm states, Light and Dark Mode, and `500 ms` (Normal), `250 ms` (Fast), and `100 ms` (Ludicrous) update rates with **`0` disconnects**.

| Theme & Thermal State | Target Nits | Duration / Workload | Ramp / Update Rate | PnP Event `1010` | Result |
| :--- | :---: | :--- | :--- | :---: | :---: |
| Light Mode (cool) | `600 nits` | `10s` hold | Fast (`1.8s` smoothstep) | `0` | **PASS** |
| Light Mode (cool) | **`750 nits`** | **`60s` hold** | **Fast (`1.8s` smoothstep)** | **`0`** | **PASS** |
| Light Mode (cool) | `760 nits` | `60s` hold | Fast (`1.8s`, `-233 nits/s` peak) | `5` (`+0.442s` post-drop) | **FAIL** |
| Light Mode (cool) | `760 nits` | `15s` hold | Slow (`8.0s` ramp-down) | `0` | **PASS** |
| Light Mode (cool) | `850 nits` | `10s` hold | Fast (`1.8s`, `-308 nits/s` peak) | `4` (`+0.469s` post-drop) | **FAIL** |
| Light Mode (cool) | `850 nits` | `10s` hold | Slow (`8.0s` ramp-down) | `0` | **PASS** |
| Light Mode (cool) | `1,000 nits` | `0.6s–1.8s` | Fast / Instant (`0s–2.3s`) | `4–8` (4/4 trials) | **FAIL** |
| Light Mode (cool) | `1,000 nits` | `60s` hold | Linear `-50 nits/s` (`10.4s`) | `0` | **PASS** |
| Light Mode (cool) | `1,000 nits` | `8s` hold | Linear `-75` to `-150 nits/s` | `0` (4/4 trials) | **PASS** |
| Dark Mode (cool) | `1,000 nits` | `60s` / `8s` | Linear `-100` / `-150 nits/s` | `0` (2/2 trials) | **PASS** |
| Dark Mode (warm, desktop + USB hub) | `1,000 nits` | Idle after `+150 nits/s` ramp | `100 ms` update rate, USB HID paused | `4–5` (`+8.4–9.5s` idle, 3/3) | **FAIL** |
| **Dark Mode (warm, desktop + USB hub)** | **`750 nits`** | **Knob + slider + `10+ min` sustained** | **`500 ms`, `250 ms`, & `100 ms` (Ludicrous)** | **`0`** | **PASS** |

#### Honest Comparison: Pro Display XDR on Windows 11 vs. macOS
For anyone considering running a Pro Display XDR on Windows 11:

| Feature | macOS (Thunderbolt) | Windows 11 + Twinkle Tray (DP Alt Mode + WinUSB) |
| :--- | :--- | :--- |
| **Native 6K 60Hz 10-bit P3 / HDR10** | Yes | Yes (with DP 1.4 DSC cable such as Belkin CAZ001) |
| **SDR Hardware Brightness (`4–500 nits`)** | Yes | Yes (via USB HID + WinUSB) |
| **Dual Ambient Light Sensors (Front/Rear)** | Yes | Yes (via Apple Display Light Sensor in Twinkle Tray, capped to `≤ 480 nits` when XDR is enabled) |
| **Sustained XDR Desktop Boost (`> 480 nits`)** | Yes (native EDR / Lunar up to `1,000 nits`) | **Yes — `750 nits` safe default** (`+56%` over Windows' `480-nit` cap), configurable up to `1,000 nits` with warning + slew-rate protection |
| **Native HDR10 Peak Highlights (`1,600 nits`)** | Yes | **Yes** — native HDR10 games/video reach `1,600 nits` on low-APL highlights automatically |
| **Sub-80-nit Dimming in HDR Mode** | Yes | Windows DWM clamps `DwmpSDRToHDRBoost` floor at `1.0×` (`80 nits`); switch to SDR for `4-nit` night floor |
| **Reference Mode Switching & Firmware Updates** | Yes (native Apple TCON protocol) | Requires a Mac (the display remembers its last macOS Reference Mode) |

---

### 7. Known Limitations & Backlog

- **[Backlog Bug] Pro Display XDR `> 750 nits` Sustained Controller Reset Under Windows HDR (`Event 1010`):**
  - **Symptom:** When driving sustained full-screen SDR desktop boost at `1,000 nits` (especially once the monitor has warmed up or has peripherals on the rear USB hub `PID_9139`), the Pro Display XDR internal controller can reset itself after ~8.4–9.5 seconds even while completely idle, triggering a cascade of Windows Kernel-PnP Event `1010` surprise removals (`PID_9243` → hub peripherals → `DISPLAY\APPAE2D` → `PID_9139`).
  - **Mitigation in Twinkle Tray:** Out-of-the-box XDR ceiling is set to **`750 nits`** (0 disconnects across all cold/warm tests and `500/250/100 ms` update rates), with an inline Settings warning for values `> 750 nits`, bidirectional slew limiting (`+150 / -100 nits/s`), full Apple USB HID pause above `480 nits`, and safe auto-restore capping.
  - **Future investigation / Apple reporting:** Investigate whether intermediate ceilings (`800–900 nits`), lower rear-USB-hub draw, or Thunderbolt vs. DP Alt Mode cables change the thermal/power threshold. *(Apple does not publish a public GitHub repository for Pro Display XDR firmware; firmware/hardware reports can be filed via [Apple Feedback Assistant](https://feedbackassistant.apple.com) under macOS / Displays.)*
- **[Backlog Enhancement] Low-APL Peak Desktop Boost (`> 1,000 → 1,600 nits`) & Sub-80-nit HDR Night Dimming:** Deferred for future exploration.

---

### 8. Troubleshooting

#### `Communication Method: None ❌` / `LIBUSB_TRANSFER_TIMED_OUT` (USB HID Controller Wedged)
If WinUSB (`libwdi`) is already installed on `VID_05AC&PID_9243` and Windows Device Manager shows the device as healthy, yet Twinkle Tray suddenly reports **`Communication Method: None`** (and session logs show `LIBUSB_TRANSFER_TIMED_OUT` across HID interfaces `0–4`), the Pro Display XDR's internal USB HID controller has entered a wedged state:
1. **Unplugging the DisplayPort/USB-C cable alone is NOT sufficient** — the display's internal controller remains powered while AC power is connected.
2. **Pull the AC power cord** from the back of the Pro Display XDR (or wall outlet), wait **10 seconds**, and reconnect AC power.
3. Restart Twinkle Tray (or click **Refresh Displays**). Hardware USB HID brightness (`Studio Display`) and dual ambient light sensors recover immediately.

> Note: Twinkle Tray backs off automatically for 15 seconds after consecutive USB HID timeouts so a wedged USB endpoint will no longer freeze startup or delay Windows HDR/XDR brightness sliders.
