//! Details of the wire format that the fixtures don't spell out.

use serde_json::{Value, json};
use tt_protocol::command::{CommandReply, PropertyValue};
use tt_protocol::monitor::FeatureValue;
use tt_protocol::value::parse_int;
use tt_protocol::worker::IncludeFeatures;
use tt_protocol::{
    HostToWorker, Maybe, Monitor, Num, ObjectMap, PageToHost, VcpReply, WorkerToHost,
};

#[test]
fn numbers_print_like_json_stringify() {
    assert_eq!(serde_json::to_string(&Num(42.0)).unwrap(), "42");
    assert_eq!(serde_json::to_string(&Num(-3.0)).unwrap(), "-3");
    assert_eq!(serde_json::to_string(&Num(37.5)).unwrap(), "37.5");
    assert_eq!(serde_json::to_string(&Num(f64::NAN)).unwrap(), "null");
    assert_eq!(serde_json::to_string(&Num(f64::INFINITY)).unwrap(), "null");
    assert!(serde_json::from_str::<Num>("null").unwrap().0.is_nan());
    assert_eq!(Num(95.625).to_string(), "95.625");
    assert_eq!(Num(f64::NAN).to_string(), "NaN");
}

#[test]
fn missing_and_null_stay_apart() {
    let m: Monitor = serde_json::from_value(json!({ "name": null })).unwrap();
    assert_eq!(m.name, Maybe::Null);
    assert_eq!(m.serial, Maybe::Absent);
    assert_eq!(serde_json::to_value(&m).unwrap(), json!({ "name": null }));
}

#[test]
fn unknown_monitor_fields_survive() {
    let input = json!({ "id": "x", "futureField": [1, 2], "type": "ddcci" });
    let m: Monitor = serde_json::from_value(input.clone()).unwrap();
    assert_eq!(m.extra.get("futureField"), Some(&json!([1, 2])));
    assert_eq!(serde_json::to_value(&m).unwrap(), input);
}

#[test]
fn object_maps_keep_key_order() {
    let text = r#"{"b":1,"a":2,"c":3}"#;
    let map: ObjectMap<Num> = serde_json::from_str(text).unwrap();
    assert_eq!(map.keys().collect::<Vec<_>>(), ["b", "a", "c"]);
    assert_eq!(serde_json::to_string(&map).unwrap(), text);
}

#[test]
fn feature_values() {
    let read = |v: Value| serde_json::from_value::<FeatureValue>(v).unwrap();
    assert_eq!(
        read(json!([70, 100])).current_and_max(),
        Some((70.0, 100.0))
    );
    assert!(matches!(
        read(json!([15, [15, 17]])),
        FeatureValue::Inputs(..)
    ));
    assert_eq!(read(json!(false)), FeatureValue::Unavailable(false));
    assert_eq!(read(json!([])), FeatureValue::Values(vec![]));
}

#[test]
fn legacy_vcp_reply_name() {
    let monitor = r"\\?\DISPLAY#GSM7707#UID1";
    let legacy = json!({ "type": format!("getVCP::{monitor}::18"), "monitor": monitor, "code": 18, "value": [70, 100] });
    let message: WorkerToHost = serde_json::from_value(legacy.clone()).unwrap();
    let WorkerToHost::VcpValue(reply) = &message else {
        panic!("not a VCP reply: {message:?}")
    };
    assert!(reply.legacy_name);
    assert_eq!(reply.request_id, Maybe::Absent);
    assert_eq!(serde_json::to_value(&message).unwrap(), legacy);

    // The Rust worker answers by request id instead
    let reply = VcpReply {
        monitor: "m".into(),
        code: Num(18.0),
        value: FeatureValue::Values(vec![Num(1.0), Num(2.0)]),
        request_id: Maybe::Some("r7".into()),
        legacy_name: false,
    };
    let written = serde_json::to_value(WorkerToHost::VcpValue(reply)).unwrap();
    assert_eq!(
        written,
        json!({ "type": "getVCP", "monitor": "m", "code": 18, "value": [1, 2], "requestId": "r7" })
    );
}

#[test]
fn include_features_accepts_shown_only_as_text() {
    let read = |v: Value| serde_json::from_value::<IncludeFeatures>(v);
    assert!(read(json!(true)).is_ok());
    assert!(read(json!("shown")).is_ok());
    assert!(read(json!("all")).is_err());
}

#[test]
fn held_command_groups_match_electron() {
    let settings = HostToWorker::Settings {
        settings: json!({}),
    };
    let write = HostToWorker::Vcp {
        monitor: "m".into(),
        code: Num(16.0),
        value: Num(5.0),
    };
    let refresh = HostToWorker::RefreshMonitors {
        full_refresh: true,
        generation: Num(1.0),
        clear_cache: Maybe::Absent,
        ddcci_type: Maybe::Absent,
    };
    assert!(settings.mutates_worker_state() && settings.required_before_refresh());
    assert!(write.mutates_worker_state() && !write.required_before_refresh());
    assert!(!refresh.mutates_worker_state() && !refresh.required_before_refresh());
}

#[test]
fn unit_channels_have_no_data_and_optional_data_may_be_missing() {
    assert_eq!(
        serde_json::to_value(PageToHost::RequestMonitors).unwrap(),
        json!({ "channel": "request-monitors" })
    );
    let bare: PageToHost = serde_json::from_value(json!({ "channel": "full-refresh" })).unwrap();
    assert_eq!(bare, PageToHost::FullRefresh(None));
}

#[test]
fn command_replies_as_text() {
    let property = |v| CommandReply::Property(Maybe::Some(v)).to_wire();
    assert_eq!(property(PropertyValue::Num(Num(-1.0))), "-1");
    assert_eq!(property(PropertyValue::String("UID1".into())), "UID1");
    assert_eq!(CommandReply::Property(Maybe::Absent).to_wire(), "undefined");
    assert_eq!(CommandReply::Done.to_wire(), "true");
    assert_eq!(CommandReply::List(ObjectMap::new()).to_wire(), "{}");
}

#[test]
fn parse_int_like_javascript() {
    assert_eq!(parse_int("0x12"), Some(18));
    assert_eq!(parse_int(" 42px"), Some(42));
    assert_eq!(parse_int("-7"), Some(-7));
    assert_eq!(parse_int("x"), None);
    assert_eq!(parse_int(""), None);
}
