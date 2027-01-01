const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const { EventEmitter } = require('node:events')

// Exercise the real idle timers, slider IPC and display saves with two fake displays.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const nodes = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true }).program.body
const script = new vm.Script(nodes.filter(n => n.type === 'FunctionDeclaration' ||
    n.expression?.arguments?.[0]?.value === 'update-brightness' ||
    (n.type === 'VariableDeclaration' && ['idleBrightnessEdits', 'brightnessThrottleTargets'].includes(n.declarations[0].id.name))
).map(n => source.slice(n.start, n.end)).join('\n'))

function createApp(dim) {
    const display = (id, brightness) => ({ id, key: id, type: 'software', brightness, min: 0, max: 100 })
    const timers = new Map()
    const writes = []
    let saved, idle = 300
    const app = {
        monitors: { left: display('left', 60), right: display('right', 45) },
        settings: { detectIdleTimeEnabled: dim, detectIdleTimeMinutes: 2, detectIdleTimeSeconds: 0,
            idleRestoreSeconds: 9, updateInterval: 100, adjustmentTimes: [] },
        ipcMain: new EventEmitter(), hotkeyOverlayTimeout: false, hasRecentlyInteracted: false,
        isUserIdle: false, isWindowsUserIdle: false, userIdleDimmed: false, idleMonitorBlock: null,
        lastIdleTime: idle, notIdleMonitor: false, powerMonitor: { getSystemIdleTime: () => idle },
        currentTransition: null, currentProfile: undefined, preProfileBrightness: undefined, tempSettings: {},
        lastKnownDisplays: null, knownDisplaysPath: 'mock', updateKnownDisplaysTimeout: null,
        fs: { readFileSync: () => saved || '{}', writeFileSync: (_, text) => { saved = text } },
        monitorsThread: { send: message => writes.push([message.id, message.brightness]) },
        setTimeout(fn, ms) { timers.set(fn, ms); return fn }, clearTimeout(fn) { timers.delete(fn) },
        setInterval: fn => fn, clearInterval() {}, debug: { error: (_, error) => { throw error } },
        console: { log() {}, error: assert.fail }
    }
    script.runInNewContext(app)
    Object.assign(app, {
        applyOrder() {}, applyRemaps() {}, recordMonitorWrite() {}, sendToAllWindows() {},
        setTrayPercent() {}, reapplyGammaRamps() {}, blockBadDisplays: () => ({ release() {} }),
        normalizeBrightness: level => level, shouldSkipDisplay: () => false,
        usesGammaSlider: () => false, usesExtendedMinimum: () => false
    })
    return {
        app, writes, saved: () => JSON.parse(saved),
        setIdle(seconds) { idle = seconds },
        slide: level => app.ipcMain.emit('update-brightness', {}, { index: 'left', level }),
        run(ms) {
            for (const [fn, delay] of [...timers]) if (ms === delay && timers.delete(fn)) fn()
        }
    }
}

async function setup(dim = false, beforeIdle = () => {}) {
    const state = createApp(dim)
    beforeIdle(state.app)
    await state.app.startIdleCheckShort()
    state.app.idleCheckShort()
    state.setIdle(0)
    state.writes.length = 0
    return state
}

test('disabled dimming does not mistake continued inactivity for input at three minutes', async () => {
    for (const minutes of [5, 30]) {
        const { app, setIdle, writes, run } = createApp(false)
        app.settings.detectIdleTimeMinutes = minutes
        let checks = 0
        app.applyCurrentAdjustmentEvent = () => { checks++; return false }
        setIdle(179)
        app.idleCheckLong()
        assert.equal(app.isUserIdle, false)
        setIdle(180)
        app.idleCheckLong()
        await new Promise(resolve => setImmediate(resolve))
        assert.equal(app.isUserIdle, true)
        setIdle(181)
        app.idleCheckShort()
        assert.deepEqual(writes, [])
        assert.equal(checks, 0)

        setIdle(0)
        app.idleCheckShort()
        run(9000)
        assert.equal(checks, 2)
        assert.deepEqual(writes, [['left', 60], ['right', 45], ['left', 60], ['right', 45]])
        assert.equal(app.isUserIdle, false)
    }
})

test('enabled dimming still waits for the configured delay', async () => {
    const { app, setIdle, writes } = createApp(true)
    app.settings.detectIdleTimeMinutes = 5
    setIdle(299)
    app.idleCheckLong()
    assert.equal(app.isUserIdle, false)
    setIdle(300)
    app.idleCheckLong()
    await new Promise(resolve => setImmediate(resolve))
    app.idleCheckShort()
    assert.deepEqual(writes, [['left', 0], ['right', 0]])
    assert.equal(app.userIdleDimmed, true)
})

test('a change before the wake poll survives both restores, including zero (#1354)', async () => {
    const { app, slide, run, saved, writes } = await setup()
    slide(0)
    app.idleCheckShort()
    run(5000) // The recent activity flag expires before a long retry.
    run(9000)
    assert.deepEqual(writes.filter(([id]) => id === 'left'), [['left', 0]])
    assert.equal(saved().left.brightness, 0)
    assert.equal(app.isUserIdle, false)
    app.setKnownBrightness()
    assert.equal(app.monitors.left.brightness, 0)
})

test('a change after waking survives the retry while the other display still recovers', async () => {
    const { app, slide, run, saved, writes } = await setup(true)
    app.idleCheckShort()
    slide(27)
    run(9000)
    run(3000)
    assert.deepEqual(writes, [['left', 60], ['right', 45], ['left', 27], ['right', 45]])
    assert.equal(saved().left.brightness, 27)
    assert.equal(saved().right.brightness, 45)
})

test('a tray scroll after idle keeps both new levels', async () => {
    const { app, run, saved } = await setup()
    app.idleCheckShort()
    app.setRecentlyInteracted(true)
    app.updateAllBrightness(-10)
    run(9000)
    run(3000)
    assert.deepEqual([saved().left.brightness, saved().right.brightness], [50, 35])
})

test('a manual level survives a forced schedule replay, but the next idle cycle can restore it', async () => {
    const { app, slide, run, saved } = await setup()
    let checks = 0
    app.applyCurrentAdjustmentEvent = () => { checks++; return false }
    slide(35)
    app.idleCheckShort()
    run(9000)
    run(3000)
    assert.equal(checks, 0)
    assert.equal(saved().left.brightness, 35)
    await app.startIdleCheckShort()
    app.monitors.left.brightness = 10
    app.idleCheckShort()
    run(9000)
    assert.equal(checks, 2)
    assert.equal(app.monitors.left.brightness, 35)
})

test('a dropped edit while Windows still reports idle does not block recovery', async () => {
    const { app, slide, run } = await setup(true)
    app.isWindowsUserIdle = true
    slide(27)
    app.isWindowsUserIdle = false
    app.idleCheckShort()
    run(9000)
    assert.equal(app.monitors.left.brightness, 60)
})

test('without an edit the delayed restore still retries the saved levels', async () => {
    const { app, run, writes } = await setup(true)
    app.idleCheckShort()
    run(9000)
    assert.deepEqual(writes, [['left', 60], ['right', 45], ['left', 60], ['right', 45]])
})

test('waking from idle dimming keeps an active app profile and changes made in the app', async () => {
    const { app, run, saved, writes } = await setup(true, app => {
        app.updateKnownDisplays(true, true)
        app.preProfileBrightness = { ...app.lastKnownDisplays }
        app.currentProfile = { setBrightness: true, monitors: { left: 30, right: 20 } }
        app.applyProfileBrightness(app.currentProfile)
        app.updateBrightness('right', 35)
    })
    assert.deepEqual([app.monitors.left.brightness, app.monitors.right.brightness], [0, 0])
    app.idleCheckShort()
    run(9000)
    assert.deepEqual(writes, [['left', 30], ['right', 35], ['left', 30], ['right', 35]])
    assert.equal(saved().left.brightness, 60)

    app.applyProfile(app.preProfileBrightness)
    assert.deepEqual([app.monitors.left.brightness, app.monitors.right.brightness], [60, 45])
})
