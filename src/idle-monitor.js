function getIdleThresholdSeconds(settings = {}) {
  if (!settings.detectIdleTimeEnabled) return 180
  const minutes = Math.max(0, parseInt(settings.detectIdleTimeMinutes, 10) || 0)
  const seconds = Math.max(0, parseInt(settings.detectIdleTimeSeconds, 10) || 0)
  return Math.max(1, (minutes * 60) + seconds)
}

function getIdleRestoreDelayMs(settings = {}) {
  const parsed = parseInt(settings.idleRestoreSeconds, 10)
  const seconds = (Number.isFinite(parsed) && parsed > 0) ? parsed : 4
  return seconds * 1000
}

function createIdleMonitor(deps = {}) {
  const {
    getSystemIdleTime,
    getSettings,
    isPaused = () => false,
    isSoftDisplaySleepActive = () => false,
    isFullscreen = () => false,
    isMediaPlaying = () => false,
    beforeShortStart = async () => {},
    dimDisplays = () => {},
    dimLGTV = async () => true,
    onWakeStart = async () => {},
    onWakeEnd = () => {},
    onStateChange = () => {},
    onLog = () => {},
    onError = () => {},
    setIntervalFn = setInterval,
    clearIntervalFn = clearInterval,
    setTimeoutFn = setTimeout,
    clearTimeoutFn = clearTimeout,
    longIntervalMs = 5000,
    shortIntervalMs = 1000
  } = deps

  let idleMonitor = null
  let notIdleMonitor = null
  let idleEndTimeout = null
  let idleCycleId = 0
  let idleSessionId = 0
  let isUserIdle = false
  let userIdleDimmed = false
  let wakingUp = false
  let startingShortMonitor = false
  let lastIdleTime = 0

  function emitState() {
    onStateChange({ isUserIdle, userIdleDimmed })
  }

  function clearIdleEndTimeout() {
    if (idleEndTimeout !== null) {
      clearTimeoutFn(idleEndTimeout)
      idleEndTimeout = null
    }
  }

  function clearShortInterval() {
    if (notIdleMonitor !== null) {
      clearIntervalFn(notIdleMonitor)
      notIdleMonitor = null
    }
  }

  async function triggerWake(cycleId, idleSeconds) {
    if (wakingUp || cycleId !== idleCycleId) return
    wakingUp = true
    idleSessionId++
    clearShortInterval()
    clearIdleEndTimeout()

    onLog(`\x1b[36mUser no longer idle after ${idleSeconds} seconds.\x1b[0m`)
    try {
      await onWakeStart(idleSeconds)
    } catch (e) {
      onError("Error in onWakeStart", e)
    }

    if (cycleId !== idleCycleId) return

    const restoreDelayMs = getIdleRestoreDelayMs(getSettings())
    idleEndTimeout = setTimeoutFn(() => {
      if (cycleId !== idleCycleId) return
      idleEndTimeout = null
      isUserIdle = false
      userIdleDimmed = false
      wakingUp = false
      lastIdleTime = 0
      emitState()
      try {
        onWakeEnd()
      } catch (e) {
        onError("Error in onWakeEnd", e)
      }
    }, restoreDelayMs)
  }

  async function checkShort(cycleId = idleCycleId) {
    try {
      if (cycleId !== idleCycleId || !isUserIdle || wakingUp) return

      const settings = getSettings() || {}
      const threshold = getIdleThresholdSeconds(settings)
      const idleTime = getSystemIdleTime()

      if (idleTime < lastIdleTime || idleTime < threshold) {
        await triggerWake(cycleId, lastIdleTime)
        return
      }

      lastIdleTime = idleTime

      if (
        !userIdleDimmed &&
        !isSoftDisplaySleepActive() &&
        settings.detectIdleTimeEnabled &&
        !settings.disableAutoApply &&
        idleTime >= threshold &&
        !isFullscreen() &&
        !isMediaPlaying()
      ) {
        onLog(`\x1b[36mUser idle. Dimming displays.\x1b[0m`)
        userIdleDimmed = true
        emitState()
        const sessionId = ++idleSessionId

        try {
          dimDisplays()
        } catch (e) {
          onError("Error dimming displays", e)
        }

        try {
          await dimLGTV(() => sessionId === idleSessionId && cycleId === idleCycleId && !wakingUp)
        } catch (e) {
          onError("Couldn't dim LG TV for idle.", e)
        }

        if (cycleId === idleCycleId && isUserIdle && !wakingUp) {
          const postIdleTime = getSystemIdleTime()
          const postThreshold = getIdleThresholdSeconds(getSettings() || {})
          if (postIdleTime < lastIdleTime || postIdleTime < postThreshold) {
            await triggerWake(cycleId, lastIdleTime)
          } else {
            lastIdleTime = postIdleTime
          }
        }
      }
    } catch (e) {
      onError("Error in idleCheckShort", e)
    }
  }

  async function startShort(initialIdleTime = getSystemIdleTime()) {
    clearIdleEndTimeout()
    clearShortInterval()

    const cycleId = ++idleCycleId
    startingShortMonitor = true
    wakingUp = false
    userIdleDimmed = false
    isUserIdle = true
    lastIdleTime = initialIdleTime
    emitState()

    try {
      await beforeShortStart()
    } catch (e) {
      onError("Error in beforeShortStart", e)
    }

    if (cycleId !== idleCycleId) return

    const nowIdle = getSystemIdleTime()
    const threshold = getIdleThresholdSeconds(getSettings() || {})
    if (nowIdle < lastIdleTime || nowIdle < threshold) {
      isUserIdle = false
      userIdleDimmed = false
      lastIdleTime = nowIdle
      startingShortMonitor = false
      emitState()
      return
    }

    onLog(`\x1b[36mStarted short idle monitor.\x1b[0m`)
    lastIdleTime = nowIdle
    notIdleMonitor = setIntervalFn(() => checkShort(cycleId), shortIntervalMs)
    startingShortMonitor = false
    await checkShort(cycleId)
  }

  function checkLong() {
    if (isPaused()) return false
    if (notIdleMonitor !== null || startingShortMonitor) return false
    if (wakingUp && idleEndTimeout === null) return false

    const settings = getSettings() || {}
    const threshold = getIdleThresholdSeconds(settings)
    const idleTime = getSystemIdleTime()

    if (isUserIdle && idleEndTimeout !== null) {
      if (idleTime >= threshold) {
        clearIdleEndTimeout()
        return startShort(idleTime)
      }
      return false
    }

    lastIdleTime = idleTime
    if (idleTime >= threshold) {
      return startShort(idleTime)
    }
    return false
  }

  function start() {
    if (idleMonitor === null) {
      idleMonitor = setIntervalFn(checkLong, longIntervalMs)
    }
  }

  function stop() {
    if (idleMonitor !== null) {
      clearIntervalFn(idleMonitor)
      idleMonitor = null
    }
    clearShortInterval()
    clearIdleEndTimeout()
    idleCycleId++
    idleSessionId++
    startingShortMonitor = false
    wakingUp = false
    isUserIdle = false
    userIdleDimmed = false
    emitState()
  }

  function getState() {
    return {
      isUserIdle,
      userIdleDimmed,
      wakingUp,
      startingShortMonitor,
      hasShortInterval: notIdleMonitor !== null,
      hasPendingRestoreTimeout: idleEndTimeout !== null,
      lastIdleTime,
      idleCycleId,
      idleSessionId
    }
  }

  return {
    start,
    stop,
    checkLong,
    startShort,
    checkShort,
    getState
  }
}

module.exports = {
  createIdleMonitor,
  getIdleThresholdSeconds,
  getIdleRestoreDelayMs
}
