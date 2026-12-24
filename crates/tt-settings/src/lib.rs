//! `settings.json`: defaults, the upgrades from older versions, a typed view,
//! and an atomic save.
//!
//! The file's own JSON stays the source of truth ([`SettingsFile`]). The old
//! app wrote loosely typed values (numbers as text, flags as numbers) and keys
//! this build may not know; keeping the JSON means a key nobody changed is
//! written back exactly as it was read, so going back to an older version, or
//! forward to a newer one, loses nothing.
#![forbid(unsafe_code)]

pub mod defaults;
pub mod js;
pub mod migrate;
pub mod schema;

pub use defaults::Env;
pub use migrate::LoadReport;
pub use schema::Settings;

use serde_json::{Map, Value};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// The settings as stored: defaults merged with the file, upgraded.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsFile {
    doc: Map<String, Value>,
}

impl SettingsFile {
    /// Reads settings the way `readSettings` does: defaults, then the file's
    /// keys over them, then the upgrades. `text` is `None` when there is no file.
    pub fn from_text(text: Option<&str>, env: &mut Env) -> (Self, LoadReport) {
        let mut report = LoadReport::default();
        let mut doc = defaults::defaults(env);
        match text {
            None => report.file_missing = true,
            Some(text) => match parse(text) {
                Ok(file) => doc.extend(file),
                Err(e) => report.read_error = Some(e),
            },
        }
        migrate::migrate(&mut doc, env, &mut report);
        (Self { doc }, report)
    }

    /// Loads `path`. A missing file gives the defaults, so deleting the file
    /// still resets the app. A file that can't be read or parsed is copied
    /// aside (see [`corrupt_path`]) and the `.bak` copy the last save kept is
    /// used instead, or the defaults when there is none.
    pub fn load(path: &Path, env: &mut Env) -> (Self, LoadReport) {
        let error = match read(path) {
            Ok(None) => return Self::from_text(None, env),
            Ok(Some(text)) => match parse(&text) {
                Ok(_) => return Self::from_text(Some(&text), env),
                Err(e) => e,
            },
            Err(e) => e,
        };
        // Keep the broken file so the user can get their settings back
        let aside = corrupt_path(path);
        let kept_aside = fs::copy(path, &aside).is_ok().then_some(aside);
        let (file, mut report) = match read(&backup_path(path)) {
            Ok(Some(text)) if parse(&text).is_ok() => {
                let (file, mut report) = Self::from_text(Some(&text), env);
                report.from_backup = true;
                (file, report)
            }
            _ => {
                let (file, mut report) = Self::from_text(None, env);
                report.file_missing = false;
                (file, report)
            }
        };
        report.read_error = Some(error);
        report.kept_aside = kept_aside;
        (file, report)
    }

    /// Settings already loaded and upgraded, such as the host's live copy,
    /// for saving.
    pub fn from_doc(doc: Map<String, Value>) -> Self {
        Self { doc }
    }

    /// The raw settings object.
    pub fn doc(&self) -> &Map<String, Value> {
        &self.doc
    }

    /// One raw value.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.doc.get(key)
    }

    /// The typed view. Never fails: values of the wrong type read as the old
    /// app would have read them.
    pub fn typed(&self) -> Settings {
        let mut settings: Settings =
            serde_json::from_value(Value::Object(self.doc.clone())).unwrap_or_default();
        let known = known_keys();
        settings.extra = self
            .doc
            .iter()
            .filter(|(k, _)| !known.contains(k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        settings
    }

    /// `writeSettings(newSettings)`: assigns the given keys over the current ones.
    pub fn merge(&mut self, new: Map<String, Value>) {
        self.doc.extend(new);
    }

    /// Stores a changed typed view. Only keys whose value changed are written,
    /// so the rest keep their exact form in the file.
    pub fn apply(&mut self, settings: &Settings) {
        let before = to_map(&self.typed());
        let after = to_map(settings);
        for (key, value) in &after {
            if before.get(key) != Some(value) {
                self.doc.insert(key.clone(), value.clone());
            }
        }
        for key in before.keys() {
            if !after.contains_key(key) {
                self.doc.shift_remove(key);
            }
        }
    }

    /// The file's text: tab-indented JSON, as `JSON.stringify(settings, null, '\t')`.
    pub fn to_json(&self) -> String {
        let mut out = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
        let mut ser = serde_json::Serializer::with_formatter(&mut out, formatter);
        serde::Serialize::serialize(&self.doc, &mut ser).expect("a JSON map always serializes");
        String::from_utf8(out).expect("serde_json writes UTF-8")
    }

    /// Saves atomically: writes a temporary file, keeps the current file as
    /// `.bak`, then renames the new file into place. A crash at any point
    /// leaves either the old or the new file readable.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = sibling(path, ".tmp");
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(self.to_json().as_bytes())?;
            f.sync_all()?;
        }
        // Only a good file becomes the backup: a broken one would replace the
        // copy that could still restore it
        if read(path).is_ok_and(|text| text.is_some_and(|text| parse(&text).is_ok())) {
            // A copy, not a rename, so `path` exists throughout
            fs::copy(path, backup_path(path))?;
        }
        fs::rename(&tmp, path)
    }
}

/// Where [`SettingsFile::save`] keeps the previous file.
pub fn backup_path(path: &Path) -> PathBuf {
    sibling(path, ".bak")
}

/// Where [`SettingsFile::load`] copies a file it couldn't read or parse:
/// `settings.json` becomes `settings.corrupt.json`.
pub fn corrupt_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    match path.extension() {
        Some(ext) => path.with_file_name(format!("{stem}.corrupt.{}", ext.to_string_lossy())),
        None => path.with_file_name(format!("{stem}.corrupt")),
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("couldn't read {}: {e}", path.display())),
    }
}

/// Parses the file. Unlike `JSON.parse`, a leading byte-order mark is allowed:
/// a file saved by a text editor shouldn't reset every setting.
fn parse(text: &str) -> Result<Map<String, Value>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(mut map)) => {
            for value in map.values_mut() {
                normalize_numbers(value);
            }
            Ok(map)
        }
        // `Object.assign(settings, 5)` does nothing
        Ok(_) => Ok(Map::new()),
        Err(e) => Err(format!("settings file is not valid JSON: {e}")),
    }
}

/// JS has one number type: `5.0` in a file reads back as `5` and is written
/// as `5`. Converting here keeps the file's text stable across a round trip.
fn normalize_numbers(value: &mut Value) {
    match value {
        Value::Number(n) if !n.is_i64() && !n.is_u64() => {
            if let Some(f) = n.as_f64() {
                *value = js::to_json_number(f);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalize_numbers),
        Value::Object(map) => map.values_mut().for_each(normalize_numbers),
        _ => {}
    }
}

fn to_map(settings: &Settings) -> Map<String, Value> {
    let mut map = match serde_json::to_value(settings) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    map.extend(settings.extra.clone());
    map
}

/// The keys [`Settings`] has a field for.
fn known_keys() -> &'static std::collections::HashSet<String> {
    static KEYS: std::sync::OnceLock<std::collections::HashSet<String>> =
        std::sync::OnceLock::new();
    KEYS.get_or_init(|| {
        let mut keys: std::collections::HashSet<String> =
            match serde_json::to_value(Settings::default()) {
                Ok(Value::Object(map)) => map.keys().cloned().collect(),
                _ => Default::default(),
            };
        // Fields left out when empty
        keys.extend(defaults::UNDECLARED_KEYS.iter().map(|k| (*k).to_owned()));
        keys.insert("settingsBuild".into());
        keys
    })
}
