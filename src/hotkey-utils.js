// Multipliers applied to "Adjust value" hotkey actions while the key is held.
// The first entry is the initial press; later entries kick in as the hold
// continues. Values are capped so a stuck key can't jump across the range.
const HOTKEY_ACCELERATION_STEPS = [
    { afterMs: 0, multiplier: 1 },
    { afterMs: 500, multiplier: 2 },
    { afterMs: 1500, multiplier: 4 },
    { afterMs: 3000, multiplier: 8 }
]

function getHotkeyAccelerationMultiplier(heldMs, enabled = false) {
    if (!enabled) return 1
    const elapsed = Number(heldMs)
    if (!Number.isFinite(elapsed) || elapsed <= 0) return 1

    let multiplier = 1
    for (const step of HOTKEY_ACCELERATION_STEPS) {
        if (elapsed >= step.afterMs) multiplier = step.multiplier
    }
    return multiplier
}

module.exports = {
    HOTKEY_ACCELERATION_STEPS,
    getHotkeyAccelerationMultiplier
}
