//! The ambient light sensors and their readings in lux. Port of the Node
//! module `windows-ambient-sensor` (`src/modules/windows-ambient-sensor`:
//! `windows_ambient_sensor.cc`, `utils.hpp` and `index.js`). Twinkle Tray's
//! Windows light sensor (`src/light-sensor/sensors/windows-ambient-light-sensor.js`)
//! calls both functions on every poll: [`get_ambient_light_sensors`] for the
//! list the settings page shows, then [`get_lux_value`] for the reading that
//! sets the brightness.
//!
//! The plan (section 5.7) names WinRT's `Windows.Devices.Sensors.LightSensor`,
//! but the C++ uses the older COM Sensor API (`ISensorManager`, from
//! `sensorsapi.h`), and so does this port: it's where the ids (sensor GUIDs)
//! and the state names come from. WinRT's `LightSensor` has no state and
//! names a sensor by its device path.
//!
//! Every call runs on one worker thread that this crate starts on first use
//! and that waits at most [`TIMEOUT`] for an answer, so both functions are
//! safe to call from any thread, whatever its COM apartment.
//!
//! Port: the C++ joins the calling thread to a single-threaded apartment for
//! each call and creates the sensor manager in it. The sensor manager is
//! registered as free-threaded, so the worker joins the multithreaded
//! apartment instead and calls the sensors directly rather than through
//! proxies. The answers are the same. The timeout, and the error for a call
//! made while the worker is still stuck on one that timed out, are new: the
//! C++ ran on the caller's thread and blocked it for as long as Windows took.
//!
//! Port: the plan suggests subscribing to the sensor's reading events with
//! a report interval instead of polling. That doesn't fit behind these two
//! functions: they would return the same values (`ISensor::GetData` already
//! gives the latest report), but the sensor would keep streaming between
//! polls and the worker would need an event sink and a message loop. The
//! gain needs a push API (a callback per reading) that the light-sensor code
//! uses in place of its interval; that is left for later.

/// How long a call waits for the worker before giving up. On a PC without a
/// sensor a call takes under 0.1 ms, and about 7 ms the first time (starting
/// the worker); the C++ took about 10 ms a call and 30 ms the first time.
pub const TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1000);

/// One ambient light sensor, shaped as `getAmbientLightSensors()` reports it
/// (`windows_ambient_sensor.cc:51`).
#[derive(Debug, Clone, PartialEq)]
pub struct Sensor {
    /// The sensor's GUID as `StringFromGUID2` writes it, with braces and in
    /// capitals: `{97F115C8-599A-4153-8894-D2D12899918A}`. Empty when
    /// Windows didn't give one.
    pub id: String,
    /// The sensor's friendly name. Empty when Windows didn't give one.
    pub name: String,
    /// One of `ready`, `not_available`, `no_data`, `initializing`,
    /// `access_denied` or `error` (see [`state_name`]). Empty when Windows
    /// didn't give a state.
    pub state: String,
    /// The latest reading in lux. `None` where the C++ gave null: no data
    /// report, no lux value in it, a value that isn't a float, or a value
    /// below 0.
    pub current_lux: Option<f64>,
}

/// `SensorInfo` (`utils.hpp:83`): one sensor as the C++ reads it, with the
/// lux kept as the C++ keeps it (-1 for none) so [`first_lux`] can follow
/// the C++ exactly.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SensorInfo {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) state: String,
    pub(crate) lux: f64,
}

impl Default for SensorInfo {
    fn default() -> SensorInfo {
        SensorInfo {
            id: String::new(),
            name: String::new(),
            state: String::new(),
            lux: -1.0,
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
impl SensorInfo {
    /// The sensor as the Node module returns it, with lux below 0 as null
    /// (`windows_ambient_sensor.cc:57`).
    pub(crate) fn into_sensor(self) -> Sensor {
        Sensor {
            id: self.id,
            name: self.name,
            state: self.state,
            current_lux: lux_or_null(self.lux),
        }
    }
}

/// The name of a `SensorState` value, from `GetSensorStateString`
/// (`utils.hpp:36`). `SENSOR_STATE_ERROR` and any value Windows adds later
/// are `error`.
pub fn state_name(state: i32) -> &'static str {
    match state {
        0 => "ready",
        1 => "not_available",
        2 => "no_data",
        3 => "initializing",
        4 => "access_denied",
        _ => "error",
    }
}

/// A GUID as `StringFromGUID2` writes it (`GuidToString`, `utils.hpp:16`):
/// in braces, in capitals. `value` is the GUID in the windows crate's
/// `GUID::to_u128` form.
pub fn guid_string(value: u128) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}",
        value >> 96,
        (value >> 80) & 0xFFFF,
        (value >> 64) & 0xFFFF,
        (value >> 48) & 0xFFFF,
        value & 0xFFFF_FFFF_FFFF,
    )
}

/// A friendly name from UTF-16, as the C++ turns its `BSTR` into UTF-8
/// (`utils.hpp:97`): up to the first NUL, since it goes through a
/// `std::wstring` made from the pointer, and with an unpaired surrogate
/// replaced by U+FFFD as `WideCharToMultiByte` does.
pub fn wide_to_string(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// A reading as the Node module reports it: the lux when it's 0 or more,
/// otherwise null (`windows_ambient_sensor.cc:57` and 107). NaN is null too.
pub fn lux_or_null(lux: f64) -> Option<f64> {
    (lux >= 0.0).then_some(lux)
}

/// `getLuxValue()` without an id (`windows_ambient_sensor.cc:90`): the first
/// sensor with a reading of 0 or more. A sensor whose listed reading is below
/// 0 is read again by id (`fresh`, the C++'s `GetLuxValueById`) before
/// moving on, as the C++ does when a sensor has no cached data yet.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn first_lux(
    sensors: &[SensorInfo],
    mut fresh: impl FnMut(&str) -> Result<f64, String>,
) -> Result<Option<f64>, String> {
    let mut lux = -1.0;
    for sensor in sensors {
        lux = sensor.lux;
        if lux < 0.0 && !sensor.id.is_empty() {
            lux = fresh(&sensor.id)?;
        }
        if lux >= 0.0 {
            break;
        }
    }
    Ok(lux_or_null(lux))
}

#[cfg(windows)]
mod sensors;
#[cfg(windows)]
mod worker;

/// `getAmbientLightSensors()`: every ambient light sensor, empty when none.
/// `Err` with the C++'s message when the Sensor API fails, or when the
/// worker doesn't answer within [`TIMEOUT`] or is still busy with a call
/// that didn't.
///
/// On systems other than Windows there are no sensors.
pub fn get_ambient_light_sensors() -> Result<Vec<Sensor>, String> {
    #[cfg(windows)]
    {
        worker::run(|| {
            Ok(sensors::all_light_sensors()?
                .into_iter()
                .map(SensorInfo::into_sensor)
                .collect())
        })
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

/// `getLuxValue()`: the default sensor's reading in lux, None when it has
/// none. As in the C++, the default sensor is the first one with a reading,
/// and a sensor listed without one is read again before moving on to the
/// next. Errors as for [`get_ambient_light_sensors`].
///
/// Port: the Node module also takes a sensor id to read that sensor only.
/// Twinkle Tray never passes one, so there's no parameter.
///
/// On systems other than Windows there's no reading.
pub fn get_lux_value() -> Result<Option<f64>, String> {
    #[cfg(windows)]
    {
        worker::run(|| first_lux(&sensors::all_light_sensors()?, sensors::lux_by_id))
    }
    #[cfg(not(windows))]
    {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn states_are_named_as_the_c_plus_plus_names_them() {
        assert_eq!(state_name(0), "ready");
        assert_eq!(state_name(1), "not_available");
        assert_eq!(state_name(2), "no_data");
        assert_eq!(state_name(3), "initializing");
        assert_eq!(state_name(4), "access_denied");
        assert_eq!(state_name(5), "error");
        assert_eq!(state_name(6), "error");
        assert_eq!(state_name(-1), "error");
    }

    #[cfg(windows)]
    #[test]
    fn state_numbers_match_the_windows_sdk() {
        use windows::Win32::Devices::Sensors::{
            SENSOR_STATE_ACCESS_DENIED, SENSOR_STATE_ERROR, SENSOR_STATE_INITIALIZING,
            SENSOR_STATE_NO_DATA, SENSOR_STATE_NOT_AVAILABLE, SENSOR_STATE_READY,
        };
        assert_eq!(state_name(SENSOR_STATE_READY.0), "ready");
        assert_eq!(state_name(SENSOR_STATE_NOT_AVAILABLE.0), "not_available");
        assert_eq!(state_name(SENSOR_STATE_NO_DATA.0), "no_data");
        assert_eq!(state_name(SENSOR_STATE_INITIALIZING.0), "initializing");
        assert_eq!(state_name(SENSOR_STATE_ACCESS_DENIED.0), "access_denied");
        assert_eq!(state_name(SENSOR_STATE_ERROR.0), "error");
    }

    #[test]
    fn guids_are_written_in_braces_and_capitals() {
        assert_eq!(
            guid_string(0x97f115c8_599a_4153_8894_d2d12899918a),
            "{97F115C8-599A-4153-8894-D2D12899918A}"
        );
        assert_eq!(guid_string(0), "{00000000-0000-0000-0000-000000000000}");
        assert_eq!(
            guid_string(u128::MAX),
            "{FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF}"
        );
        // Each field keeps its leading zeros.
        assert_eq!(
            guid_string(0x00000001_0002_0003_0004_000000000005),
            "{00000001-0002-0003-0004-000000000005}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn guids_match_string_from_guid2() {
        use windows::Win32::System::Com::StringFromGUID2;
        use windows::core::GUID;
        for value in [
            0x97f115c8_599a_4153_8894_d2d12899918a,
            0x00000001_0002_0003_0004_000000000005,
            0xfedcba98_7654_3210_0123_456789abcdef,
            u128::MAX,
        ] {
            let guid = GUID::from_u128(value);
            let mut buffer = [0u16; 40];
            // SAFETY: the buffer holds the 39 characters and the NUL that
            // StringFromGUID2 writes; it returns the count with the NUL.
            let written = unsafe { StringFromGUID2(&guid, &mut buffer) };
            assert_eq!(written, 39);
            let expected = String::from_utf16(&buffer[..38]).unwrap();
            assert_eq!(guid_string(guid.to_u128()), expected);
        }
    }

    #[test]
    fn names_stop_at_the_first_nul_and_replace_lone_surrogates() {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(
            wide_to_string(&wide("Ambient Light Sensor")),
            "Ambient Light Sensor"
        );
        assert_eq!(wide_to_string(&[]), "");
        let mut with_nul = wide("ALS");
        with_nul.push(0);
        with_nul.extend(wide("rest"));
        assert_eq!(wide_to_string(&with_nul), "ALS");
        assert_eq!(wide_to_string(&[0x0041, 0xD800, 0x0042]), "A\u{FFFD}B");
        assert_eq!(
            wide_to_string(&wide("Capteur de lumière")),
            "Capteur de lumière"
        );
    }

    #[test]
    fn readings_below_zero_and_nan_are_null() {
        assert_eq!(lux_or_null(0.0), Some(0.0));
        assert_eq!(lux_or_null(123.5), Some(123.5));
        assert_eq!(lux_or_null(-1.0), None);
        assert_eq!(lux_or_null(-0.001), None);
        assert_eq!(lux_or_null(f64::NAN), None);
        assert_eq!(lux_or_null(-0.0), Some(-0.0));
    }

    fn info(id: &str, lux: f64) -> SensorInfo {
        SensorInfo {
            id: id.to_owned(),
            name: "Ambient Light Sensor".to_owned(),
            state: "ready".to_owned(),
            lux,
        }
    }

    #[test]
    fn the_listed_sensor_turns_into_the_node_shape() {
        assert_eq!(
            info("{1}", 40.0).into_sensor(),
            Sensor {
                id: "{1}".to_owned(),
                name: "Ambient Light Sensor".to_owned(),
                state: "ready".to_owned(),
                current_lux: Some(40.0),
            }
        );
        assert_eq!(info("{1}", -1.0).into_sensor().current_lux, None);
        // A sensor the collection couldn't hand over (`GetAt` failing)
        // comes out empty, as the C++'s SensorInfo of a null pointer does.
        assert_eq!(
            SensorInfo::default().into_sensor(),
            Sensor {
                id: String::new(),
                name: String::new(),
                state: String::new(),
                current_lux: None,
            }
        );
    }

    #[test]
    fn no_sensors_means_no_reading() {
        let lux = first_lux(&[], |_| panic!("nothing to read again"));
        assert_eq!(lux, Ok(None));
    }

    #[test]
    fn the_first_sensor_with_a_reading_wins() {
        let lux = first_lux(&[info("{1}", 12.0), info("{2}", 99.0)], |_| {
            panic!("nothing to read again")
        });
        assert_eq!(lux, Ok(Some(12.0)));
    }

    #[test]
    fn a_sensor_without_a_reading_is_read_again_by_id_before_moving_on() {
        let asked = RefCell::new(Vec::new());
        let lux = first_lux(
            &[info("{1}", -1.0), info("{2}", -1.0), info("{3}", 7.0)],
            |id| {
                asked.borrow_mut().push(id.to_owned());
                Ok(if id == "{2}" { 55.0 } else { -1.0 })
            },
        );
        assert_eq!(lux, Ok(Some(55.0)));
        assert_eq!(*asked.borrow(), ["{1}", "{2}"]);
    }

    #[test]
    fn a_sensor_without_an_id_is_not_read_again() {
        let lux = first_lux(&[info("", -1.0), info("{2}", 3.0)], |_| {
            panic!("a sensor without an id can't be found again")
        });
        assert_eq!(lux, Ok(Some(3.0)));
        let lux = first_lux(&[info("", -1.0)], |_| panic!("no id"));
        assert_eq!(lux, Ok(None));
    }

    #[test]
    fn no_reading_anywhere_is_null() {
        let lux = first_lux(&[info("{1}", -1.0), info("{2}", -1.0)], |_| Ok(-1.0));
        assert_eq!(lux, Ok(None));
    }

    #[test]
    fn a_nan_reading_moves_on_without_reading_again() {
        // NaN isn't below 0, so the C++ doesn't read it again, and isn't 0
        // or more, so it moves on.
        let lux = first_lux(&[info("{1}", f64::NAN), info("{2}", 4.0)], |_| {
            panic!("NaN isn't read again")
        });
        assert_eq!(lux, Ok(Some(4.0)));
        let lux = first_lux(&[info("{1}", f64::NAN)], |_| panic!("NaN isn't read again"));
        assert_eq!(lux, Ok(None));
    }

    #[test]
    fn an_error_reading_again_is_the_call_s_error() {
        let lux = first_lux(&[info("{1}", -1.0), info("{2}", 3.0)], |_| {
            Err("Failed to create ISensorManager: HRESULT -2147221164".to_owned())
        });
        assert_eq!(
            lux,
            Err("Failed to create ISensorManager: HRESULT -2147221164".to_owned())
        );
    }

    #[test]
    fn the_last_sensor_s_failed_reading_is_still_null() {
        // The C++ keeps the last value it saw; below 0 it's null.
        let lux = first_lux(&[info("{1}", 2.0)], |_| Ok(-5.0));
        assert_eq!(lux, Ok(Some(2.0)));
        let lux = first_lux(&[info("{1}", -2.0)], |_| Ok(-5.0));
        assert_eq!(lux, Ok(None));
    }
}
