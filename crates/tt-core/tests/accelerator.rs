//! Accelerator strings as the settings window saves them, parsed the way
//! Electron's `globalShortcut.register` does.
use tt_core::accelerator::{Accelerator, Hotkey, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, parse};

fn key(modifiers: u32, vk: u16) -> Option<Hotkey> {
    Some(Hotkey::Accelerator(Accelerator {
        modifiers,
        vk,
        alt_gr: false,
    }))
}

#[test]
fn strings_the_settings_window_saves() {
    let table: &[(&str, Option<Hotkey>)] = &[
        ("Control+num9", key(MOD_CONTROL, 0x69)),
        ("Control+num0", key(MOD_CONTROL, 0x60)),
        ("Control+Shift+F12", key(MOD_CONTROL | MOD_SHIFT, 0x7B)),
        ("Alt+Up", key(MOD_ALT, 0x26)),
        ("Alt+Down", key(MOD_ALT, 0x28)),
        ("Super+B", key(MOD_WIN, 0x42)),
        ("Control+Alt+Left", key(MOD_CONTROL | MOD_ALT, 0x25)),
        ("Control+Alt+Right", key(MOD_CONTROL | MOD_ALT, 0x27)),
        ("Shift+Space", key(MOD_SHIFT, 0x20)),
        ("Control+Minus", None), // "Minus" is not an Electron key name; "-" is
        ("Control+-", key(MOD_CONTROL, 0xBD)),
        ("Control+Plus", key(MOD_CONTROL | MOD_SHIFT, 0xBB)), // Plus implies Shift
        ("Control+=", key(MOD_CONTROL, 0xBB)),
        ("Control+numadd", key(MOD_CONTROL, 0x6B)),
        ("Control+numsub", key(MOD_CONTROL, 0x6D)),
        ("Control+nummult", key(MOD_CONTROL, 0x6A)),
        ("Control+numdiv", key(MOD_CONTROL, 0x6F)),
        ("Control+numdec", key(MOD_CONTROL, 0x6E)),
        ("F13", key(0, 0x7C)),
        ("F24", key(0, 0x87)),
        ("F25", None),
        ("F0", None),
        ("Control+1", key(MOD_CONTROL, 0x31)),
        ("Control+!", key(MOD_CONTROL | MOD_SHIFT, 0x31)),
        ("Alt+PageUp", key(MOD_ALT, 0x21)),
        ("Alt+PageDown", key(MOD_ALT, 0x22)),
        ("Control+Home", key(MOD_CONTROL, 0x24)),
        ("Control+End", key(MOD_CONTROL, 0x23)),
        ("Control+Insert", key(MOD_CONTROL, 0x2D)),
        ("Control+Delete", key(MOD_CONTROL, 0x2E)),
        ("Control+Backspace", key(MOD_CONTROL, 0x08)),
        ("Control+Enter", key(MOD_CONTROL, 0x0D)),
        ("Control+Escape", key(MOD_CONTROL, 0x1B)),
        ("Control+Tab", key(MOD_CONTROL, 0x09)),
        ("PrintScreen", key(0, 0x2C)),
        ("MediaPlayPause", key(0, 0xB3)),
        ("Control+;", key(MOD_CONTROL, 0xBA)),
        ("Control+[", key(MOD_CONTROL, 0xDB)),
        ("Control+'", key(MOD_CONTROL, 0xDE)),
        ("Control+`", key(MOD_CONTROL, 0xC0)),
        ("Control+/", key(MOD_CONTROL, 0xBF)),
        ("Control+\\", key(MOD_CONTROL, 0xDC)),
        ("BrightnessUp", Some(Hotkey::BrightnessUp)),
        ("BrightnessDown", Some(Hotkey::BrightnessDown)),
    ];
    for (accelerator, expected) in table {
        assert_eq!(parse(accelerator), *expected, "{accelerator:?}");
    }
}

#[test]
fn odd_strings_the_browser_can_produce() {
    let table: &[(&str, Option<Hotkey>)] = &[
        ("", None),
        ("Control", None), // only a modifier
        ("Control+Shift", None),
        ("Shift+AudioVolumeUp", None), // browser name; Electron says VolumeUp
        ("Shift+VolumeUp", key(MOD_SHIFT, 0xAF)),
        ("MediaTrackNext", None), // browser name; Electron says MediaNextTrack
        ("MediaNextTrack", key(0, 0xB0)),
        ("Control+Dead", None),
        ("Control+Unidentified", None),
        ("Control+Pause", None),
        ("Control+ContextMenu", None),
        ("Control+Control+A", key(MOD_CONTROL, 0x41)), // duplicate modifiers
        ("Shift+Shift+Shift+Z", key(MOD_SHIFT, 0x5A)),
        ("Control+A+B", key(MOD_CONTROL, 0x42)), // the last key wins
        ("Control+Dead+A", key(MOD_CONTROL, 0x41)), // unknown before the key is overwritten
        ("Control+A+Dead", None),                // unknown after the key replaces it
        ("Control++", None),                     // empty parts
        ("Control+", None),
        ("+A", key(0, 0x41)),
        ("control+a", key(MOD_CONTROL, 0x41)), // case-insensitive
        ("CONTROL+SHIFT+F1", key(MOD_CONTROL | MOD_SHIFT, 0x70)),
        (" Control + A ", key(MOD_CONTROL, 0x41)), // parts are trimmed
        ("Ctrl+CmdOrCtrl+CommandOrControl+A", key(MOD_CONTROL, 0x41)),
        ("Meta+A", key(MOD_WIN, 0x41)),
        ("Command+A", key(MOD_WIN, 0x41)),
        ("Option+A", key(MOD_ALT, 0x41)),
        ("Control+ß", None), // not ASCII
        ("Control+é", None),
        ("brightnessup", None), // the raw-input names are exact
        ("Control+BrightnessUp", None),
        ("F01", key(0, 0x70)),
        ("Fx", None),
        ("Return", key(0, 0x0D)),
        ("Esc", key(0, 0x1B)),
        ("Capslock", key(0, 0x14)),
        ("Numlock", key(0, 0x90)),
        ("Scrolllock", key(0, 0x91)),
        ("num10", None),
    ];
    for (accelerator, expected) in table {
        assert_eq!(parse(accelerator), *expected, "{accelerator:?}");
    }
}

#[test]
fn alt_gr_is_accepted_but_adds_no_modifier() {
    assert_eq!(
        parse("AltGr+A"),
        Some(Hotkey::Accelerator(Accelerator {
            modifiers: 0,
            vk: 0x41,
            alt_gr: true
        }))
    );
}
