//! Reads and writes that need no window, callable from any thread (the core
//! thread calls them): the theme and taskbar registry values, the accent
//! colours, and the Run key.

/// The registry's personalisation values
/// (`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`),
/// each `None` when missing. `getThemeRegistry`, `electron.js:2525`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Personalize {
    pub apps_use_light_theme: Option<u32>,
    pub enable_transparency: Option<u32>,
    pub system_uses_light_theme: Option<u32>,
    pub color_prevalence: Option<u32>,
}

/// The names `accent_palette` returns, in order: the `windows-accent-colors`
/// module's keys (`windows_accent_colors.cc:24`).
pub const PALETTE_NAMES: [&str; 9] = [
    "accent",
    "accentDark1",
    "accentDark2",
    "accentDark3",
    "accentLight1",
    "accentLight2",
    "accentLight3",
    "background",
    "foreground",
];

/// Electron's `hexColorDWORDToRGBA`: the colorization colour, `0xAARRGGBB`,
/// rotated to `0xRRGGBBAA` and written as 8 lower-case hex digits.
pub fn colorization_to_rgba(color: u32) -> String {
    format!("{:08x}", color.rotate_left(8))
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
    use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RRF_RT_REG_BINARY,
        RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegDeleteKeyValueW, RegGetValueW,
        RegOpenKeyExW, RegSetKeyValueW,
    };
    use windows::core::{BOOL, HSTRING, PCWSTR};

    const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    const STUCK_RECTS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3";
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const STARTUP_APPROVED_RUN: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    fn describe(error: WIN32_ERROR) -> String {
        windows::core::Error::from(error.to_hresult()).message()
    }

    /// An open registry key, closed when dropped.
    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: the key came from RegOpenKeyExW and is closed once.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }

    /// Opens an HKCU key for reading only.
    fn open_read(path: &str) -> Result<Key, String> {
        let mut key = HKEY::default();
        // SAFETY: the path lives for the call; `key` receives the handle.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path),
                None,
                KEY_READ,
                &mut key,
            )
        };
        if status.is_err() {
            return Err(format!("couldn't open HKCU\\{path}: {}", describe(status)));
        }
        Ok(Key(key))
    }

    fn dword(key: &Key, name: &str) -> Option<u32> {
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: `value` holds the 4 bytes the call writes.
        let status = unsafe {
            RegGetValueW(
                key.0,
                PCWSTR::null(),
                &HSTRING::from(name),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut size),
            )
        };
        status.is_ok().then_some(value)
    }

    /// `getThemeRegistry` (`electron.js:2525`). Port: the JavaScript opened
    /// the key with full access; reading needs only read access.
    pub fn read_personalize() -> Result<Personalize, String> {
        let key = open_read(PERSONALIZE)?;
        Ok(Personalize {
            apps_use_light_theme: dword(&key, "AppsUseLightTheme"),
            enable_transparency: dword(&key, "EnableTransparency"),
            system_uses_light_theme: dword(&key, "SystemUsesLightTheme"),
            color_prevalence: dword(&key, "ColorPrevalence"),
        })
    }

    /// The taskbar's `Settings` value from
    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3`
    /// (`electron.js:2559`), for `tt_core::taskbar::parse_stuck_rects`.
    pub fn read_stuck_rects() -> Result<Vec<u8>, String> {
        let key = open_read(STUCK_RECTS)?;
        let name = HSTRING::from("Settings");
        // The value can change size between the two calls; try a few times
        for _ in 0..3 {
            let mut size = 0u32;
            // SAFETY: a size query with no buffer.
            let status = unsafe {
                RegGetValueW(
                    key.0,
                    PCWSTR::null(),
                    &name,
                    RRF_RT_REG_BINARY,
                    None,
                    None,
                    Some(&mut size),
                )
            };
            if status.is_err() {
                return Err(format!(
                    "couldn't read StuckRects3 Settings: {}",
                    describe(status)
                ));
            }
            let mut bytes = vec![0u8; size as usize];
            // SAFETY: `bytes` holds `size` bytes.
            let status = unsafe {
                RegGetValueW(
                    key.0,
                    PCWSTR::null(),
                    &name,
                    RRF_RT_REG_BINARY,
                    None,
                    Some(bytes.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            if status.is_ok() {
                bytes.truncate(size as usize);
                return Ok(bytes);
            }
        }
        Err("couldn't read StuckRects3 Settings: it kept changing size".into())
    }

    /// `systemPreferences.getAccentColor()` on Windows: the DWM colorization
    /// colour as `rrggbbaa`. `None` when DWM doesn't answer.
    pub fn accent_color() -> Option<String> {
        let mut color = 0u32;
        let mut opaque = BOOL::default();
        // SAFETY: both outputs are valid.
        unsafe { DwmGetColorizationColor(&mut color, &mut opaque) }.ok()?;
        Some(colorization_to_rgba(color))
    }

    /// The Windows build number (`os.release()`'s third part). 0 when it
    /// can't be read.
    ///
    /// Port: Node reads it with `RtlGetVersion`; the registry's
    /// `CurrentBuildNumber` is the same number (as `tt-app` reads it).
    fn build_number() -> u32 {
        let mut buffer = [0u16; 32];
        let mut size = (buffer.len() * 2) as u32;
        // SAFETY: the buffer is writable and `size` holds its length in bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                windows::core::w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
                windows::core::w!("CurrentBuildNumber"),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status.is_err() {
            return 0;
        }
        let text = buffer.split(|c| *c == 0).next().unwrap_or_default();
        String::from_utf16_lossy(text).trim().parse().unwrap_or(0)
    }

    /// Port of the `windows-accent-colors` npm module (`index.js` and
    /// `windows_accent_colors.cc`): WinRT's `UISettings.GetColorValue` for
    /// each name in [`PALETTE_NAMES`], as `[r, g, b]`. Empty below Windows 10
    /// (build 10240) or if any read fails, as the JavaScript returns `{}`.
    pub fn accent_palette() -> Vec<(&'static str, [u8; 3])> {
        if build_number() < 10240 {
            return Vec::new();
        }
        let types = [
            UIColorType::Accent,
            UIColorType::AccentDark1,
            UIColorType::AccentDark2,
            UIColorType::AccentDark3,
            UIColorType::AccentLight1,
            UIColorType::AccentLight2,
            UIColorType::AccentLight3,
            UIColorType::Background,
            UIColorType::Foreground,
        ];
        let read = || -> windows::core::Result<Vec<(&'static str, [u8; 3])>> {
            let settings = UISettings::new()?;
            PALETTE_NAMES
                .iter()
                .zip(types)
                .map(|(name, kind)| {
                    let color = settings.GetColorValue(kind)?;
                    Ok((*name, [color.R, color.G, color.B]))
                })
                .collect()
        };
        read().unwrap_or_else(|e| {
            log::warn!("tt-shell: couldn't read the accent colours: {e}");
            Vec::new()
        })
    }

    /// `enableStartup` and `disableStartup` (`electron.js:2302`). `Some`
    /// writes `command` as is (the JavaScript passes the quoted executable
    /// path) as a `REG_SZ` named `value_name` under
    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. `None` deletes
    /// that value and the one of the same name under
    /// `…\Explorer\StartupApproved\Run`, where Task Manager keeps its
    /// on/off choice; values or keys already missing are fine.
    pub fn set_run_key(value_name: &str, command: Option<&str>) -> Result<(), String> {
        set_run_key_in(RUN, STARTUP_APPROVED_RUN, value_name, command)
    }

    /// [`set_run_key`] on any two HKCU key paths, so tests can use scratch
    /// keys.
    pub(crate) fn set_run_key_in(
        run: &str,
        approved: &str,
        value_name: &str,
        command: Option<&str>,
    ) -> Result<(), String> {
        let name = HSTRING::from(value_name);
        match command {
            Some(command) => {
                let data: Vec<u16> = command.encode_utf16().chain([0]).collect();
                // SAFETY: the strings and `data` live for the call; the
                // size is in bytes and includes the NUL. The key is created
                // when missing.
                let status = unsafe {
                    RegSetKeyValueW(
                        HKEY_CURRENT_USER,
                        &HSTRING::from(run),
                        &name,
                        REG_SZ.0,
                        Some(data.as_ptr().cast()),
                        (data.len() * 2) as u32,
                    )
                };
                if status.is_err() {
                    return Err(format!(
                        "couldn't write HKCU\\{run}\\{value_name}: {}",
                        describe(status)
                    ));
                }
                Ok(())
            }
            None => {
                for path in [run, approved] {
                    // SAFETY: the strings live for the call.
                    let status = unsafe {
                        RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(path), &name)
                    };
                    if status.is_err() && status != ERROR_FILE_NOT_FOUND {
                        return Err(format!(
                            "couldn't delete HKCU\\{path}\\{value_name}: {}",
                            describe(status)
                        ));
                    }
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorization_colours_become_rgba() {
        // Opaque Windows blue
        assert_eq!(colorization_to_rgba(0xFF00_78D7), "0078d7ff");
        assert_eq!(colorization_to_rgba(0xC40F_0F0F), "0f0f0fc4");
        assert_eq!(colorization_to_rgba(0), "00000000");
    }

    /// Reads only.
    #[cfg(windows)]
    #[test]
    fn reads_this_users_theme_and_colours() {
        let theme = read_personalize().expect("the Personalize key exists");
        assert!(
            theme.system_uses_light_theme.is_some_and(|v| v <= 1)
                || theme.system_uses_light_theme.is_none()
        );

        let accent = accent_color().expect("DWM answers");
        assert_eq!(accent.len(), 8);
        assert!(
            accent
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );

        let palette = accent_palette();
        let names: Vec<_> = palette.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, PALETTE_NAMES);

        // Not every machine has a taskbar position saved; when it does it
        // is the 40-odd bytes parse_stuck_rects reads
        if let Ok(bytes) = read_stuck_rects() {
            assert!(bytes.len() > 20, "{bytes:?}");
        }
    }

    /// Uses a scratch key under HKCU\Software, deleted at the end; the real
    /// Run key is never touched.
    #[cfg(windows)]
    #[test]
    fn writes_and_deletes_the_run_value_in_scratch_keys() {
        use windows::Win32::System::Registry::{
            HKEY_CURRENT_USER, REG_BINARY, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW,
            RegSetKeyValueW,
        };
        use windows::core::HSTRING;

        struct Scratch(String);
        impl Drop for Scratch {
            fn drop(&mut self) {
                // SAFETY: deletes only the scratch key this test made.
                let _ =
                    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.0.as_str())) };
            }
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let scratch = Scratch(format!(
            r"Software\TwinkleTrayTest-{:x}{:x}",
            std::process::id(),
            nanos
        ));
        let run = format!(r"{}\Run", scratch.0);
        let approved = format!(r"{}\StartupApproved\Run", scratch.0);
        let name = "electron.app.Twinkle Tray";

        let read = |path: &str| -> Option<String> {
            let mut buffer = [0u16; 260];
            let mut size = (buffer.len() * 2) as u32;
            // SAFETY: the buffer is writable and `size` holds its length in bytes.
            let status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(path),
                    &HSTRING::from(name),
                    RRF_RT_REG_SZ,
                    None,
                    Some(buffer.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            status.is_ok().then(|| {
                let text = buffer.split(|c| *c == 0).next().unwrap_or_default();
                String::from_utf16_lossy(text)
            })
        };

        // Deleting from keys that don't exist is fine
        win::set_run_key_in(&run, &approved, name, None).expect("nothing to delete");

        let command = r#""C:\Users\Someone\AppData\Local\Programs\twinkle-tray\Twinkle Tray.exe""#;
        win::set_run_key_in(&run, &approved, name, Some(command)).expect("written");
        assert_eq!(read(&run).as_deref(), Some(command));

        // Task Manager's choice, as a binary value
        let approval = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        // SAFETY: the strings and bytes live for the call.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(approved.as_str()),
                &HSTRING::from(name),
                REG_BINARY.0,
                Some(approval.as_ptr().cast()),
                approval.len() as u32,
            )
        };
        assert!(status.is_ok());

        win::set_run_key_in(&run, &approved, name, None).expect("deleted");
        assert_eq!(read(&run), None);
        // SAFETY: a size query on a value that should be gone.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(approved.as_str()),
                &HSTRING::from(name),
                windows::Win32::System::Registry::RRF_RT_ANY,
                None,
                None,
                None,
            )
        };
        assert!(status.is_err(), "the StartupApproved value is gone");

        // Deleting again is fine
        win::set_run_key_in(&run, &approved, name, None).expect("already gone");
    }
}
