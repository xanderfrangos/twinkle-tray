const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const { parse } = require('@babel/parser')
const { traverseFast } = require('@babel/types')

// Run the main process's power hook, idle timers and restore code without Electron.
const source = fs.readFileSync(path.join(__dirname, '../src/electron.js'), 'utf8')
const ast = parse(source, { allowReturnOutsideFunction: true })
const names = [
    'getKnownDisplays', 'updateKnownDisplays', 'setKnownBrightness', 'applyProfile',
    'finishPanelRestore', 'isFocusedWindowFullscreen', 'isMediaPlaying',
    'handleMetricsChange', 'handleMonitorChange', 'startIdleCheckShort', 'idleCheckShort', 'getIdleSettingValue',
    'withoutWindowsBrightness', 'usesGammaSlider', 'canUseGammaRamp', 'usesExtendedMinimum',
    'updateBrightness', 'normalizeBrightness', 'applyLinkedFeatures'
]
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && names.includes(n.id.name))
traverseFast(ast, node => {
    if (node.type === 'CallExpression' && node.callee.property?.name === 'hookWindowMessage'
        && node.arguments[0].value === 0x218) functions.push(node)
})
const script = new vm.Script(functions.map(n => source.slice(n.start, n.end)).join('\n'))

function displays(panel, external) {
    return {
        panel: { id: 'panel', key: 'panel', type: 'wmi', brightness: panel, brightnessRaw: panel },
        external: { id: 'external', key: 'external', type: 'ddcci', brightnessType: 16, brightness: external }
    }
}

function setup(t) {
    t.mock.timers.enable({ apis: ['setTimeout', 'setInterval'] })
    let onPower
    const writes = []
    const saves = []
    const noop = () => {}
    const fail = (...args) => assert.fail(args.join(' '))
    const state = {
        mainWindow: { hookWindowMessage: (_, fn) => { onPower = fn } },
        PowerEvents: { getPowerSetting: value => value },
        settings: { useGuidPresenceEvent: true, useGuidBrightnessEvent: true, detectIdleTimeSeconds: 0, detectIdleTimeMinutes: 5 },
        monitors: displays(90, 40), lastKnownDisplays: displays(90, 40),
        monitorsThread: { send: msg => writes.push([msg.id || 'panel', msg.brightness]) },
        knownDisplaysPath: 'memory', fs: { writeFileSync: (_, json) => saves.push(JSON.parse(json)) },
        refreshMonitors: async () => { state.monitors = displays(60, 10) },
        isWindowsUserIdle: false, isUserIdle: false, userIdleDimmed: false, monitorThreadStartDeferred: false,
        displayOff: false, windowsDimmed: false, panelRestorePending: false, pendingPanelEdits: new Map(),
        ignoreBrightnessEvent: false, ignoreBrightnessEventTimeout: null,
        resumeRecoveryInProgress: false, hasRecentlyInteracted: false, isStartupGracePeriod: false,
        handleChangeTimeout1: null, handleChangeTimeout2: null, updateKnownDisplaysTimeout: null, skipFirstMonChange: true,
        currentTransition: null, notIdleMonitor: null, idleMonitorBlock: null, lastIdleTime: 200,
        powerMonitor: { getSystemIdleTime: () => 0 }, applyCurrentAdjustmentEvent: () => false,
        setTimeout, clearTimeout, setInterval, clearInterval,
        Utils: require('../src/Utils'), debug: { error: fail }, console: { log: noop, error: fail },
        blockBadDisplays: () => ({ release: noop }), shouldSkipDisplay: () => false,
        hasEnabledLinkedFeatures: () => false, clearRecentlyWokeUpLater: noop, handleBackgroundUpdate: noop,
        applyOrder: noop, applyRemaps: noop, sendToAllWindows: noop, setTrayPercent: noop,
        recordMonitorWrite: noop, reapplyGammaRamps: noop
    }
    script.runInNewContext(state)
    const event = (name, data) => onPower({ readUInt32LE: () => 32787 }, { readBigUInt64LE: () => ({ name, data }) })
    const presence = value => event('GUID_SESSION_USER_PRESENCE', value)
    const display = value => event('GUID_SESSION_DISPLAY_STATUS', value)
    return {
        state, writes, saves, presence, display,
        brightness: value => event('GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS', value),
        advance: async ms => {
            t.mock.timers.tick(ms)
            await new Promise(setImmediate)
        }
    }
}


const externalOnly = [['external', 40]]
const full = [['panel', 90], ...externalOnly]

test('returning from a Windows dim leaves 60% alone despite a stale 90% profile', async t => {
    const { state, brightness, presence, display, advance, writes, saves } = setup(t)
    brightness(60)
    await advance(3000)
    assert.equal(state.monitors.panel.brightness, 60)
    assert.equal(state.lastKnownDisplays.panel.brightness, 90)
    presence(2)
    brightness(30)
    display(2)
    brightness(60)
    display(1)
    presence(0)
    await advance(7000)
    assert.deepEqual(writes, externalOnly)
    assert.equal(state.monitors.panel.brightness, 60)
    await advance(3000)
    assert.deepEqual(saves.map(s => s.panel.brightness), [60])
})

test('missing key events do not trigger a backlight write or remove the manual restore target', async t => {
    const { state, presence, advance, writes } = setup(t)
    state.settings.useGuidBrightnessEvent = false
    presence(2)
    presence(0)
    await advance(7000)
    assert.deepEqual(writes, externalOnly)
    state.setKnownBrightness()
    assert.deepEqual(writes, [...externalOnly, ...full])
})

test('a Windows dim stays out of pending saves and the idle snapshot even through screen-off', async t => {
    const { state, display, brightness, advance, saves } = setup(t)
    state.updateBrightness('external', 55)
    display(2)
    brightness(30)
    await advance(3000)
    display(0)
    await state.startIdleCheckShort()
    assert.deepEqual(saves.map(s => [s.panel.brightness, s.external.brightness]), [[90, 55], [90, 55]])
})

test('a panel command while Windows is dimmed survives the save and the next full restore', async t => {
    const { state, presence, display, advance, saves, writes } = setup(t)
    state.settings.useGuidPresenceEvent = false
    presence(2)
    display(2)
    state.updateBrightness('panel', 75)
    await advance(3000)
    assert.deepEqual(saves.map(s => s.panel.brightness), [75])
    display(1)
    state.handleMetricsChange('wm_displaychange')
    await advance(7000)
    assert.deepEqual(writes, [['panel', 75], ['panel', 75], ...externalOnly])
})

test('a pending panel edit survives a Windows dim and an external edit', async t => {
    const { state, display, brightness, advance, saves } = setup(t)
    state.updateBrightness('panel', 75)
    await advance(600) // Let the 500 ms brightness echo suppression expire.
    display(2)
    brightness(30)
    state.updateBrightness('external', 50)
    await advance(3000)
    assert.equal(state.monitors.panel.brightness, 30)
    assert.deepEqual(saves.map(s => [s.panel.brightness, s.panel.brightnessRaw, s.external.brightness]), [[75, 75, 50]])
})

test('screen-off alone does not discard an outstanding slider edit', async t => {
    const { state, presence, display, advance, saves } = setup(t)
    state.updateBrightness('panel', 75)
    presence(2)
    display(0)
    await advance(3000)
    assert.equal(saves[0].panel.brightness, 75)
})

for (const [reason, change] of [
    ['display change before inactivity', ({ state, presence }) => { state.handleMetricsChange('wm_displaychange'); presence(2) }],
    ['display change during inactivity', ({ state, presence }) => { presence(2); state.handleMetricsChange('wm_displaychange') }],
    ['reconnect before inactivity', ({ state, presence }) => { state.handleMonitorChange('win32'); presence(2) }]
]) {
    test(reason + ' survives timer cancellation for this return only', async t => {
        const ctx = setup(t)
        ctx.state.refreshMonitors = async () => { ctx.state.monitors = displays(100, 10) }
        change(ctx)
        ctx.presence(0)
        ctx.brightness(100)
        await ctx.advance(3000)
        await ctx.advance(4000)
        assert.deepEqual(ctx.writes, full)
        ctx.presence(2)
        ctx.presence(0)
        await ctx.advance(7000)
        assert.deepEqual(ctx.writes, [...full, ...externalOnly])
    })
}

test('a superseded refresh cannot consume the next display change', async t => {
    const { state, presence, advance, writes } = setup(t)
    const refresh = state.refreshMonitors
    let finish
    state.refreshMonitors = () => new Promise(resolve => { finish = resolve })
    presence(2)
    presence(0)
    await advance(7000)
    state.handleMetricsChange('wm_displaychange')
    presence(2)
    presence(0)
    finish()
    await advance(0)
    assert.deepEqual(writes, [])
    state.refreshMonitors = refresh
    await advance(7000)
    assert.deepEqual(writes, full)
})

test('screen-off during the presence delay still restores the backlight', async t => {
    const { presence, display, advance, writes } = setup(t)
    presence(2)
    presence(0)
    display(0)
    display(1)
    await advance(7000)
    assert.deepEqual(writes, full)
})

test('one power cycle covers both polling passes and the pending presence restore', async t => {
    const { state, presence, display, advance, writes } = setup(t)
    // The later refresh reads back the levels already written by polling.
    state.refreshMonitors = async () => {}
    await state.startIdleCheckShort()
    presence(2)
    display(0)
    display(1)
    state.monitors = displays(100, 10)
    presence(0)
    state.idleCheckShort()
    await advance(4000)
    await advance(3000)
    assert.deepEqual(writes, [...full, ...full, ...full])
    presence(2)
    presence(0)
    await advance(7000)
    assert.deepEqual(writes.slice(6), externalOnly)
})

for (const [reason, offBeforePass, disabled, first, second] of [
    ['input only', 0, false, externalOnly, externalOnly],
    ['screen-off before input', 1, false, full, full],
    ['screen-off between passes', 2, false, externalOnly, full],
    ['power notifications disabled', 1, true, full, full]
]) {
    test('idle polling with ' + reason, async t => {
        const { state, brightness, display, advance, writes } = setup(t)
        state.settings.useGuidPresenceEvent = false
        state.settings.disablePowerNotifications = disabled
        await state.startIdleCheckShort()
        if (offBeforePass === 1) {
            display(0)
            display(1)
        }
        state.monitors.panel.brightness = 100
        brightness(100)
        state.idleCheckShort()
        assert.deepEqual(writes, first)
        if (offBeforePass === 2) {
            display(0)
            display(1)
        }
        await advance(4000)
        assert.deepEqual(writes, [...first, ...second])
    })
}

test('Twinkle Tray restores its own idle dim on both passes', async t => {
    const { state, writes, advance } = setup(t)
    state.settings.detectIdleTimeEnabled = true
    state.powerMonitor.getSystemIdleTime = () => 300
    await state.startIdleCheckShort()
    await advance(1000)
    assert.deepEqual(writes, [['panel', 0], ['external', 0]])
    state.powerMonitor.getSystemIdleTime = () => 0
    await advance(1000)
    await advance(4000)
    assert.deepEqual(writes.slice(2), [...full, ...full])
})

test('presence respects startup readings and disabled auto-apply', async t => {
    const { state, presence, advance, writes } = setup(t)
    state.isStartupGracePeriod = true
    presence(2)
    presence(0)
    await advance(7000)
    assert.deepEqual(writes, [['external', 10]])
    state.isStartupGracePeriod = false
    state.settings.disableAutoApply = true
    presence(2)
    presence(0)
    await advance(7000)
    assert.equal(writes.length, 1)
})

for (const control of ['gamma', 'sdr']) {
    test('presence still restores a WMI panel controlled via ' + control, async t => {
        const { state, presence, advance } = setup(t)
        state.settings[control + 'AsMainSliderDisplays'] = { panel: true }
        state.sliderLevelToGammaLevel = value => value
        state.refreshMonitors = async () => {}
        for (const displays of [state.monitors, state.lastKnownDisplays]) {
            if (control === 'sdr') Object.assign(displays.panel, { hdr: 'active', sdrLevel: 80 })
            else displays.panel.gammaBrightness = 80
        }
        const controls = []
        state.monitorsThread.send = msg => controls.push(msg.type)
        presence(2)
        presence(0)
        await advance(7000)
        assert.deepEqual(controls, [control, 'brightness'])
    })
}
