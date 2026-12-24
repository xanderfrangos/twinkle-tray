//! Sun times for time-of-day adjustments.
//!
//! A literal port of `SunCalc.getTimes` from `suncalc` 1.9.0
//! (`node_modules/suncalc/suncalc.js`, (c) 2011-2015 Vladimir Agafonkin, BSD-2-Clause),
//! plus the app's `getSunCalcTime` formatting from `electron.js`.
//!
//! Times are milliseconds since the Unix epoch, like a JavaScript `Date`. A
//! time that does not happen on that day (polar day or night) is `None`, where
//! the JavaScript gives an invalid date.

use std::f64::consts::PI;

const RAD: f64 = PI / 180.0;
const DAY_MS: f64 = 1000.0 * 60.0 * 60.0 * 24.0;
const J1970: f64 = 2440588.0;
const J2000: f64 = 2451545.0;
const J0: f64 = 0.0009;
/// Obliquity of the Earth.
const E: f64 = RAD * 23.4397;

/// Names of the times, in the order `getTimes` adds them to its result.
pub const TIME_NAMES: [&str; 14] = [
    "solarNoon",
    "nadir",
    "sunrise",
    "sunset",
    "sunriseEnd",
    "sunsetStart",
    "dawn",
    "dusk",
    "nauticalDawn",
    "nauticalDusk",
    "nightEnd",
    "night",
    "goldenHourEnd",
    "goldenHour",
];

/// Sun altitude in degrees, morning name, evening name (`SunCalc.times`).
const TIMES: [(f64, &str, &str); 6] = [
    (-0.833, "sunrise", "sunset"),
    (-0.3, "sunriseEnd", "sunsetStart"),
    (-6.0, "dawn", "dusk"),
    (-12.0, "nauticalDawn", "nauticalDusk"),
    (-18.0, "nightEnd", "night"),
    (6.0, "goldenHourEnd", "goldenHour"),
];

/// The result of [`get_times`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunTimes {
    pub solar_noon: Option<f64>,
    pub nadir: Option<f64>,
    pub sunrise: Option<f64>,
    pub sunset: Option<f64>,
    pub sunrise_end: Option<f64>,
    pub sunset_start: Option<f64>,
    pub dawn: Option<f64>,
    pub dusk: Option<f64>,
    pub nautical_dawn: Option<f64>,
    pub nautical_dusk: Option<f64>,
    pub night_end: Option<f64>,
    pub night: Option<f64>,
    pub golden_hour_end: Option<f64>,
    pub golden_hour: Option<f64>,
}

impl SunTimes {
    /// Looks a time up by its SunCalc name, as saved in an adjustment time's
    /// `sunCalc` field. The outer `None` is an unknown name (in JavaScript,
    /// `undefined`, which also becomes an invalid date).
    pub fn get(&self, name: &str) -> Option<Option<f64>> {
        Some(match name {
            "solarNoon" => self.solar_noon,
            "nadir" => self.nadir,
            "sunrise" => self.sunrise,
            "sunset" => self.sunset,
            "sunriseEnd" => self.sunrise_end,
            "sunsetStart" => self.sunset_start,
            "dawn" => self.dawn,
            "dusk" => self.dusk,
            "nauticalDawn" => self.nautical_dawn,
            "nauticalDusk" => self.nautical_dusk,
            "nightEnd" => self.night_end,
            "night" => self.night,
            "goldenHourEnd" => self.golden_hour_end,
            "goldenHour" => self.golden_hour,
            _ => return None,
        })
    }

    /// Every time with its SunCalc name, in [`TIME_NAMES`] order.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, Option<f64>)> + '_ {
        TIME_NAMES
            .iter()
            .map(|&name| (name, self.get(name).flatten()))
    }

    fn set(&mut self, name: &str, value: Option<f64>) {
        let slot = match name {
            "sunrise" => &mut self.sunrise,
            "sunset" => &mut self.sunset,
            "sunriseEnd" => &mut self.sunrise_end,
            "sunsetStart" => &mut self.sunset_start,
            "dawn" => &mut self.dawn,
            "dusk" => &mut self.dusk,
            "nauticalDawn" => &mut self.nautical_dawn,
            "nauticalDusk" => &mut self.nautical_dusk,
            "nightEnd" => &mut self.night_end,
            "night" => &mut self.night,
            "goldenHourEnd" => &mut self.golden_hour_end,
            "goldenHour" => &mut self.golden_hour,
            _ => unreachable!("not a SunCalc time: {name}"),
        };
        *slot = value;
    }
}

/// JavaScript `Math.round`: halves round up, towards positive infinity.
fn js_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// `new Date(ms).valueOf()`: whole milliseconds, invalid outside ±8.64e15.
fn js_date(ms: f64) -> Option<f64> {
    if ms.is_finite() && ms.abs() <= 8.64e15 {
        Some(ms.trunc() + 0.0)
    } else {
        None
    }
}

fn to_julian(ms: f64) -> f64 {
    ms / DAY_MS - 0.5 + J1970
}

fn from_julian(j: f64) -> Option<f64> {
    js_date((j + 0.5 - J1970) * DAY_MS)
}

fn to_days(ms: f64) -> f64 {
    to_julian(ms) - J2000
}

fn declination(l: f64, b: f64) -> f64 {
    (b.sin() * E.cos() + b.cos() * E.sin() * l.sin()).asin()
}

fn solar_mean_anomaly(d: f64) -> f64 {
    RAD * (357.5291 + 0.98560028 * d)
}

fn ecliptic_longitude(m: f64) -> f64 {
    let c = RAD * (1.9148 * m.sin() + 0.02 * (2.0 * m).sin() + 0.0003 * (3.0 * m).sin());
    let p = RAD * 102.9372;
    m + c + p + PI
}

fn julian_cycle(d: f64, lw: f64) -> f64 {
    js_round(d - J0 - lw / (2.0 * PI))
}

fn approx_transit(ht: f64, lw: f64, n: f64) -> f64 {
    J0 + (ht + lw) / (2.0 * PI) + n
}

fn solar_transit_j(ds: f64, m: f64, l: f64) -> f64 {
    J2000 + ds + 0.0053 * m.sin() - 0.0069 * (2.0 * l).sin()
}

fn hour_angle(h: f64, phi: f64, d: f64) -> f64 {
    ((h.sin() - phi.sin() * d.sin()) / (phi.cos() * d.cos())).acos()
}

fn observer_angle(height: f64) -> f64 {
    -2.076 * height.sqrt() / 60.0
}

#[allow(clippy::too_many_arguments)]
fn get_set_j(h: f64, lw: f64, phi: f64, dec: f64, n: f64, m: f64, l: f64) -> f64 {
    let w = hour_angle(h, phi, dec);
    let a = approx_transit(w, lw, n);
    solar_transit_j(a, m, l)
}

/// `SunCalc.getTimes(date, lat, lng)`: sun times for the day around `date_ms`.
pub fn get_times(date_ms: f64, lat: f64, lng: f64) -> SunTimes {
    get_times_with_height(date_ms, lat, lng, 0.0)
}

/// `SunCalc.getTimes(date, lat, lng, height)`, with the observer `height`
/// in metres above the horizon. The app always passes no height.
pub fn get_times_with_height(date_ms: f64, lat: f64, lng: f64, height: f64) -> SunTimes {
    // `height || 0`
    let height = if height.is_nan() { 0.0 } else { height };

    let lw = RAD * -lng;
    let phi = RAD * lat;
    let dh = observer_angle(height);
    let d = to_days(date_ms);
    let n = julian_cycle(d, lw);
    let ds = approx_transit(0.0, lw, n);
    let m = solar_mean_anomaly(ds);
    let l = ecliptic_longitude(m);
    let dec = declination(l, 0.0);
    let j_noon = solar_transit_j(ds, m, l);

    let mut result = SunTimes {
        solar_noon: from_julian(j_noon),
        nadir: from_julian(j_noon - 0.5),
        sunrise: None,
        sunset: None,
        sunrise_end: None,
        sunset_start: None,
        dawn: None,
        dusk: None,
        nautical_dawn: None,
        nautical_dusk: None,
        night_end: None,
        night: None,
        golden_hour_end: None,
        golden_hour: None,
    };

    for (angle, rise_name, set_name) in TIMES {
        let h0 = (angle + dh) * RAD;
        let j_set = get_set_j(h0, lw, phi, dec, n, m, l);
        let j_rise = j_noon - (j_set - j_noon);
        result.set(rise_name, from_julian(j_rise));
        result.set(set_name, from_julian(j_set));
    }
    result
}

/// The app's `getSunCalcTime` formatting (`electron.js`): the sun time moved by
/// `offset_minutes`, as local `"H:M"` with no zero padding (`"6:5"` for 06:05).
///
/// `utc_offset_minutes` is the local time zone's offset from UTC at that time
/// (`-Date.getTimezoneOffset()`, so +60 for UTC+1). `offset_minutes` is the
/// adjustment time's offset, after the JavaScript's `parseInt(offset) || 0`.
/// A time that does not happen gives `"NaN:NaN"`, as in JavaScript; the
/// schedule code then treats that event as never reached.
pub fn format_sun_time(
    time_ms: Option<f64>,
    utc_offset_minutes: i64,
    offset_minutes: i64,
) -> String {
    let Some(time) = time_ms else {
        return "NaN:NaN".to_owned();
    };
    // In floats, as the JavaScript did: a huge offset gives a time past
    // `Date`'s range, which is "NaN:NaN", not an overflow
    let moved = time + offset_minutes as f64 * 60_000.0;
    if moved.is_nan() || moved.abs() > 8.64e15 {
        return "NaN:NaN".to_owned();
    }
    let local_ms = moved + utc_offset_minutes as f64 * 60_000.0;
    let minute_of_day = (local_ms / 60_000.0).floor().rem_euclid(1440.0) as i64;
    format!("{}:{}", minute_of_day / 60, minute_of_day % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_round_rounds_halves_up() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-2.6), -3.0);
        assert_eq!(js_round(0.49999999999999994), 0.0);
    }

    #[test]
    fn js_date_truncates_towards_zero() {
        assert_eq!(js_date(1.9), Some(1.0));
        assert_eq!(js_date(-1.9), Some(-1.0));
        assert_eq!(js_date(f64::NAN), None);
        assert_eq!(js_date(9e15), None);
    }

    #[test]
    fn a_huge_offset_is_no_time_rather_than_an_overflow() {
        assert_eq!(format_sun_time(Some(0.0), 60, i64::MAX), "NaN:NaN");
        assert_eq!(format_sun_time(Some(0.0), 60, i64::MIN), "NaN:NaN");
        assert_eq!(format_sun_time(Some(0.0), 60, 5), "1:5");
    }
}
