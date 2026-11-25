//! Hotkey accelerator strings, as saved in `settings.hotkeys[].accelerator`.
//!
//! The settings window builds them from browser key names joined with `+`
//! (`cleanUpKeyboardKeys` in `SettingsWindow.jsx`), for example
//! `"Control+num9"` or `"Control+Shift+F12"`, and Electron's
//! `globalShortcut.register` parses them. This follows Electron's parser
//! (`StringToAccelerator` and `KeyboardCodeFromStr` in
//! `shell/common/keyboard_util.cc`) so the same hotkeys work and the same ones
//! stay inactive:
//!
//! - The string must be ASCII. It is split on `+` and each part trimmed.
//! - Parts are case-insensitive. A modifier adds to the modifiers; any other
//!   part replaces the key, so an unknown part after the key (or an empty
//!   part, as in `"Control++"`) makes the whole accelerator invalid.
//! - A one-character part is a key by its character. Shifted characters
//!   (`!`, `:`, `+`, `"` and so on) and the name `Plus` add Shift.
//! - Without a key (`"Control"` alone) the accelerator is invalid.
//!
//! `BrightnessUp` and `BrightnessDown` are not Electron accelerators. The app
//! handles them through raw input, so they parse to their own variants.

/// `RegisterHotKey` modifier flags.
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

/// A parsed hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hotkey {
    /// A key with modifiers, registered with `RegisterHotKey`.
    Accelerator(Accelerator),
    /// The keyboard's brightness-up key, read through raw input.
    BrightnessUp,
    /// The keyboard's brightness-down key, read through raw input.
    BrightnessDown,
}

/// A key and modifiers in `RegisterHotKey` terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accelerator {
    /// `MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN`.
    pub modifiers: u32,
    /// Windows virtual-key code.
    pub vk: u16,
    /// `AltGr` was named. Electron accepts it but Chromium's Windows hotkey
    /// listener has no flag for it, so it does not change the registration.
    pub alt_gr: bool,
}

/// Parses a saved accelerator. `None` when Electron would refuse it, which
/// leaves the hotkey inactive.
pub fn parse(accelerator: &str) -> Option<Hotkey> {
    match accelerator {
        "BrightnessUp" => return Some(Hotkey::BrightnessUp),
        "BrightnessDown" => return Some(Hotkey::BrightnessDown),
        _ => {}
    }
    parse_electron(accelerator).map(Hotkey::Accelerator)
}

enum Token {
    Modifier(u32),
    AltGr,
    Key(u16),
}

/// Electron's `StringToAccelerator`, for Windows.
pub fn parse_electron(accelerator: &str) -> Option<Accelerator> {
    if !accelerator.is_ascii() {
        return None;
    }
    let mut modifiers = 0;
    let mut alt_gr = false;
    let mut key = None;
    let mut shifted = false;
    for part in accelerator.split('+') {
        // base::TRIM_WHITESPACE on an ASCII string trims space, tab, LF, VT, FF and CR.
        let part = part.trim_matches([' ', '\t', '\n', '\x0B', '\x0C', '\r']);
        let token = token(&part.to_ascii_lowercase(), &mut shifted);
        if shifted {
            modifiers |= MOD_SHIFT;
        }
        match token {
            Some(Token::Modifier(flag)) => modifiers |= flag,
            Some(Token::AltGr) => alt_gr = true,
            Some(Token::Key(vk)) => key = Some(vk),
            None => key = None,
        }
    }
    key.map(|vk| Accelerator {
        modifiers,
        vk,
        alt_gr,
    })
}

/// One lower-cased part. `None` is Electron's `VKEY_UNKNOWN`.
fn token(part: &str, shifted: &mut bool) -> Option<Token> {
    if part.len() == 1 {
        return char_key(part.as_bytes()[0], shifted).map(Token::Key);
    }
    let key = |vk: u16| Some(Token::Key(vk));
    match part {
        "ctrl" | "control" | "commandorcontrol" | "cmdorctrl" => Some(Token::Modifier(MOD_CONTROL)),
        "super" | "cmd" | "command" | "meta" => Some(Token::Modifier(MOD_WIN)),
        "alt" | "option" => Some(Token::Modifier(MOD_ALT)),
        "shift" => Some(Token::Modifier(MOD_SHIFT)),
        "altgr" => Some(Token::AltGr),
        "plus" => {
            *shifted = true;
            key(0xBB) // VK_OEM_PLUS
        }
        "capslock" => key(0x14),
        "numlock" => key(0x90),
        "scrolllock" => key(0x91),
        "tab" => key(0x09),
        "num0" | "num1" | "num2" | "num3" | "num4" | "num5" | "num6" | "num7" | "num8" | "num9" => {
            key(0x60 + u16::from(part.as_bytes()[3] - b'0')) // VK_NUMPAD0..9
        }
        "numadd" => key(0x6B),
        "numsub" => key(0x6D),
        "nummult" => key(0x6A),
        "numdiv" => key(0x6F),
        "numdec" => key(0x6E),
        "space" => key(0x20),
        "backspace" => key(0x08),
        "delete" => key(0x2E),
        "insert" => key(0x2D),
        "enter" | "return" => key(0x0D),
        "up" => key(0x26),
        "down" => key(0x28),
        "left" => key(0x25),
        "right" => key(0x27),
        "home" => key(0x24),
        "end" => key(0x23),
        "pageup" => key(0x21),
        "pagedown" => key(0x22),
        "esc" | "escape" => key(0x1B),
        "volumemute" => key(0xAD),
        "volumeup" => key(0xAF),
        "volumedown" => key(0xAE),
        "medianexttrack" => key(0xB0),
        "mediaprevioustrack" => key(0xB1),
        "mediastop" => key(0xB2),
        "mediaplaypause" => key(0xB3),
        "printscreen" => key(0x2C),
        _ => function_key(part).map(Token::Key),
    }
}

/// `F1` to `F24`.
fn function_key(part: &str) -> Option<u16> {
    let number = part.strip_prefix('f')?;
    // Chromium's StringToInt: optional sign, then decimal digits only.
    let digits = number.strip_prefix('+').unwrap_or(number);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = digits.parse().ok()?;
    (1..25).contains(&n).then(|| 0x70 + n as u16 - 1) // VK_F1..VK_F24
}

/// Electron's `KeyboardCodeFromCharCode`.
fn char_key(c: u8, shifted: &mut bool) -> Option<u16> {
    let c = c.to_ascii_lowercase();
    let mut shift = |vk: u16| {
        *shifted = true;
        Some(vk)
    };
    match c {
        0x08 => Some(0x08),
        0x7F => Some(0x2E),
        0x09 => Some(0x09),
        0x0D => Some(0x0D),
        0x1B => Some(0x1B),
        b' ' => Some(0x20),
        b'a'..=b'z' => Some(u16::from(c - b'a') + 0x41),
        b'0'..=b'9' => Some(u16::from(c - b'0') + 0x30),
        b')' => shift(0x30),
        b'!' => shift(0x31),
        b'@' => shift(0x32),
        b'#' => shift(0x33),
        b'$' => shift(0x34),
        b'%' => shift(0x35),
        b'^' => shift(0x36),
        b'&' => shift(0x37),
        b'*' => shift(0x38),
        b'(' => shift(0x39),
        b';' => Some(0xBA),
        b':' => shift(0xBA),
        b'=' => Some(0xBB),
        b'+' => shift(0xBB),
        b',' => Some(0xBC),
        b'<' => shift(0xBC),
        b'-' => Some(0xBD),
        b'_' => shift(0xBD),
        b'.' => Some(0xBE),
        b'>' => shift(0xBE),
        b'/' => Some(0xBF),
        b'?' => shift(0xBF),
        b'`' => Some(0xC0),
        b'~' => shift(0xC0),
        b'[' => Some(0xDB),
        b'{' => shift(0xDB),
        b'\\' => Some(0xDC),
        b'|' => shift(0xDC),
        b']' => Some(0xDD),
        b'}' => shift(0xDD),
        b'\'' => Some(0xDE),
        b'"' => shift(0xDE),
        _ => None,
    }
}
