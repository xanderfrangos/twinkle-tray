//! Made-up host state the settings examples feed the window: the four
//! styles, three displays, the theme and accent colours, and English text.
#![allow(dead_code)]

use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub struct Style {
    pub name: &'static str,
    pub win11: bool,
    pub dark: bool,
}

pub const STYLES: [Style; 4] = [
    Style {
        name: "win11-dark",
        win11: true,
        dark: true,
    },
    Style {
        name: "win11-light",
        win11: true,
        dark: false,
    },
    Style {
        name: "win10-dark",
        win11: false,
        dark: true,
    },
    Style {
        name: "win10-light",
        win11: false,
        dark: false,
    },
];

/// A built-in display, a DDC/CI display and one with HDR on.
pub fn monitors() -> Value {
    json!({
        "4&2b1&0&UID8388688": {
            "id": "\\\\?\\DISPLAY#BOE0900#4&2b1&0&UID8388688", "key": "4&2b1&0&UID8388688",
            "num": 0, "brightness": 64, "type": "wmi", "min": 0, "max": 100, "order": 1,
            "hwid": ["\\\\?\\DISPLAY", "BOE0900", "4&2b1&0&UID8388688"], "name": "Built-in Display",
            "features": {}, "hdr": "unsupported"
        },
        "5&7a9822e&1&UID4353": {
            "id": "\\\\?\\DISPLAY#DELA0FF#5&7a9822e&1&UID4353", "key": "5&7a9822e&1&UID4353",
            "num": 1, "brightness": 41.6, "type": "ddcci", "brightnessType": 16, "min": 0, "max": 100,
            "order": 0, "hwid": ["\\\\?\\DISPLAY", "DELA0FF", "5&7a9822e&1&UID4353"],
            "name": "DELL U2723QE", "features": { "0x10": [41, 100], "0x12": [70, 100] },
            "hdr": "unsupported", "ddcciSupported": true
        },
        "5&7a9822e&1&UID4355": {
            "id": "\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355", "key": "5&7a9822e&1&UID4355",
            "num": 2, "brightness": 24, "type": "ddcci", "brightnessType": 16, "min": 0, "max": 100,
            "hwid": ["\\\\?\\DISPLAY", "GSM7707", "5&7a9822e&1&UID4355"],
            "name": "LG HDR 4K", "features": { "0x10": [24, 100] }, "hdr": "active"
        }
    })
}

pub fn theme(style: Style) -> Value {
    let light = u32::from(!style.dark);
    json!({
        "AppsUseLightTheme": light,
        "EnableTransparency": 1,
        "SystemUsesLightTheme": light,
        "ColorPrevalence": 0,
        "UseAcrylic": true,
    })
}

pub fn colors() -> Value {
    let c = |hex: &str| json!({ "hex": hex });
    json!({
        "accent": c("#0078d4"), "medium": "#0089F5",
        "accentDark1": c("#005a9e"), "accentDark2": c("#004275"), "accentDark3": c("#002642"),
        "accentLight1": c("#0099bc"), "accentLight2": c("#60cdff"), "accentLight3": c("#99ebff"),
    })
}

pub fn localization() -> Value {
    let path = format!(
        "{}/../../src/localization/en.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let english: Value = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(json!({}));
    json!({
        "desired": english,
        "default": english,
        "languages": [
            { "id": "en", "name": "English" }, { "id": "de", "name": "Deutsch" },
            { "id": "ar", "name": "العربية" }
        ],
    })
}
