function getBrightnessFromLux(lux, minLux = 5, maxLux = 250) {
    const span = maxLux - minLux;
    if (span <= 0) {
        return 0;
    }
    return Math.round(
        Math.max(0, Math.min(100,
            ((lux - minLux) / span) * 100
        ))
    );
}

function applyMonitorBrightnessFromLux(lux, monitors, monitorSettings, applyBrightness, previousLevels) {
    // Compare the final levels after applying each display's own lux range.
    // Rebuild the map so a display returning after an empty scan gets a write.
    const levels = new Map();
    for (const [key, monitor] of Object.entries(monitors ?? {})) {
        const monitorSetting = monitorSettings?.[key];

        if (!monitorSetting?.enabled) {
            continue;
        }

        const { minLux = 5, maxLux = 250 } = monitorSetting
        if (maxLux - minLux <= 0) {
            continue;
        }
        const brightness = getBrightnessFromLux(lux, minLux, maxLux);
        if (previousLevels?.get(monitor.id) !== brightness) {
            // Only remember targets accepted by the main process.
            if (applyBrightness(monitor.id, brightness, true, false) === false) continue;
        }
        levels.set(monitor.id, brightness);
    }
    return levels;
}

module.exports = { applyMonitorBrightnessFromLux, getBrightnessFromLux };
