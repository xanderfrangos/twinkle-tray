//! The curve against the C++ compiled as is (`fixtures/gamma-curve.json`,
//! from `fixtures/gen/gamma-curve.cjs`). Every value must match exactly.

use serde_json::Value;
use tt_windows_utils::display_brightness::curve;

fn cases() -> Vec<Value> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/gamma-curve.json"
    );
    let text =
        std::fs::read_to_string(path).expect("run `node fixtures/generate.cjs` (needs MSVC)");
    serde_json::from_str::<Value>(&text).unwrap()["cases"]
        .as_array()
        .unwrap()
        .clone()
}

fn ramp(value: &Value) -> Vec<u16> {
    value
        .as_str()
        .unwrap()
        .split(' ')
        .map(|n| n.parse().unwrap())
        .collect()
}

fn int(value: &Value) -> i32 {
    i32::try_from(value.as_i64().unwrap()).unwrap()
}

#[test]
fn curves_match_the_cpp() {
    let all = cases();
    let curves: Vec<&Value> = all.iter().filter(|c| c["kind"] == "curve").collect();
    assert_eq!(curves.len(), 101);
    for case in curves {
        let c = curve::curve_for_brightness(int(&case["level"]));
        // Bit-for-bit: the fixture prints 17 significant digits
        assert_eq!(
            c.requested_scale,
            case["requestedScale"].as_f64().unwrap(),
            "{case}"
        );
        assert_eq!(c.peak_scale, case["peakScale"].as_f64().unwrap(), "{case}");
        assert_eq!(c.exponent, case["exponent"].as_f64().unwrap(), "{case}");
    }
}

#[test]
fn ramps_match_the_cpp() {
    let all = cases();
    let bases: Vec<Vec<u16>> = all
        .iter()
        .filter(|c| c["kind"] == "base")
        .map(|c| ramp(&c["ramp"]))
        .collect();
    assert_eq!(bases.len(), 3);
    assert_eq!(bases[0], curve::default_ramp());
    let mut checked = 0;
    for case in all.iter().filter(|c| c["kind"] == "ramp") {
        let base = &bases[usize::try_from(case["base"].as_u64().unwrap()).unwrap()];
        let level = int(&case["level"]);
        let built = curve::build_brightness_ramp(base, level);
        let what = format!("base {} level {level}", case["base"]);
        assert_eq!(built, ramp(&case["ramp"]), "build: {what}");
        assert_eq!(
            curve::mid_tone_index(base),
            usize::try_from(case["midTone"].as_u64().unwrap()).unwrap(),
            "{what}"
        );
        assert_eq!(
            curve::brightness_from_ramp(base, &built),
            int(&case["brightnessFromRamp"]),
            "measure: {what}"
        );
        assert_eq!(
            curve::level_from_ramp(base, &built).unwrap_or(-1),
            int(&case["levelFromRamp"]),
            "level: {what}"
        );
        let state = curve::state_from_ramp(&built);
        assert_eq!(
            state.brightness,
            int(&case["stateLevel"]),
            "state level: {what}"
        );
        assert_eq!(
            state.base_ramp,
            ramp(&case["stateBase"]),
            "state base: {what}"
        );
        assert_eq!(
            curve::restore_base_ramp(&built, level),
            ramp(&case["restoredBase"]),
            "restore: {what}"
        );
        assert_eq!(
            curve::ramps_match(base, &built),
            case["matchesBase"].as_bool().unwrap(),
            "{what}"
        );
        checked += 1;
    }
    assert_eq!(checked, 36);
}

#[test]
fn a_stored_state_survives_its_own_ramp_and_resets_on_a_foreign_one() {
    let base = curve::default_ramp();
    let stored = curve::GammaState {
        base_ramp: base.clone(),
        brightness: 100,
    };
    let dimmed = curve::build_brightness_ramp(&base, 45);
    assert_eq!(
        curve::sync_state(Some(&stored), &dimmed),
        curve::GammaState {
            base_ramp: base.clone(),
            brightness: 45
        }
    );
    // Night light replaced the ramp: its peak stays full, so it's the new base at 100
    let mut warm = base.clone();
    for v in &mut warm[512..] {
        *v /= 2;
    }
    let state = curve::sync_state(Some(&stored), &warm);
    assert_eq!(
        state,
        curve::GammaState {
            base_ramp: warm,
            brightness: 100
        }
    );
}
