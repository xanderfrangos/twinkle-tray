//! Which build this is, and where it keeps its files (plan 13.1).
//!
//! Electron told its builds apart by package name (`twinkle-tray-appx`,
//! `-portable`, `-arm64`) and used that name as the settings folder's. The
//! Rust build keeps the folders:
//!
//! | Build | Settings, known displays, logs | Other files (`ddc-unstable.json`, the worker's lock) |
//! |---|---|---|
//! | Installed, x64 | `%APPDATA%\twinkle-tray` | the same |
//! | Installed, arm64 | `%APPDATA%\twinkle-tray-arm64` | the same |
//! | Store | `%APPDATA%\twinkle-tray-appx` (Windows keeps it in the package) | the same |
//! | Portable | `config\` beside the executable | `%APPDATA%\twinkle-tray-portable` |
//!
//! The portable build is the `portable` feature. The Store build is found at
//! run time: it is the only one with a package identity.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Installed,
    Portable,
    Store,
}

impl Variant {
    pub fn current() -> Variant {
        if cfg!(feature = "portable") {
            Variant::Portable
        } else if tt_windows_utils::app_startup::is_packaged() {
            Variant::Store
        } else {
            Variant::Installed
        }
    }

    /// Electron's `app.name`, which named the `%APPDATA%` folder.
    pub fn app_name(self) -> &'static str {
        match self {
            Variant::Store => "twinkle-tray-appx",
            Variant::Portable => "twinkle-tray-portable",
            Variant::Installed if cfg!(target_arch = "aarch64") => "twinkle-tray-arm64",
            Variant::Installed => "twinkle-tray",
        }
    }
}

/// The folders a build uses: `config` for settings, known displays, logs,
/// the Mica wallpaper and the update download; `user_data` for the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    pub config: PathBuf,
    pub user_data: PathBuf,
}

pub fn folders(variant: Variant, appdata: &Path, exe_dir: &Path) -> Folders {
    let user_data = appdata.join(variant.app_name());
    match variant {
        Variant::Portable => Folders {
            config: exe_dir.join("config"),
            user_data,
        },
        _ => Folders {
            config: user_data.clone(),
            user_data,
        },
    }
}

/// The Electron portable build kept its settings in `resources\config`
/// (`__dirname/../../config` from inside `app.asar`). When a Rust portable
/// build is unzipped over one and has no `config` folder yet, copy the old
/// files across, so the settings carry over. The old folder stays.
pub fn carry_over_portable_config(exe_dir: &Path) -> std::io::Result<bool> {
    let new = exe_dir.join("config");
    let old = exe_dir.join("resources").join("config");
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    copy_dir(&old, &new)?;
    Ok(true)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_build_keeps_the_electron_folders() {
        let appdata = Path::new(r"C:\Users\a\AppData\Roaming");
        let exe = Path::new(r"D:\Apps\Twinkle Tray");
        let installed = folders(Variant::Installed, appdata, exe);
        let name = if cfg!(target_arch = "aarch64") {
            "twinkle-tray-arm64"
        } else {
            "twinkle-tray"
        };
        assert_eq!(installed.config, appdata.join(name));
        assert_eq!(installed.user_data, appdata.join(name));
        let store = folders(Variant::Store, appdata, exe);
        assert_eq!(store.config, appdata.join("twinkle-tray-appx"));
        let portable = folders(Variant::Portable, appdata, exe);
        assert_eq!(portable.config, exe.join("config"));
        assert_eq!(portable.user_data, appdata.join("twinkle-tray-portable"));
    }

    #[test]
    fn an_electron_portable_folder_is_copied_once() {
        let dir = std::env::temp_dir().join(format!("tt-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = dir.join("resources").join("config");
        std::fs::create_dir_all(old.join("logs")).unwrap();
        std::fs::write(old.join("settings.json"), "{\"a\":1}").unwrap();
        std::fs::write(old.join("logs").join("session-1.log"), "x").unwrap();

        assert!(carry_over_portable_config(&dir).unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.join("config").join("settings.json")).unwrap(),
            "{\"a\":1}"
        );
        assert!(
            dir.join("config")
                .join("logs")
                .join("session-1.log")
                .is_file()
        );
        assert!(old.join("settings.json").is_file(), "the old folder stays");

        // A second start, or one with settings already, copies nothing
        std::fs::write(old.join("settings.json"), "{\"a\":2}").unwrap();
        assert!(!carry_over_portable_config(&dir).unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.join("config").join("settings.json")).unwrap(),
            "{\"a\":1}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_without_electron_files_gets_nothing() {
        let dir = std::env::temp_dir().join(format!("tt-portable-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!carry_over_portable_config(&dir).unwrap());
        assert!(!dir.join("config").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
