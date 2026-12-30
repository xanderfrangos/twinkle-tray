const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const root = path.resolve(__dirname, '..')
const { unscaleFeature } = require(path.join(root, 'src/feature-utils'))
const { unscaleVolume } = require(path.join(root, 'src/volume-utils'))

// Execute the actual main-process hotkey handler with only OS/IPC effects
// stubbed, the same way the feature/volume value tests exercise electron.js.
const source = fs.readFileSync(path.join(root, 'src/electron.js'), 'utf8')
const ast = require(path.join(root, 'node_modules/@babel/parser')).parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const names = ['doHotkey', 'hotkeyOverlayItem', 'vcpStr', 'minMax']
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && names.includes(n.id.name))

function createContext() {
    const overlayCalls = []
    const writes = []
    const monitor = {
        id: 'DISPLAY#TEST#ONE',
        hwid: ['DISPLAY', 'TEST', 'ONE'],
        key: 'ONE',
        name: 'Test Display',
        type: 'ddcci',
        brightness: 50,
        sdrLevel: 40,
        features: { '0x12': [50, 100], '0x62': [25, 50], '0xDC': [5, 11], '0xD6': [1, 5] }
    }
    const context = {
        console: { log() {} },
        settings: {
            linkedLevelsActive: false,
            hotkeysBreakLinkedLevels: true,
            sleepAction: 'none',
            monitorFeaturesSettings: { TEST: {} }
        },
        monitors: { ONE: monitor },
        panelState: 'hidden',
        lastRefreshMonitors: Date.now(),
        hotkeyThrottle: [],
        hotkeyCycleIndexes: [],
        doingHotkey: false,
        unscaleFeature,
        unscaleVolume,
        setRecentlyInteracted() {},
        refreshKnownBrightness: async () => {},
        refreshMonitors: async () => {},
        sleepDisplays() {},
        pauseMonitorUpdates() {},
        writeSettings() {},
        sendToAllWindows() {},
        getVCP: async (m, code) => m.features[`0x${code.toString(16).toUpperCase()}`][0],
        updateBrightnessThrottle: (id, value, cap, send, vcp) => writes.push({ id, value, vcp }),
        hotkeyOverlayStart: (timeout, force, items) => overlayCalls.push({ timeout, force, items })
    }
    vm.createContext(context)
    vm.runInContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    return { context, monitor, overlayCalls, writes }
}

// Items are created inside the vm realm, so compare their plain shape
const itemsOf = call => JSON.parse(JSON.stringify(call.items))

function hotkey(action) {
    return { id: `hotkey-${action.target}-${action.type}`, actions: [{ allMonitors: true, monitors: {}, ...action }] }
}

test('a contrast hotkey shows the overlay with the new contrast level (#1006)', async () => {
    const { context, overlayCalls, writes } = createContext()
    await context.doHotkey(hotkey({ type: 'offset', target: 'contrast', value: 10 }))
    assert.deepEqual(writes.map(w => [w.value, w.vcp]), [[60, 0x12]])
    assert.equal(overlayCalls.length, 1)
    assert.deepEqual(itemsOf(overlayCalls[0]), [{ target: 'contrast', monitorKey: 'ONE', level: 60 }])
})

test('volume and custom VCP hotkeys show the overlay scaled like their sliders', async () => {
    const volume = createContext()
    await volume.context.doHotkey(hotkey({ type: 'offset', target: 'volume', value: 5 }))
    assert.deepEqual(itemsOf(volume.overlayCalls[0]), [{ target: 'volume', monitorKey: 'ONE', level: 60 }])

    const custom = createContext()
    await custom.context.doHotkey(hotkey({ type: 'set', target: '0xDC', value: 11 }))
    assert.deepEqual(itemsOf(custom.overlayCalls[0]), [{ target: '0xDC', monitorKey: 'ONE', level: 100 }])
})

test('an SDR hotkey shows the overlay with the new SDR level', async () => {
    const { context, overlayCalls } = createContext()
    await context.doHotkey(hotkey({ type: 'offset', target: 'sdr', value: 10 }))
    assert.deepEqual(itemsOf(overlayCalls[0]), [{ target: 'sdr', monitorKey: 'ONE', level: 50 }])
})

test('a brightness hotkey still shows the plain brightness overlay', async () => {
    const { context, overlayCalls } = createContext()
    await context.doHotkey(hotkey({ type: 'offset', target: 'brightness', value: 10 }))
    assert.equal(overlayCalls.length, 1)
    assert.equal(overlayCalls[0].items, null)
})

test('power-state and display-off hotkeys show no overlay', async () => {
    const power = createContext()
    await power.context.doHotkey(hotkey({ type: 'set', target: 'powerState', value: 4 }))
    assert.equal(power.overlayCalls.length, 0)

    const off = createContext()
    await off.context.doHotkey({ id: 'off', actions: [{ type: 'off' }] })
    assert.equal(off.overlayCalls.length, 0)
})
