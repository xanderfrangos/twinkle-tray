//! Every message in `fixtures/protocol-messages.json` must read into its
//! Rust type and write back as the same JSON. Regenerate the fixtures with
//! `node fixtures/generate.cjs`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tt_protocol::{
    ClientCommand, HOST_TO_PAGE_CHANNELS, HostToPage, HostToWorker, PAGE_TO_HOST_CHANNELS,
    PageToHost, WorkerToHost,
};

fn fixture(name: &str) -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let file: Value = serde_json::from_str(&text).unwrap();
    file["cases"].as_array().unwrap().clone()
}

fn round_trip<T: Serialize + DeserializeOwned>(name: &str, message: &Value) -> T {
    let parsed: T = serde_json::from_value(message.clone())
        .unwrap_or_else(|e| panic!("{name}: doesn't read: {e}\n{message:#}"));
    let written = serde_json::to_value(&parsed).unwrap();
    assert_eq!(&written, message, "{name}: written differently");
    parsed
}

#[test]
fn every_message_round_trips() {
    let cases = fixture("protocol-messages");
    let mut seen = BTreeSet::new();
    for case in &cases {
        let kind = case["kind"].as_str().unwrap();
        let name = format!("{kind}: {}", case["name"].as_str().unwrap());
        let message = &case["message"];
        match kind {
            "hostToWorker" => {
                let m: HostToWorker = round_trip(&name, message);
                assert_eq!(m.type_name(), message["type"].as_str().unwrap(), "{name}");
            }
            "workerToHost" => {
                round_trip::<WorkerToHost>(&name, message);
            }
            "command" => {
                round_trip::<ClientCommand>(&name, message);
            }
            "pageToHost" => {
                round_trip::<PageToHost>(&name, message);
                seen.insert((
                    "pageToHost",
                    message["channel"].as_str().unwrap().to_owned(),
                ));
            }
            "hostToPage" => {
                round_trip::<HostToPage>(&name, message);
                seen.insert((
                    "hostToPage",
                    message["channel"].as_str().unwrap().to_owned(),
                ));
            }
            other => panic!("unknown kind {other}"),
        }
    }
    // Every channel has at least one example
    for channel in PAGE_TO_HOST_CHANNELS {
        assert!(
            seen.contains(&("pageToHost", channel.to_owned())),
            "no example for page → host {channel}"
        );
    }
    for channel in HOST_TO_PAGE_CHANNELS {
        assert!(
            seen.contains(&("hostToPage", channel.to_owned())),
            "no example for host → page {channel}"
        );
    }
}

#[test]
fn channel_lists_match_the_sources() {
    for case in fixture("protocol-channels") {
        let found: BTreeSet<&str> = case["channels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap())
            .collect();
        let ours: BTreeSet<&str> = match case["direction"].as_str().unwrap() {
            "pageToHost" => PAGE_TO_HOST_CHANNELS.into_iter().collect(),
            "hostToPage" => HOST_TO_PAGE_CHANNELS.into_iter().collect(),
            other => panic!("unknown direction {other}"),
        };
        assert_eq!(
            ours, found,
            "{} channels differ from the sources",
            case["direction"]
        );
    }
}
