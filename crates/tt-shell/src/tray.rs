//! The tray icon: the app's icon files, the tooltip, and telling a click
//! from a keyboard selection.
//!
//! Electron's `Tray` (`createTray`, `electron.js:4858`) did this before.
//! The window module makes the `Shell_NotifyIconW` calls.

use crate::{IconStyle, TrayIcon};

/// The six `.ico` files (`src/assets/tray-icons/{dark,light}`), compiled in.
pub(crate) fn ico_bytes(icon: TrayIcon) -> &'static [u8] {
    match (icon.light, icon.style) {
        (false, IconStyle::Icon) => include_bytes!("../../../src/assets/tray-icons/dark/icon.ico"),
        (false, IconStyle::Mdl2) => include_bytes!("../../../src/assets/tray-icons/dark/mdl2.ico"),
        (false, IconStyle::Fluent) => {
            include_bytes!("../../../src/assets/tray-icons/dark/fluent.ico")
        }
        (true, IconStyle::Icon) => include_bytes!("../../../src/assets/tray-icons/light/icon.ico"),
        (true, IconStyle::Mdl2) => include_bytes!("../../../src/assets/tray-icons/light/mdl2.ico"),
        (true, IconStyle::Fluent) => {
            include_bytes!("../../../src/assets/tray-icons/light/fluent.ico")
        }
    }
}

/// One image in an `.ico` file's directory (`ICONDIRENTRY`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IcoEntry {
    /// 0 means 256.
    pub width: u8,
    pub height: u8,
    pub color_count: u8,
    pub planes: u16,
    pub bit_count: u16,
    /// The image's size and where it starts in the file.
    pub size: u32,
    pub offset: u32,
}

/// The directory of an `.ico` file; `None` when it isn't one or an image
/// lies outside the file.
pub(crate) fn parse_ico(data: &[u8]) -> Option<Vec<IcoEntry>> {
    let word = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let dword = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    // ICONDIR: reserved 0, type 1 (icon), count
    if word(0)? != 0 || word(2)? != 1 {
        return None;
    }
    let count = word(4)? as usize;
    let entries = (0..count)
        .map(|i| {
            let at = 6 + i * 16;
            Some(IcoEntry {
                width: *data.get(at)?,
                height: *data.get(at + 1)?,
                color_count: *data.get(at + 2)?,
                planes: word(at + 4)?,
                bit_count: word(at + 6)?,
                size: dword(at + 8)?,
                offset: dword(at + 12)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let fits = entries.iter().all(|e| {
        (e.offset as usize)
            .checked_add(e.size as usize)
            .is_some_and(|end| end <= data.len())
    });
    (count > 0 && fits).then_some(entries)
}

/// The same directory in the resource format `LookupIconIdFromDirectoryEx`
/// reads (`GRPICONDIR`): each 16-byte file entry becomes a 14-byte entry
/// whose last field is an id, here the entry's index plus 1.
pub(crate) fn resource_directory(entries: &[IcoEntry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + entries.len() * 14);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (index, entry) in entries.iter().enumerate() {
        out.extend_from_slice(&[entry.width, entry.height, entry.color_count, 0]);
        out.extend_from_slice(&entry.planes.to_le_bytes());
        out.extend_from_slice(&entry.bit_count.to_le_bytes());
        out.extend_from_slice(&entry.size.to_le_bytes());
        out.extend_from_slice(&(index as u16 + 1).to_le_bytes());
    }
    out
}

/// `NOTIFYICONDATAW::szTip`: the text cut to the 127 UTF-16 units that fit
/// before the terminating NUL, never in the middle of a surrogate pair.
pub(crate) fn tooltip_units(text: &str) -> [u16; 128] {
    let mut tip = [0u16; 128];
    let mut length = 0;
    for c in text.chars() {
        let mut units = [0u16; 2];
        let encoded = c.encode_utf16(&mut units);
        if length + encoded.len() > tip.len() - 1 {
            break;
        }
        tip[length..length + encoded.len()].copy_from_slice(encoded);
        length += encoded.len();
    }
    tip
}

/// The tray notifications that can mean "open the panel".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrayInput {
    /// `WM_LBUTTONDOWN`: a click, as Electron's tray "click" fires on
    /// button down.
    LeftDown,
    /// `WM_LBUTTONUP` or `WM_LBUTTONDBLCLK`: part of a click, not one.
    LeftOther,
    /// `NIN_SELECT`: sent after a left click, and for Enter on the icon.
    Select,
    /// `NIN_KEYSELECT`: the icon chosen with the keyboard.
    KeySelect,
}

/// Turns [`TrayInput`]s into one click each.
///
/// With `NOTIFYICON_VERSION_4` a left click sends `WM_LBUTTONDOWN`, then
/// `WM_LBUTTONUP`, then `NIN_SELECT`; the keyboard sends `NIN_KEYSELECT`,
/// and for Enter `NIN_SELECT` as well. Counting each would toggle the panel
/// twice. So: a button down is a click; a `NIN_SELECT` close behind a mouse
/// button is part of that click; any other select is a keyboard click, and
/// a second one close behind it is the same key.
#[derive(Debug, Default)]
pub(crate) struct ClickFilter {
    last_mouse: Option<u64>,
    last_keyboard: Option<u64>,
}

/// How close (ms) a select must follow a mouse button, or another
/// keyboard select, to belong to it.
pub(crate) const SAME_CLICK_MS: u64 = 500;

impl ClickFilter {
    /// Whether `input` at `now` (ms, any steady clock) is a new click.
    pub(crate) fn accept(&mut self, input: TrayInput, now: u64) -> bool {
        let recent =
            |last: Option<u64>| last.is_some_and(|t| now.saturating_sub(t) < SAME_CLICK_MS);
        match input {
            TrayInput::LeftDown => {
                self.last_mouse = Some(now);
                true
            }
            TrayInput::LeftOther => {
                self.last_mouse = Some(now);
                false
            }
            TrayInput::Select if recent(self.last_mouse) => false,
            TrayInput::Select | TrayInput::KeySelect => {
                if recent(self.last_keyboard) {
                    return false;
                }
                self.last_keyboard = Some(now);
                true
            }
        }
    }
}

#[cfg(windows)]
pub(crate) use win::{IconHandle, load_icon};

#[cfg(windows)]
mod win {
    use super::{parse_ico, resource_directory};
    use crate::TrayIcon;
    use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, DestroyIcon, HICON, LR_DEFAULTCOLOR, LookupIconIdFromDirectoryEx,
        SM_CXSMICON,
    };

    /// An icon handle, destroyed when dropped.
    #[derive(Debug)]
    pub(crate) struct IconHandle(pub HICON);

    impl Drop for IconHandle {
        fn drop(&mut self) {
            // SAFETY: the icon came from CreateIconFromResourceEx and is
            // destroyed once.
            let _ = unsafe { DestroyIcon(self.0) };
        }
    }

    /// `bytes` copied into memory aligned for the structures inside.
    fn aligned(bytes: &[u8]) -> Vec<u64> {
        let mut buffer = vec![0u64; bytes.len().div_ceil(8)];
        // SAFETY: the buffer holds at least `bytes.len()` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.as_mut_ptr().cast(), bytes.len())
        };
        buffer
    }

    /// The image of an `.ico` file Windows thinks best for `size` pixels,
    /// as an icon of that size.
    pub(crate) fn icon_from_ico(data: &[u8], size: i32) -> Option<IconHandle> {
        let entries = parse_ico(data)?;
        let directory = aligned(&resource_directory(&entries));
        // SAFETY: a well-formed GRPICONDIR (built above) in aligned memory.
        let id = unsafe {
            LookupIconIdFromDirectoryEx(
                directory.as_ptr().cast(),
                true,
                size,
                size,
                LR_DEFAULTCOLOR,
            )
        };
        let entry = entries.get(usize::try_from(id).ok()?.checked_sub(1)?)?;
        let start = entry.offset as usize;
        let image = aligned(data.get(start..start + entry.size as usize)?);
        // SAFETY: the slice covers the aligned copy of the image's bytes.
        let image =
            unsafe { std::slice::from_raw_parts(image.as_ptr().cast::<u8>(), entry.size as usize) };
        // SAFETY: one icon image (a DIB or PNG) from the file.
        unsafe { CreateIconFromResourceEx(image, true, 0x0003_0000, size, size, LR_DEFAULTCOLOR) }
            .ok()
            .filter(|icon| !icon.is_invalid())
            .map(IconHandle)
    }

    /// The small-icon size at the system DPI, which the notification area
    /// uses.
    pub(crate) fn small_icon_size() -> i32 {
        // SAFETY: no arguments beyond plain values.
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
        if size > 0 { size } else { 16 }
    }

    pub(crate) fn load_icon(icon: TrayIcon) -> Option<IconHandle> {
        let loaded = icon_from_ico(super::ico_bytes(icon), small_icon_size());
        if loaded.is_none() {
            log::warn!("tt-shell: couldn't make the tray icon {icon:?}");
        }
        loaded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [TrayIcon; 6] = [
        TrayIcon {
            light: false,
            style: IconStyle::Icon,
        },
        TrayIcon {
            light: false,
            style: IconStyle::Mdl2,
        },
        TrayIcon {
            light: false,
            style: IconStyle::Fluent,
        },
        TrayIcon {
            light: true,
            style: IconStyle::Icon,
        },
        TrayIcon {
            light: true,
            style: IconStyle::Mdl2,
        },
        TrayIcon {
            light: true,
            style: IconStyle::Fluent,
        },
    ];

    #[test]
    fn every_icon_file_has_a_readable_directory() {
        for icon in ALL {
            let entries = parse_ico(ico_bytes(icon)).expect("an icon file");
            assert!(entries.iter().any(|e| e.width == 16), "{icon:?}");
            assert!(entries.iter().any(|e| e.width == 32), "{icon:?}");
            let directory = resource_directory(&entries);
            assert_eq!(directory.len(), 6 + 14 * entries.len());
            // The last entry's id is its position
            assert_eq!(
                directory[directory.len() - 2..],
                (entries.len() as u16).to_le_bytes()
            );
        }
    }

    #[test]
    fn rejects_what_isnt_an_icon_file() {
        assert_eq!(parse_ico(b""), None);
        assert_eq!(parse_ico(b"\x89PNG\r\n\x1a\n"), None);
        // One entry pointing past the end
        let mut bad = vec![0, 0, 1, 0, 1, 0];
        bad.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0]);
        bad.extend_from_slice(&100u32.to_le_bytes());
        bad.extend_from_slice(&22u32.to_le_bytes());
        assert_eq!(parse_ico(&bad), None);
    }

    #[test]
    fn tooltips_are_cut_to_fit() {
        let short = tooltip_units("Twinkle Tray (50%)");
        assert_eq!(String::from_utf16_lossy(&short[..18]), "Twinkle Tray (50%)");
        assert_eq!(short[18], 0);

        let long = tooltip_units(&"x".repeat(300));
        assert_eq!(long.iter().filter(|u| **u == u16::from(b'x')).count(), 127);
        assert_eq!(long[127], 0);

        // 126 units, then an emoji (two units) that would end on the NUL
        let text = format!("{}😀", "x".repeat(126));
        let cut = tooltip_units(&text);
        assert_eq!(cut[125], u16::from(b'x'));
        assert_eq!(cut[126], 0, "the pair is dropped whole");
    }

    #[test]
    fn a_mouse_click_is_one_click() {
        let mut filter = ClickFilter::default();
        assert!(filter.accept(TrayInput::LeftDown, 1000));
        assert!(!filter.accept(TrayInput::LeftOther, 1080));
        assert!(!filter.accept(TrayInput::Select, 1081));
        // A double click: down, up, select, double-click, up, select
        assert!(filter.accept(TrayInput::LeftDown, 5000));
        assert!(!filter.accept(TrayInput::LeftOther, 5050));
        assert!(!filter.accept(TrayInput::Select, 5051));
        assert!(!filter.accept(TrayInput::LeftOther, 5200));
        assert!(!filter.accept(TrayInput::LeftOther, 5250));
        assert!(!filter.accept(TrayInput::Select, 5251));
        // A slow click: held for 2 s
        assert!(filter.accept(TrayInput::LeftDown, 10_000));
        assert!(!filter.accept(TrayInput::LeftOther, 12_000));
        assert!(!filter.accept(TrayInput::Select, 12_001));
    }

    #[test]
    fn a_keyboard_selection_is_one_click() {
        let mut filter = ClickFilter::default();
        // Enter: select and key-select together
        assert!(filter.accept(TrayInput::KeySelect, 1000));
        assert!(!filter.accept(TrayInput::Select, 1001));
        // Space, later
        assert!(filter.accept(TrayInput::KeySelect, 3000));
        // A select long after any mouse button is the keyboard
        assert!(filter.accept(TrayInput::Select, 6000));
    }

    #[cfg(windows)]
    #[test]
    fn windows_picks_the_image_for_the_size() {
        for icon in ALL {
            for size in [16, 20, 24, 32, 40] {
                let handle = win::icon_from_ico(ico_bytes(icon), size);
                assert!(handle.is_some(), "{icon:?} at {size}");
            }
        }
        assert!(win::small_icon_size() >= 16);
    }
}
