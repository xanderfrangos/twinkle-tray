//! Checks a downloaded update before it runs (plan section 9 item 18): its
//! Authenticode signature must be valid and from the same publisher as the
//! running app. Today the Electron app only compares the file size.

use std::path::Path;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};
use windows::core::HSTRING;

/// What [`signer`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signature {
    /// A valid signature, with the signing certificate's name (the publisher
    /// Windows shows).
    Valid { publisher: String },
    /// No signature, or one Windows doesn't trust. The code is
    /// `WinVerifyTrust`'s (`TRUST_E_NOSIGNATURE` is 0x800B0100).
    Invalid { code: i32 },
}

/// Verify `path`'s embedded Authenticode signature, without network checks
/// for revocation, and name its signer.
pub fn signer(path: &Path) -> Signature {
    let path = HSTRING::from(path.as_os_str());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: windows::core::PCWSTR(path.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` and `file` point at live values; the state the verify
    // call opens is closed below whatever it returned.
    let code = unsafe { WinVerifyTrust(HWND(-1isize as _), &mut action, (&raw mut data).cast()) };
    let result = if code == 0 {
        // SAFETY: the state data is valid until the close below.
        match unsafe { publisher_of(data.hWVTStateData) } {
            Some(publisher) => Signature::Valid { publisher },
            None => Signature::Invalid { code },
        }
    } else {
        Signature::Invalid { code }
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: closes the state the verify call opened.
    unsafe {
        WinVerifyTrust(HWND(-1isize as _), &mut action, (&raw mut data).cast());
    }
    result
}

/// The first signer's certificate name.
///
/// # Safety
/// `state` must be open state data from a successful `WinVerifyTrust`.
unsafe fn publisher_of(state: HANDLE) -> Option<String> {
    // SAFETY: the provider data and its signer chain live as long as the
    // state data, which the caller keeps open.
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        let cert = (*(*signer).pasCertChain).pCert;
        if cert.is_null() {
            return None;
        }
        let length = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, None);
        if length <= 1 {
            return None;
        }
        let mut name = vec![0u16; length as usize];
        let written = CertGetNameStringW(
            cert,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            None,
            Some(&mut name),
        );
        let end = (written as usize).saturating_sub(1).min(name.len());
        Some(String::from_utf16_lossy(&name[..end]))
    }
}

/// Whether the installer at `installer` may run in place of the app at
/// `running`. A signed app only runs installers validly signed by the same
/// publisher. An unsigned app (a development build) keeps the Electron
/// app's rule: the size check the caller already did is all there is, and
/// this only logs.
pub fn check_installer(installer: &Path, running: &Path) -> Result<(), String> {
    decide(&signer(installer), &signer(running))
}

fn decide(installer: &Signature, running: &Signature) -> Result<(), String> {
    match (running, installer) {
        (Signature::Valid { publisher: ours }, Signature::Valid { publisher: theirs })
            if ours.eq_ignore_ascii_case(theirs) =>
        {
            Ok(())
        }
        (Signature::Valid { publisher: ours }, Signature::Valid { publisher: theirs }) => Err(
            format!("The update is signed by \"{theirs}\", not \"{ours}\". It won't be run."),
        ),
        (Signature::Valid { .. }, Signature::Invalid { code }) => Err(format!(
            "The update isn't validly signed (0x{:08X}). It won't be run.",
            *code as u32
        )),
        (Signature::Invalid { .. }, _) => {
            log::warn!("This build isn't signed, so the update's signature can't be compared.");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(name: &str) -> Signature {
        Signature::Valid {
            publisher: name.into(),
        }
    }

    #[test]
    fn only_the_same_publisher_may_replace_a_signed_app() {
        let none = Signature::Invalid {
            code: 0x800B0100u32 as i32,
        };
        assert_eq!(
            decide(&valid("Xander Frangos"), &valid("Xander Frangos")),
            Ok(())
        );
        assert_eq!(
            decide(&valid("XANDER FRANGOS"), &valid("Xander Frangos")),
            Ok(())
        );
        assert!(decide(&valid("Someone Else"), &valid("Xander Frangos")).is_err());
        let unsigned = decide(&none, &valid("Xander Frangos")).unwrap_err();
        assert!(unsigned.contains("0x800B0100"), "{unsigned}");
        // A development build can't compare, so it keeps the size check only
        assert_eq!(decide(&none, &none), Ok(()));
        assert_eq!(decide(&valid("Anyone"), &none), Ok(()));
    }

    #[test]
    fn an_unsigned_file_has_no_valid_signature() {
        let path = std::env::temp_dir().join(format!("tt-unsigned-{}.exe", std::process::id()));
        std::fs::write(&path, b"MZ not really a program").unwrap();
        assert!(matches!(signer(&path), Signature::Invalid { .. }));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn reads_the_publisher_of_a_signed_program() {
        // Programs with an embedded signature (most of Windows' own files
        // are signed through catalogues instead). Skips if none is here.
        let candidates = [
            std::env::var_os("ProgramFiles")
                .map(|p| std::path::PathBuf::from(p).join(r"nodejs\node.exe")),
            std::env::var_os("ProgramFiles")
                .map(|p| std::path::PathBuf::from(p).join(r"Git\git-bash.exe")),
            std::env::var_os("LOCALAPPDATA").map(|p| {
                std::path::PathBuf::from(p).join(r"Programs\twinkle-tray\Twinkle Tray.exe")
            }),
            Some(std::path::PathBuf::from(r"C:\Windows\explorer.exe")),
        ];
        let found = candidates
            .into_iter()
            .flatten()
            .filter(|path| path.exists())
            .find_map(|path| match signer(&path) {
                Signature::Valid { publisher } => Some((path, publisher)),
                Signature::Invalid { .. } => None,
            });
        match found {
            Some((path, publisher)) => {
                assert!(!publisher.is_empty(), "{}", path.display());
                assert_eq!(check_installer(&path, &path), Ok(()));
            }
            None => eprintln!("No program with an embedded signature found; skipped"),
        }
    }
}
