//! A Node addon over tt-ddcci with the same exports as the node-ddcci C++
//! addon (`ddcci.cc`'s `Init`), so `src/modules/node-ddcci/index.js` can load
//! either one (plan phase 2, step 3).
//!
//! Arguments are read the way the C++ reads them: numbers through `ToInt32`
//! and then cast to the byte or word the API takes. Errors carry `win32Code`
//! where Windows gave one, which `Monitors.js` uses to classify failures.

use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::sync::{Mutex, MutexGuard, OnceLock};
use tt_ddcci::{DdcError, Ddcci, Method};

/// The module state. The C++ kept it in globals; JS calls it from one thread.
fn ddcci() -> MutexGuard<'static, Ddcci> {
    static STATE: OnceLock<Mutex<Ddcci>> = OnceLock::new();
    let state = STATE.get_or_init(|| {
        let mut d = Ddcci::new();
        // The C++ wrote log lines to standard output
        d.set_logger(Box::new(|line| println!("[node-ddcci] {line}")));
        Mutex::new(d)
    });
    // A panic while holding the lock leaves the state as it was; keep going
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Runs the warm-up enumeration when the module loads, as `Init` did.
#[napi(module_exports)]
pub fn init(_exports: Object) {
    drop(ddcci());
}

/// Throws a JS `Error` with `win32Code` when Windows gave a code.
fn throw(env: &Env, e: DdcError) -> Error {
    let result = (|| -> Result<()> {
        let mut error = env.create_error(Error::from_reason(e.message.clone()))?;
        if let Some(code) = e.win32_code {
            error.set_named_property("win32Code", f64::from(code))?;
        }
        env.throw(error)
    })();
    match result {
        Ok(()) => Error::new(Status::PendingException, ""),
        Err(other) => other,
    }
}

/// `refresh(method, usePreviousResults, checkHighLevel, excludedKeys?)`.
#[napi]
pub fn refresh(
    method: String,
    use_previous_results: bool,
    check_high_level: bool,
    excluded_keys: Option<Vec<Unknown>>,
) {
    let excluded: Vec<String> = excluded_keys
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v.get_type().ok() == Some(ValueType::String))
        .filter_map(|v| {
            v.coerce_to_string()
                .ok()
                .and_then(|s| s.into_utf8().ok())
                .and_then(|s| s.into_owned().ok())
        })
        .collect();
    ddcci().refresh(
        Method::from_name(&method),
        use_previous_results,
        check_high_level,
        &excluded,
    );
}

/// `getMonitorList()`: device keys, sorted.
#[napi]
pub fn get_monitor_list() -> Vec<String> {
    ddcci().monitor_list()
}

/// One entry of `getAllMonitors()`, with the C++'s fields in its order.
#[napi(object)]
pub struct Monitor {
    pub ddcci_supported: bool,
    pub hl_brightness_supported: bool,
    pub hl_contrast_supported: bool,
    pub handle_is_valid: bool,
    pub name: String,
    pub full_name: String,
    pub physical_name: String,
    pub result: String,
    pub device_key: String,
    #[napi(js_name = "deviceID")]
    pub device_id: String,
}

#[napi]
pub fn get_all_monitors() -> Vec<Monitor> {
    ddcci()
        .all_monitors()
        .into_iter()
        .map(|m| Monitor {
            ddcci_supported: m.ddcci_supported,
            hl_brightness_supported: m.hl_brightness_supported,
            hl_contrast_supported: m.hl_contrast_supported,
            handle_is_valid: m.handle_is_valid,
            name: m.name,
            full_name: m.full_name,
            physical_name: m.physical_name,
            result: m.result,
            device_key: m.device_key,
            device_id: m.device_id,
        })
        .collect()
}

#[napi]
pub fn clear_display_cache() {
    ddcci().clear_display_cache();
}

/// `getVCP(monitor, code)`: `[current, maximum]`.
#[napi(js_name = "getVCP")]
pub fn get_vcp(env: Env, monitor: String, code: i32) -> Result<Vec<f64>> {
    let (cur, max) = ddcci()
        .get_vcp(&monitor, code as u8)
        .map_err(|e| throw(&env, e))?;
    Ok(vec![f64::from(cur), f64::from(max)])
}

/// `setVCP(monitor, code, value)`.
#[napi(js_name = "setVCP")]
pub fn set_vcp(env: Env, monitor: String, code: i32, value: i32) -> Result<()> {
    ddcci()
        .set_vcp(&monitor, code as u8, value as u32)
        .map_err(|e| throw(&env, e))
}

#[napi]
pub fn get_capabilities_string(env: Env, monitor: String) -> Result<String> {
    ddcci()
        .capabilities_string(&monitor)
        .map_err(|e| throw(&env, e))
}

#[napi]
pub fn save_current_settings(env: Env, monitor: String) -> Result<bool> {
    ddcci()
        .save_current_settings(&monitor)
        .map_err(|e| throw(&env, e))
}

/// `[current, maximum, minimum]`.
#[napi]
pub fn get_high_level_brightness(env: Env, monitor: String) -> Result<Vec<f64>> {
    let (c, x, n) = ddcci()
        .high_level_brightness(&monitor)
        .map_err(|e| throw(&env, e))?;
    Ok(vec![f64::from(c), f64::from(x), f64::from(n)])
}

#[napi]
pub fn set_high_level_brightness(env: Env, monitor: String, value: i32) -> Result<()> {
    ddcci()
        .set_high_level_brightness(&monitor, value as u32)
        .map_err(|e| throw(&env, e))
}

/// `[current, maximum, minimum]`.
#[napi]
pub fn get_high_level_contrast(env: Env, monitor: String) -> Result<Vec<f64>> {
    let (c, x, n) = ddcci()
        .high_level_contrast(&monitor)
        .map_err(|e| throw(&env, e))?;
    Ok(vec![f64::from(c), f64::from(x), f64::from(n)])
}

#[napi]
pub fn set_high_level_contrast(env: Env, monitor: String, value: i32) -> Result<()> {
    ddcci()
        .set_high_level_contrast(&monitor, value as u32)
        .map_err(|e| throw(&env, e))
}

#[napi]
pub fn set_log_level(level: f64) {
    ddcci().set_log_level(level as i32);
}

/// `getMonitorInputs(key, currentInput?)`: `[]`, or `[current, [inputs]]`.
#[napi]
pub fn get_monitor_inputs<'env>(
    env: &'env Env,
    key: String,
    current_input: Option<Unknown>,
) -> Result<Array<'env>> {
    // The C++ reads the second argument only when it is a number (Uint32Value)
    let current = match current_input {
        Some(v) if v.get_type()? == ValueType::Number => Some(v.coerce_to_number()?.get_uint32()?),
        _ => None,
    };
    let inputs = ddcci()
        .monitor_inputs(&key, current)
        .map_err(|e| throw(env, e))?;
    let mut out = env.create_array(0)?;
    if let Some((cur, all)) = inputs {
        out.insert(f64::from(cur))?;
        out.insert(all.into_iter().map(f64::from).collect::<Vec<_>>())?;
    }
    Ok(out)
}
