//! The worker with Apple Studio Displays attached, which no recording has.
//! A fake answers the Studio Display calls as the real backend does (see
//! hardware.rs), with tt-studio-display's maths, and everything else as a
//! machine with no other display. The tests check the calls the worker
//! makes, in the order `Monitors.js` makes them, and what it reports.

use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use tt_monitors::{Hardware, HwError, HwResult, Options, VirtualClock, Worker};
use tt_studio_display as sd;

struct FakeDisplay {
    serial: &'static str,
    product: u16,
    nits: u16,
}

#[derive(Default)]
struct State {
    displays: Vec<FakeDisplay>,
    /// `extractDisplayConfig` entries.
    win32: Vec<Value>,
    /// `module.function` names, or `module.function@serial`, that throw on
    /// their next matching call.
    failing: Vec<&'static str>,
    calls: Vec<(String, Vec<Value>)>,
    sent: Vec<Value>,
    logs: Vec<String>,
}

type Shared = Rc<RefCell<State>>;

struct Fake(Shared);

fn display_json(d: &FakeDisplay) -> Value {
    json!({
        "serialNumber": d.serial,
        "productId": d.product,
        "modelName": sd::model_name(d.product),
    })
}

impl State {
    fn display(&mut self, args: &[Option<Value>]) -> Result<&mut FakeDisplay, HwError> {
        let serial = args.first().cloned().flatten();
        self.displays
            .iter_mut()
            .find(|d| serial.as_ref().and_then(Value::as_str) == Some(d.serial))
            .ok_or_else(|| HwError::new("Studio Display not found"))
    }
}

impl Hardware for Fake {
    fn call(&mut self, module: &str, function: &str, args: &[Option<Value>]) -> HwResult {
        let mut s = self.0.borrow_mut();
        let name = format!("{module}.{function}");
        s.calls.push((
            name.clone(),
            args.iter()
                .map(|a| a.clone().unwrap_or(json!({ "$js": "undefined" })))
                .collect(),
        ));
        let serial = args.first().cloned().flatten();
        let with_serial = format!(
            "{name}@{}",
            serial.as_ref().and_then(Value::as_str).unwrap_or("")
        );
        if let Some(i) = s
            .failing
            .iter()
            .position(|f| *f == name || *f == with_serial)
        {
            s.failing.remove(i);
            return Err(HwError::new(format!("{name} failed")));
        }
        let number = |i: usize| args.get(i).cloned().flatten().and_then(|v| v.as_f64());
        match name.as_str() {
            "wmi-bridge.getMonitors" => Ok(Some(json!({ "failed": true }))),
            "wmi-bridge.getBrightness" => Ok(Some(json!({ "failed": true, "unsupported": true }))),
            "win32-displayconfig.extractDisplayConfig" => Ok(Some(Value::Array(s.win32.clone()))),
            "@hensm/ddcci.getAllMonitors" => Ok(Some(json!([]))),
            "@hensm/ddcci._setLogLevel" | "@hensm/ddcci._refresh" => Ok(None),
            "windows-hdr.getDisplays" => Ok(Some(json!([]))),
            "studio-display-control.getDisplays" => Ok(Some(Value::Array(
                s.displays.iter().map(display_json).collect(),
            ))),
            "studio-display-control.Display.getBrightness" => {
                let nits = s.display(args)?.nits;
                Ok(Some(json!(sd::nits_to_percent(f64::from(nits)))))
            }
            "studio-display-control.Display.setBrightness" => {
                let percent = number(1).ok_or_else(|| HwError::new("Invalid arguments"))?;
                let nits = sd::module_nits(percent).map_err(|e| HwError::new(e.to_string()))?;
                s.display(args)?.nits = nits;
                Ok(None)
            }
            _ => Err(HwError::new(format!("{name} is not faked"))),
        }
    }
}

const MODULE_SERIAL: &str = "F0XDR1";
const NEW_SERIAL: &str = "F2026B";
const MODULE_KEY: &str = "APLSTD-F0XDR1-NUM0";
const NEW_KEY: &str = "APLSTD-F2026B-NUM1";
/// The JavaScript's id, with its doubled `\\?\` prefix.
const MODULE_ID: &str = r"\\?\\\?\DISPLAY#APPAE3A#APLSTD-F0XDR1-NUM0";
const NEW_ID: &str = r"\\?\\\?\DISPLAY#APPAE3A#APLSTD-F2026B-NUM1";

/// A Studio Display XDR at 50%, and a 2026 Studio Display at 20246
/// (33.3% as read).
fn two_displays() -> State {
    State {
        displays: vec![
            FakeDisplay {
                serial: MODULE_SERIAL,
                product: 0x1116,
                nits: 30200,
            },
            FakeDisplay {
                serial: NEW_SERIAL,
                product: 0x1118,
                nits: 20246,
            },
        ],
        ..State::default()
    }
}

fn settings(extra: Value) -> Value {
    let mut settings = json!({
        "order": [], "remaps": {}, "names": {}, "monitorFeatures": {},
        "monitorFeaturesSettings": {}, "userDDCBrightnessVCPs": {}, "disableDDCDisplays": {},
        "hideDisplays": {}, "gammaAsMainSliderDisplays": {}, "extendMinimumDisplays": {},
        "sdrAsMainSliderDisplays": {}, "preferredDDCCIMethod": "fast",
        "getDDCBrightnessUpdates": false, "disableHighLevel": false, "disableHDR": false,
        "disableWin32": false, "disableWMI": false, "disableWMIC": false,
        "disableAppleStudio": false, "hideClosedLid": false,
        "useSoftwareBrightnessFallback": false, "checkVCPWaitMS": 20
    });
    for (k, v) in extra.as_object().unwrap() {
        settings[k] = v.clone();
    }
    json!({ "type": "settings", "settings": settings })
}

/// A worker that has had the host's start-up messages and a full refresh.
fn started(state: State, extra_settings: Value) -> (Worker<Fake, VirtualClock>, Shared) {
    let shared = Rc::new(RefCell::new(state));
    let (sent, logs) = (shared.clone(), shared.clone());
    let mut worker = Worker::new(
        Fake(shared.clone()),
        VirtualClock::default(),
        &Options::from_args(&["--isdev=false"]),
        Box::new(move |m| sent.borrow_mut().sent.push(m)),
        Box::new(move |line| logs.borrow_mut().logs.push(line.to_owned())),
    );
    for message in [
        settings(extra_settings),
        json!({ "type": "ddcBrightnessVCPs", "ddcBrightnessVCPs": {} }),
        json!({ "type": "wmi-bridge-ok", "value": true }),
        json!({ "type": "localization", "localization": { "GENERIC_DISPLAY_SINGLE": "Display" } }),
        json!({ "type": "refreshMonitors", "fullRefresh": true, "generation": 1 }),
    ] {
        worker.handle_message(&message);
    }
    (worker, shared)
}

/// The Studio Display calls made so far, then forgotten.
fn studio_calls(shared: &Shared) -> Vec<(String, Vec<Value>)> {
    let calls = std::mem::take(&mut shared.borrow_mut().calls);
    calls
        .into_iter()
        .filter(|(name, _)| name.starts_with("studio-display-control."))
        .collect()
}

fn call(name: &str, args: Value) -> (String, Vec<Value>) {
    (name.to_owned(), args.as_array().unwrap().clone())
}

fn last_sent(shared: &Shared, kind: &str) -> Value {
    shared
        .borrow()
        .sent
        .iter()
        .rev()
        .find(|m| m["type"] == kind)
        .cloned()
        .unwrap_or_else(|| panic!("no {kind} message"))
}

fn list_calls() -> Vec<(String, Vec<Value>)> {
    vec![call("studio-display-control.getDisplays", json!([]))]
}

fn read_calls() -> Vec<(String, Vec<Value>)> {
    vec![
        call(
            "studio-display-control.Display.getBrightness",
            json!([MODULE_SERIAL]),
        ),
        call(
            "studio-display-control.Display.getBrightness",
            json!([NEW_SERIAL]),
        ),
    ]
}

#[test]
fn finds_both_displays_twice_per_scan_and_reports_them() {
    let (mut worker, shared) = started(two_displays(), json!({}));

    // getAllMonitors lists them before DDC/CI and again after (:836, :923)
    let scan: Vec<_> = [list_calls(), read_calls()].concat();
    assert_eq!(studio_calls(&shared), [scan.clone(), scan].concat());

    let monitors = last_sent(&shared, "refreshMonitors")["monitors"].clone();
    assert_eq!(
        monitors.as_object().unwrap().keys().collect::<Vec<_>>(),
        [MODULE_KEY, NEW_KEY]
    );
    let xdr = &monitors[MODULE_KEY];
    assert_eq!(xdr["type"], "studio-display");
    assert_eq!(xdr["name"], "Apple Studio Display XDR");
    assert_eq!(xdr["key"], MODULE_KEY);
    assert_eq!(xdr["id"], MODULE_ID);
    assert_eq!(xdr["hwid"], json!([r"\\?\DISPLAY", "APPAE3A", MODULE_KEY]));
    assert_eq!(xdr["serial"], MODULE_SERIAL);
    assert_eq!(xdr["brightness"], 50);
    assert_eq!(xdr["brightnessRaw"], 50);
    assert_eq!(xdr["brightnessMax"], 100);
    assert_eq!(xdr["brightnessValues"], json!([50, 100]));
    assert_eq!(
        (xdr["min"].clone(), xdr["max"].clone()),
        (json!(0), json!(100))
    );
    assert_eq!(xdr["num"], 0);

    // Port: the JavaScript found the 2026 model through its usb fallback,
    // then threw on that display's missing getModelName and found neither
    let new = &monitors[NEW_KEY];
    assert_eq!(new["type"], "studio-display");
    assert_eq!(new["name"], "Apple Studio Display");
    assert_eq!(new["id"], NEW_ID);
    assert_eq!(new["brightness"], 33.29865771812081);
    assert_eq!(new["num"], 1);

    // The diagnostics report lists what each display is
    worker.handle_message(&json!({ "type": "getReport" }));
    let known = last_sent(&shared, "getReport")["report"]["monitorsAppleStudio"].clone();
    assert_eq!(
        known,
        json!({
            MODULE_KEY: { "serialNumber": MODULE_SERIAL, "productId": 0x1116, "modelName": "Apple Studio Display XDR" },
            NEW_KEY: { "serialNumber": NEW_SERIAL, "productId": 0x1118, "modelName": "Apple Studio Display" },
        })
    );
}

#[test]
fn takes_over_the_windows_entry_of_the_same_display() {
    let mut state = two_displays();
    state.displays.truncate(1);
    state.win32.push(json!({
        "displayName": "StudioDisplay",
        "devicePath": r"\\?\DISPLAY#APPAE3A#5&2&0&UID9#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}",
        "sourceConfigId": { "adapterId": { "LowPart": 1000, "HighPart": 0 }, "id": 0 },
        "targetConfigId": { "adapterId": { "LowPart": 1000, "HighPart": 0 }, "id": 4353 },
        "inUse": true,
        "outputTechnology": "displayport_external",
        "rotation": 0,
        "scaling": "identity",
        "sourceMode": { "width": 5120, "height": 2880, "pixelFormat": 32, "position": { "x": 0, "y": 0 } }
    }));
    let (_worker, shared) = started(state, json!({}));

    let monitors = last_sent(&shared, "refreshMonitors")["monitors"].clone();
    assert_eq!(
        monitors.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["5&2&0&UID9"]
    );
    let display = &monitors["5&2&0&UID9"];
    assert_eq!(display["type"], "studio-display");
    assert_eq!(display["key"], "5&2&0&UID9");
    // Windows' name, id and hwid stay
    assert_eq!(display["name"], "StudioDisplay");
    assert_eq!(display["id"], r"\\?\DISPLAY#APPAE3A#5&2&0&UID9");
    assert_eq!(
        display["hwid"],
        json!([
            r"\\?\DISPLAY",
            "APPAE3A",
            "5&2&0&UID9",
            "{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
        ])
    );
    assert_eq!(display["connector"], "displayport_external");
    assert_eq!(display["serial"], MODULE_SERIAL);
    assert_eq!(display["brightness"], 50);
}

#[test]
fn reads_known_brightness_and_reports_the_unreadable() {
    let (mut worker, shared) = started(two_displays(), json!({}));
    studio_calls(&shared);
    shared.borrow_mut().displays[0].nits = 60000;
    shared
        .borrow_mut()
        .failing
        .push("studio-display-control.Display.getBrightness@F2026B");

    worker.handle_message(&json!({ "type": "readKnownBrightness", "requestId": "r1" }));
    // Only the displays already known are read, not listed again
    assert_eq!(studio_calls(&shared), read_calls());
    let reply = last_sent(&shared, "knownBrightness");
    assert_eq!(reply["requestId"], "r1");
    assert_eq!(reply["brightness"][MODULE_ID]["brightness"], 100);
    assert_eq!(reply["brightness"][MODULE_ID]["brightnessRaw"], 100);
    assert_eq!(reply["brightness"][MODULE_ID]["brightnessMax"], 100);
    assert!(reply["brightness"].get(NEW_ID).is_none());
    assert_eq!(reply["unreadable"], json!([NEW_ID]));
    assert!(
        shared
            .borrow()
            .logs
            .iter()
            .any(|l| l.starts_with("getKnownBrightnessStudioDisplay() failed!"))
    );
}

#[test]
fn sets_brightness_on_both_models() {
    let (mut worker, shared) = started(two_displays(), json!({}));
    studio_calls(&shared);

    worker.handle_message(&json!({ "type": "brightness", "brightness": 40, "id": MODULE_ID }));
    worker.handle_message(&json!({ "type": "brightness", "brightness": 33.3, "id": NEW_ID }));
    assert_eq!(
        studio_calls(&shared),
        [
            call(
                "studio-display-control.Display.setBrightness",
                json!([MODULE_SERIAL, 40])
            ),
            call(
                "studio-display-control.Display.setBrightness",
                json!([NEW_SERIAL, 33.3])
            ),
        ]
    );
    // The fraction of the nits is dropped (20246.8 is 20246). The
    // JavaScript's usb fallback rounded it for the 2026 model.
    assert_eq!(shared.borrow().displays[0].nits, 24240);
    assert_eq!(shared.borrow().displays[1].nits, 20246);

    // The display reads back what was set
    worker.handle_message(&json!({ "type": "readKnownBrightness" }));
    let reply = last_sent(&shared, "knownBrightness");
    assert_eq!(reply["brightness"][MODULE_ID]["brightness"], 40);
    studio_calls(&shared);

    // Out of range: refused for both
    worker.handle_message(&json!({ "type": "brightness", "brightness": 150, "id": MODULE_ID }));
    worker.handle_message(&json!({ "type": "brightness", "brightness": 150, "id": NEW_ID }));
    assert_eq!(
        studio_calls(&shared),
        [
            call(
                "studio-display-control.Display.setBrightness",
                json!([MODULE_SERIAL, 150])
            ),
            call(
                "studio-display-control.Display.setBrightness",
                json!([NEW_SERIAL, 150])
            ),
        ]
    );
    let logs = shared.borrow().logs.clone();
    let failures: Vec<_> = logs
        .iter()
        .filter(|l| l.starts_with("setStudioDisplayBrightness(): failed to set brightness"))
        .collect();
    assert_eq!(failures.len(), 2);
    assert!(
        failures
            .iter()
            .all(|f| f.ends_with("expected percent within range [0, 100]"))
    );
    assert_eq!(shared.borrow().displays[0].nits, 24240);
    assert_eq!(shared.borrow().displays[1].nits, 20246);
}

#[test]
fn sets_brightness_by_listing_again_when_the_last_scan_failed() {
    let (mut worker, shared) = started(two_displays(), json!({}));
    shared
        .borrow_mut()
        .failing
        .push("studio-display-control.getDisplays");
    worker.handle_message(
        &json!({ "type": "refreshMonitors", "fullRefresh": false, "generation": 2 }),
    );
    // The displays stay in the list, but the worker no longer knows them
    let monitors = last_sent(&shared, "refreshMonitors")["monitors"].clone();
    assert_eq!(monitors[NEW_KEY]["type"], "studio-display");
    assert!(
        shared
            .borrow()
            .logs
            .iter()
            .any(|l| l.starts_with("getStudioDisplay(): failed to access Studio Display"))
    );
    studio_calls(&shared);

    worker.handle_message(&json!({ "type": "brightness", "brightness": 0, "id": NEW_ID }));
    assert_eq!(
        studio_calls(&shared),
        [
            list_calls(),
            vec![call(
                "studio-display-control.Display.setBrightness",
                json!([NEW_SERIAL, 0])
            )]
        ]
        .concat()
    );
    assert_eq!(shared.borrow().displays[1].nits, 400);

    // Reads of an unknown display fail rather than list again (:705)
    worker.handle_message(&json!({ "type": "readKnownBrightness" }));
    assert!(studio_calls(&shared).is_empty());
    assert_eq!(
        last_sent(&shared, "knownBrightness")["unreadable"],
        json!([MODULE_ID, NEW_ID])
    );
}

#[test]
fn a_failed_read_while_listing_forgets_every_display() {
    let (mut worker, shared) = started(two_displays(), json!({}));
    studio_calls(&shared);
    shared
        .borrow_mut()
        .failing
        .push("studio-display-control.Display.getBrightness@F2026B");
    worker.handle_message(&json!({ "type": "refreshMonitors", "fullRefresh": false }));
    // The scan stops at the second display's read (:1176), so the worker
    // knows neither, though the first was updated
    assert_eq!(studio_calls(&shared), [list_calls(), read_calls()].concat());
    assert!(shared.borrow().logs.iter().any(|l| l
        == "getStudioDisplay(): failed to access Studio Display studio-display-control.Display.getBrightness failed"));
    worker.handle_message(&json!({ "type": "getReport" }));
    let known = last_sent(&shared, "getReport")["report"]["monitorsAppleStudio"].clone();
    assert_eq!(known, json!({}));
}

#[test]
fn disable_apple_studio_leaves_the_displays_alone() {
    let (mut worker, shared) = started(two_displays(), json!({ "disableAppleStudio": true }));
    assert!(studio_calls(&shared).is_empty());
    let monitors = last_sent(&shared, "refreshMonitors")["monitors"].clone();
    assert!(monitors.as_object().unwrap().is_empty());
    assert!(
        shared
            .borrow()
            .logs
            .iter()
            .any(|l| l == "getStudioDisplay() skipped due to previous failure.")
    );
    worker.handle_message(&json!({ "type": "readKnownBrightness" }));
    worker.handle_message(&json!({ "type": "refreshMonitors", "fullRefresh": false }));
    assert!(studio_calls(&shared).is_empty());
}

#[test]
fn no_display_makes_only_the_list_calls() {
    let (mut worker, shared) = started(State::default(), json!({}));
    assert_eq!(studio_calls(&shared), [list_calls(), list_calls()].concat());
    worker.handle_message(&json!({ "type": "readKnownBrightness" }));
    assert!(studio_calls(&shared).is_empty());
    worker.handle_message(&json!({ "type": "refreshMonitors", "fullRefresh": false }));
    assert_eq!(studio_calls(&shared), list_calls());
}
