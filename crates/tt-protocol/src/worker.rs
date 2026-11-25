//! Messages between the host and the monitor worker (`src/Monitors.js`),
//! one JSON object per message, tagged by `type` (plan section 13.2).
//!
//! The host sends from `src/electron.js` (`monitorsThread.send`); the worker
//! handles them in `handleMonitorMessage` (`src/Monitors.js:175`).

use serde::de::Error as _;
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::monitor::{FeatureValue, KnownBrightness, Monitor};
use crate::value::{Maybe, Num, ObjectMap, OrFalse};

/// Which features a light brightness read includes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum IncludeFeatures {
    /// `true` reads every enabled feature, `false` none.
    All(bool),
    /// `"shown"`: only features shown in the flyout, not linked ones
    /// (`src/electron.js:4946`).
    Shown(ShownTag),
}

/// The literal string `"shown"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShownTag {
    #[serde(rename = "shown")]
    Shown,
}

/// The one translated string the worker needs: the name for a display
/// with no name of its own ("Display 1").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkerLocalization {
    #[serde(
        default,
        rename = "GENERIC_DISPLAY_SINGLE",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub generic_display_single: Maybe<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Host → worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum HostToWorker {
    /// Detect displays and read their levels. A full refresh also scans
    /// features (`src/electron.js:2592`). Replied to with `refreshMonitors`.
    #[serde(rename = "refreshMonitors", rename_all = "camelCase")]
    RefreshMonitors {
        full_refresh: bool,
        /// Echoed in the reply so the host can drop superseded results.
        generation: Num,
        /// Clears the worker's caches first. The worker accepts it; the
        /// host never sends it today.
        #[serde(default, skip_serializing_if = "Maybe::is_absent")]
        clear_cache: Maybe<bool>,
        /// DDC/CI method override. Accepted by the worker, never sent.
        #[serde(default, skip_serializing_if = "Maybe::is_absent")]
        ddcci_type: Maybe<String>,
    },
    /// Read current levels of the known displays without detecting them
    /// again (`src/electron.js:2643`). Replied to with `knownBrightness`.
    #[serde(rename = "readKnownBrightness")]
    ReadKnownBrightness {
        #[serde(rename = "requestId")]
        request_id: String,
        #[serde(rename = "readDDC")]
        read_ddc: bool,
        #[serde(rename = "includeFeatures")]
        include_features: IncludeFeatures,
    },
    /// Read capabilities strings and scan features after a fast refresh
    /// (`src/electron.js:2690`). Replied to with `monitorsEnriched`.
    #[serde(rename = "enrichMonitorCapabilities")]
    EnrichMonitorCapabilities { generation: Num },
    /// Set brightness in the display's raw units. No `id` means the
    /// internal panel (`src/electron.js:3486`, `:3505`).
    #[serde(rename = "brightness")]
    Brightness {
        brightness: Num,
        #[serde(default, skip_serializing_if = "Maybe::is_absent")]
        id: Maybe<String>,
    },
    /// Set the SDR white level of an HDR display, as a slider level 0–100
    /// (`src/electron.js:3404`).
    #[serde(rename = "sdr")]
    Sdr {
        brightness: Num,
        #[serde(default, skip_serializing_if = "Maybe::is_absent")]
        id: Maybe<String>,
    },
    /// Set a display's gamma ramp level, 20–100 (`src/electron.js:3202`).
    #[serde(rename = "gamma")]
    Gamma {
        brightness: Num,
        #[serde(default, skip_serializing_if = "Maybe::is_absent")]
        id: Maybe<String>,
    },
    /// Write a VCP code. `monitor` is the hwid joined by `#`
    /// (`src/electron.js:3470`). `value` comes from `parseInt`, so a bad
    /// input arrives as `null` (NaN).
    #[serde(rename = "vcp")]
    Vcp {
        monitor: String,
        code: Num,
        value: Num,
    },
    /// Read one VCP code (`src/electron.js:607`). The Electron host has no
    /// request id and waits for a reply named `getVCP::<monitor>::<code>`;
    /// the Rust host sets `requestId` and gets a reply named `getVCP`.
    #[serde(rename = "getVCP")]
    GetVcp {
        code: Num,
        monitor: String,
        #[serde(
            default,
            rename = "requestId",
            skip_serializing_if = "Maybe::is_absent"
        )]
        request_id: Maybe<String>,
    },
    /// Clear the worker's VCP and capabilities caches.
    #[serde(rename = "flushvcp")]
    FlushVcp,
    /// The whole settings object, sent after every settings change
    /// (`src/electron.js:1487`).
    #[serde(rename = "settings")]
    Settings { settings: Value },
    /// Brightness VCP overrides: monitor model (hwid[1]) to code
    /// (`getDDCBrightnessVCPs`, `src/electron.js:2372`).
    #[serde(rename = "ddcBrightnessVCPs")]
    DdcBrightnessVcps {
        #[serde(rename = "ddcBrightnessVCPs")]
        ddc_brightness_vcps: ObjectMap<Num>,
    },
    /// Translated strings the worker uses (`src/electron.js:2315`).
    #[serde(rename = "localization")]
    Localization { localization: WorkerLocalization },
    /// Whether the WMI bridge passed its probe (`src/electron.js:402`).
    #[serde(rename = "wmi-bridge-ok")]
    WmiBridgeOk { value: bool },
    /// Ask for a diagnostics report (`src/electron.js:3909`).
    #[serde(rename = "getReport")]
    GetReport,
}

/// Reply to a single VCP read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VcpReply {
    pub monitor: String,
    pub code: Num,
    /// The reading, or `false` if it failed.
    pub value: FeatureValue,
    /// Set when the request had one; the reply is then named `getVCP`.
    #[serde(
        default,
        rename = "requestId",
        skip_serializing_if = "Maybe::is_absent"
    )]
    pub request_id: Maybe<String>,
    /// True for the Electron-era reply name `getVCP::<monitor>::<code>`.
    /// Read from and written to the `type` field, not a field of its own.
    #[serde(skip)]
    pub legacy_name: bool,
}

impl VcpReply {
    /// The Electron-era reply name the host listens for.
    pub fn legacy_type(&self) -> String {
        format!("getVCP::{}::{}", self.monitor, self.code)
    }
}

/// Worker → host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", tag = "type")]
pub enum WorkerToHost {
    /// Sent once when the worker has started (`src/Monitors.js:2316`).
    #[serde(rename = "ready")]
    Ready,
    /// Result of the old DDC/CI mode test. The host still handles it
    /// (`src/electron.js:410`) but the worker no longer sends it.
    #[serde(rename = "ddcciModeTestResult")]
    DdcciModeTestResult { value: Value },
    /// Reply to `refreshMonitors` (`src/Monitors.js:187`).
    #[serde(rename = "refreshMonitors", rename_all = "camelCase")]
    RefreshMonitors {
        /// Keyed by `Monitor::key`.
        monitors: ObjectMap<Monitor>,
        #[serde(default, skip_serializing_if = "Maybe::is_absent")]
        generation: Maybe<Num>,
        /// True when the refresh was fast and a capabilities read may follow.
        can_enrich_capabilities: bool,
    },
    /// Reply to `readKnownBrightness` (`src/Monitors.js:198`).
    #[serde(rename = "knownBrightness")]
    KnownBrightness {
        /// Keyed by `Monitor::id`.
        brightness: ObjectMap<KnownBrightness>,
        /// Ids of displays that could not be read.
        unreadable: Vec<String>,
        #[serde(
            rename = "requestId",
            default,
            skip_serializing_if = "Maybe::is_absent"
        )]
        request_id: Maybe<String>,
    },
    /// Reply to `enrichMonitorCapabilities` (`src/Monitors.js:207`).
    #[serde(rename = "monitorsEnriched")]
    MonitorsEnriched {
        /// The full display list, or `false` if enrichment failed.
        monitors: OrFalse<ObjectMap<Monitor>>,
        #[serde(default, skip_serializing_if = "Maybe::is_absent")]
        generation: Maybe<Num>,
        failed: bool,
    },
    /// Reply to `getVCP` (`src/Monitors.js:282`). See [`VcpReply`] for the name.
    #[serde(rename = "getVCP")]
    VcpValue(VcpReply),
    /// Reply to `getReport`: the worker's state for a diagnostics file
    /// (`src/Monitors.js:289`).
    #[serde(rename = "getReport")]
    Report { report: Value },
}

const LEGACY_VCP_PREFIX: &str = "getVCP::";

impl Serialize for WorkerToHost {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            WorkerToHost::VcpValue(reply) if reply.legacy_name => {
                let mut map = s.serialize_map(None)?;
                map.serialize_entry("type", &reply.legacy_type())?;
                map.serialize_entry("monitor", &reply.monitor)?;
                map.serialize_entry("code", &reply.code)?;
                map.serialize_entry("value", &reply.value)?;
                if !reply.request_id.is_absent() {
                    map.serialize_entry("requestId", &reply.request_id)?;
                }
                map.end()
            }
            _ => WorkerToHost::serialize(self, s),
        }
    }
}

impl<'de> Deserialize<'de> for WorkerToHost {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        let legacy = value
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t.starts_with(LEGACY_VCP_PREFIX));
        if legacy {
            let mut reply: VcpReply = serde_json::from_value(value).map_err(D::Error::custom)?;
            reply.legacy_name = true;
            return Ok(WorkerToHost::VcpValue(reply));
        }
        WorkerToHost::deserialize(value).map_err(D::Error::custom)
    }
}

impl HostToWorker {
    /// The `type` string.
    pub fn type_name(&self) -> &'static str {
        match self {
            HostToWorker::RefreshMonitors { .. } => "refreshMonitors",
            HostToWorker::ReadKnownBrightness { .. } => "readKnownBrightness",
            HostToWorker::EnrichMonitorCapabilities { .. } => "enrichMonitorCapabilities",
            HostToWorker::Brightness { .. } => "brightness",
            HostToWorker::Sdr { .. } => "sdr",
            HostToWorker::Gamma { .. } => "gamma",
            HostToWorker::Vcp { .. } => "vcp",
            HostToWorker::GetVcp { .. } => "getVCP",
            HostToWorker::FlushVcp => "flushvcp",
            HostToWorker::Settings { .. } => "settings",
            HostToWorker::DdcBrightnessVcps { .. } => "ddcBrightnessVCPs",
            HostToWorker::Localization { .. } => "localization",
            HostToWorker::WmiBridgeOk { .. } => "wmi-bridge-ok",
            HostToWorker::GetReport => "getReport",
        }
    }

    /// Commands the host holds while a refresh or scan is running, because
    /// they change the worker's state (`src/electron.js:158`).
    pub fn mutates_worker_state(&self) -> bool {
        matches!(
            self,
            HostToWorker::Brightness { .. }
                | HostToWorker::Sdr { .. }
                | HostToWorker::Gamma { .. }
                | HostToWorker::Vcp { .. }
                | HostToWorker::GetVcp { .. }
                | HostToWorker::FlushVcp
                | HostToWorker::Settings { .. }
                | HostToWorker::DdcBrightnessVcps { .. }
                | HostToWorker::Localization { .. }
                | HostToWorker::WmiBridgeOk { .. }
        )
    }

    /// Held commands that must still go out before a queued refresh
    /// (`src/electron.js:162`). Writes wait until after it.
    pub fn required_before_refresh(&self) -> bool {
        matches!(
            self,
            HostToWorker::FlushVcp
                | HostToWorker::Settings { .. }
                | HostToWorker::DdcBrightnessVcps { .. }
                | HostToWorker::Localization { .. }
                | HostToWorker::WmiBridgeOk { .. }
        )
    }
}
