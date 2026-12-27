export function getMonitorName(monitor, renames) {
    if (Object.keys(renames).indexOf(monitor.id) >= 0 && renames[monitor.id] != "") {
        return renames[monitor.id] + ` (${monitor.name})`
    } else {
        return monitor.name
    }
}

// Normalization, calibration and read-back ramps can all produce fractional
// levels. Users only ever see whole numbers. Anything that isn't a number
// (like a placeholder) is shown as is.
export function displayLevel(value) {
    const number = Number(value)
    return (value !== "" && value !== null && Number.isFinite(number) ? Math.round(number) : value)
}

// Per-display opt-in: the primary slider drives the display's gamma ramp
// instead of the brightness control that was detected for it.
export function usesGammaSlider(monitor) {
    if (!window.settings?.gammaAsMainSliderDisplays?.[monitor?.key]) return false
    if (monitor?.hdr === "active") return false // Mirrors canUseGammaRamp() in electron.js
    return (monitor?.gammaBrightness >= 0)
}

// Displays without a detected brightness control are typed "none", but the
// gamma slider still gives them a primary slider.
export function isAdjustableDisplay(monitor) {
    return (monitor?.type !== "none" || usesGammaSlider(monitor))
}

const inputNames = {
    1: "VGA-1",
    2: "VGA-2",
    3: "DVI-1",
    4: "DVI-2",
    5: "Composite video 1",
    6: "Composite video 2",
    7: "S-Video-1",
    8: "S-Video-2",
    9: "Tuner-1",
    10: "Tuner-2",
    11: "Tuner-3",
    12: "Component video (YPrPb/YCrCb) 1",
    13: "Component video (YPrPb/YCrCb) 2",
    14: "Component video (YPrPb/YCrCb) 3",
    15: "DisplayPort-1",
    16: "DisplayPort-2",
    17: "HDMI-1",
    18: "HDMI-2"
}

// VCP 0x60 reports [current input, available inputs]. Monitors can repeat
// codes or advertise vendor-specific inputs with no standard name.
export function getInputSources(feature) {
    if (!Array.isArray(feature) || !Array.isArray(feature[1])) return []
    const [current, codes] = feature
    return [...new Set(codes)]
        .filter(code => Number.isInteger(code) && code >= 0 && code <= 0xFFFF)
        .map(code => ({
            code,
            label: inputNames[code] ?? "0x" + code.toString(16).toUpperCase().padStart(2, "0"),
            active: code === current
        }))
}
