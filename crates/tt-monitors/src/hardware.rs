//! Everything the worker asks of the hardware, as `Monitors.js` asks it of
//! the Node modules: one call per module function, with the same arguments
//! and the same JSON results. The real backend, a recorded session and the
//! JavaScript worker therefore see exactly the same calls.

use serde_json::Value;

/// A thrown error: its first message line and, for DDC/CI, the Win32 code
/// node-ddcci attaches as `win32Code`.
#[derive(Debug, Clone, PartialEq)]
pub struct HwError {
    pub message: String,
    pub win32_code: Option<f64>,
}

impl HwError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            win32_code: None,
        }
    }
}

/// A call's result. `None` is `undefined`.
pub type HwResult = Result<Option<Value>, HwError>;

/// The modules and functions `Monitors.js` calls:
///
/// | module | functions |
/// |---|---|
/// | `@hensm/ddcci` | `getAllMonitors`, `_refresh`, `_getVCP`, `_setVCP`, `_getHighLevelBrightness`, `_setHighLevelBrightness`, `getCapabilitiesRaw`, `getMonitorInputs`, `_clearDisplayCache`, `_setLogLevel` |
/// | `win32-displayconfig` | `extractDisplayConfig` |
/// | `wmi-bridge` | `getMonitors`, `getBrightness`, `setBrightness` |
/// | `windows-hdr` | `getDisplays`, `setSDRBrightness` |
/// | `tt-windows-utils` | `DisplayBrightness.getBrightness`, `DisplayBrightness.setBrightness` |
/// | `studio-display-control` | `getDisplays`, `Display.getBrightness`, `Display.setBrightness` |
///
/// Arguments are JSON, with `None` for `undefined`. Async functions return
/// their awaited value.
///
/// Apple Studio Displays: the JavaScript holds the module's `Display`
/// objects and calls their methods. Here a display is named by its USB
/// serial number, which comes with the list; the JavaScript read it later
/// with `getSerialNumber`. A serial number that can't be read is left out.
///
/// - `studio-display-control.getDisplays()`: every Studio Display (product
///   0x1114, 0x1116 or 0x1118), as
///   `[{ "serialNumber": "…", "productId": 4372, "modelName": "Apple Studio Display" }]`
///   (`getSerialNumber()`, `getProductId()`, `getModelName()`). The npm
///   module knew only the first two; `Monitors.js` found the 2026 model
///   through raw `usb` transfers, which are gone.
/// - `Display.getBrightness(serialNumber)`: the brightness in percent, a
///   fraction (`nitsToPercent`).
/// - `Display.setBrightness(serialNumber, percent)`: `undefined`. Throws
///   "expected percent within range [0, 100]" outside 0 to 100.
pub trait Hardware {
    fn call(&mut self, module: &str, function: &str, args: &[Option<Value>]) -> HwResult;

    /// The PowerShell fallback `setBrightness` uses for an internal panel
    /// when the WMI bridge is unusable (`Monitors.js:1809`). Not recorded:
    /// the JavaScript runs it as a separate process.
    fn powershell_set_wmi_brightness(&mut self, _level: f64) {}
}

/// What the worker needs from time: `wait(ms)` and a clock for the scan
/// timeouts.
pub trait Clock {
    fn sleep_ms(&mut self, ms: f64);
    fn now_ms(&self) -> f64;
    /// Milliseconds since the Unix epoch, for `Date.now()` in files.
    fn epoch_ms(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_millis() as f64)
    }
}

/// Real time.
pub struct SystemClock(std::time::Instant);

impl Default for SystemClock {
    fn default() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Clock for SystemClock {
    fn sleep_ms(&mut self, ms: f64) {
        if ms > 0.0 && ms.is_finite() {
            std::thread::sleep(std::time::Duration::from_secs_f64(ms / 1000.0));
        }
    }
    fn now_ms(&self) -> f64 {
        self.0.elapsed().as_secs_f64() * 1000.0
    }
}

/// Time that only moves when the worker sleeps, for replays.
#[derive(Default)]
pub struct VirtualClock(pub f64);

impl Clock for VirtualClock {
    fn sleep_ms(&mut self, ms: f64) {
        if ms > 0.0 && ms.is_finite() {
            self.0 += ms;
        }
    }
    fn now_ms(&self) -> f64 {
        self.0
    }
}
