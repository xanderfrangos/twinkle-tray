//! Loading settings matches the old app's `readSettings` byte for byte, for
//! sample files from every era (fixtures/settings-load.json).

use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;
use tt_settings::{Env, Settings, SettingsFile};

fn fixture() -> Vec<Value> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/settings-load.json"
    );
    let text = std::fs::read_to_string(path).expect("run `node fixtures/generate.cjs`");
    let body: Value = serde_json::from_str(&text).unwrap();
    body["cases"].as_array().unwrap().clone()
}

fn env_for(case: &Value) -> Env {
    let counter = Rc::new(Cell::new(0));
    Env {
        is_dev: case["isDev"].as_bool().unwrap(),
        app_version: case["appVersion"].as_str().unwrap().into(),
        app_build: case["appBuild"].as_str().map(Into::into),
        is_really_win11: case["isReallyWin11"].as_bool().unwrap(),
        new_uuid: Box::new(move || {
            counter.set(counter.get() + 1);
            format!("uuid-{}", counter.get())
        }),
    }
}

#[test]
fn loads_every_era_like_the_old_app() {
    let mut failures = Vec::new();
    for case in fixture() {
        let name = case["name"].as_str().unwrap();
        let mut env = env_for(&case);
        let (file, report) = SettingsFile::from_text(case["text"].as_str(), &mut env);
        let expected = case["output"].as_str().unwrap();
        if file.to_json() != expected {
            failures.push(format!(
                "{name}:\n--- expected\n{expected}\n--- got\n{}",
                file.to_json()
            ));
        }
        assert_eq!(
            report.file_missing,
            case["fileMissing"].as_bool().unwrap(),
            "{name}: file missing"
        );
        assert_eq!(
            report.read_error.is_some(),
            case["readError"].as_bool().unwrap(),
            "{name}: read error"
        );
        assert_eq!(
            report.show_console,
            case["showConsole"].as_bool().unwrap(),
            "{name}: show console"
        );
        assert_eq!(
            report.reset_known_displays,
            case["resetKnownDisplays"].as_bool().unwrap(),
            "{name}: reset"
        );
    }
    assert!(
        failures.is_empty(),
        "{} of the cases differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// Every key path in a JSON value, for checking nothing is lost.
fn paths(value: &Value, prefix: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let p = format!("{prefix}/{k}");
                out.push(p.clone());
                paths(v, &p, out);
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                paths(v, &format!("{prefix}/{i}"), out);
            }
        }
        _ => {}
    }
}

#[test]
fn a_load_and_save_through_the_typed_view_keeps_every_key() {
    for case in fixture() {
        let name = case["name"].as_str().unwrap();
        let (mut file, _) = SettingsFile::from_text(case["text"].as_str(), &mut env_for(&case));
        let before = file.to_json();
        let typed = file.typed();
        file.apply(&typed);
        assert_eq!(
            file.to_json(),
            before,
            "{name}: an unchanged typed view must not change the file"
        );

        // Change one value and check only that key changes
        let mut changed: Settings = file.typed();
        changed.hotkey_percent += 1.0;
        file.apply(&changed);
        let mut a = Vec::new();
        let mut b = Vec::new();
        paths(&serde_json::from_str(&before).unwrap(), "", &mut a);
        paths(&serde_json::from_str(&file.to_json()).unwrap(), "", &mut b);
        assert_eq!(a, b, "{name}: keys changed");
        assert_eq!(
            file.typed().hotkey_percent,
            typed.hotkey_percent + 1.0,
            "{name}"
        );
    }
}

#[test]
fn save_is_atomic_and_keeps_a_backup() {
    let dir = std::env::temp_dir().join(format!("tt-settings-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(tt_settings::backup_path(&path));
    let case = &fixture()[0];

    let (mut file, report) = SettingsFile::load(&path, &mut env_for(case));
    assert!(report.file_missing);
    file.save(&path).unwrap();
    assert!(!tt_settings::backup_path(&path).exists());

    file.merge(serde_json::from_str(r#"{"theme": "dark"}"#).unwrap());
    file.save(&path).unwrap();
    let backup = std::fs::read_to_string(tt_settings::backup_path(&path)).unwrap();
    assert!(backup.contains("\"theme\": \"default\""));

    // A broken file falls back to the backup instead of the defaults, and is
    // kept aside
    std::fs::write(&path, "{ broken").unwrap();
    let (loaded, report) = SettingsFile::load(&path, &mut env_for(case));
    assert!(report.from_backup && report.read_error.is_some());
    assert_eq!(loaded.get("theme"), Some(&Value::from("default")));
    let aside = tt_settings::corrupt_path(&path);
    assert_eq!(aside.file_name().unwrap(), "settings.corrupt.json");
    assert_eq!(report.kept_aside.as_deref(), Some(aside.as_path()));
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), "{ broken");

    // Saving over a broken file doesn't replace the good backup with it
    loaded.save(&path).unwrap();
    let backup = std::fs::read_to_string(tt_settings::backup_path(&path)).unwrap();
    assert!(backup.contains("\"theme\": \"default\""));

    // A deleted file resets the settings; the backup isn't brought back
    std::fs::remove_file(&path).unwrap();
    let (loaded, report) = SettingsFile::load(&path, &mut env_for(case));
    assert!(report.file_missing && !report.from_backup && report.read_error.is_none());
    assert_eq!(loaded.get("theme"), Some(&Value::from("default")));
    let (loaded, _) = {
        std::fs::write(tt_settings::backup_path(&path), "{\"theme\": \"dark\"}").unwrap();
        SettingsFile::load(&path, &mut env_for(case))
    };
    assert_ne!(loaded.get("theme"), Some(&Value::from("dark")));

    // A byte-order mark doesn't reset the settings
    std::fs::write(&path, "\u{feff}{\"theme\": \"light\"}").unwrap();
    let (loaded, report) = SettingsFile::load(&path, &mut env_for(case));
    assert!(report.read_error.is_none());
    assert_eq!(loaded.get("theme"), Some(&Value::from("light")));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_local_settings_file_round_trips() {
    // Optional: point TT_SETTINGS_SAMPLE at a real settings.json to check it.
    // Real files hold private keys, so none is committed.
    let Ok(path) = std::env::var("TT_SETTINGS_SAMPLE") else {
        return;
    };
    let text = std::fs::read_to_string(path).unwrap();
    let case = &fixture()[0];
    let (mut file, _) = SettingsFile::from_text(Some(&text), &mut env_for(case));
    let before = file.to_json();
    file.apply(&file.typed());
    assert_eq!(file.to_json(), before);
    let original: Value = serde_json::from_str(&text).unwrap();
    let saved: Value = serde_json::from_str(&before).unwrap();
    let mut a = Vec::new();
    let mut b = Vec::new();
    paths(&original, "", &mut a);
    paths(&saved, "", &mut b);
    let lost: Vec<_> = a.iter().filter(|p| !b.contains(p)).collect();
    assert!(lost.is_empty(), "keys lost: {lost:?}");
}
