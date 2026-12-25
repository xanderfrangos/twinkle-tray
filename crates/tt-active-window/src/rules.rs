//! The plain rules from `ActiveWindow.cpp`, kept apart from the Win32 calls
//! so they can be tested anywhere.

// Only the Windows code calls these
#![cfg_attr(not(windows), allow(dead_code))]

/// The language and code page `getProcessName` falls back on when a file
/// lists no translations: US English, Windows-1252 (`ActiveWindow.cpp:170`).
const DEFAULT_TRANSLATION: (u16, u16) = (0x0409, 0x04E4);

/// The file name at the end of a path: what follows the last backslash, or
/// the whole path when it has none (`basename`, `ActiveWindow.cpp:227`).
/// Forward slashes are not separators, as in the C++; Windows reports
/// process paths with backslashes.
pub(crate) fn basename(path: &str) -> &str {
    path.rsplit_once('\\').map_or(path, |(_, name)| name)
}

/// Whether a process path is the frame host that shows Store apps' windows
/// (`isUWPApp`, `ActiveWindow.cpp:237`). The file name must match exactly,
/// case included, as in the C++.
pub(crate) fn is_frame_host(path: &str) -> bool {
    basename(path) == "ApplicationFrameHost.exe"
}

/// The `application` reported for an executable: its file description, or
/// its file name when the description is empty (`ActiveWindow.cpp:67`).
pub(crate) fn application_name(description: &str, path: &str) -> String {
    if description.is_empty() {
        basename(path).to_string()
    } else {
        description.to_string()
    }
}

/// The language and code page to read version strings in: the first entry
/// of the file's `\VarFileInfo\Translation` table, given as its 16-bit words
/// (language, then code page), or US English when the table is missing
/// (`ActiveWindow.cpp:170`).
///
/// Port: a table shorter than one entry counts as missing; the C++ would
/// read past its end.
pub(crate) fn first_translation(table: &[u16]) -> (u16, u16) {
    match table {
        [language, code_page, ..] => (*language, *code_page),
        _ => DEFAULT_TRANSLATION,
    }
}

/// The version-resource key of a file's description in one language and
/// code page, as `VerQueryValueW` takes it: four upper-case hex digits each
/// (`ActiveWindow.cpp:182`).
pub(crate) fn file_description_key(language: u16, code_page: u16) -> String {
    format!("\\StringFileInfo\\{language:04X}{code_page:04X}\\FileDescription")
}

/// UTF-16 text up to its first NUL, or all of it when there is none. The
/// C++ builds its strings from NUL-terminated buffers (`ActiveWindow.cpp:203`).
pub(crate) fn text_until_nul(text: &[u16]) -> String {
    let end = text
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basename_is_what_follows_the_last_backslash() {
        assert_eq!(basename(r"C:\Windows\explorer.exe"), "explorer.exe");
        assert_eq!(basename(r"\\server\share\tool.exe"), "tool.exe");
        assert_eq!(basename("notepad.exe"), "notepad.exe");
        assert_eq!(basename(r"C:\folder\"), "");
        assert_eq!(basename(""), "");
        // Forward slashes are not separators
        assert_eq!(basename("C:/Tools/app.exe"), "C:/Tools/app.exe");
    }

    #[test]
    fn only_the_frame_host_counts_as_a_store_app_window() {
        assert!(is_frame_host(
            r"C:\Windows\System32\ApplicationFrameHost.exe"
        ));
        assert!(is_frame_host("ApplicationFrameHost.exe"));
        // An exact match, as in the C++
        assert!(!is_frame_host(
            r"C:\Windows\System32\applicationframehost.exe"
        ));
        assert!(!is_frame_host(r"C:\Windows\explorer.exe"));
        assert!(!is_frame_host(r"C:\Tools\ApplicationFrameHost.exe.bak"));
        assert!(!is_frame_host(""));
    }

    #[test]
    fn application_is_the_description_or_else_the_file_name() {
        assert_eq!(
            application_name("Windows Explorer", r"C:\Windows\explorer.exe"),
            "Windows Explorer"
        );
        assert_eq!(application_name("", r"C:\Games\game.exe"), "game.exe");
        // A description of spaces still counts, as in the C++
        assert_eq!(application_name(" ", r"C:\a.exe"), " ");
        // No path and no description: nothing to report
        assert_eq!(application_name("", ""), "");
    }

    #[test]
    fn the_first_translation_wins_and_us_english_is_the_fallback() {
        // German, Unicode; then US English, Windows-1252
        assert_eq!(
            first_translation(&[0x0407, 0x04B0, 0x0409, 0x04E4]),
            (0x0407, 0x04B0)
        );
        assert_eq!(first_translation(&[0x0409, 0x04B0]), (0x0409, 0x04B0));
        assert_eq!(first_translation(&[]), (0x0409, 0x04E4));
        // Half an entry is no entry
        assert_eq!(first_translation(&[0x0407]), (0x0409, 0x04E4));
    }

    #[test]
    fn the_description_key_uses_four_upper_case_hex_digits_each() {
        assert_eq!(
            file_description_key(0x0409, 0x04E4),
            r"\StringFileInfo\040904E4\FileDescription"
        );
        assert_eq!(
            file_description_key(0x0409, 0x04B0),
            r"\StringFileInfo\040904B0\FileDescription"
        );
        // Language neutral, code page 0: still padded to four digits
        assert_eq!(
            file_description_key(0, 0),
            r"\StringFileInfo\00000000\FileDescription"
        );
        assert_eq!(
            file_description_key(0xABCD, 0xEF01),
            r"\StringFileInfo\ABCDEF01\FileDescription"
        );
    }

    #[test]
    fn text_stops_at_the_first_nul() {
        let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(text_until_nul(&wide("Notepad\0")), "Notepad");
        assert_eq!(text_until_nul(&wide("Notepad")), "Notepad");
        assert_eq!(text_until_nul(&wide("Note\0pad\0")), "Note");
        assert_eq!(text_until_nul(&wide("\0")), "");
        assert_eq!(text_until_nul(&[]), "");
        assert_eq!(text_until_nul(&wide("Café 🌙\0")), "Café 🌙");
        // A lone surrogate can't be kept in a String
        assert_eq!(text_until_nul(&[0x41, 0xD800, 0x42]), "A\u{FFFD}B");
    }
}
