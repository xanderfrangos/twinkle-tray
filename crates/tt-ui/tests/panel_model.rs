//! The panel's behaviour without a window, fed with `monitors-updated`
//! payloads from the worker recordings in `fixtures/worker`. Row ids are rows
//! of `FEATURE_CHECKLIST.md`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tt_ui::model::{
    AFTER_BLUR, Block, DisplayMode, FeatureKind, FeatureRow, Icon, Message, PanelModel, SliderId,
    UpdateBar, glyph,
};

/// The last monitor list of a kind that a recorded worker session sent, as
/// the host passes it on in `monitors-updated`.
fn recorded(session: &str, kind: &str) -> Value {
    recorded_all(session, kind).pop().expect("a monitor list")
}

/// The first one.
fn first_recorded(session: &str, kind: &str) -> Value {
    recorded_all(session, kind).swap_remove(0)
}

fn recorded_all(session: &str, kind: &str) -> Vec<Value> {
    let path = format!(
        "{}/../../fixtures/worker/{session}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(path).expect("read the fixture");
    let file: Value = serde_json::from_str(&text).expect("parse the fixture");
    file["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e.get("out"))
        .filter(|out| out["type"] == kind)
        .map(|out| out["monitors"].clone())
        .collect()
}

/// Three DDC/CI monitors and a TV without a brightness control, with
/// capabilities read (contrast, volume, power and inputs reported).
fn real() -> Value {
    recorded("real-startup-accurate", "monitorsEnriched")
}

const GIGABYTE: &str = "5&7a9822e&1&UID4353";
const LG: &str = "5&7a9822e&1&UID4355";
const DELL: &str = "5&7a9822e&1&UID4641";
const TV: &str = "5&7a9822e&1&UID4352";

fn settings() -> Value {
    json!({
        "isWin11": true,
        "enableSunValley": true,
        "theme": "default",
        "updateInterval": 500,
        "scrollFlyoutAmount": 2,
        "sleepAction": "ps",
        "ddcPowerOffValue": 5,
        "linkedLevelsActive": false,
        "remaps": {},
        "names": {},
        "hideDisplays": {},
        "monitorFeatures": {},
        "monitorFeaturesSettings": {},
        "hdrDisplays": {},
        "sdrAsMainSliderDisplays": {},
        "gammaAsMainSliderDisplays": {},
    })
}

struct Rig {
    model: PanelModel,
    t0: Instant,
}

impl Rig {
    fn new(monitors: Value, settings: Value) -> Self {
        let t0 = Instant::now();
        let mut model = PanelModel::new();
        model.host_event("settings-updated", &settings, t0);
        model.host_event("sliders-locked", &json!(false), t0);
        model.host_event("monitors-updated", &monitors, t0);
        model.host_event("tray-clicked", &Value::Null, t0);
        Self { model, t0 }
    }

    fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    fn event(&mut self, channel: &str, data: Value, ms: u64) {
        let now = self.at(ms);
        self.model.host_event(channel, &data, now);
    }
}

fn channels(messages: &[Message]) -> Vec<&str> {
    messages.iter().map(|m| m.channel.as_str()).collect()
}

fn names(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .map(|b| match b {
            Block::Simple { name, .. } | Block::Extended { name, .. } => name.name.clone(),
            Block::Message { text, .. } => format!("message: {text}"),
        })
        .collect()
}

fn brightness(model: &PanelModel, key: &str) -> Value {
    model.monitors()[key]["brightness"].clone()
}

#[test]
fn startup_asks_for_everything() {
    let model = PanelModel::new();
    let sent = model.startup_messages();
    assert_eq!(
        channels(&sent),
        [
            "request-settings",
            "request-colors",
            "get-sliders-locked",
            "request-monitors",
            "request-localization"
        ]
    );
    assert!(sent.iter().all(|m| m.data.is_null() && m.delay.is_zero()));
}

#[test]
fn starts_locked_then_empty_states() {
    // W2, C52
    let mut model = PanelModel::new();
    assert_eq!(
        model.blocks(),
        [Block::Message {
            text: "Detecting displays…".into(),
            centered: true
        }]
    );
    // C53
    model.host_event("sliders-locked", &json!(false), Instant::now());
    match &model.blocks()[0] {
        Block::Message { text, centered } => {
            assert!(text.starts_with("No compatible displays found."));
            assert!(!centered);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn real_displays_get_one_simple_slider_each() {
    let rig = Rig::new(real(), settings());
    // C4: the TV has no brightness control
    assert_eq!(rig.model.num_monitors(), 3);
    let blocks = rig.model.blocks();
    // C6: no order, so as received
    assert_eq!(names(&blocks), ["AORUS FO27Q2", "LG HDR 4K", "DELL U2415"]);
    match &blocks[0] {
        Block::Simple { name, slider } => {
            assert_eq!(name.icon, glyph::MONITOR);
            assert_eq!(name.power, None);
            assert_eq!(slider.id, SliderId::Brightness(GIGABYTE.into()));
            assert_eq!(slider.level, 41.0);
            assert_eq!(slider.shown(), "41");
        }
        other => panic!("{other:?}"),
    }
    // C27, C49
    let bar = rig.model.titlebar();
    assert_eq!(bar.title, "Adjust Brightness");
    assert_eq!(bar.link, Some(false));
    assert_eq!(bar.turn_off.as_deref(), Some("Turn off displays"));
    assert_eq!(bar.settings, "Settings");
    assert_eq!(rig.model.update_bar(), None);
}

#[test]
fn order_names_and_hidden_displays() {
    let mut monitors = real();
    monitors[DELL]["order"] = json!(0);
    monitors[LG]["order"] = json!(1);
    let mut s = settings();
    s["names"] = json!({ monitors[GIGABYTE]["id"].as_str().unwrap(): "Left" });
    s["hideDisplays"] = json!({ LG: true });
    let rig = Rig::new(monitors, s);
    // C6, C7, C8
    assert_eq!(names(&rig.model.blocks()), ["DELL U2415", "Left"]);
    assert_eq!(rig.model.num_monitors(), 2);
}

#[test]
fn brightness_goes_in_a_trailing_batch() {
    let mut rig = Rig::new(real(), settings());
    let id = SliderId::Brightness(GIGABYTE.into());
    // C18: pause-updates at once
    let sent = rig.model.set_slider(&id, 60.0, rig.at(10));
    assert_eq!(channels(&sent), ["pause-updates"]);
    assert_eq!(brightness(&rig.model, GIGABYTE), json!(60));
    // C21: nothing before 333 ms; C20: the timer restarts on each change
    assert!(rig.model.flush(rig.at(300)).is_empty());
    assert_eq!(
        rig.model.next_flush(rig.at(300)),
        Some(Duration::from_millis(533))
    );
    rig.model.set_slider(&id, 62.0, rig.at(400));
    assert!(rig.model.flush(rig.at(850)).is_empty());
    let sent = rig.model.flush(rig.at(900));
    // C19: only the display that changed, by id
    assert_eq!(
        sent,
        [Message {
            channel: "update-brightness".into(),
            data: json!({ "index": "\\\\?\\DISPLAY#GBT2729#5&7a9822e&1&UID4353", "level": 62 }),
            delay: Duration::ZERO,
        }]
    );
    assert!(rig.model.flush(rig.at(2000)).is_empty());
    assert_eq!(rig.model.next_flush(rig.at(2000)), None);
}

#[test]
fn brightness_waits_while_hidden() {
    let mut rig = Rig::new(real(), settings());
    rig.event("panelBlur", Value::Null, 0);
    let id = SliderId::Brightness(DELL.into());
    rig.model.set_slider(&id, 10.0, rig.at(400));
    // C22
    assert_eq!(rig.model.next_flush(rig.at(400)), None);
    assert!(rig.model.flush(rig.at(2000)).is_empty());
    rig.model.set_visible(true);
    let sent = rig.model.flush(rig.at(2000));
    assert_eq!(channels(&sent), ["update-brightness"]);
    assert_eq!(sent[0].data["level"], json!(10));
}

#[test]
fn a_slider_in_use_ignores_old_data() {
    let mut rig = Rig::new(real(), settings());
    let id = SliderId::Brightness(GIGABYTE.into());
    rig.model.set_slider(&id, 80.0, rig.at(1000));
    // C24: the host's data is behind the user
    rig.event("monitors-updated", real(), 1500);
    assert_eq!(rig.model.slider_level(&id), Some(80.0));
    rig.event("monitors-updated", real(), 2100);
    assert_eq!(rig.model.slider_level(&id), Some(41.0));
}

#[test]
fn levels_are_linked() {
    let mut s = settings();
    s["hideDisplays"] = json!({ LG: true });
    let mut rig = Rig::new(real(), s);
    let sent = rig.model.toggle_link();
    // C28
    assert_eq!(
        sent,
        [Message {
            channel: "send-settings".into(),
            data: json!({ "newSettings": { "linkedLevelsActive": true }, "sendUpdate": true }),
            delay: Duration::ZERO,
        }]
    );
    // C29: one slider showing the last display that has one
    let blocks = rig.model.blocks();
    assert_eq!(names(&blocks), ["All Displays"]);
    match &blocks[0] {
        Block::Simple { slider, name } => {
            assert_eq!(slider.id, SliderId::Linked);
            assert_eq!(slider.level, 27.0);
            assert_eq!(name.power, None);
        }
        other => panic!("{other:?}"),
    }
    rig.model.set_slider(&SliderId::Linked, 55.0, rig.at(10));
    // Fix (checklist C29): the hidden LG stays put; the TV can't be adjusted
    for key in [GIGABYTE, DELL, TV] {
        assert_eq!(brightness(&rig.model, key), json!(55));
    }
    assert_eq!(brightness(&rig.model, LG), json!(24));
    let sent = rig.model.flush(rig.at(1000));
    let ids: Vec<_> = sent
        .iter()
        .map(|m| m.data["index"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|id| !id.contains("GSM81CD")));
    // Linked follows the host's settings
    rig.event("settings-updated", settings(), 1100);
    assert!(!rig.model.linked());
}

fn with_features() -> Value {
    let mut s = settings();
    s["monitorFeatures"] = json!({
        "GBT2729": { "0x12": true, "0x62": true, "0x60": true, "0xD6": true },
    });
    s
}

#[test]
fn feature_rows_use_the_extended_layout_for_all() {
    let rig = Rig::new(real(), with_features());
    let blocks = rig.model.blocks();
    // C12: one display with contrast on moves every display
    assert!(blocks.iter().all(|b| matches!(b, Block::Extended { .. })));
    let Block::Extended { name, rows } = &blocks[0] else {
        unreachable!()
    };
    // C44, C45: the display is on
    assert_eq!(name.power.as_ref().unwrap().label, "Power off");
    let kinds: Vec<_> = rows
        .iter()
        .map(|r| match r {
            FeatureRow::Slider { kind, .. } => format!("{kind:?}"),
            FeatureRow::Inputs { .. } => "Inputs".into(),
        })
        .collect();
    // C11, C31: brightness, then the features in the worker's order
    assert_eq!(kinds, ["Brightness", "Contrast", "Inputs", "Volume"]);
    match &rows[1] {
        FeatureRow::Slider { icon, slider, .. } => {
            assert_eq!(*icon, Icon::Glyph(glyph::CONTRAST.into()));
            assert_eq!(slider.level, 56.0);
            assert_eq!(slider.label, "AORUS FO27Q2: Contrast");
        }
        other => panic!("{other:?}"),
    }
    // C34: DisplayPort-1 is current
    match &rows[2] {
        FeatureRow::Inputs { options, .. } => {
            let labels: Vec<_> = options
                .iter()
                .map(|o| (o.label.as_str(), o.current))
                .collect();
            assert_eq!(
                labels,
                [
                    ("DisplayPort-1", true),
                    ("DisplayPort-2", false),
                    ("HDMI-1", false),
                    ("HDMI-2", false)
                ]
            );
        }
        other => panic!("{other:?}"),
    }
    // Another display: only brightness
    let Block::Extended { rows, .. } = &blocks[1] else {
        unreachable!()
    };
    assert_eq!(rows.len(), 1);
}

#[test]
fn feature_changes_are_sent_at_once() {
    let mut s = with_features();
    s["monitorFeaturesSettings"] = json!({ "GBT2729": { "0x12": { "min": 10, "max": 90 } } });
    let mut rig = Rig::new(real(), s);
    let id = "\\\\?\\DISPLAY#GBT2729#5&7a9822e&1&UID4353";
    // C32: percent of the Min/Max range, as a raw value
    let sent = rig.model.set_slider(
        &SliderId::Feature(GIGABYTE.into(), "0x12".into()),
        50.0,
        rig.at(5),
    );
    assert_eq!(
        sent[0].data,
        json!({ "monitor": id, "code": 18, "value": 50, "raw": true })
    );
    let sent = rig.model.set_slider(
        &SliderId::Feature(GIGABYTE.into(), "0x12".into()),
        100.0,
        rig.at(6),
    );
    assert_eq!(sent[0].data["value"], json!(90));
    // C33
    let sent = rig.model.set_slider(
        &SliderId::Feature(GIGABYTE.into(), "0x62".into()),
        30.0,
        rig.at(7),
    );
    assert_eq!(channels(&sent), ["set-volume"]);
    assert_eq!(sent[0].data, json!({ "monitor": id, "value": 30 }));
    // C34
    let sent = rig.model.select_input(GIGABYTE, &json!(17), rig.at(8));
    assert_eq!(
        sent[0].data,
        json!({ "monitor": id, "code": 96, "value": 17, "raw": false })
    );
    let Block::Extended { rows, .. } = &rig.model.blocks()[0] else {
        unreachable!()
    };
    let FeatureRow::Inputs { options, .. } = &rows[2] else {
        unreachable!()
    };
    assert!(options[2].current && !options[0].current);
    // C38: nothing while hidden
    rig.model.set_visible(false);
    let sent = rig.model.set_slider(
        &SliderId::Feature(GIGABYTE.into(), "0x12".into()),
        20.0,
        rig.at(9),
    );
    assert!(sent.is_empty());
    assert!(
        rig.model
            .select_input(GIGABYTE, &json!(15), rig.at(9))
            .is_empty()
    );
}

#[test]
fn feature_sliders_follow_data_unless_in_use() {
    let mut rig = Rig::new(real(), with_features());
    let contrast = SliderId::Feature(GIGABYTE.into(), "0x12".into());
    let volume = SliderId::Feature(GIGABYTE.into(), "0x62".into());
    rig.model.set_slider(&contrast, 70.0, rig.at(1000));
    let mut newer = real();
    newer[GIGABYTE]["features"]["0x12"] = json!([60, 100]);
    newer[GIGABYTE]["features"]["0x62"] = json!([40, 100]);
    // C37
    rig.event("monitors-updated", newer.clone(), 1500);
    assert_eq!(rig.model.slider_level(&contrast), Some(70.0));
    assert_eq!(rig.model.slider_level(&volume), Some(40.0));
    newer[GIGABYTE]["features"]["0x12"] = json!([61, 100]);
    rig.event("monitors-updated", newer, 2100);
    assert_eq!(rig.model.slider_level(&contrast), Some(61.0));
}

#[test]
fn power_button() {
    let mut rig = Rig::new(real(), with_features());
    // C46
    let sent = rig.model.toggle_power(GIGABYTE);
    assert_eq!(
        sent,
        [Message {
            channel: "sleep-display".into(),
            data: json!("\\\\?\\DISPLAY#GBT2729#5&7a9822e&1&UID4353"),
            delay: Duration::ZERO,
        }]
    );
    // C47: the stored state flips to ddcPowerOffValue, so the label does
    assert_eq!(
        rig.model.monitors()[GIGABYTE]["features"]["0xD6"][0],
        json!(5)
    );
    let Block::Extended { name, .. } = &rig.model.blocks()[0] else {
        unreachable!()
    };
    assert_eq!(name.power.as_ref().unwrap().label, "Power on");
    rig.model.toggle_power(GIGABYTE);
    assert_eq!(
        rig.model.monitors()[GIGABYTE]["features"]["0xD6"][0],
        json!(1)
    );
}

#[test]
fn power_button_without_a_reported_value_does_not_break_the_panel() {
    // C48 (fixed): custom settings, but the display doesn't report 0xD6
    let mut monitors = real();
    monitors[GIGABYTE]["features"]
        .as_object_mut()
        .unwrap()
        .remove("0xD6");
    let mut s = settings();
    s["monitorFeatures"] = json!({ "GBT2729": { "0xD6": true } });
    s["monitorFeaturesSettings"] = json!({ "GBT2729": { "0xD6": { "min": 0 } } });
    let mut rig = Rig::new(monitors, s);
    match &rig.model.blocks()[0] {
        Block::Simple { name, .. } => assert_eq!(name.power.as_ref().unwrap().label, "Power off"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        channels(&rig.model.toggle_power(GIGABYTE)),
        ["sleep-display"]
    );
}

#[test]
fn unknown_input_codes_show_their_number() {
    // C35 (fixed)
    let mut monitors = real();
    monitors[GIGABYTE]["features"]["0x60"] = json!([15, [15, 27]]);
    let rig = Rig::new(monitors, with_features());
    let Block::Extended { rows, .. } = &rig.model.blocks()[0] else {
        unreachable!()
    };
    let FeatureRow::Inputs { options, .. } = &rows[2] else {
        unreachable!()
    };
    assert_eq!(options[1].label, "27");
}

#[test]
fn custom_feature_icons() {
    let mut monitors = real();
    monitors[GIGABYTE]["features"]["0xE0"] = json!([20, 40]);
    monitors[GIGABYTE]["features"]["0xE1"] = json!([1, 100]);
    let mut s = settings();
    s["monitorFeatures"] = json!({ "GBT2729": { "0xE0": true, "0xE1": true } });
    s["monitorFeaturesSettings"] = json!({ "GBT2729": {
        "0xE0": { "iconType": "windows", "icon": "e7f4" },
        "0xE1": { "iconType": "text", "iconText": "Hz" },
    } });
    let mut rig = Rig::new(monitors, s);
    let Block::Extended { rows, .. } = &rig.model.blocks()[0] else {
        unreachable!()
    };
    // C36
    let icons: Vec<_> = rows[1..]
        .iter()
        .map(|r| match r {
            FeatureRow::Slider { icon, slider, kind } => {
                assert_eq!(*kind, FeatureKind::Custom);
                (icon.clone(), slider.level)
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        icons,
        [
            (Icon::Glyph("\u{e7f4}".into()), 50.0),
            (Icon::Text("Hz".into()), 1.0)
        ]
    );
    let sent = rig.model.set_slider(
        &SliderId::Feature(GIGABYTE.into(), "0xE0".into()),
        25.0,
        rig.at(1),
    );
    assert_eq!(sent[0].data["code"], json!(0xE0));
    assert_eq!(sent[0].data["value"], json!(10));
}

#[test]
fn hdr_display_gets_an_sdr_slider() {
    let monitors = first_recorded("fake-hdr", "refreshMonitors");
    let first = "4&1&0&UID1";
    let second = "4&1&0&UID2";
    let mut rig = Rig::new(monitors.clone(), settings());
    let blocks = rig.model.blocks();
    // Fix (checklist C13): every display goes extended, not only the HDR
    // display and those after it
    assert!(matches!(blocks[0], Block::Extended { .. }));
    let Block::Extended { rows, .. } = &blocks[1] else {
        panic!("{blocks:?}")
    };
    // C40
    match rows.last().unwrap() {
        FeatureRow::Slider { kind, icon, slider } => {
            assert_eq!(*kind, FeatureKind::Sdr);
            assert_eq!(*icon, Icon::Text("SDR".into()));
            assert_eq!(slider.level, 30.0);
        }
        other => panic!("{other:?}"),
    }
    // C41: sent at once, even while hidden
    rig.model.set_visible(false);
    let sent = rig
        .model
        .set_slider(&SliderId::Sdr(second.into()), 45.6, rig.at(1));
    assert_eq!(
        sent[0],
        Message {
            channel: "set-sdr-brightness".into(),
            data: json!({ "monitor": "\\\\?\\DISPLAY#FAK0002#4&1&0&UID2", "value": 45 }),
            delay: Duration::ZERO,
        }
    );
    // Fix (checklist C42): later data moves it, but not within a second of
    // the user moving it
    let mut newer = monitors;
    newer[second]["sdrLevel"] = json!(70);
    rig.event("monitors-updated", newer.clone(), 500);
    assert_eq!(
        rig.model.slider_level(&SliderId::Sdr(second.into())),
        Some(45.6)
    );
    newer[second]["sdrLevel"] = json!(71);
    rig.event("monitors-updated", newer, 5000);
    assert_eq!(
        rig.model.slider_level(&SliderId::Sdr(second.into())),
        Some(71.0)
    );
    assert!(
        rig.model
            .slider_level(&SliderId::Sdr(first.into()))
            .is_some()
    );
}

#[test]
fn hdr_only_display_shows_just_the_sdr_row() {
    // C43
    let mut monitors = recorded("fake-hdr", "refreshMonitors");
    let key = "4&1&0&UID2";
    monitors[key]["type"] = json!("none");
    let rig = Rig::new(monitors, settings());
    let Block::Extended { rows, name } = &rig.model.blocks()[1] else {
        panic!()
    };
    assert_eq!(name.icon, glyph::MONITOR);
    assert_eq!(rows.len(), 1);
    assert!(matches!(
        rows[0],
        FeatureRow::Slider {
            kind: FeatureKind::Sdr,
            ..
        }
    ));
    // O17: the Windows 11 overlay finds no brightness slider there
    assert!(rig.model.blocks()[1].brightness().is_none());
    assert!(rig.model.blocks()[1].first_slider().is_some());
}

#[test]
fn laptop_panel_icon() {
    let rig = Rig::new(first_recorded("fake-laptop", "refreshMonitors"), settings());
    let blocks = rig.model.blocks();
    let Block::Simple { name, .. } = &blocks[0] else {
        panic!("{blocks:?}")
    };
    // C9
    assert_eq!(name.icon, glyph::LAPTOP);
    assert_eq!(name.name, "Display 1");
}

#[test]
fn gamma_slider_display() {
    let mut s = settings();
    s["gammaAsMainSliderDisplays"] = json!({ TV: true });
    let mut monitors = real();
    monitors[TV]["gammaBrightness"] = json!(100);
    let rig = Rig::new(monitors, s);
    assert_eq!(rig.model.num_monitors(), 4);
    assert!(names(&rig.model.blocks()).contains(&"LG TV SSCR2".to_owned()));
}

#[test]
fn update_banner() {
    let mut rig = Rig::new(real(), settings());
    let version = json!({
        "version": "v1.17.0",
        "downloadURL": "https://example.invalid/setup.exe",
        "filesize": 1000,
        "changelog": "",
        "show": true,
        "error": false,
    });
    rig.event("latest-version", version.clone(), 0);
    // C58 (fixed): with the space
    assert_eq!(
        rig.model.update_bar(),
        Some(UpdateBar::Available {
            text: "New version available (v1.17.0)".into(),
            install: "Install".into(),
            dismiss: "Dismiss".into(),
        })
    );
    // C59
    let sent = rig.model.install_update();
    assert_eq!(channels(&sent), ["get-update", "clear-update"]);
    assert_eq!(sent[0].data, version);
    assert_eq!(sent[1].data, json!("v1.17.0"));
    // C60
    assert_eq!(rig.model.dismiss_update()[0].data, json!("v1.17.0"));
    // C61
    let mut downloading = version;
    downloading["show"] = json!(false);
    downloading["downloading"] = json!(true);
    rig.event("latest-version", downloading, 0);
    rig.event("updateProgress", json!(42), 0);
    assert_eq!(
        rig.model.update_bar(),
        Some(UpdateBar::Downloading { progress: 42.0 })
    );
}

#[test]
fn title_bar_buttons() {
    let mut rig = Rig::new(real(), settings());
    // C50
    let sent = rig.model.turn_off_displays();
    assert_eq!(channels(&sent), ["blur-panel", "sleep-displays"]);
    assert_eq!(sent[1].delay, AFTER_BLUR);
    assert!(!rig.model.visible());
    // C51
    let sent = rig.model.open_settings();
    assert_eq!(channels(&sent), ["blur-panel", "open-settings"]);
    assert_eq!(sent[1].delay, Duration::from_millis(111));
    // K13
    assert_eq!(channels(&rig.model.escape()), ["blur-panel"]);
    // C49
    let mut s = settings();
    s["sleepAction"] = json!("none");
    rig.event("settings-updated", s, 0);
    assert_eq!(rig.model.titlebar().turn_off, None);
}

#[test]
fn number_box() {
    let mut rig = Rig::new(real(), settings());
    let id = SliderId::Brightness(LG.into());
    // K8 (fixed): an empty box is ignored
    assert!(rig.model.type_level(&id, "", rig.at(1)).is_empty());
    assert!(rig.model.type_level(&id, "abc", rig.at(1)).is_empty());
    assert_eq!(brightness(&rig.model, LG), json!(24));
    // K7: kept within 0 to 100
    assert_eq!(
        channels(&rig.model.type_level(&id, "150", rig.at(2))),
        ["pause-updates"]
    );
    assert_eq!(brightness(&rig.model, LG), json!(100));
    rig.model.type_level(&id, "7", rig.at(3));
    assert_eq!(rig.model.slider_level(&id), Some(7.0));
}

#[test]
fn the_lock_stops_every_input() {
    let mut rig = Rig::new(real(), settings());
    rig.event("sliders-locked", json!(true), 0);
    assert!(rig.model.sliders_locked());
    // Fix (checklist C55): the wheel, keys and number box moved the slider
    let id = SliderId::Brightness(LG.into());
    assert!(rig.model.set_slider(&id, 30.0, rig.at(1)).is_empty());
    assert!(rig.model.type_level(&id, "30", rig.at(1)).is_empty());
    assert_eq!(brightness(&rig.model, LG), json!(24));
    assert!(rig.model.toggle_power(LG).is_empty());
    assert!(rig.model.select_input(LG, &json!(15), rig.at(1)).is_empty());
    rig.event("sliders-locked", json!(false), 2);
    assert_eq!(
        channels(&rig.model.set_slider(&id, 30.0, rig.at(3))),
        ["pause-updates"]
    );
}

#[test]
fn remap_change_resends_while_visible() {
    let mut rig = Rig::new(real(), settings());
    let mut s = settings();
    s["remaps"] = json!({ "DELL U2415": { "min": 10, "max": 90 } });
    rig.event("settings-updated", s.clone(), 1000);
    // C25
    let sent = rig.model.flush(rig.at(1600));
    assert_eq!(channels(&sent), ["update-brightness"]);
    assert_eq!(sent[0].data["level"], json!(27));
    // Fix (checklist C25): the re-send goes while hidden too; it was lost
    rig.model.set_visible(false);
    s["remaps"] = json!({ "DELL U2415": { "min": 20, "max": 90 } });
    rig.event("settings-updated", s, 2000);
    assert_eq!(
        channels(&rig.model.flush(rig.at(2600))),
        ["update-brightness"]
    );
    rig.model.set_visible(true);
    assert!(rig.model.flush(rig.at(5000)).is_empty());
}

#[test]
fn theme_translations_and_mode_from_events() {
    let mut rig = Rig::new(real(), settings());
    rig.event(
        "theme-settings",
        json!({
            "AppsUseLightTheme": 1, "SystemUsesLightTheme": 1, "EnableTransparency": 1,
            "ColorPrevalence": 0, "UseAcrylic": true,
        }),
        0,
    );
    rig.event(
        "update-colors",
        json!({ "accent": { "hex": "#0078d4" }, "accentDark1": { "hex": "#005a9e" } }),
        0,
    );
    let theme = rig.model.theme();
    assert!(!theme.dark && theme.windows11 && theme.transparency);
    assert_eq!(theme.accent.dark1, 0x005a9e);
    rig.event(
        "localization-updated",
        json!({ "desired": { "PANEL_TITLE": "Helligkeit anpassen" }, "default": {} }),
        0,
    );
    assert_eq!(rig.model.titlebar().title, "Helligkeit anpassen");
    assert_eq!(rig.model.titlebar().settings, "Settings");
    rig.event("display-mode", json!("overlay"), 0);
    assert_eq!(rig.model.mode(), DisplayMode::Overlay);
    rig.event("display-mode", json!("normal"), 0);
    assert_eq!(rig.model.mode(), DisplayMode::Normal);
}

#[test]
fn wheel_amount() {
    let mut rig = Rig::new(real(), settings());
    assert_eq!(rig.model.scroll_amount(), 2.0);
    let mut s = settings();
    s.as_object_mut().unwrap().remove("scrollFlyoutAmount");
    rig.event("settings-updated", s, 0);
    // K1
    assert_eq!(rig.model.scroll_amount(), 1.0);
}
