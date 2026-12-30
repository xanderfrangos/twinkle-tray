// Keys that type a character, by Windows virtual-key code. Hotkeys are
// registered by this code, so these keys are named after it rather than after
// the character they type. That character depends on the keyboard layout and
// the modifiers held (Ctrl+Alt types the AltGr character), and Electron can't
// register a hotkey with a non-ASCII character in it.
const characterKeyNames = {
    186: ";",
    187: "=",
    188: ",",
    189: "-",
    190: ".",
    191: "/",
    192: "`",
    219: "[",
    220: "\\",
    221: "]",
    222: "'"
}

function getCharacterKeyName(code) {
    if ((code >= 48 && code <= 57) || (code >= 65 && code <= 90)) return String.fromCharCode(code)
    return characterKeyNames[code]
}

// The names from KeyboardEvent.key differ from Electron's accelerator names.
function mediaKeyName(key) {
    switch (key) {
        case 'AudioVolumeMute': return 'VolumeMute'
        case 'AudioVolumeUp': return 'VolumeUp'
        case 'AudioVolumeDown': return 'VolumeDown'
        case 'MediaTrackNext': return 'MediaNextTrack'
        case 'MediaTrackPrevious': return 'MediaPreviousTrack'
        default: return key
    }
}

// Name of a key in an Electron accelerator, from a key event's key and keyCode
const cleanUpKeyboardKeys = (inKey, inCode = false) => {
    let key = inKey
    let code = inCode

    const characterKeyName = getCharacterKeyName(code)
    if (characterKeyName) return characterKeyName

    if (key.length == 1) {
        key = key.toUpperCase()
    }

    switch (key) {
        case "Meta":
            key = "Super";
            break;
        case " ":
            key = "Space";
            break;
        case "ArrowUp":
            key = "Up";
            break;
        case "ArrowDown":
            key = "Down";
            break;
        case "ArrowLeft":
            key = "Left";
            break;
        case "ArrowRight":
            key = "Right";
            break;
        case "+":
            key = "Plus";
            break;
    }

    if (code >= 96 && code <= 105) key = "num" + (code - 96);

    switch (code) {
        case 106: key = "nummult"; break;
        case 107: key = "numadd"; break;
        case 109: key = "numsub"; break;
        case 110: key = "numdec"; break;
        case 111: key = "numdiv"; break;
    }

    return mediaKeyName(key)
}

const modifierKeys = new Set([
    'control', 'ctrl', 'alt', 'altgr', 'option', 'shift', 'super', 'meta',
    'command', 'cmd', 'commandorcontrol', 'cmdorctrl'
])
const isModifier = key => modifierKeys.has(key.toLowerCase())

// Electron keeps only the last non-modifier. Never turn e.g. Alt+Z+Up into
// a global Alt+Up binding. Also normalize media keys in existing settings.
function getRegistrationAccelerator(accelerator) {
    const keys = accelerator.split('+').map(key => key.trim())
    if (keys.includes('') || keys.filter(key => !isModifier(key)).length !== 1) return null
    return keys.map(mediaKeyName).join('+')
}

// Joins the held keys into an accelerator, modifiers first. Digit keys would
// otherwise come first, as object keys that look like numbers are listed
// before the others.
const getAccelerator = keys => keys.slice().sort((a, b) => isModifier(b) - isModifier(a)).join("+")

module.exports = {
    cleanUpKeyboardKeys,
    getAccelerator,
    getRegistrationAccelerator
}
