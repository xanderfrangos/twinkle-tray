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

// Per-display opt-in: the primary slider drives Windows HDR SDR/XDR brightness
// instead of the hardware brightness control.
export function usesSdrAsMainSlider(monitor) {
    return Boolean(monitor?.hdr === "active" && window.settings?.sdrAsMainSliderDisplays?.[monitor?.key])
}

// Displays without a detected brightness control are typed "none", but the
// gamma slider or HDR SDR-as-primary slider still gives them a primary slider.
export function isAdjustableDisplay(monitor) {
    return (monitor?.type !== "none" || usesGammaSlider(monitor) || usesSdrAsMainSlider(monitor))
}

export function getHDRSummary(monitor, T) {
    const base = (monitor?.hdr == "active" ? T.t("GENERIC_ACTIVE") : monitor?.hdr == "supported" ? T.t("GENERIC_SUPPORTED") : T.t("GENERIC_UNSUPPORTED"))
    if (monitor?.hdr !== "active") return base
    const details = []
    if (monitor.hdrMaxLuminance > 0) details.push(`${Math.round(monitor.hdrMaxLuminance)} nits peak`)
    if (monitor.sdrNits > 0) details.push(`${Math.round(monitor.sdrNits)} nits current`)
    return details.length > 0 ? `${base} (${details.join(" · ")})` : base
}
