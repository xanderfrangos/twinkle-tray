const { scaleFeature } = require("./feature-utils")

// An untouched profile slider displays 50. Zero is a valid saved level.
function getProfileLevel(level) {
    return Number.isFinite(level) ? Math.min(100, Math.max(0, level)) : 50
}

function supportsProfileContrast(monitor) {
    // Some displays use contrast as their only brightness control. Writing
    // both levels there would immediately overwrite the brightness setting.
    const feature = monitor.features?.["0x12"]
    return monitor.type === "ddcci" && Number(monitor.brightnessType) !== 0x12 &&
        Array.isArray(feature) && Number.isFinite(feature[0])
}

// Brightness uses slider units. Contrast is converted once to the monitor's
// own units, so restoring the original value doesn't lose precision.
function getProfileLevels(profile, monitor, settings, saved) {
    const levels = {}
    const model = monitor.hwid?.[1]
    const limits = settings.monitorFeaturesSettings?.[model]?.["0x12"]
    const hasContrast = supportsProfileContrast(monitor)
    if (profile?.setBrightness) {
        levels.brightness = getProfileLevel(profile.monitors?.[monitor.id])
    }
    if (profile?.setContrast && hasContrast) {
        levels.contrast = scaleFeature(getProfileLevel(profile.contrast?.[monitor.id]), monitor.features["0x12"], limits)
    }

    // Only app triggers supply a snapshot. Keep the original value across
    // consecutive profiles and restore each control as soon as it is released.
    if (saved) {
        // A brightness-only profile can drive contrast through a link. Let
        // the link run, but keep the same snapshot if the next app sets both.
        const linked = hasContrast && profile?.setBrightness && limits?.linked && settings.monitorFeatures?.[model]?.["0x12"]
            && !(monitor.hdr === "active" && settings.sdrAsMainSliderDisplays?.[monitor.key])
        const current = { brightness: monitor.brightness, contrast: monitor.features?.["0x12"]?.[0] }
        for (const key of ["brightness", "contrast"]) {
            if (levels[key] !== undefined || (key === "contrast" && linked)) {
                if (Number.isFinite(current[key])) saved[key] ??= current[key]
            } else if (saved[key] !== undefined) {
                if (key !== "contrast" || hasContrast) levels[key] = saved[key]
                delete saved[key]
            }
        }
    }
    return levels
}

module.exports = { getProfileLevel, supportsProfileContrast, getProfileLevels }
