//! The COM side, kept to the old module's sequence of calls.

use crate::{WmiBrightness, WmiError, WmiMonitor};
use std::sync::Mutex;
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, RPC_E_TOO_LATE};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoInitializeSecurity,
    CoSetProxyBlanket, CoUninitialize, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_CONNECT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Ole::{
    SafeArrayGetElement, SafeArrayGetElemsize, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{
    VAR_CHANGE_FLAGS, VARIANT, VT_ARRAY, VT_BSTR, VT_I4, VT_UI1, VariantChangeType, VariantClear,
};
use windows::Win32::System::Wmi::{
    CIM_UINT8, CIM_UINT32, IEnumWbemClassObject, IWbemClassObject, IWbemLocator, IWbemServices,
    WBEM_E_INVALID_CLASS, WBEM_E_NOT_FOUND, WBEM_E_NOT_SUPPORTED, WBEM_FLAG_CONNECT_USE_MAX_WAIT,
    WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_S_FALSE,
    WBEM_S_TIMEDOUT, WbemLocator,
};
use windows::core::{BSTR, HRESULT, PCWSTR, w};

fn failed(stage: &'static str, code: HRESULT) -> WmiError {
    WmiError::Failed {
        stage,
        code: Some(code.0),
    }
}

/// Initializes COM for one call and undoes it afterwards, unless the thread
/// was already set up in another mode: then COM is usable but not ours to undo.
struct ComScope {
    result: HRESULT,
}

impl ComScope {
    fn new() -> Self {
        // SAFETY: no reserved pointer; balanced in Drop when it succeeded.
        Self {
            result: unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) },
        }
    }

    fn usable(&self) -> Result<(), WmiError> {
        if self.result.is_ok() || self.result == RPC_E_CHANGED_MODE {
            Ok(())
        } else {
            Err(failed("CoInitializeEx", self.result))
        }
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.result.is_ok() {
            // SAFETY: pairs with the successful CoInitializeEx in `new`.
            unsafe { CoUninitialize() };
        }
    }
}

static SECURITY: Mutex<()> = Mutex::new(());

/// Process-wide COM security, set for the current COM lifetime. If the host
/// set it already (RPC_E_TOO_LATE), that configuration works here too.
fn initialize_security() -> Result<(), WmiError> {
    let _lock = SECURITY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: every optional pointer is None, as in the C++.
    let result = unsafe {
        CoInitializeSecurity(
            None,
            -1,
            None,
            None,
            RPC_C_AUTHN_LEVEL_CONNECT,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
            None,
        )
    };
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.code() == RPC_E_TOO_LATE => Ok(()),
        Err(e) => Err(failed("CoInitializeSecurity", e.code())),
    }
}

/// COM and a connection to `ROOT\WMI`. Field order releases the COM
/// objects before COM is uninitialized.
struct Session {
    service: IWbemServices,
    _locator: IWbemLocator,
    _com: ComScope,
}

fn connect() -> Result<Session, WmiError> {
    let com = ComScope::new();
    com.usable()?;
    initialize_security()?;
    // SAFETY: plain COM object creation.
    let locator: IWbemLocator = unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_ALL) }
        .map_err(|e| failed("CoCreateInstance", e.code()))?;
    // SAFETY: the BSTRs live for the call; empty BSTRs stand for NULL.
    let service = unsafe {
        locator.ConnectServer(
            &BSTR::from("ROOT\\WMI"),
            &BSTR::new(),
            &BSTR::new(),
            &BSTR::new(),
            WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
            &BSTR::new(),
            None,
        )
    }
    .map_err(|e| failed("ConnectServer", e.code()))?;
    Ok(Session {
        service,
        _locator: locator,
        _com: com,
    })
}

/// A VARIANT that is cleared when dropped. A BSTR or SAFEARRAY inside it is
/// freed by `VariantClear`, never by Rust.
struct Variant(VARIANT);

impl Variant {
    fn new() -> Self {
        Self(VARIANT::default())
    }

    fn vt(&self) -> u16 {
        // SAFETY: `vt` is valid in every VARIANT.
        unsafe { self.0.Anonymous.Anonymous.vt.0 }
    }

    fn bstr(&self) -> Option<String> {
        if self.vt() != VT_BSTR.0 {
            return None;
        }
        // SAFETY: vt says the union holds a BSTR.
        let bstr: &BSTR = unsafe { &self.0.Anonymous.Anonymous.Anonymous.bstrVal };
        Some(String::from_utf16_lossy(bstr))
    }
}

impl Drop for Variant {
    fn drop(&mut self) {
        // SAFETY: the VARIANT is initialized and owned here.
        let _ = unsafe { VariantClear(&mut self.0) };
    }
}

fn get(object: &IWbemClassObject, name: PCWSTR) -> Result<Variant, HRESULT> {
    let mut value = Variant::new();
    // SAFETY: `value` is a valid VARIANT to receive the property.
    unsafe { object.Get(name, 0, &mut value.0, None, None) }.map_err(|e| e.code())?;
    Ok(value)
}

fn is_unsupported(hr: HRESULT) -> bool {
    hr.0 == WBEM_E_NOT_SUPPORTED.0 || hr.0 == WBEM_E_NOT_FOUND.0 || hr.0 == WBEM_E_INVALID_CLASS.0
}

/// One step of a forward-only enumeration, waiting at most 500 ms.
fn next(enumerator: &IEnumWbemClassObject) -> (HRESULT, Option<IWbemClassObject>) {
    let mut objects = [None];
    let mut returned = 0u32;
    // SAFETY: one slot and a valid count pointer.
    let hr = unsafe { enumerator.Next(500, &mut objects, &mut returned) };
    let [object] = objects;
    (hr, if returned == 0 { None } else { object })
}

fn query(
    service: &IWbemServices,
    wql: &str,
    flags: WBEM_GENERIC_FLAG_TYPE,
) -> Result<IEnumWbemClassObject, HRESULT> {
    // SAFETY: the BSTRs live for the call.
    unsafe { service.ExecQuery(&BSTR::from("WQL"), &BSTR::from(wql), flags, None) }
        .map_err(|e| e.code())
}

pub fn get_brightness() -> Result<WmiBrightness, WmiError> {
    let session = connect()?;
    let enumerator = match query(
        &session.service,
        "SELECT * FROM WmiMonitorBrightness",
        WBEM_FLAG_FORWARD_ONLY,
    ) {
        Ok(e) => e,
        Err(hr) if is_unsupported(hr) => return Err(WmiError::Unsupported),
        Err(hr) => return Err(failed("ExecQuery", hr)),
    };

    let mut found_instance = false;
    let last = loop {
        let (hr, object) = next(&enumerator);
        // A forward-only query can report an unsupported class on the first Next()
        if hr.is_err() && !found_instance && is_unsupported(hr) {
            return Err(WmiError::Unsupported);
        }
        // WBEM_S_TIMEDOUT also returns nothing, but the enumeration isn't over
        let Some(object) = object.filter(|_| hr.is_ok() && hr.0 != WBEM_S_TIMEDOUT.0) else {
            break hr;
        };
        found_instance = true;

        let Some(instance_name) = get(&object, w!("InstanceName")).ok().and_then(|v| v.bstr())
        else {
            continue;
        };
        let Ok(raw) = get(&object, w!("CurrentBrightness")) else {
            continue;
        };
        let mut as_int = Variant::new();
        // SAFETY: both VARIANTs are initialized; the destination is owned.
        if unsafe { VariantChangeType(&mut as_int.0, &raw.0, VAR_CHANGE_FLAGS(0), VT_I4) }.is_err()
        {
            continue;
        }
        // SAFETY: VariantChangeType succeeded, so the union holds an I4.
        let brightness = unsafe { as_int.0.Anonymous.Anonymous.Anonymous.lVal };
        // The first readable display, as before
        return Ok(WmiBrightness {
            instance_name,
            brightness,
        });
    };

    // An enumeration that ended cleanly without one instance: nothing to
    // read. Instances that couldn't be read are a real failure.
    if !found_instance && last.0 == WBEM_S_FALSE.0 {
        return Err(WmiError::Unsupported);
    }
    Err(WmiError::Failed {
        stage: "reading WmiMonitorBrightness",
        code: last.is_err().then_some(last.0),
    })
}

/// `WmiMonitorID`'s names are arrays of UINT16 with one character each. The
/// old module kept the low byte of each and read the bytes as UTF-8.
///
/// WMI hands UINT16 arrays over as 4-byte integers (VT_I4), so each element
/// is read into a buffer of the array's own element size. Reading into a
/// u16, as this did first, wrote past it and corrupted the loop in release
/// builds.
fn uint16_string(value: &Variant) -> String {
    if value.vt() & VT_ARRAY.0 == 0 {
        return String::new();
    }
    // SAFETY: vt says the union holds a SAFEARRAY pointer.
    let array = unsafe { value.0.Anonymous.Anonymous.Anonymous.parray };
    if array.is_null() {
        return String::new();
    }
    let mut bytes = Vec::new();
    // SAFETY: `array` is a live one-dimensional SAFEARRAY owned by `value`.
    // Each element is copied into `element`, which is checked to be at
    // least as large as the array's element size.
    unsafe {
        let size = SafeArrayGetElemsize(array) as usize;
        if size == 0 || size > 8 {
            return String::new();
        }
        let (Ok(lower), Ok(upper)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1))
        else {
            return String::new();
        };
        for i in lower..=upper {
            let mut element = [0u8; 8];
            if SafeArrayGetElement(array, &i, element.as_mut_ptr().cast()).is_ok() {
                // Little-endian: the first byte is the character's low byte
                let code = u16::from_le_bytes([element[0], if size > 1 { element[1] } else { 0 }]);
                if code != 0 {
                    #[allow(clippy::cast_possible_truncation)]
                    bytes.push(code as u8);
                }
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn get_monitors() -> Result<Vec<WmiMonitor>, WmiError> {
    let session = connect()?;
    let enumerator = query(
        &session.service,
        "SELECT * FROM WmiMonitorID",
        WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
    )
    .map_err(|hr| failed("ExecQuery", hr))?;

    let mut monitors = Vec::new();
    loop {
        let (hr, object) = next(&enumerator);
        let Some(object) = object.filter(|_| hr.is_ok()) else {
            break;
        };
        let Some(instance_name) = get(&object, w!("InstanceName")).ok().and_then(|v| v.bstr())
        else {
            continue;
        };
        if instance_name.is_empty() {
            continue;
        }
        let user_friendly_name = get(&object, w!("UserFriendlyName"))
            .ok()
            .map(|v| uint16_string(&v));
        monitors.push(WmiMonitor {
            instance_name,
            user_friendly_name,
        });
    }
    Ok(monitors)
}

fn byte_variant(value: u8) -> Variant {
    let mut v = Variant::new();
    // SAFETY: writing a plain UI1 into a fresh, empty VARIANT.
    unsafe {
        let inner = &mut v.0.Anonymous.Anonymous;
        inner.vt = VT_UI1;
        inner.Anonymous.bVal = value;
    }
    v
}

pub fn set_brightness(level: u8) -> Result<(), WmiError> {
    let session = connect()?;
    let service = &session.service;
    // SAFETY: the service proxy is live; the rest are constants.
    unsafe {
        CoSetProxyBlanket(
            service,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
    .map_err(|e| failed("CoSetProxyBlanket", e.code()))?;

    let enumerator = query(
        service,
        "SELECT * FROM WmiMonitorBrightnessMethods",
        WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
    )
    .map_err(|hr| failed("ExecQuery", hr))?;
    let (hr, method_object) = next(&enumerator);
    let method_object = match method_object {
        Some(o) if hr.is_ok() => o,
        _ => {
            return Err(WmiError::Failed {
                stage: "WmiMonitorBrightnessMethods",
                code: hr.is_err().then_some(hr.0),
            });
        }
    };

    let mut class = None;
    // SAFETY: the out pointer is a local Option.
    unsafe {
        service.GetObject(
            &BSTR::from("WmiMonitorBrightnessMethods"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            Some(&mut class),
            None,
        )
    }
    .map_err(|e| failed("GetObject", e.code()))?;
    let class = class.ok_or(WmiError::Failed {
        stage: "GetObject",
        code: None,
    })?;

    let mut input_definition = None;
    // SAFETY: out pointers to locals; the output signature isn't wanted.
    unsafe {
        class.GetMethod(
            w!("WmiSetBrightness"),
            0,
            &mut input_definition,
            std::ptr::null_mut(),
        )
    }
    .map_err(|e| failed("GetMethod", e.code()))?;
    let input_definition = input_definition.ok_or(WmiError::Failed {
        stage: "GetMethod",
        code: None,
    })?;
    // SAFETY: plain COM call.
    let input = unsafe { input_definition.SpawnInstance(0) }
        .map_err(|e| failed("SpawnInstance", e.code()))?;

    // As the old module: both as UI1 VARIANTs, Timeout declared a UINT32
    let timeout = byte_variant(0);
    // SAFETY: the VARIANT lives for the call.
    unsafe { input.Put(w!("Timeout"), 0, &timeout.0, CIM_UINT32.0) }
        .map_err(|e| failed("Put Timeout", e.code()))?;
    let brightness = byte_variant(level);
    // SAFETY: as above.
    unsafe { input.Put(w!("Brightness"), 0, &brightness.0, CIM_UINT8.0) }
        .map_err(|e| failed("Put Brightness", e.code()))?;

    let path = get(&method_object, w!("__PATH"))
        .map_err(|hr| failed("__PATH", hr))?
        .bstr()
        .ok_or(WmiError::Failed {
            stage: "__PATH",
            code: None,
        })?;
    // SAFETY: the BSTRs live for the call; no output is wanted.
    unsafe {
        service.ExecMethod(
            &BSTR::from(path),
            &BSTR::from("WmiSetBrightness"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            &input,
            None,
            None,
        )
    }
    .map_err(|e| failed("ExecMethod", e.code()))
}
