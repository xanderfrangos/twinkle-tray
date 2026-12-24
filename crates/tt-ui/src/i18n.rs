//! Translations, looked up as `src/Translate.js` does: the user's language
//! first, then the English fallback, then an empty string.
//!
//! The host sends both in `localization-updated` (`{ desired, default, … }`).
//! Until it does, the English file compiled in here is the fallback, so the
//! panel has labels from its first frame (the React panel showed none until
//! the host answered).

use serde_json::{Map, Value};

/// `src/localization/en.json`, compiled in.
const ENGLISH: &str = include_str!("../../../src/localization/en.json");

fn english() -> Map<String, Value> {
    match serde_json::from_str(ENGLISH) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// The strings of one language and its fallback.
#[derive(Debug, Clone)]
pub struct Translations {
    desired: Map<String, Value>,
    fallback: Map<String, Value>,
}

impl Default for Translations {
    fn default() -> Self {
        Self {
            desired: Map::new(),
            fallback: english(),
        }
    }
}

impl Translations {
    /// Takes a `localization-updated` payload. A missing `default` keeps the
    /// compiled-in English.
    pub fn set(&mut self, payload: &Value) {
        self.desired = match payload.get("desired") {
            Some(Value::Object(map)) => map.clone(),
            _ => Map::new(),
        };
        self.fallback = match payload.get("default") {
            Some(Value::Object(map)) if !map.is_empty() => map.clone(),
            _ => english(),
        };
    }

    /// `T.t(key)`.
    pub fn t(&self, key: &str) -> String {
        self.t_args(key, &[])
    }

    /// `T.t(key, ...args)`: `{{1}}`, `{{2}}`, … are replaced by the arguments
    /// (the first occurrence of each, as `String.replace` does).
    pub fn t_args(&self, key: &str, args: &[&str]) -> String {
        let found = [&self.desired, &self.fallback].into_iter().find_map(|map| {
            map.get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        });
        let Some(text) = found else {
            return String::new();
        };
        let mut out = text.to_owned();
        for (i, arg) in args.iter().enumerate() {
            out = out.replacen(&format!("{{{{{}}}}}", i + 1), arg, 1);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn english_is_built_in() {
        let t = Translations::default();
        assert_eq!(t.t("PANEL_TITLE"), "Adjust Brightness");
        assert_eq!(t.t("NOT_A_KEY"), "");
    }

    #[test]
    fn desired_then_fallback_then_empty() {
        let mut t = Translations::default();
        t.set(&json!({
            "desired": { "PANEL_TITLE": "Helligkeit anpassen", "GENERIC_SETTINGS": "" },
            "default": { "PANEL_TITLE": "Adjust Brightness", "GENERIC_SETTINGS": "Settings" },
        }));
        assert_eq!(t.t("PANEL_TITLE"), "Helligkeit anpassen");
        // An empty translation falls back to English
        assert_eq!(t.t("GENERIC_SETTINGS"), "Settings");
        assert_eq!(t.t("GENERIC_INSTALL"), "");
    }

    #[test]
    fn missing_default_keeps_english() {
        let mut t = Translations::default();
        t.set(&json!({ "desired": {} }));
        assert_eq!(t.t("GENERIC_ALL_DISPLAYS"), "All Displays");
    }

    #[test]
    fn arguments_replace_placeholders() {
        let mut t = Translations::default();
        t.set(&json!({ "desired": { "K": "{{1}} of {{2}}, {{1}}" } }));
        assert_eq!(t.t_args("K", &["a", "b"]), "a of b, {{1}}");
    }
}
