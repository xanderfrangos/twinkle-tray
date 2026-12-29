const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const root = path.resolve(__dirname, '..')

// Run the main process's refresh, write and restore paths without starting Electron.
const source = fs.readFileSync(path.join(root, 'src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration')
const script = new vm.Script(functions.map(n => source.slice(n.start, n.end)).join('\n'))

function createApp(saved = '{}', settings = {}) {
    const writes = []
    const app = vm.createContext({
        Utils: require('../src/Utils'), settings, monitors: {}, writes,
        monitorsThread: { send: ({ id, type, brightness }) => writes.push([id, type, brightness]) },
        lightSensor: { setMonitors() {} }, isUserIdle: false, isWindowsUserIdle: false,
        currentTransition: null, displaysMayBeIdleBlocks: [], monitorRules: { skipReapply: [] },
        currentProfile: undefined, preProfileBrightness: {},
        knownDisplaysPath: 'known-displays.json', lastKnownDisplays: null,
        fs: { readFileSync: () => saved, writeFileSync: (_, data) => { saved = data } },
        // Hold the debounced write until save() so switches can race the pending save.
        updateKnownDisplaysTimeout: null, setTimeout: callback => callback, clearTimeout() {},
        save() {
            app.updateKnownDisplaysTimeout()
            return saved
        },
        console: { log() {}, error: assert.fail }, debug: { error: (_, error) => { throw error } }
    })
    script.runInContext(app)
    Object.assign(app, {
        applyHotkeys() {}, flushDeferredFeatureUpdates() {}, setTrayPercent() {}, sendToAllWindows() {},
        recordMonitorWrite() {}, wasBrightnessWrittenSince: () => false
    })
    return app
}

function display(hdr, brightness, key = 'A') {
    return {
        key, id: 'DISPLAY#TEST#' + key, hwid: ['DISPLAY', 'TEST', key], type: 'ddcci',
        brightnessType: 0x10, min: 0, max: 100, hdr, brightness, brightnessRaw: brightness
    }
}

test('rapid SDR/HDR switches retain both levels before the pending save (#1357)', () => {
    const app = createApp()
    const A = display('supported', 30)
    const { id } = A
    app.commitRefreshedMonitors({ A })
    app.updateBrightness(id, 50)
    app.commitRefreshedMonitors({ A: display('active', 50) }, app.monitors)
    app.updateBrightness(id, 100)
    app.writes.length = 0

    app.commitRefreshedMonitors({ A: display('supported', 100) }, app.monitors)
    assert.equal(app.monitors.A.brightness, 50)
    app.setKnownBrightness() // The display event reapplies the profile after a refresh.
    assert.deepEqual(app.writes, [[id, 'brightness', 50]])
    app.setKnownBrightness(true) // A display event during the startup grace period
    app.writes.length = 0
    app.applyKnownBrightness({ [id]: { hdr: 'active', brightness: 50 } })
    assert.equal(app.monitors.A.brightness, 100)
    assert.deepEqual(app.writes, [[id, 'brightness', 100]])

    // An ordinary read in the same mode should still follow the monitor.
    app.writes.length = 0
    app.applyKnownBrightness({ [id]: { hdr: 'active', brightness: 85 } })
    assert.equal(app.monitors.A.brightness, 85)
    assert.deepEqual(app.writes, [])
})

test('first use of HDR keeps the current reading and preserves a legacy SDR save', () => {
    const legacy = display('unsupported', 50)
    const app = createApp(JSON.stringify({ A: legacy }))
    app.commitRefreshedMonitors({ A: display('active', 80) })
    app.setKnownBrightness()
    assert.equal(app.monitors.A.brightness, 80)
    app.updateBrightness(legacy.id, 90)
    app.save()
    app.commitRefreshedMonitors({ A: display('unsupported', 90) }, app.monitors)
    assert.equal(app.monitors.A.brightness, 50)
})

test('saved levels survive restart per display, including zero', () => {
    const app = createApp()
    const A = display('supported', 40)
    const B = display('active', 75, 'B')
    app.commitRefreshedMonitors({ A, B })
    app.updateBrightness(A.id, 0)
    app.save()
    app.applyKnownBrightness({ [A.id]: { hdr: 'active', brightness: 90 } })
    app.updateBrightness(A.id, 100)
    app.updateBrightness(B.id, 45)

    const restarted = createApp(app.save())
    restarted.commitRefreshedMonitors({ A: display('supported', 60), B: display('active', 60, 'B') })
    restarted.setKnownBrightness()
    assert.equal(restarted.monitors.A.brightness, 0)
    assert.equal(restarted.monitors.B.brightness, 45)
    restarted.writes.length = 0
    restarted.commitRefreshedMonitors({ A: display('active', 0), B: display('active', 45, 'B') }, restarted.monitors)
    assert.deepEqual(restarted.writes, [[A.id, 'brightness', 100]])
})

test('an app profile cannot replace the normal SDR level on a delayed save or HDR switch', () => {
    const app = createApp()
    const A = display('supported', 0)
    app.commitRefreshedMonitors({ A })
    app.preProfileBrightness = structuredClone(app.monitors)
    app.currentProfile = { setBrightness: true, monitors: { [A.id]: 80 } }
    app.applyProfileBrightness(app.currentProfile)
    const saved = JSON.parse(app.save()).A
    assert.equal(saved.brightness, 0)
    assert.equal(saved.brightnessByMode.sdr, 0)
    app.setKnownBrightness(true)
    assert.equal(A.brightness, 80)

    app.applyKnownBrightness({ [A.id]: { hdr: 'active', brightness: 65 } })
    app.applyProfile(app.preProfileBrightness)
    app.currentProfile = undefined
    assert.equal(A.brightness, 65)
    app.commitRefreshedMonitors({ A: display('supported', 65) }, app.monitors)
    assert.equal(app.monitors.A.brightness, 0)
})

test('a display that resets while an app is active returns to the level used in that app', () => {
    const app = createApp()
    const A = display('supported', 80)
    app.commitRefreshedMonitors({ A })
    app.updateKnownDisplays(true, true)
    app.preProfileBrightness = { ...app.lastKnownDisplays }
    app.currentProfile = { setBrightness: true, monitors: { [A.id]: 30 } }
    app.applyProfileBrightness(app.currentProfile)
    const reset = () => {
        app.save()
        app.commitRefreshedMonitors({ A: display('supported', 100) }, app.monitors)
        assert.equal(app.monitors.A.brightness, 100)
        app.setKnownBrightness()
        return app.monitors.A.brightness
    }
    assert.equal(reset(), 30)
    app.updateBrightness(A.id, 45)
    assert.equal(reset(), 45)

    app.applyProfile(app.preProfileBrightness)
    app.currentProfile = undefined
    assert.equal(reset(), 80)
})

test('profile saves respect the HDR main slider, manual changes and replacement displays', () => {
    const app = createApp('{}', { sdrAsMainSliderDisplays: { A: true } })
    const A = { ...display('active', 70), sdrLevel: 34 }
    app.commitRefreshedMonitors({ A })
    app.preProfileBrightness = structuredClone(app.monitors)
    app.currentProfile = { setBrightness: true, monitors: { [A.id]: 0 } }
    app.applyProfileBrightness(app.currentProfile)
    const saved = JSON.parse(app.save()).A
    assert.equal(saved.brightnessByMode.hdr, 34)
    assert.equal(saved.sdrLevel, 34)
    assert.equal(A.sdrLevel, 0)
    app.updateBrightness(A.id, 17)
    assert.equal(JSON.parse(app.save()).A.brightnessByMode.hdr, 17)
    const replacement = { ...display('active', 70), id: 'OTHER', sdrLevel: 50 }
    app.commitRefreshedMonitors({ A: replacement }, app.monitors)
    app.applyProfileBrightness(app.currentProfile)
    assert.deepEqual(JSON.parse(app.save()).A.brightnessByMode, { hdr: 50 })
})

test('disabled auto-apply allows mode switches without brightness writes', () => {
    const app = createApp('{}', { disableAutoApply: true })
    const A = display('supported', 40)
    app.commitRefreshedMonitors({ A })
    app.updateBrightness(A.id, 50)
    app.save()
    app.writes.length = 0
    app.commitRefreshedMonitors({ A: display('active', 90) }, app.monitors)
    app.applyKnownBrightness({ [A.id]: { hdr: 'supported', brightness: 90 } })
    assert.equal(app.monitors.A.brightness, 90)
    assert.deepEqual(app.writes, [])
})

test('mode changes respect excluded displays and idle dimming', () => {
    const cases = [
        { settings: { userSkipReapply: ['TEST'] } },
        { settings: { hideDisplays: { A: true } } },
        { settings: { disableHDR: true } },
        { settings: { disableAutoRefresh: true } },
        { idle: true }
    ]
    for (const { settings, idle = false } of cases) {
        const app = createApp('{}', settings)
        app.commitRefreshedMonitors({ A: display('supported', 50) })
        app.updateKnownDisplays(true, true)
        app.isUserIdle = idle
        app.commitRefreshedMonitors({ A: display('active', 100) }, app.monitors)
        app.commitRefreshedMonitors({ A: display('supported', 100) }, app.monitors)
        assert.deepEqual(app.writes, [])
    }
})

test('SDR content brightness as the HDR main slider never replaces hardware SDR brightness', () => {
    const app = createApp('{}', { sdrAsMainSliderDisplays: { A: true } })
    const A = display('supported', 50)
    app.commitRefreshedMonitors({ A })
    app.updateBrightness(A.id, 50)
    app.commitRefreshedMonitors({ A: { ...display('active', 50), sdrLevel: 30 } }, app.monitors)
    app.updateBrightness(A.id, 95)
    app.writes.length = 0
    app.commitRefreshedMonitors({ A: display('supported', 60) }, app.monitors)
    app.applyKnownBrightness({ [A.id]: { hdr: 'active', brightness: 50, sdrLevel: 30 } })
    assert.deepEqual(app.writes, [[A.id, 'brightness', 50], [A.id, 'sdr', 95]])
})

test('a write during a refresh stays with the mode in which it was made', () => {
    const A = display('active', 100)
    const app = createApp(JSON.stringify({ A }))
    app.commitRefreshedMonitors({ A: display('supported', 50) })
    app.updateBrightness(A.id, 52)
    app.writes.length = 0
    app.wasBrightnessWrittenSince = () => true
    app.commitRefreshedMonitors({ A: display('active', 60) }, app.monitors)
    assert.deepEqual(app.writes, [])
    app.save()

    app.wasBrightnessWrittenSince = () => false
    app.commitRefreshedMonitors({ A: display('active', 52) }, app.monitors)
    assert.equal(app.monitors.A.brightness, 100)
    app.applyKnownBrightness({ [A.id]: { hdr: 'supported', brightness: 100 } })
    assert.equal(app.monitors.A.brightness, 52)
})

test('a missing HDR reading cannot apply the wrong mode or erase the last known level', () => {
    const A = display('active', 100)
    const app = createApp(JSON.stringify({ A }))
    app.commitRefreshedMonitors({ A: display('supported', 50) })
    app.updateBrightness(A.id, 55)
    app.save()
    app.writes.length = 0
    app.commitRefreshedMonitors({ A: display(undefined, 85) }, app.monitors)
    app.setKnownBrightness()
    assert.deepEqual(app.writes, [])
    app.commitRefreshedMonitors({ A: display('active', 85) }, app.monitors)
    assert.equal(app.monitors.A.brightness, 100)
    app.commitRefreshedMonitors({ A: display('supported', 100) }, app.monitors)
    assert.equal(app.monitors.A.brightness, 55)
})
