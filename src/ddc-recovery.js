// Recovery helper for stale DDC/CI physical monitor handles.
// After long Windows uptime, display standby, input switching, or GPU driver
// resets, cached PHYSICAL_MONITOR handles can become invalid even when no
// power/display-change notification triggered a full refresh.

const DDC_HANDLE_REFRESH_COOLDOWN_MS = 5000

// Win32 error codes that commonly indicate an invalidated physical monitor
// handle or a dead I2C/display handle (note: transient I2C errors have already
// been retried 3x in native code before reaching JS).
const RECOVERABLE_DDC_HANDLE_ERROR_CODES = new Set([
    0xC0262581, // ERROR_GRAPHICS_I2C_DEVICE_DOES_NOT_EXIST
    0xC0262582, // ERROR_GRAPHICS_I2C_ERROR_TRANSMITTING_DATA
    0xC0262583, // ERROR_GRAPHICS_I2C_ERROR_RECEIVING_DATA
    0xC026258C, // ERROR_GRAPHICS_INVALID_PHYSICAL_MONITOR_HANDLE
    0xC026258D  // ERROR_GRAPHICS_MONITOR_NO_LONGER_EXISTS
])

function isRecoverableDDCHandleError(error) {
    if (!error) return false
    if (typeof error.win32Code === "number" && Number.isFinite(error.win32Code)) {
        const unsignedCode = error.win32Code >>> 0
        if (RECOVERABLE_DDC_HANDLE_ERROR_CODES.has(unsignedCode)) {
            return true
        }
    }
    if (typeof error.message === "string" && error.message.startsWith("Monitor not found")) {
        return true
    }
    return false
}

function createDDCHandleRecovery({
    refreshHandles,
    canRefresh = () => true,
    cooldownMs = DDC_HANDLE_REFRESH_COOLDOWN_MS,
    now = () => Date.now(),
    onRecover = () => { }
}) {
    let lastRefreshAt = -Infinity

    function run(operation, context = "DDC/CI operation") {
        try {
            return operation()
        } catch (error) {
            if (!isRecoverableDDCHandleError(error) || !canRefresh()) {
                throw error
            }

            const currentTime = now()
            if (currentTime - lastRefreshAt < cooldownMs) {
                throw error
            }

            lastRefreshAt = currentTime
            onRecover(error, context)
            refreshHandles()
            return operation()
        }
    }

    function resetCooldown() {
        lastRefreshAt = -Infinity
    }

    return {
        run,
        resetCooldown
    }
}

module.exports = {
    DDC_HANDLE_REFRESH_COOLDOWN_MS,
    RECOVERABLE_DDC_HANDLE_ERROR_CODES,
    isRecoverableDDCHandleError,
    createDDCHandleRecovery
}
