"use strict";

// Shared XDR Brightness constants and slider <-> nits conversion helpers.
// Used by Monitors.js (worker), electron.js (main), and React components (UI).

const XDR_MIN_NITS = 80
const XDR_SDR_MAX_NITS = 480
const XDR_CONFIG_MIN_NITS = 520
const XDR_CONFIG_MAX_NITS = 1000
const XDR_RECOMMENDED_MAX_NITS = 750
const XDR_DEFAULT_MAX_NITS = XDR_RECOMMENDED_MAX_NITS

// Piecewise linear slider mapping when XDR Brightness is enabled:
//   0% .. 60%  ->  80 .. 480 nits (standard Windows HDR SDR range)
//  60% .. 100% -> 480 .. maxNits  (XDR Boost range via DwmpSDRToHDRBoost)
const XDR_SDR_BREAKPOINT_PERCENT = 60

// Empirically verified on Apple Pro Display XDR (Windows 11, Light & Dark Mode):
//   - Fast drops >= -233 nits/s and rapid upward bursts (+400 nits/s via rotary knob)
//     can trigger a Pro Display XDR TCON/USB surprise removal (Kernel-PnP Event 1010).
//   - Controlled ramps (+232 nits/s up, -50..-150 nits/s down) passed 7/7 trials
//     (including 60s 1000-nit soaks in Light & Dark Mode).
//   - +150 nits/s up and -100 nits/s down enforce a wide bidirectional safety margin
//     regardless of how fast a slider or keyboard rotary knob is spun.
const XDR_SAFE_DOWN_SLEW_NITS_PER_SEC = 100
const XDR_UP_SLEW_NITS_PER_SEC = 150
const XDR_SLEW_TICK_MS = 33
// Brief hold when reversing direction while > 480 nits so rapidly scrubbing a slider
// back and forth cannot oscillate the Pro Display XDR backlight power rail.
const XDR_REVERSAL_HOLD_MS = 180
// Guard window after XDR activity during which Apple USB HID polling (ALS / brightness)
// is paused so USB control transfers never collide with high-power backlight transitions.
const XDR_USB_SETTLE_MS = 2500

function clampXdrMaxNits(value) {
    const parsed = Number(value)
    if (!Number.isFinite(parsed)) return XDR_DEFAULT_MAX_NITS
    return Math.min(XDR_CONFIG_MAX_NITS, Math.max(XDR_CONFIG_MIN_NITS, Math.round(parsed)))
}

function getXdrMaxNitsForMonitor(monitor, settings) {
    const configured = settings?.xdrBrightnessMaxNits?.[monitor?.key]
    if (configured !== undefined && configured !== null && configured !== "") {
        return clampXdrMaxNits(configured)
    }
    return XDR_DEFAULT_MAX_NITS
}

function isXdrEnabledForMonitor(monitor, settings) {
    if (!monitor || !settings) return false
    if (settings.disableHDR) return false
    if (!settings.xdrBrightnessDisplays?.[monitor.key]) return false
    if (monitor.hdr !== "active") return false
    if (monitor.xdrBoostSupported === false) return false
    return true
}

function sdrLevelToNits(level, xdrEnabled = false, maxNits = XDR_DEFAULT_MAX_NITS) {
    const clampedLevel = Math.min(100, Math.max(0, Number(level) || 0))
    if (!xdrEnabled) {
        return XDR_MIN_NITS + (clampedLevel * 0.01 * (XDR_SDR_MAX_NITS - XDR_MIN_NITS))
    }

    const effectiveMax = clampXdrMaxNits(maxNits)
    if (clampedLevel <= XDR_SDR_BREAKPOINT_PERCENT) {
        return XDR_MIN_NITS + (clampedLevel / XDR_SDR_BREAKPOINT_PERCENT) * (XDR_SDR_MAX_NITS - XDR_MIN_NITS)
    }

    const xdrFraction = (clampedLevel - XDR_SDR_BREAKPOINT_PERCENT) / (100 - XDR_SDR_BREAKPOINT_PERCENT)
    return XDR_SDR_MAX_NITS + xdrFraction * (effectiveMax - XDR_SDR_MAX_NITS)
}

function nitsToSdrLevel(nits, xdrEnabled = false, maxNits = XDR_DEFAULT_MAX_NITS) {
    const parsed = Number(nits)
    if (!Number.isFinite(parsed)) return 0

    if (!xdrEnabled) {
        const clamped = Math.min(XDR_SDR_MAX_NITS, Math.max(XDR_MIN_NITS, parsed))
        return Math.round(((clamped - XDR_MIN_NITS) / (XDR_SDR_MAX_NITS - XDR_MIN_NITS)) * 100)
    }

    const effectiveMax = clampXdrMaxNits(maxNits)
    const clamped = Math.min(effectiveMax, Math.max(XDR_MIN_NITS, parsed))
    if (clamped <= XDR_SDR_MAX_NITS) {
        return Math.round(((clamped - XDR_MIN_NITS) / (XDR_SDR_MAX_NITS - XDR_MIN_NITS)) * XDR_SDR_BREAKPOINT_PERCENT)
    }

    const xdrFraction = (clamped - XDR_SDR_MAX_NITS) / (effectiveMax - XDR_SDR_MAX_NITS)
    return Math.round(XDR_SDR_BREAKPOINT_PERCENT + xdrFraction * (100 - XDR_SDR_BREAKPOINT_PERCENT))
}

module.exports = {
    XDR_MIN_NITS,
    XDR_SDR_MAX_NITS,
    XDR_CONFIG_MIN_NITS,
    XDR_CONFIG_MAX_NITS,
    XDR_RECOMMENDED_MAX_NITS,
    XDR_DEFAULT_MAX_NITS,
    XDR_SDR_BREAKPOINT_PERCENT,
    XDR_SAFE_DOWN_SLEW_NITS_PER_SEC,
    XDR_UP_SLEW_NITS_PER_SEC,
    XDR_SLEW_TICK_MS,
    XDR_REVERSAL_HOLD_MS,
    XDR_USB_SETTLE_MS,
    clampXdrMaxNits,
    getXdrMaxNitsForMonitor,
    isXdrEnabledForMonitor,
    sdrLevelToNits,
    nitsToSdrLevel
}
