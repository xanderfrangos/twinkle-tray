//! Which translation file to load: the language part of `getLocalization`
//! (`src/electron.js:2274`).
//!
//! `locale` is the locale Electron reported (`app.getLocale()`, Chromium's
//! form, e.g. "en-US", "zh-CN", "pt-BR"). The Rust host has to produce the
//! same form from Windows' user languages so the same file is picked.

use serde_json::Value;
use tt_settings::js::to_js_string;

/// The translation file's base name (`src/localization/<name>.json`) for the
/// detected locale and the `language` setting. When no such file exists the
/// app shows English, as before.
pub fn language_file(locale: &str, language_setting: Option<&Value>) -> String {
    let detected = match locale {
        "zh-CN" => "zh_Hans".to_owned(),
        "zh-TW" | "zh-HK" | "zh-MO" => "zh-Hant".to_owned(),
        _ if locale.split('-').next() == Some("pt") => locale.to_owned(),
        _ => locale.split('-').next().unwrap_or_default().to_owned(),
    };
    // settings.language == "system", with JS loose equality
    match language_setting {
        Some(Value::String(s)) if s == "system" => detected,
        Some(v) => to_js_string(v),
        None => "undefined".to_owned(),
    }
}
