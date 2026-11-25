//! `suncalc` against fixtures generated from the suncalc module and from the
//! app's `getSunCalcTime` (fixtures/gen/suncalc.cjs).
use serde_json::Value;
use tt_core::suncalc::{TIME_NAMES, format_sun_time, get_times, get_times_with_height};

fn fixture(name: &str) -> Vec<Value> {
    let path = format!("{}/../../fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut value: Value = serde_json::from_str(&text).unwrap();
    match value["cases"].take() {
        Value::Array(cases) => cases,
        _ => panic!("{path}: no cases"),
    }
}

/// A JavaScript time value: a number, or NaN (tagged, or null after JSON).
fn time(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::Null => None,
        Value::Object(o) if o.get("$js") == Some(&Value::from("NaN")) => None,
        other => panic!("unexpected time {other}"),
    }
}

#[test]
fn get_times_matches_suncalc() {
    let cases = fixture("suncalc");
    assert!(cases.len() > 600);
    let mut max_difference = 0.0_f64;
    let mut missing = 0;
    for case in &cases {
        let date = case["date"].as_f64().unwrap();
        let lat = case["lat"].as_f64().unwrap();
        let lng = case["lng"].as_f64().unwrap();
        let actual = match case.get("height") {
            Some(h) => get_times_with_height(date, lat, lng, h.as_f64().unwrap()),
            None => get_times(date, lat, lng),
        };
        let expected = case["times"].as_object().unwrap();
        assert_eq!(expected.len(), TIME_NAMES.len());
        for (name, value) in actual.iter() {
            let want = time(&expected[name]);
            match (value, want) {
                (Some(a), Some(b)) => {
                    let difference = (a - b).abs();
                    max_difference = max_difference.max(difference);
                    assert!(
                        difference <= 1.0,
                        "{name} at {date} {lat},{lng}: {a} vs {b}"
                    );
                }
                (None, None) => missing += 1,
                _ => panic!("{name} at {date} {lat},{lng}: {value:?} vs {want:?}"),
            }
        }
    }
    assert!(
        missing > 0,
        "the fixture should include polar days without some times"
    );
    println!("largest difference: {max_difference} ms");
}

#[test]
fn format_matches_get_sun_calc_time() {
    let cases = fixture("sun-time-format");
    assert!(cases.len() > 1000);
    for case in &cases {
        let actual = format_sun_time(
            time(&case["time"]),
            case["utcOffsetMinutes"].as_i64().unwrap(),
            case["offsetMinutes"].as_i64().unwrap(),
        );
        assert_eq!(actual, case["result"].as_str().unwrap(), "{case}");
    }
}

#[test]
fn looks_times_up_by_name() {
    let times = get_times(1_768_478_400_000.0, 51.5, -0.13);
    assert_eq!(times.get("sunrise"), Some(times.sunrise));
    assert_eq!(times.get("goldenHourEnd"), Some(times.golden_hour_end));
    assert_eq!(times.get("moonrise"), None);
}
