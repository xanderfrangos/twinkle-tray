//! Small desktop services the core asks for: the save dialog for the
//! diagnostics report, the desktop folder, `os.release()`, starting the
//! update installer, and the console switches.

use std::path::{Path, PathBuf};

/// `app.getPath("desktop")`.
pub fn desktop_dir() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the returned string is copied, then freed as documented.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let owned = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as _));
        owned.map(PathBuf::from)
    }
}

/// Node's `os.release()` on Windows: `major.minor.build` from `RtlGetVersion`,
/// which doesn't lie about the version the way `GetVersionEx` does.
pub fn os_release() -> String {
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a correctly sized, writable OSVERSIONINFOW.
    let status = unsafe { RtlGetVersion(&mut info) };
    if status.is_err() {
        return String::new();
    }
    format!(
        "{}.{}.{}",
        info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
    )
}

/// `dialog.showSaveDialog` for the diagnostics report: a text-file save
/// dialog opening at `default_path`. Runs on its own thread (the dialog
/// needs a single-threaded COM apartment and pumps its own messages), and
/// resolves to the chosen path, or `None` if it was cancelled.
pub async fn save_file_dialog(title: String, default_path: PathBuf) -> Option<PathBuf> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let started = std::thread::Builder::new()
        .name("save dialog".into())
        .spawn(move || {
            let _ = tx.send(show_save_dialog(&title, &default_path));
        });
    if let Err(e) = started {
        log::error!("Couldn't open the save dialog: {e}");
        return None;
    }
    match rx.await {
        Ok(Ok(path)) => path,
        Ok(Err(e)) => {
            log::error!("Couldn't show the save dialog: {e}");
            None
        }
        Err(_) => None,
    }
}

fn show_save_dialog(title: &str, default_path: &Path) -> windows::core::Result<Option<PathBuf>> {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_OVERWRITEPROMPT, FileSaveDialog, IFileSaveDialog, IShellItem,
        SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::{HSTRING, w};

    // SAFETY: COM is set up on this new thread for its lifetime; every
    // string passed lives until its call returns.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let dialog: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetTitle(&HSTRING::from(title))?;
            dialog.SetOkButtonLabel(w!("Save file"))?;
            let filters = [COMDLG_FILTERSPEC {
                pszName: w!(".txt"),
                pszSpec: w!("*.txt"),
            }];
            dialog.SetFileTypes(&filters)?;
            dialog.SetDefaultExtension(w!("txt"))?;
            let options = dialog.GetOptions()?;
            dialog.SetOptions(options | FOS_OVERWRITEPROMPT)?;
            if let Some(folder) = default_path.parent()
                && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                    &HSTRING::from(folder.as_os_str()),
                    None,
                )
            {
                dialog.SetFolder(&item)?;
            }
            if let Some(name) = default_path.file_name() {
                dialog.SetFileName(&HSTRING::from(name))?;
            }
            match dialog.Show(None) {
                Ok(()) => {}
                Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
                Err(e) => return Err(e),
            }
            let item = dialog.GetResult()?;
            let path = item.GetDisplayName(SIGDN_FILESYSPATH)?;
            let chosen = path.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(path.0 as _));
            Ok(chosen)
        })();
        CoUninitialize();
        result
    }
}

/// `spawn(updatePath, { detached: true, stdio: 'ignore' })`: start the
/// installer on its own, so it outlives this app, and retry once a second
/// later if it couldn't start, as `runUpdate` does.
pub fn start_detached(program: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let start = || {
        Command::new(program)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .spawn()
    };
    match start() {
        Ok(_) => Ok(()),
        Err(first) => {
            log::info!("Couldn't start the update ({first}). Trying again.");
            std::thread::sleep(std::time::Duration::from_secs(1));
            start().map(|_| ()).map_err(|e| e.to_string())
        }
    }
}

/// Shows output in the terminal the app was started from, if there is one.
/// The app is a Windows (GUI) program, so it has no console of its own;
/// `--dev`, `--console` and a second launch's printed reply use the parent's.
pub fn attach_parent_console() -> bool {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: plain call; fails harmlessly when there's no parent console or
    // one is already attached.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() }
}

/// `reopenAppWithConsole()` for `--show-console`: start the app again in a
/// new console window (`conhost.exe cmd.exe /c <exe> … --console`), without
/// the switch that asked for it. The caller then exits.
pub fn reopen_with_console(exe: &Path, args: &[String]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    let mut forwarded: Vec<String> = args
        .iter()
        .filter(|arg| !crate::host::has_switch(std::slice::from_ref(arg), "show-console"))
        .cloned()
        .collect();
    forwarded.push("--console".into());
    Command::new("conhost.exe")
        .arg("cmd.exe")
        .arg("/c")
        .arg(exe)
        .args(&forwarded)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Where the settings window's `open-url` sends the browser: the three
/// names the JavaScript knew, or any `http`/`https` address (the window's
/// links, as `openExternalHttpUrl` allowed). `None` for anything else.
pub fn link_target(url: &str) -> Option<String> {
    match url {
        "ms-store" => Some("ms-windows-store://pdp/?productid=9PLJWWSV01LK".into()),
        "privacy-policy" => Some("https://twinkletray.com/privacy-policy.html".into()),
        "troubleshooting-features" => Some(
            "https://github.com/xanderfrangos/twinkle-tray/wiki/Display-Detection-&-Support-Issues#disabling-monitor-detection-methods-available-in-v1140".into(),
        ),
        _ => {
            let lower = url.to_ascii_lowercase();
            (lower.starts_with("https://") || lower.starts_with("http://")).then(|| url.to_owned())
        }
    }
}

/// `shell.openExternal(url)` for [`link_target`]'s addresses.
pub fn open_link(url: &str) {
    let Some(target) = link_target(url) else {
        log::info!("Not opening {url}: not a web address");
        return;
    };
    shell_open(&target, None);
}

/// `exec(\`notepad.exe "${settingsPath}"\`)`.
pub fn open_in_notepad(path: &Path) {
    shell_open("notepad.exe", Some(&format!("\"{}\"", path.display())));
}

fn shell_open(file: &str, parameters: Option<&str>) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};
    let file = HSTRING::from(file);
    let parameters = parameters.map(HSTRING::from);
    // SAFETY: the strings are NUL-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &file,
            parameters
                .as_ref()
                .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success
    if result.0 as isize <= 32 {
        log::info!("Couldn't open {file}: {}", result.0 as isize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_open_only_web_addresses_and_the_known_names() {
        assert_eq!(
            link_target("privacy-policy").as_deref(),
            Some("https://twinkletray.com/privacy-policy.html")
        );
        assert!(
            link_target("ms-store")
                .unwrap()
                .starts_with("ms-windows-store://")
        );
        assert_eq!(
            link_target("https://twinkletray.com").as_deref(),
            Some("https://twinkletray.com")
        );
        assert_eq!(link_target("HTTP://x.y").as_deref(), Some("HTTP://x.y"));
        assert_eq!(link_target("file:///C:/Windows/notepad.exe"), None);
        assert_eq!(link_target("C:\\Windows"), None);
        assert_eq!(link_target("javascript:alert(1)"), None);
    }

    #[test]
    fn finds_the_desktop() {
        let desktop = desktop_dir().expect("a desktop folder");
        assert!(desktop.is_absolute(), "{}", desktop.display());
    }

    #[test]
    fn reports_the_os_release_like_node() {
        let release = os_release();
        let parts: Vec<u32> = release.split('.').map(|p| p.parse().unwrap()).collect();
        assert_eq!(parts.len(), 3, "{release}");
        assert!(parts[0] >= 10, "{release}");
        assert_eq!(parts[2], crate::win::windows_build_number(), "{release}");
    }
}
