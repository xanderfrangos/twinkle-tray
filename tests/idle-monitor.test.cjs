const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const root = path.resolve(__dirname, '..')
const {
  createIdleMonitor,
  getIdleThresholdSeconds,
  getIdleRestoreDelayMs
} = require(path.join(root, 'src/idle-monitor'))

function createHarness(initialSettings = {}) {
  let nowMs = 0
  let lastInputAtMs = 0
  let nextTimerId = 1
  const timers = new Map()
  const settings = {
    detectIdleTimeEnabled: true,
    detectIdleTimeMinutes: 0,
    detectIdleTimeSeconds: 10,
    idleRestoreSeconds: 0,
    disableAutoApply: false,
    ...initialSettings
  }

  let paused = false
  let softSleep = false
  let fullscreen = false
  let mediaPlaying = false

  const events = []
  let dimDisplayCount = 0
  let dimLGTVCount = 0
  let wakeStartCount = 0
  let wakeEndCount = 0
  let lastState = { isUserIdle: false, userIdleDimmed: false }

  let beforeShortHook = async () => {}
  let dimLGTVHook = async () => true
  let wakeStartHook = async () => {}

  function setVirtualTimeout(fn, ms) {
    const id = nextTimerId++
    timers.set(id, { id, fn, interval: ms, nextRun: nowMs + ms, type: 'timeout' })
    return id
  }

  function waitMs(ms) {
    return new Promise((resolve) => {
      setVirtualTimeout(resolve, ms)
    })
  }

  const monitor = createIdleMonitor({
    getSystemIdleTime: () => Math.floor((nowMs - lastInputAtMs) / 1000),
    getSettings: () => settings,
    isPaused: () => paused,
    isSoftDisplaySleepActive: () => softSleep,
    isFullscreen: () => fullscreen,
    isMediaPlaying: () => mediaPlaying,
    beforeShortStart: async () => {
      await beforeShortHook()
    },
    dimDisplays: () => {
      dimDisplayCount++
      events.push({ type: 'dimDisplays', t: nowMs })
    },
    dimLGTV: async (isSessionActive) => {
      dimLGTVCount++
      events.push({ type: 'dimLGTV:start', t: nowMs })
      const ok = await dimLGTVHook(isSessionActive)
      events.push({ type: 'dimLGTV:end', t: nowMs, active: isSessionActive(), ok })
      return ok
    },
    onWakeStart: async (idleSeconds) => {
      wakeStartCount++
      events.push({ type: 'wakeStart', t: nowMs, idleSeconds })
      await wakeStartHook(idleSeconds)
    },
    onWakeEnd: () => {
      wakeEndCount++
      events.push({ type: 'wakeEnd', t: nowMs })
    },
    onStateChange: (state) => {
      lastState = { ...state }
    },
    setIntervalFn: (fn, ms) => {
      const id = nextTimerId++
      timers.set(id, { id, fn, interval: ms, nextRun: nowMs + ms, type: 'interval' })
      return id
    },
    clearIntervalFn: (id) => {
      timers.delete(id)
    },
    setTimeoutFn: setVirtualTimeout,
    clearTimeoutFn: (id) => {
      timers.delete(id)
    }
  })

  async function flushMicrotasks() {
    for (let i = 0; i < 8; i++) {
      await Promise.resolve()
    }
  }

  async function advanceBy(ms) {
    const target = nowMs + ms
    while (true) {
      let next = null
      for (const timer of timers.values()) {
        if (timer.nextRun <= target && (!next || timer.nextRun < next.nextRun)) {
          next = timer
        }
      }
      if (!next) break
      nowMs = next.nextRun
      if (next.type === 'interval') {
        next.nextRun = nowMs + next.interval
        void next.fn()
      } else {
        timers.delete(next.id)
        void next.fn()
      }
      await flushMicrotasks()
    }
    nowMs = target
    await flushMicrotasks()
  }

  function simulateUserInput() {
    lastInputAtMs = nowMs
  }

  return {
    monitor,
    settings,
    events,
    get nowMs() { return nowMs },
    get counts() {
      return { dimDisplayCount, dimLGTVCount, wakeStartCount, wakeEndCount }
    },
    get lastState() { return lastState },
    setPaused: (v) => { paused = v },
    setSoftSleep: (v) => { softSleep = v },
    setFullscreen: (v) => { fullscreen = v },
    setMediaPlaying: (v) => { mediaPlaying = v },
    setBeforeShortHook: (fn) => { beforeShortHook = fn },
    setDimLGTVHook: (fn) => { dimLGTVHook = fn },
    setWakeStartHook: (fn) => { wakeStartHook = fn },
    waitMs,
    advanceBy,
    simulateUserInput,
    flushMicrotasks
  }
}

test('getIdleThresholdSeconds and getIdleRestoreDelayMs handle edge cases', () => {
  assert.equal(getIdleThresholdSeconds({ detectIdleTimeEnabled: false, detectIdleTimeSeconds: 10 }), 180)
  assert.equal(getIdleThresholdSeconds({ detectIdleTimeEnabled: true, detectIdleTimeMinutes: 0, detectIdleTimeSeconds: 0 }), 1)
  assert.equal(getIdleThresholdSeconds({ detectIdleTimeEnabled: true, detectIdleTimeMinutes: 0, detectIdleTimeSeconds: 10 }), 10)
  assert.equal(getIdleThresholdSeconds({ detectIdleTimeEnabled: true, detectIdleTimeMinutes: 1, detectIdleTimeSeconds: 30 }), 90)
  assert.equal(getIdleThresholdSeconds({ detectIdleTimeEnabled: true, detectIdleTimeMinutes: 5, detectIdleTimeSeconds: 0 }), 300)

  assert.equal(getIdleRestoreDelayMs({ idleRestoreSeconds: 0 }), 4000)
  assert.equal(getIdleRestoreDelayMs({}), 4000)
  assert.equal(getIdleRestoreDelayMs({ idleRestoreSeconds: 7 }), 7000)
})

for (const cfg of [
  { label: '1s', minutes: 0, seconds: 1 },
  { label: '2s', minutes: 0, seconds: 2 },
  { label: '5s', minutes: 0, seconds: 5 },
  { label: '10s', minutes: 0, seconds: 10 },
  { label: '20s', minutes: 0, seconds: 20 },
  { label: '30s', minutes: 0, seconds: 30 }
]) {
  test(`repeated idle and wake cycles work reliably for ${cfg.label} timeout`, async () => {
    const h = createHarness({
      detectIdleTimeMinutes: cfg.minutes,
      detectIdleTimeSeconds: cfg.seconds,
      idleRestoreSeconds: 0
    })
    const thresholdMs = Math.max(1, cfg.minutes * 60 + cfg.seconds) * 1000
    h.monitor.start()

    for (let cycle = 1; cycle <= 3; cycle++) {
      // Remain idle until long check triggers short monitor and dims
      await h.advanceBy(thresholdMs + 5000)
      assert.equal(h.counts.dimDisplayCount, cycle, `cycle ${cycle}: dimDisplayCount`)
      assert.equal(h.counts.dimLGTVCount, cycle, `cycle ${cycle}: dimLGTVCount`)
      assert.equal(h.monitor.getState().isUserIdle, true)
      assert.equal(h.monitor.getState().userIdleDimmed, true)

      // Move mouse/keyboard -> wakeStart fires within 1s
      h.simulateUserInput()
      await h.advanceBy(1100)
      assert.equal(h.counts.wakeStartCount, cycle, `cycle ${cycle}: wakeStartCount`)

      // Keep user active during the 4s restore delay so short timeouts (1s/2s/5s) wait cleanly for wakeEnd
      for (let step = 0; step < 5; step++) {
        h.simulateUserInput()
        await h.advanceBy(900)
      }
      assert.equal(h.counts.wakeEndCount, cycle, `cycle ${cycle}: wakeEndCount`)
      assert.deepEqual(h.lastState, { isUserIdle: false, userIdleDimmed: false })
      assert.equal(h.monitor.getState().hasShortInterval, false)
    }

    h.monitor.stop()
  })
}

test('slow/failing dimLGTV (10s timeout) does not trigger false wake-up or deadlock', async () => {
  const h = createHarness({
    detectIdleTimeMinutes: 0,
    detectIdleTimeSeconds: 10,
    idleRestoreSeconds: 0
  })

  h.setDimLGTVHook(async () => {
    await h.waitMs(10000)
    throw new Error('LGTVcli 10s timeout')
  })

  h.monitor.start()
  // Enter idle at 10s; dimLGTV starts and fails after +10s (at t=20s)
  await h.advanceBy(22000)
  assert.equal(h.counts.dimDisplayCount, 1)
  assert.equal(h.counts.wakeStartCount, 0, 'failing dimLGTV while still idle must NOT trigger wake-up')
  assert.equal(h.monitor.getState().isUserIdle, true)
  assert.equal(h.monitor.getState().userIdleDimmed, true)

  // Now user actually moves mouse -> wakes cleanly
  h.simulateUserInput()
  await h.advanceBy(1500)
  assert.equal(h.counts.wakeStartCount, 1)
  for (let step = 0; step < 5; step++) {
    h.simulateUserInput()
    await h.advanceBy(900)
  }
  assert.equal(h.counts.wakeEndCount, 1)
  assert.deepEqual(h.lastState, { isUserIdle: false, userIdleDimmed: false })

  // Second 10s idle cycle must still work (no deadlock)
  await h.advanceBy(15000)
  assert.equal(h.counts.dimDisplayCount, 2)
  h.monitor.stop()
})

test('re-entering idle during the 4s restore delay cancels stale idleEndTimeout (2s timeout vs 4s restore)', async () => {
  const h = createHarness({
    detectIdleTimeMinutes: 0,
    detectIdleTimeSeconds: 2,
    idleRestoreSeconds: 4
  })
  h.monitor.start()

  // Cycle 1: go idle and dim
  await h.advanceBy(5000)
  assert.equal(h.counts.dimDisplayCount, 1)

  // Wake up -> starts 4s idleEndTimeout
  h.simulateUserInput()
  await h.advanceBy(1000)
  assert.equal(h.counts.wakeStartCount, 1)
  assert.equal(h.monitor.getState().hasPendingRestoreTimeout, true)

  // Do not touch input: checkLong re-enters cycle 2 while 4s idleEndTimeout is pending (or just after)
  await h.advanceBy(3900)
  await h.advanceBy(3000)

  // Cycle 2 must have dimmed AND stale idleEndTimeout must have been cancelled (wakeEndCount === 0)
  assert.equal(h.counts.dimDisplayCount, 2)
  assert.equal(h.counts.wakeEndCount, 0)
  assert.equal(h.monitor.getState().isUserIdle, true)
  assert.equal(h.monitor.getState().userIdleDimmed, true)
  assert.equal(h.monitor.getState().hasShortInterval, true)

  // Wake from cycle 2 must still work cleanly
  h.simulateUserInput()
  await h.advanceBy(1500)
  assert.equal(h.counts.wakeStartCount, 2)
  for (let step = 0; step < 5; step++) {
    h.simulateUserInput()
    await h.advanceBy(900)
  }
  assert.equal(h.counts.wakeEndCount, 1)
  assert.deepEqual(h.lastState, { isUserIdle: false, userIdleDimmed: false })
  h.monitor.stop()
})

test('waking up mid-dimLGTV flips isSessionActive() to false and prevents stuck state', async () => {
  const activeFlagsDuringDim = []
  let releaseDim = null

  const h = createHarness({
    detectIdleTimeMinutes: 0,
    detectIdleTimeSeconds: 5,
    idleRestoreSeconds: 0
  })

  h.setDimLGTVHook(async (isSessionActive) => {
    activeFlagsDuringDim.push(isSessionActive())
    await new Promise((resolve) => { releaseDim = resolve })
    activeFlagsDuringDim.push(isSessionActive())
    return true
  })

  h.monitor.start()
  await h.advanceBy(5000)
  assert.equal(h.counts.dimDisplayCount, 1)
  assert.equal(activeFlagsDuringDim[0], true)

  // User moves mouse while dimLGTV is still awaiting
  h.simulateUserInput()
  await h.advanceBy(1000)
  assert.equal(h.counts.wakeStartCount, 1)

  // dimLGTV finishes afterwards -> isSessionActive() must now be false
  releaseDim()
  await h.flushMicrotasks()
  assert.equal(activeFlagsDuringDim[1], false)

  for (let step = 0; step < 5; step++) {
    h.simulateUserInput()
    await h.advanceBy(900)
  }
  assert.equal(h.counts.wakeEndCount, 1)
  assert.deepEqual(h.lastState, { isUserIdle: false, userIdleDimmed: false })
  h.monitor.stop()
})

test('waking up mid-beforeShortStart aborts cleanly without leaving isUserIdle true', async () => {
  let releaseBeforeShort = null
  const h = createHarness({
    detectIdleTimeMinutes: 0,
    detectIdleTimeSeconds: 5,
    idleRestoreSeconds: 0
  })
  h.setBeforeShortHook(() => new Promise((resolve) => { releaseBeforeShort = resolve }))

  h.monitor.start()
  await h.advanceBy(5000)
  assert.equal(h.monitor.getState().startingShortMonitor, true)

  // User moves while updateKnownDisplays/beforeShortStart is running
  h.simulateUserInput()
  releaseBeforeShort()
  await h.flushMicrotasks()

  assert.equal(h.counts.dimDisplayCount, 0)
  assert.equal(h.monitor.getState().isUserIdle, false)
  assert.equal(h.monitor.getState().startingShortMonitor, false)
  assert.equal(h.monitor.getState().hasShortInterval, false)
  h.monitor.stop()
})

test('fullscreen, media playback, and soft display sleep block dimming until cleared', async () => {
  const h = createHarness({
    detectIdleTimeMinutes: 0,
    detectIdleTimeSeconds: 5,
    idleRestoreSeconds: 0
  })

  h.setFullscreen(true)
  h.monitor.start()
  await h.advanceBy(6000)
  assert.equal(h.counts.dimDisplayCount, 0)

  h.setFullscreen(false)
  h.setMediaPlaying(true)
  await h.advanceBy(2000)
  assert.equal(h.counts.dimDisplayCount, 0)

  h.setMediaPlaying(false)
  h.setSoftSleep(true)
  await h.advanceBy(2000)
  assert.equal(h.counts.dimDisplayCount, 0)

  h.setSoftSleep(false)
  await h.advanceBy(1100)
  assert.equal(h.counts.dimDisplayCount, 1)

  h.simulateUserInput()
  await h.advanceBy(1100)
  for (let step = 0; step < 5; step++) {
    h.simulateUserInput()
    await h.advanceBy(900)
  }
  assert.equal(h.counts.wakeStartCount, 1)
  assert.equal(h.counts.wakeEndCount, 1)
  h.monitor.stop()
})
