const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const parser = require('@babel/parser')

// Exercise the real tray and worker handlers with a simulated display.
function load(file, names, context) {
    const source = fs.readFileSync(require.resolve(file), 'utf8')
    const nodes = parser.parse(source, { allowReturnOutsideFunction: true }).program.body
    const code = nodes.filter(n => names.includes(n.id?.name ?? n.declarations?.[0]?.id.name))
        .map(n => source.slice(n.start, n.end)).join('\n')
    return vm.runInNewContext(code + '\n;({ ' + names.join(', ') + ' })', context)
}

function setup() {
    const id = 'DISPLAY#TEST#ONE'
    const display = { id, key: 'ONE', type: 'ddcci', hwid: id.split('#'), brightnessType: 16,
        brightness: 45, features: { '0x60': [18, [15, 18]], '0x12': [32, 100] } }
    const settings = { monitorFeatures: { TEST: { '0x60': true } }, getDDCBrightnessUpdates: false }
    const calls = [], updates = [], requests = []
    const noop = () => {}
    const main = {
        monitors: { ONE: display }, settings, monitorRefreshGeneration: 1,
        isRefreshing: false, monitorsThreadReady: true, isWindowsUserIdle: false,
        pausedMonitorUpdates: false, monitorWorkerHasExclusiveWork: () => false,
        knownBrightnessReadPromise: false, lastEagerUpdate: Date.now(), refreshKnownBrightness: noop,
        monitorsThread: { send: data => requests.push(data) },
        queuedMonitorCommands: [], monitorControlWrites: new Map(), MAIN_BRIGHTNESS_CONTROLS: [],
        mainWindow: { setBackgroundColor: noop, focus: noop, webContents: { send: noop }, setSkipTaskbar: noop },
        canReposition: true, getThemeRegistry: noop, getSettings: noop, getAccentColors: noop,
        latestVersion: false, sendMicaWallpaper: noop, showPanel: noop, panelSize: {},
        sendToAllWindows: name => { if (name === 'monitors-updated') updates.push(display.features['0x60'][0]) }
    }
    const app = load('../src/electron.js', ['toggleTray', 'tryEagerUpdate', 'refreshPanelInputs',
        'applyPanelInputs', 'isVisibleBrightnessMonitor', 'wasWrittenSince', 'hasQueuedMonitorWrite',
        'monitorControlName', 'vcpStr'], main)
    const worker = {
        settings, monitors: structuredClone(main.monitors), monitorReports: { [id]: { '0x60': [15, 18] } },
        ddcci: { _getVCP(monitor, code) { calls.push([monitor, code]); return [15, 255] } },
        process: { send: data => app.applyPanelInputs(structuredClone(data)) },
        classifyDDCError: e => e.message, vcpCache: {}
    }
    const { handleMonitorMessage } = load('../src/Monitors.js', ['handleMonitorMessage', 'checkVCP',
        'vcpStr', 'getMonitorInputs', 'getDDCBlockedKeys', 'isDDCBlocked'], worker)
    async function flush() {
        for (const data of requests.splice(0)) await handleMonitorMessage(data)
    }
    return { app, display, settings, calls, updates, main, worker, flush }
}

test('reopening after switching back to DisplayPort reads just the input despite a recent tray hover (#1397)', async () => {
    const { app, display, calls, updates, flush } = setup()
    await app.toggleTray()
    await flush()
    assert.deepEqual(calls, [[display.id, 0x60]])
    assert.deepEqual(updates, [15])
    assert.deepEqual(display.features['0x60'], [15, [15, 18]])
    assert.equal(display.brightness, 45)
    assert.deepEqual(display.features['0x12'], [32, 100])
})

test('an input read cannot undo a later click or replace a refreshed display', async () => {
    for (const change of [
        main => main.monitorControlWrites.set('DISPLAY#TEST#ONE::0x60', Date.now()),
        main => main.queuedMonitorCommands.push({ data: { type: 'vcp', monitor: main.monitors.ONE.id, code: 0x60 } }),
        main => main.monitorRefreshGeneration++
    ]) {
        const { app, main, display, updates, flush } = setup()
        await app.toggleTray()
        change(main)
        await flush()
        assert.equal(display.features['0x60'][0], 18)
        assert.deepEqual(updates, [])
    }
})

test('recover from an earlier failed feature read and publish only the change', async () => {
    const { app, settings, worker, updates, calls, flush } = setup()
    settings.getDDCBrightnessUpdates = true
    worker.monitors.ONE.features['0x60'] = false
    await app.toggleTray()
    await flush()
    await app.toggleTray()
    await flush()
    assert.equal(calls.length, 2)
    assert.deepEqual(updates, [15])
    assert.deepEqual(structuredClone(worker.monitors.ONE.features['0x60']), [15, [15, 18]])
})

test('tray hover and hotkey overlays do not trigger dedicated input reads', async () => {
    const { app, main, calls, flush } = setup()
    main.lastEagerUpdate = 0
    app.tryEagerUpdate(false)
    await app.toggleTray(true, true)
    await flush()
    assert.deepEqual(calls, [])
})

test('a failed input read leaves the previous selection and buttons intact', async () => {
    const { app, worker, display, calls, updates, flush } = setup()
    worker.ddcci._getVCP = () => { calls.push(0x60); throw new Error('unavailable') }
    await app.toggleTray()
    await flush()
    assert.deepEqual(calls, [0x60])
    assert.deepEqual(display.features['0x60'], [18, [15, 18]])
    assert.deepEqual(updates, [])
})

test('skip disabled, hidden, linked or blocked inputs and avoid duplicating a current-values read', async () => {
    for (const options of [
        { monitorFeatures: {} }, { hideDisplays: { ONE: true } },
        { monitorFeaturesSettings: { TEST: { '0x60': { linked: true } } } },
        { disableDDCDisplays: { ONE: true } }, { getDDCBrightnessUpdates: true }
    ]) {
        const { app, main, settings, calls, flush } = setup()
        Object.assign(settings, options)
        if (settings.getDDCBrightnessUpdates) main.knownBrightnessReadPromise = Promise.resolve()
        await app.toggleTray()
        await flush()
        assert.deepEqual(calls, [])
    }
})
