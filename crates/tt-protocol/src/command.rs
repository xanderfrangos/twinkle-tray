//! Commands from other programs over the named pipe
//! (`\\.\pipe\twinkle-tray\cmds`) and UDP (plan section 13.3).
//!
//! Each command is one JSON object tagged by `type`. UDP requires `key` to
//! match the `udpKey` setting. Handled in `handleClientMessage`
//! (`src/electron.js:6368`); the reply is the handler's return value
//! turned into text with `${response}`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::monitor::Monitor;
use crate::value::{Maybe, Num, NumOrString, ObjectMap};

/// The property a `get` command reads (`src/electron.js:6419`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Property {
    Brightness,
    MaxBrightness,
    RawBrightness,
    BrightnessType,
    Id,
    Key,
    Name,
    /// The hwid joined by `#`.
    Hwid,
    Type,
    Connector,
    Serial,
    Order,
    /// The next six always answer -1 today: they read `features.contrast`
    /// and friends, but features are keyed by VCP code since v1.16
    /// (plan section 11).
    Contrast,
    MaxContrast,
    PowerState,
    MaxPowerState,
    Volume,
    MaxVolume,
    /// Read a VCP code given in `code`.
    Vcp,
}

/// Fields every command may carry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Auth {
    /// Must equal the `udpKey` setting for UDP. Ignored on the pipe.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub key: Maybe<String>,
    /// The bundled client (`Utils.pipeSendCommand`, `src/Utils.js:38`)
    /// sends its arguments here, but the host reads them from the top
    /// level, so this is ignored.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub data: Maybe<Value>,
}

/// Arguments of `set` and `setvcp` (`src/electron.js:6460`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetArgs {
    /// Part of a display id (case-insensitive), or `"all"`. With `"all"`
    /// the host always sets brightness, whatever `vcp` says.
    pub monitor: String,
    /// `"brightness"`, `"contrast"`, `"power"`, `"volume"`, or a VCP code.
    pub vcp: NumOrString,
    /// Read with `parseInt`.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub value: Maybe<NumOrString>,
    /// `"set"` (default) or `"offset"`. Only used for brightness.
    #[serde(default, skip_serializing_if = "Maybe::is_absent")]
    pub mode: Maybe<String>,
    #[serde(flatten)]
    pub auth: Auth,
}

/// A command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ClientCommand {
    /// List every display. Replies with the monitors map as JSON.
    #[serde(rename = "list")]
    List {
        #[serde(flatten)]
        auth: Auth,
    },
    /// Read one property of one display.
    #[serde(rename = "get")]
    Get {
        /// Part of a display id (case-insensitive).
        monitor: String,
        property: Property,
        /// The VCP code for `property: "vcp"`.
        #[serde(default, skip_serializing_if = "Maybe::is_absent")]
        code: Maybe<NumOrString>,
        #[serde(flatten)]
        auth: Auth,
    },
    /// Set brightness or a VCP code.
    #[serde(rename = "set")]
    Set(SetArgs),
    /// Same as `set`.
    #[serde(rename = "setvcp")]
    SetVcp(SetArgs),
    /// Apply the current time-of-day adjustment.
    #[serde(rename = "checktime")]
    CheckTime {
        #[serde(flatten)]
        auth: Auth,
    },
    /// Detect displays again and re-read everything.
    #[serde(rename = "refresh")]
    Refresh {
        #[serde(flatten)]
        auth: Auth,
    },
}

impl ClientCommand {
    pub fn auth(&self) -> &Auth {
        match self {
            ClientCommand::List { auth }
            | ClientCommand::Get { auth, .. }
            | ClientCommand::CheckTime { auth }
            | ClientCommand::Refresh { auth } => auth,
            ClientCommand::Set(args) | ClientCommand::SetVcp(args) => &args.auth,
        }
    }
}

/// What the host answers. The wire format is plain text, not JSON.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandReply {
    /// `list`: the monitors map, as JSON.
    List(ObjectMap<Monitor>),
    /// `get`: a number, a string, or nothing.
    Property(Maybe<PropertyValue>),
    /// `set` with `monitor: "all"` answers `true`.
    Done,
    /// Everything else, including errors, answers `undefined`.
    Undefined,
}

/// A value read by `get`.
#[derive(Debug, Clone, PartialEq)]
pub enum PropertyValue {
    Num(Num),
    String(String),
    Bool(bool),
}

impl CommandReply {
    /// The text the Electron host sends back.
    pub fn to_wire(&self) -> String {
        match self {
            CommandReply::List(monitors) => {
                serde_json::to_string(monitors).unwrap_or_else(|_| "{}".into())
            }
            CommandReply::Property(Maybe::Some(PropertyValue::Num(n))) => n.to_string(),
            CommandReply::Property(Maybe::Some(PropertyValue::String(s))) => s.clone(),
            CommandReply::Property(Maybe::Some(PropertyValue::Bool(b))) => b.to_string(),
            CommandReply::Property(Maybe::Null) => "null".into(),
            CommandReply::Property(Maybe::Absent) | CommandReply::Undefined => "undefined".into(),
            CommandReply::Done => "true".into(),
        }
    }
}
