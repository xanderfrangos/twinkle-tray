const {
    XDR_SDR_BREAKPOINT_PERCENT,
    XDR_SDR_MAX_NITS,
    isXdrEnabledForMonitor
} = require('../xdr-utils');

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

// Compute the target slider level for a monitor from ambient lux.
// When XDR Brightness (>480 nits) is enabled on a display's primary HDR/SDR slider,
// ambient light maps across the safe 0..60% (80..480 nit) SDR ceiling—matching macOS
// Auto-Brightness—and skips auto-adjusting while the user has manually boosted >480 nits.
function getLightSensorBrightnessForMonitor(lux, monitor, monitorSetting, appSettings = null) {
    const { minLux = 5, maxLux = 250 } = monitorSetting || {};
    if (maxLux - minLux <= 0) {
        return null;
    }

    const rawPercent = getBrightnessFromLux(lux, minLux, maxLux);
    const xdrPrimary = Boolean(
        monitor?.hdr === "active" &&
        appSettings?.sdrAsMainSliderDisplays?.[monitor?.key] &&
        isXdrEnabledForMonitor(monitor, appSettings)
    );

    if (xdrPrimary) {
        if (
            Number(monitor?.sdrNits) > XDR_SDR_MAX_NITS ||
            Number(monitor?.sdrLevel) > XDR_SDR_BREAKPOINT_PERCENT
        ) {
            return null;
        }
        return Math.round((rawPercent / 100) * XDR_SDR_BREAKPOINT_PERCENT);
    }

    return rawPercent;
}

function applyMonitorBrightnessFromLux(lux, monitors, monitorSettings, updateBrightnessThrottle, appSettings = null) {
    for (const [key, monitor] of Object.entries(monitors ?? {})) {
        const monitorSetting = monitorSettings[key];

        if (!monitorSetting?.enabled) {
            continue;
        }

        const brightness = getLightSensorBrightnessForMonitor(lux, monitor, monitorSetting, appSettings);
        if (brightness === null) {
            continue;
        }

        updateBrightnessThrottle(monitor.id, brightness, true, false);
    }
}

module.exports = { applyMonitorBrightnessFromLux, getBrightnessFromLux, getLightSensorBrightnessForMonitor };