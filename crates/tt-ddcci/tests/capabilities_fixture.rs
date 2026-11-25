//! `parse_capabilities` against fixtures/capabilities.json, generated from
//! the JavaScript `parseCapabilitiesString`.
use serde_json::Value;
use tt_ddcci::parse_capabilities;

const FIXTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/capabilities.json"
));

fn expected_value(v: &Value) -> Option<u8> {
    match v {
        Value::Number(n) => Some(u8::try_from(n.as_u64().expect("integer")).expect("byte")),
        Value::Object(o) if o.get("$js") == Some(&Value::from("NaN")) => None,
        other => panic!("unexpected value {other}"),
    }
}

#[test]
fn matches_javascript() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert!(cases.len() >= 30);
    for case in cases {
        let report = case["report"].as_str().unwrap();
        let actual = parse_capabilities(report);
        match &case["result"] {
            Value::Bool(false) => assert_eq!(actual, None, "report {report:?}"),
            Value::Array(pairs) => {
                let actual = actual.unwrap_or_else(|| panic!("report {report:?}: expected a list"));
                let actual: Vec<(&str, &[Option<u8>])> = actual.iter().collect();
                let expected: Vec<(String, Vec<Option<u8>>)> = pairs
                    .iter()
                    .map(|p| {
                        let code = p[0].as_str().unwrap().to_owned();
                        let values = p[1]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(expected_value)
                            .collect();
                        (code, values)
                    })
                    .collect();
                let expected: Vec<(&str, &[Option<u8>])> = expected
                    .iter()
                    .map(|(c, v)| (c.as_str(), v.as_slice()))
                    .collect();
                assert_eq!(actual, expected, "report {report:?}");
            }
            other => panic!("unexpected result {other}"),
        }
    }
}
