//! tt-core against fixtures generated from the JavaScript (`node fixtures/generate.cjs`).

use serde_json::{Map, Value};
use tt_core::brightness::{self as b, CalibrationPoint, GammaState};
use tt_core::{args, features, locale, schedule, taskbar, util};
use tt_settings::js;

fn cases(name: &str) -> Vec<Value> {
    let path = format!("{}/../../fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{path}: run `node fixtures/generate.cjs`"));
    let body: Value = serde_json::from_str(&text).unwrap();
    body["cases"].as_array().unwrap().clone()
}

/// A fixture value with load.cjs's tags turned back into JS values: `None`
/// for undefined, NaN and infinities as numbers.
fn untag(value: &Value) -> Option<Value> {
    match value.get("$js").and_then(Value::as_str) {
        Some("undefined") => None,
        Some(_) => Some(value.clone()),
        None => Some(value.clone()),
    }
}

/// A fixture number, with NaN for a NaN tag and for undefined.
fn num(value: &Value) -> f64 {
    match value.get("$js").and_then(Value::as_str) {
        Some("NaN") | Some("undefined") => f64::NAN,
        Some("Infinity") => f64::INFINITY,
        Some("-Infinity") => f64::NEG_INFINITY,
        _ => value
            .as_f64()
            .unwrap_or_else(|| panic!("not a number: {value}")),
    }
}

fn same(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a == b
}

fn points(value: &Value) -> Vec<CalibrationPoint> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|p| CalibrationPoint {
            input: num(&p["input"]),
            output: num(&p["output"]),
        })
        .collect()
}

/// Collects mismatches so one run shows them all.
struct Check(Vec<String>);
impl Check {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn num(&mut self, what: impl Fn() -> String, got: f64, expected: f64) {
        if !same(got, expected) {
            self.0
                .push(format!("{}: got {got}, expected {expected}", what()));
        }
    }
    fn eq<T: PartialEq + std::fmt::Debug>(
        &mut self,
        what: impl Fn() -> String,
        got: T,
        expected: T,
    ) {
        if got != expected {
            self.0
                .push(format!("{}: got {got:?}, expected {expected:?}", what()));
        }
    }
    fn done(self, total: usize) {
        let shown: Vec<_> = self.0.iter().take(25).collect();
        assert!(
            self.0.is_empty(),
            "{} of {total} differ:\n{shown:#?}",
            self.0.len()
        );
    }
}

#[test]
fn calibrated_value() {
    let all = cases("calibrated-value");
    let mut c = Check::new();
    for case in &all {
        let got = b::calibrated_value(
            num(&case["value"]),
            &points(&case["points"]),
            case["reverse"].as_bool().unwrap(),
        );
        c.num(|| case.to_string(), got, num(&case["result"]));
    }
    c.done(all.len());
}

#[test]
fn normalize_brightness() {
    let all = cases("normalize-brightness");
    let mut c = Check::new();
    for case in &all {
        let got = b::normalize_brightness(
            num(&case["value"]),
            case["normalize"].as_bool().unwrap(),
            num(&case["min"]),
            num(&case["max"]),
            &points(&case["points"]),
        );
        c.num(|| case.to_string(), got, num(&case["result"]));
    }
    c.done(all.len());
}

#[test]
fn gamma_helpers() {
    let all = cases("gamma");
    let mut c = Check::new();
    for case in &all {
        let input = &case["input"];
        let got = match case["fn"].as_str().unwrap() {
            "sliderToGamma" => b::slider_level_to_gamma_level(num(input)),
            "gammaToSlider" => b::gamma_level_to_slider_level(num(input)),
            "trackedGamma" => b::tracked_gamma_level(num(input)),
            "breakpoint" => b::extended_minimum_breakpoint(untag(input).as_ref()),
            other => panic!("{other}"),
        };
        c.num(|| case.to_string(), got, num(&case["result"]));
    }
    c.done(all.len());
}

fn gamma_state<'a>(monitor: &'a Value, gamma_opt: &Value, ext_opt: &Value) -> GammaState<'a> {
    GammaState {
        gamma_slider_opt_in: js::truthy(gamma_opt),
        extended_minimum_opt_in: js::truthy(ext_opt),
        hdr: monitor.get("hdr").and_then(Value::as_str),
        gamma_brightness: monitor
            .get("gammaBrightness")
            .and_then(untag)
            .and_then(|v| v.as_f64()),
        kind: monitor["type"].as_str().unwrap(),
    }
}

#[test]
fn brightness_modes() {
    let all = cases("brightness-modes");
    let mut c = Check::new();
    for case in &all {
        let s = gamma_state(&case["monitor"], &case["gammaOpt"], &case["extOpt"]);
        c.eq(
            || format!("gamma slider {case}"),
            s.uses_gamma_slider(),
            case["gammaSlider"].as_bool().unwrap(),
        );
        c.eq(
            || format!("extended {case}"),
            s.uses_extended_minimum(),
            case["extendedMinimum"].as_bool().unwrap(),
        );
        c.eq(
            || format!("ramp {case}"),
            s.uses_gamma_ramp(),
            case["gammaRamp"].as_bool().unwrap(),
        );
    }
    c.done(all.len());
}

#[test]
fn extended_minimum_level() {
    let all = cases("extended-minimum-level");
    let mut c = Check::new();
    for case in &all {
        let (bp, hw, gamma, pinned) = (
            num(&case["breakpoint"]),
            num(&case["hardware"]),
            num(&case["gammaBrightness"]),
            case["pinned"].as_bool().unwrap(),
        );
        c.eq(
            || format!("floor {case}"),
            b::is_at_extended_minimum_floor(hw, pinned, gamma),
            case["atFloor"].as_bool().unwrap(),
        );
        c.num(
            || format!("level {case}"),
            b::extended_minimum_level(bp, hw, pinned, gamma),
            num(&case["level"]),
        );
    }
    c.done(all.len());
}

/// Composes the primitives the way `updateBrightness` does for the
/// brightness control, and checks the messages it sends.
#[test]
fn brightness_writes() {
    let all = cases("brightness-writes");
    let mut c = Check::new();
    for case in &all {
        let m = &case["monitor"];
        let mode = case["mode"].as_str().unwrap();
        let kind = m["type"].as_str().unwrap();
        let level = num(&case["level"]);
        let use_cap = case["useCap"].as_bool().unwrap();
        let gamma_before = num(&m["gammaBrightness"]);
        let raw_before = num(&m["brightnessRaw"]);
        let mut pinned = case["pinnedBefore"].as_bool().unwrap();
        let state = GammaState {
            gamma_slider_opt_in: mode == "gamma",
            extended_minimum_opt_in: mode == "extended",
            hdr: None,
            gamma_brightness: Some(gamma_before),
            kind,
        };
        let (min, max, calibration) = if use_cap {
            (
                num(&m["min"]),
                num(&m["max"]),
                m.get("calibration").map(points).unwrap_or_default(),
            )
        } else {
            (0.0, 100.0, Vec::new())
        };

        let mut sent = Vec::new();
        let mut gamma_after = gamma_before;
        let extended = state.uses_extended_minimum();
        let mut hardware = level;
        if extended {
            let bp = b::extended_minimum_breakpoint(Some(&case["breakpoint"]));
            let (h, ramp) = b::extended_minimum_split(level, bp);
            hardware = h;
            let g = b::tracked_gamma_level(ramp);
            if g != gamma_after {
                gamma_after = g;
                sent.push(("gamma-throttle", g));
            }
        }
        let normalized = b::normalize_brightness(hardware, false, min, max, &calibration);
        let skip = extended && (raw_before == normalized || (hardware <= 0.0 && pinned));
        if extended {
            pinned = hardware <= 0.0;
        }
        let max_raw = m.get("brightnessMax").map_or(100.0, num);
        if state.uses_gamma_slider() {
            let g = b::slider_level_to_gamma_level(normalized);
            gamma_after = g;
            sent.push(("gamma", g));
        } else if !skip {
            match kind {
                "ddcci" | "studio-display" => {
                    sent.push(("brightness", normalized * (max_raw / 100.0)))
                }
                "wmi" | "software" => sent.push(("brightness", normalized)),
                _ => {}
            }
        }

        let expected: Vec<(String, f64)> = case["sent"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                let t = s["type"].as_str().unwrap().to_owned();
                let v = if t == "gamma-throttle" {
                    num(&s["level"])
                } else {
                    num(&s["brightness"])
                };
                (t, v)
            })
            .collect();
        let got: Vec<(String, f64)> = sent.iter().map(|(t, v)| ((*t).to_owned(), *v)).collect();
        let matches = got.len() == expected.len()
            && got
                .iter()
                .zip(&expected)
                .all(|(g, e)| g.0 == e.0 && same(g.1, e.1));
        c.eq(
            || format!("messages {case}"),
            matches.then_some(()).ok_or(&got),
            Ok(()),
        );
        c.num(
            || format!("gamma after {case}"),
            gamma_after,
            num(&case["after"]["gammaBrightness"]),
        );
        c.eq(
            || format!("pinned after {case}"),
            pinned,
            case["after"]["pinned"].as_bool().unwrap(),
        );
    }
    c.done(all.len());
}

#[test]
fn feature_scaling() {
    let all = cases("feature-scaling");
    let mut c = Check::new();
    for case in &all {
        let feature = untag(&case["feature"]).unwrap_or(Value::Null);
        let settings = untag(&case["settings"]).unwrap_or(Value::Null);
        let value = case.get("value").map_or(f64::NAN, num);
        match case["fn"].as_str().unwrap() {
            "featureRawRange" => {
                let (lo, hi) = features::feature_raw_range(&feature, &settings);
                c.num(|| format!("low {case}"), lo, num(&case["result"][0]));
                c.num(|| format!("high {case}"), hi, num(&case["result"][1]));
            }
            f => {
                let got = match f {
                    "scaleFeature" => features::scale_feature(value, &feature, &settings),
                    "unscaleFeature" => features::unscale_feature(value, &feature, &settings),
                    "scaleVolume" => features::scale_volume(value, &feature, &settings),
                    "unscaleVolume" => features::unscale_volume(value, &feature, &settings),
                    "volumeMaximum" => features::volume_maximum(&feature, &settings),
                    other => panic!("{other}"),
                };
                c.num(|| case.to_string(), got, num(&case["result"]));
            }
        }
    }
    c.done(all.len());
}

#[test]
fn linked_features() {
    let all = cases("linked-features");
    let mut c = Check::new();
    for case in &all {
        let feats: Map<String, Value> = case["features"].as_object().unwrap().clone();
        let settings = untag(&case["settings"]).filter(|v| !v.is_null());
        let got: Vec<(String, f64)> = features::linked_feature_writes(
            &feats,
            settings.as_ref(),
            Some(&case["enabled"]),
            num(&case["level"]),
        )
        .into_iter()
        .map(|w| (w.vcp, w.raw))
        .collect();
        let expected: Vec<(String, f64)> = case["writes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| (w["vcp"].as_str().unwrap().to_owned(), num(&w["raw"])))
            .collect();
        c.eq(|| case.to_string(), got, expected);
    }
    c.done(all.len());
}

/// The fixed sun-time table the fixture used in place of `getSunCalcTime`.
fn sun_time(name: &Value, offset: &Value) -> String {
    let base = match name.as_str() {
        Some("sunrise") => 6 * 60 + 12,
        Some("sunset") => 19 * 60 + 45,
        Some("solarNoon") => 12 * 60 + 58,
        Some("dusk") => 20 * 60 + 15,
        _ => return "NaN:NaN".into(),
    };
    let offset = js::parse_int(offset);
    let m = base as f64 + if offset.is_nan() { 0.0 } else { offset };
    let wrapped = ((m % 1440.0) + 1440.0) % 1440.0;
    format!("{}:{}", (wrapped / 60.0).floor(), wrapped % 60.0)
}

#[test]
fn schedule() {
    let all = cases("schedule");
    let mut c = Check::new();
    for case in &all {
        let events = case["events"].as_array().unwrap();
        let now = num(&case["now"]);
        let individual = case["individual"].as_bool().unwrap();
        let times = schedule::event_times(events, &mut sun_time);
        // Fix (plan section 11): before the day's first event the JavaScript
        // found none, and the port now carries on from yesterday's last
        // event (its minutes below 0). The schedule's unit tests cover those.
        if case["current"].is_null()
            && schedule::current_event(&times, now).is_some_and(|p| p.minutes < 0.0)
        {
            continue;
        }
        // Minutes may be NaN, so compare them as JS would see them in JSON
        let pick =
            |p: Option<schedule::Picked>| p.map(|p| (p.index, js::to_json_number(p.minutes)));
        let expect = |v: &Value| {
            (!v.is_null()).then(|| {
                (
                    v["index"].as_u64().unwrap() as usize,
                    js::to_json_number(num(&v["minutes"])),
                )
            })
        };
        c.eq(
            || format!("current {case}"),
            pick(schedule::current_event(&times, now)),
            expect(&case["current"]),
        );
        c.eq(
            || format!("next {case}"),
            pick(schedule::next_event(&times, now)),
            expect(&case["next"]),
        );
        let expected = match &case["blend"] {
            Value::Bool(false) => None,
            Value::Object(m) if m.contains_key("$js") => {
                Some(schedule::Blend::Linked(num(&case["blend"])))
            }
            Value::Number(n) => Some(schedule::Blend::Linked(n.as_f64().unwrap())),
            // NaN levels are tagged in the fixture and null after JSON
            Value::Object(m) => Some(schedule::Blend::PerDisplay(
                m.iter()
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            if v.get("$js").is_some() {
                                Value::Null
                            } else {
                                v.clone()
                            },
                        )
                    })
                    .collect(),
            )),
            other => panic!("{other}"),
        };
        let got = schedule::blend(events, &times, now, individual);
        let equal = match (&got, &expected) {
            (Some(schedule::Blend::Linked(a)), Some(schedule::Blend::Linked(b))) => same(*a, *b),
            (a, b) => a == b,
        };
        c.eq(|| format!("blend {case}: {got:?}"), equal, true);
    }
    c.done(all.len());
}

#[test]
fn process_args() {
    let all = cases("process-args");
    let mut c = Check::new();
    for case in &all {
        let argv: Vec<&str> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let got = args::process_args(&argv);
        let expected = &case["result"];
        // NaN serializes as null; compare those fields by hand
        let mut got_json = serde_json::to_value(&got).unwrap();
        for (field, value) in [
            ("MonitorNum", got.monitor_num),
            ("Brightness", got.brightness),
        ] {
            if let Some(v) = value {
                c.num(|| format!("{field} {case}"), v, num(&expected[field]));
                got_json.as_object_mut().unwrap().remove(field);
            }
        }
        let mut expected = expected.clone();
        for field in ["MonitorNum", "Brightness"] {
            expected.as_object_mut().unwrap().remove(field);
        }
        c.eq(|| case.to_string(), got_json, expected);
    }
    c.done(all.len());
}

#[test]
fn language() {
    let all = cases("language");
    let mut c = Check::new();
    for case in &all {
        let setting = untag(&case["language"]);
        let got = locale::language_file(case["locale"].as_str().unwrap(), setting.as_ref());
        // The JS keeps a non-string setting as is; the file name is its text
        let expected = untag(&case["detected"])
            .map_or_else(|| "undefined".to_owned(), |v| js::to_js_string(&v));
        c.eq(|| case.to_string(), got, expected);
    }
    c.done(all.len());
}

#[test]
fn taskbar_registry() {
    let all = cases("taskbar-registry");
    let mut c = Check::new();
    for case in &all {
        let bytes: Vec<u8> = case["bytes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b.as_u64().unwrap() as u8)
            .collect();
        let got = taskbar::parse_stuck_rects(&bytes);
        let edge = got.edge.map_or("unchanged", taskbar::Edge::name);
        c.eq(
            || format!("edge {case}"),
            edge,
            case["edge"].as_str().unwrap(),
        );
        c.num(
            || format!("height {case}"),
            got.height,
            num(&case["height"]),
        );
        c.eq(
            || format!("auto-hide {case}"),
            got.auto_hide,
            case["autoHide"].as_bool().unwrap(),
        );
    }
    c.done(all.len());
}

#[test]
fn helpers() {
    let all = cases("helpers");
    let mut c = Check::new();
    for case in &all {
        let input = &case["input"];
        match case["fn"].as_str().unwrap() {
            "parseBrightnessVCP" => {
                let expected = case["result"].as_f64().map(|v| v as u8);
                c.eq(
                    || case.to_string(),
                    util::parse_brightness_vcp(input),
                    expected,
                );
            }
            "determineTheme" => c.eq(
                || case.to_string(),
                util::determine_theme(
                    input.as_str().unwrap(),
                    case["systemUsesLight"].as_bool().unwrap(),
                ),
                case["result"].as_str().unwrap(),
            ),
            "minMax" => c.num(
                || case.to_string(),
                util::min_max(num(&input[0]), num(&input[1]), num(&input[2])),
                num(&case["result"]),
            ),
            "getVersionValue" => c.num(
                || case.to_string(),
                js::version_value(input.as_str().unwrap()),
                num(&case["result"]),
            ),
            "parseTime" => c.num(
                || case.to_string(),
                util::parse_time(input).unwrap(),
                num(&case["result"]),
            ),
            other => panic!("{other}"),
        }
    }
    c.done(all.len());
}
