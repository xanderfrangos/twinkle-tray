//! The Sensor API calls: `GetSensors`, `SensorInfo` (`utils.hpp:83` and
//! 151) and `GetLuxValueById` (`windows_ambient_sensor.cc:29`). They run on
//! the worker thread (`worker.rs`), which is in the multithreaded apartment.

use crate::{SensorInfo, guid_string, state_name, wide_to_string};
use windows::Win32::Devices::Sensors::{
    ISensor, ISensorManager, SENSOR_DATA_TYPE_LIGHT_LEVEL_LUX, SENSOR_TYPE_AMBIENT_LIGHT,
    SensorManager,
};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::{VT_R4, VT_R8};
use windows::core::HRESULT;

/// `GetSensorManager()` (`utils.hpp:128`), with its error message.
fn sensor_manager() -> Result<ISensorManager, String> {
    // SAFETY: COM activation of the Sensor API's in-process server, on the
    // worker thread, which has joined the multithreaded apartment.
    unsafe { CoCreateInstance(&SensorManager, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| format!("Failed to create ISensorManager: HRESULT {}", e.code().0))
}

/// `GetSensors()` (`utils.hpp:151`): the ambient light sensors, `None` for
/// any the collection couldn't hand over. None at all when Windows says
/// `ERROR_NOT_FOUND`, which is what it says on a PC without one.
fn sensors() -> Result<Vec<Option<ISensor>>, String> {
    let manager = sensor_manager()?;
    // SAFETY: the manager is a live COM object made on this thread; the
    // GUID outlives the call.
    let collection = match unsafe { manager.GetSensorsByType(&SENSOR_TYPE_AMBIENT_LIGHT) } {
        Ok(collection) => collection,
        Err(e) if e.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) => return Ok(Vec::new()),
        Err(e) => {
            return Err(format!(
                "Failed to create ISensorCollection: HRESULT {}",
                e.code().0
            ));
        }
    };
    // The C++ ignores a failed count (leaving it 0) and a failed GetAt
    // (keeping the null pointer).
    // SAFETY: the collection is a live COM object; GetCount and GetAt only
    // write their out values.
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    Ok((0..count)
        .map(|i| unsafe { collection.GetAt(i) }.ok())
        .collect())
}

/// `SensorInfo(sensor)` (`utils.hpp:89`): each field the sensor gives, empty
/// (or -1 lux) where a call fails. A missing sensor gives an empty one, as a
/// null pointer does in the C++.
fn read_sensor(sensor: Option<&ISensor>) -> SensorInfo {
    let Some(sensor) = sensor else {
        return SensorInfo::default();
    };
    // SAFETY: the sensor is a live COM object; these getters only write
    // their out values, which the windows crate owns (the BSTR is freed
    // when it drops, as the C++'s SysFreeString does).
    let (id, name, state) = unsafe {
        (
            sensor.GetID().map(|guid| guid_string(guid.to_u128())),
            sensor.GetFriendlyName().map(|name| wide_to_string(&name)),
            sensor
                .GetState()
                .map(|state| state_name(state.0).to_owned()),
        )
    };
    SensorInfo {
        id: id.unwrap_or_default(),
        name: name.unwrap_or_default(),
        state: state.unwrap_or_default(),
        lux: current_lux(sensor),
    }
}

/// The lux in the sensor's latest data report (`utils.hpp:113`): a `VT_R4`
/// or `VT_R8` value, otherwise -1.
fn current_lux(sensor: &ISensor) -> f64 {
    // SAFETY: the sensor is a live COM object; GetData only writes the
    // report pointer.
    let Ok(report) = (unsafe { sensor.GetData() }) else {
        return -1.0;
    };
    // SAFETY: the report is a live COM object and the key a constant.
    let Ok(mut value) = (unsafe { report.GetSensorValue(&SENSOR_DATA_TYPE_LIGHT_LEVEL_LUX) })
    else {
        return -1.0;
    };
    // SAFETY: `vt` says which member of the union is set, and only the
    // float members are read, for their types.
    let lux = unsafe {
        let inner = &value.Anonymous.Anonymous;
        match inner.vt {
            VT_R4 => f64::from(inner.Anonymous.fltVal),
            VT_R8 => inner.Anonymous.dblVal,
            _ => -1.0,
        }
    };
    // SAFETY: the value came from GetSensorValue and is cleared once,
    // freeing whatever it holds, as the C++'s PropVariantClear does.
    let _ = unsafe { PropVariantClear(&mut value) };
    lux
}

/// `GetAllLightSensors()` (`windows_ambient_sensor.cc:15`).
pub(crate) fn all_light_sensors() -> Result<Vec<SensorInfo>, String> {
    Ok(sensors()?.iter().map(|s| read_sensor(s.as_ref())).collect())
}

/// `GetLuxValueById(id)` (`windows_ambient_sensor.cc:29`): a fresh read of
/// the sensor with this id, -1 when there's none or it has no reading.
///
/// Port: the C++ calls `GetID` on a sensor the collection couldn't hand
/// over, a null pointer, which crashes; here it's skipped. And it reads the
/// whole `SensorInfo` to use only the lux; here only the lux is read.
pub(crate) fn lux_by_id(id: &str) -> Result<f64, String> {
    for sensor in sensors()?.iter().flatten() {
        // SAFETY: the sensor is a live COM object; GetID only writes the
        // GUID.
        if let Ok(guid) = unsafe { sensor.GetID() }
            && guid_string(guid.to_u128()) == id
        {
            return Ok(current_lux(sensor));
        }
    }
    Ok(-1.0)
}
