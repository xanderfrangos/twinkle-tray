//! App updates. Port of `src/electron.js`: `checkForUpdates` (5346),
//! `getLatestUpdate` (5398), `runUpdate` (5458), and the update messages
//! (`check-for-updates`, `ignore-update`, `clear-update`, `get-update`).
//!
//! The network, the download and starting the installer go through
//! [`crate::shell::ShellPlatform`]; `latestVersion` lives here.

use crate::app::App;
use log::info;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use tt_jsval::{Js, obj};
use tt_settings::js::{number_to_string, version_value};

/// The GitHub releases the update check reads.
pub const RELEASES_URL: &str = "https://api.github.com/repos/xanderfrangos/twinkle-tray/releases";

impl App {
    /// `latestVersion`: `false`, or the newest release found (`releaseURL`,
    /// `version`, `downloadURL`, `filesize`, `changelog`, `show`, `error`,
    /// and `downloading` once a download starts).
    pub fn latest_version(&self) -> Js {
        self.st().shell.latest_version.clone()
    }

    /// `sendToAllWindows('latest-version', latestVersion)`.
    pub fn send_latest_version(&self) {
        let latest = self.latest_version();
        self.send_to_all_windows("latest-version", &latest);
    }

    /// `updatePath`: where the installer is downloaded.
    pub fn update_path(&self) -> PathBuf {
        self.opts.config_dir.join("update.exe")
    }

    /// `checkForUpdates(force)`: look for a newer release on GitHub. Not
    /// forced, only with the `checkForUpdates` setting on and at most once a
    /// (local) day. Never for the portable and Store builds. Returns whether
    /// a check started; the answer comes later as `latest-version`.
    pub fn check_for_updates(&self, force: bool) -> bool {
        let today = self.local_minutes_and_date().1;
        if !force {
            if !self.settings().get("checkForUpdates").truthy() {
                return false;
            }
            if self.st().shell.last_check == Some(today) {
                return false;
            }
        }
        if self.is_portable() || self.is_appx() {
            return false;
        }
        self.st().shell.last_check = Some(today);
        info!("Checking for updates...");
        self.spawn(|app| async move { app.read_releases(force).await });
        true
    }

    /// The `fetch` half of `checkForUpdates`: keep the first release that
    /// suits the branch and isn't older than this version, and tell the
    /// windows when it's new and not dismissed.
    async fn read_releases(&self, force: bool) {
        let request = match self.shell_platform() {
            Some(platform) => platform.http_get(RELEASES_URL),
            None => return,
        };
        let response = match request.await {
            Ok(response) => response,
            Err(e) => {
                info!("Couldn't check for updates. {e}");
                return;
            }
        };
        let releases = match serde_json::from_str(&response.body) {
            Ok(releases) => Js::from_json(&releases),
            Err(e) => {
                info!("Couldn't read the releases (HTTP {}). {e}", response.status);
                return;
            }
        };
        // `for (let release of releases)` throws on anything but a list,
        // such as GitHub's rate-limit message
        if !releases.is_array() {
            info!(
                "Couldn't read the releases (HTTP {}): not a list.",
                response.status
            );
            return;
        }

        let settings = self.settings();
        let app_version = format!("v{}", self.opts.app_version);
        let app_version_value = version_value(&app_version);
        let mut found_version = false;
        for release in releases.items() {
            if settings.get("branch").strict_eq(&Js::from("master"))
                && release.get("prerelease").strict_eq(&Js::Bool(true))
            {
                continue;
            }

            // Skip versions older than current
            let tag = release.get("tag_name");
            let version_parsed = match &tag {
                // Utils.getVersionValue's default parameter
                Js::Undefined => version_value("v1.0.0"),
                Js::Str(tag) => version_value(tag),
                _ => {
                    info!("Couldn't read a release's tag.");
                    return;
                }
            };
            if version_parsed < app_version_value {
                continue;
            }

            let assets = release.get("assets");
            let asset = assets.get("0");
            if assets.is_nullish() || asset.is_nullish() {
                info!("Couldn't read the release's download.");
                return;
            }
            let latest = obj([
                ("releaseURL", release.get("html_url")),
                ("version", tag.clone()),
                ("downloadURL", asset.get("browser_download_url")),
                ("filesize", asset.get("size")),
                // Port: GitHub's checksum for the file, checked before it
                // runs (`start_installer`)
                ("sha256", release_sha256(&asset)),
                ("changelog", release.get("body")),
                ("show", false.into()),
                ("error", false.into()),
            ]);
            info!("Found version: {}", tag.to_js_string());
            self.st().shell.latest_version = latest;
            found_version = true;
            break;
        }

        let latest = self.latest_version();
        let version = latest.get("version");
        if found_version
            && !Js::from(app_version).loose_eq(&version)
            && (!settings.get("dismissedUpdate").loose_eq(&version) || force)
        {
            if !force {
                latest.put("show", true);
            }
            info!("Sending new version to windows.");
            self.send_to_all_windows("latest-version", &latest);
        }
    }

    /// `getLatestUpdate(version)`: download the release the window asked
    /// for, with progress messages, and run it 1.25 s after it's saved.
    pub async fn get_latest_update(&self, version: Js) {
        if let Err(e) = self.download_update(&version).await {
            info!("Couldn't download update! {e}");
            let latest = self.latest_version();
            latest.put("show", true);
            latest.put("downloading", false);
            self.send_latest_version();
        }
    }

    /// The `try` block of `getLatestUpdate`.
    async fn download_update(&self, version: &Js) -> Result<(), String> {
        if version.is_nullish() {
            return Err("No version to download.".into());
        }
        let url = version.get("downloadURL").to_js_string();
        info!("Downloading update from: {url}");

        self.latest_version().put("downloading", true);
        self.send_latest_version();

        // Remove old update
        let path = self.update_path();
        if path.exists() && std::fs::remove_file(&path).is_err() {
            info!("Couldn't delete old update file");
        }

        let filesize = version.get("filesize");
        let total = filesize.to_number();
        let last_size_update = Rc::new(Cell::new(0.0));
        let me = Rc::downgrade(&self.rc());
        let progress: crate::shell::DownloadProgress = {
            let filesize = filesize.clone();
            Rc::new(move |written: u64| {
                let size = written as f64;
                let last = last_size_update.get();
                if size >= last + total * 0.01 || last == 0.0 || Js::Num(size).strict_eq(&filesize)
                {
                    last_size_update.set(size);
                    let percent = (size / total * 100.0).floor();
                    if let Some(app) = me.upgrade() {
                        app.send_to_all_windows("updateProgress", &Js::Num(percent));
                    }
                    info!(
                        "Downloaded {}KB. [{}%]",
                        number_to_string(size / 1000.0),
                        number_to_string(percent)
                    );
                }
            })
        };
        let download = match self.shell_platform() {
            Some(platform) => platform.download(&url, &path, progress),
            None => return Err("Downloads aren't available.".into()),
        };
        info!("Downloading...!");
        let size = download.await? as f64;

        if !Js::Num(size).strict_eq(&filesize) {
            return Err(format!(
                "Update download was incomplete. Expected {} bytes, got {}",
                filesize.to_js_string(),
                number_to_string(size)
            ));
        }

        info!("Saved! Running...");
        self.set_timeout(1250.0, move |app| {
            app.run_update(&filesize);
        });
        Ok(())
    }

    /// `runUpdate(expectedSize)`: check the downloaded installer's size,
    /// start it and quit. On a problem, the windows show the update notice
    /// with its error. Returns whether it started.
    ///
    /// Port: the JavaScript quit even when the installer failed to start
    /// (retrying once a second later, from a quitting app). Here a failed
    /// start, or a signature that doesn't match (plan section 9, item 18),
    /// reports the error and keeps the app running.
    pub fn run_update(&self, expected_size: &Js) -> bool {
        match self.start_installer(expected_size) {
            Ok(()) => {
                self.quit_app();
                true
            }
            Err(e) => {
                info!("{e}");
                let latest = self.latest_version();
                latest.put("show", true);
                latest.put("error", true);
                self.send_latest_version();
                false
            }
        }
    }

    /// The `try` block of `runUpdate`, up to `app.quit()`.
    fn start_installer(&self, expected_size: &Js) -> Result<(), String> {
        let path = self.update_path();
        if !path.exists() {
            return Err("Update file doesn't exist!".into());
        }
        info!("Expected size: {}", expected_size.to_js_string());
        let file_size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len() as f64;
        if expected_size.truthy() && !Js::Num(file_size).loose_eq(expected_size) {
            // Wrong file size, will try to delete
            std::fs::remove_file(&path).map_err(|e| format!("Couldn't delete update file. {e}"))?;
            info!("Atempted to delete update file");
            return Err(format!(
                "Update is wrong file size! Expected: {}. Got: {}",
                expected_size.to_js_string(),
                number_to_string(file_size)
            ));
        }
        // Fix (plan section 9, item 18): the GitHub builds aren't signed
        // (decided in phase 6), so the check is the file's SHA-256 against
        // the one GitHub gives for the release file. GitHub has given one
        // for every file uploaded since mid-2025.
        let expected = self.latest_version().get("sha256");
        if let Some(expected) = expected.as_str() {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let actual = sha256_hex(&bytes);
            if actual != expected {
                let _ = std::fs::remove_file(&path);
                return Err(format!(
                    "Update doesn't match its checksum! Expected: {expected}. Got: {actual}"
                ));
            }
            info!("Checksum matches: {actual}");
        }
        match self.shell_platform() {
            Some(platform) => platform.run_installer(&path),
            None => Err("Can't start the installer.".into()),
        }
    }

    /// `check-for-updates`: the settings window's button.
    pub fn on_check_for_updates(&self) {
        self.latest_version().put("error", false);
        self.send_latest_version();
        self.check_for_updates(true);
    }

    /// `ignore-update`: the version the user dismissed.
    pub fn on_ignore_update(&self, dismissed_update: &Js) {
        self.write_settings(
            &obj([("dismissedUpdate", dismissed_update.clone())]),
            true,
            true,
        );
        self.latest_version().put("show", false);
        self.send_latest_version();
    }

    /// `clear-update`.
    pub fn on_clear_update(&self) {
        self.latest_version().put("show", false);
        self.send_latest_version();
    }

    /// `get-update`: download and run the version the window shows.
    pub fn on_get_update(&self, version: &Js) {
        self.latest_version().put("error", false);
        let version = version.clone();
        self.spawn(|app| async move { app.get_latest_update(version).await });
    }
}

/// GitHub's `digest` for a release file (`sha256:<hex>`), as lowercase hex,
/// or undefined when it has none.
fn release_sha256(asset: &Js) -> Js {
    let digest = asset.get("digest");
    match digest.as_str().and_then(|d| d.strip_prefix("sha256:")) {
        Some(hex) if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) => {
            Js::from(hex.to_ascii_lowercase())
        }
        _ => Js::Undefined,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
