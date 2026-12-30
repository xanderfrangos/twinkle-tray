const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const root = path.resolve(__dirname, '..')
const { getFeatureRawRange, scaleFeature, unscaleFeature } = require(path.join(root, 'src/feature-utils'))
const { scaleVolume, unscaleVolume } = require(path.join(root, 'src/volume-utils'))

test('Min/Max are percentages of the reported maximum', () => {
    assert.deepEqual(getFeatureRawRange([0, 100], {}), [0, 100])
    assert.deepEqual(getFeatureRawRange([0, 255], {}), [0, 255])
    assert.deepEqual(getFeatureRawRange([0, 200], { min: 20, max: 80 }), [40, 160])
    assert.deepEqual(getFeatureRawRange([0, 100], { min: 1, max: 2 }), [1, 2])
    // A maximum the display doesn't report is treated as 100
    assert.deepEqual(getFeatureRawRange([0, 0], { min: 1, max: 2 }), [1, 2])
    // Invalid ranges fall back to the whole range
    assert.deepEqual(getFeatureRawRange([0, 100], { min: 80, max: 20 }), [0, 100])
    assert.deepEqual(getFeatureRawRange([0, 100], { min: -5, max: 120 }), [0, 100])
})

test('a Min above 0 never sends 0, even when it rounds to less than one step', () => {
    for (const maximum of [2, 5, 11, 100, 255]) {
        for (const percent of [0, 1, 50, 99, 100]) {
            const raw = scaleFeature(percent, [0, maximum], { min: 1, max: 2 })
            assert.ok(raw >= 1, `maximum ${maximum}, ${percent}% sent ${raw}`)
        }
    }
})

test('slider values stay within Min and Max', () => {
    for (const maximum of [11, 100, 255, 65535]) {
        for (const range of [{ min: 0, max: 100 }, { min: 20, max: 80 }, { min: 9, max: 91 }]) {
            const [low, high] = getFeatureRawRange([0, maximum], range)
            assert.ok(low >= range.min * maximum / 100 && high <= range.max * maximum / 100)
            for (const percent of [0, 25, 50, 75, 100, -10, 150]) {
                const raw = scaleFeature(percent, [0, maximum], range)
                assert.ok(Number.isInteger(raw) && raw >= low && raw <= high)
            }
            assert.equal(scaleFeature(0, [0, maximum], range), low)
            assert.equal(scaleFeature(100, [0, maximum], range), high)
        }
    }
})

test('raw values round-trip through the slider percentage', () => {
    for (const maximum of [11, 100, 255]) {
        for (const range of [{ min: 0, max: 100 }, { min: 20, max: 80 }]) {
            const [low, high] = getFeatureRawRange([0, maximum], range)
            for (let raw = low; raw <= high; raw++) {
                assert.equal(scaleFeature(unscaleFeature(raw, [raw, maximum], range), [raw, maximum], range), raw)
            }
        }
    }
    assert.equal(unscaleFeature(50, [50, 100], { min: 30, max: 30 }), 0)
    assert.equal(unscaleFeature(undefined, [0, 100], {}), 0)
    assert.equal(unscaleFeature(500, [500, 255], {}), 100)
})

// Execute the actual main-process functions with only OS/IPC effects stubbed.
const source = fs.readFileSync(path.join(root, 'src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const names = ['applyLinkedFeatures', 'updateBrightness', 'normalizeBrightness', 'settleFeatureReadings']
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && names.includes(n.id.name))
function createContext(features, featureSettings) {
    const messages = []
    const monitor = { id: 'DISPLAY#TEST#ONE', hwid: ['DISPLAY', 'TEST', 'ONE'], key: 'ONE', type: 'ddcci', min: 0, max: 100, features }
    const enabled = Object.fromEntries(Object.keys(features).map(vcp => [vcp, true]))
    const context = {
        scaleVolume() { throw new Error('unexpected volume') }, scaleFeature, unscaleFeature, Utils: require(path.join(root, 'src/Utils')),
        settings: { monitorFeaturesSettings: { TEST: featureSettings }, monitorFeatures: { TEST: enabled } },
        monitors: { ONE: monitor }, monitorsThread: { send: message => messages.push(message) },
        isWindowsUserIdle: false, currentTransition: null,
        usesExtendedMinimum: () => false, shouldSkipDisplay: () => false, wasWrittenSince: () => false,
        setTrayPercent() {}, updateKnownDisplays() {}, recordMonitorWrite() {},
        console: { log() {} }, debug: { error: (...args) => { throw new Error(args.join(' ')) } }
    }
    vm.createContext(context)
    vm.runInContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    context.updateBrightnessThrottle = (id, value, cap, send, vcp, raw) => context.updateBrightness(id, value, cap, vcp, true, raw)
    return { context, monitor, messages }
}

function hotkeys() {
    const range = { min: 0, max: 100 }
    const { context, monitor, messages } = createContext(
        { '0x60': [17, [17, 144]], '0xD6': [1, 5], '0x12': [30, 100] },
        { '0x60': range, '0xD6': range, '0x12': { min: 20, max: 80 } })
    const handlers = ast.program.body.filter(n => n.type === 'FunctionDeclaration' &&
        ['doHotkey', 'offsetWithinLimits', 'minMax', 'vcpStr', 'updateBrightnessThrottle', 'flushBrightnessThrottle'].includes(n.id.name))
    vm.runInContext(handlers.map(n => source.slice(n.start, n.end)).join('\n'), context)
    let now = 1000
    const timers = []
    context.settings.updateInterval = 500
    Object.assign(context, {
        Date: { now: () => now }, lastRefreshMonitors: now, panelState: 'visible',
        scaleVolume, unscaleVolume,
        doingHotkey: false, hotkeyThrottle: [], hotkeyCycleIndexes: [], brightnessThrottleTargets: new Map(),
        setTimeout(fn) { timers.push(fn); return fn },
        setRecentlyInteracted() {}, sendToAllWindows() {}, getVCP: async () => 17
    })
    async function press(target, action) {
        now += 150
        await context.doHotkey({ id: target, actions: [{ allMonitors: true, target, ...action }] })
    }
    return { context, monitor, messages, press, flush() { timers.splice(0).forEach(fn => fn()) } }
}

test('input hotkeys preserve selector values above 100, including queued cycles (#1044)', async () => {
    const { monitor, messages, press, flush } = hotkeys()
    await press('0x60', { type: 'set', value: '144' })
    await press('96', { type: 'cycle', values: ['17', '65535'] })
    assert.deepEqual(messages.map(m => [m.code, m.value]), [[0x60, 144]])
    flush()
    assert.deepEqual(messages.map(m => [m.code, m.value]), [[0x60, 144], [0x60, 65535]])
    assert.equal(monitor.features['0x60'][0], 65535)
})

test('power hotkeys write the power control and contrast still uses its range', async () => {
    const { messages, press } = hotkeys()
    await press('powerState', { type: 'set', value: '5' })
    await press('contrast', { type: 'set', value: '25' })
    assert.deepEqual(messages.map(m => [m.code, m.value]), [[0xD6, 5], [0x12, 35]])
})

test('offset hotkeys step through the Min/Max range in the right direction', async () => {
    const { context, monitor, messages, press, flush } = hotkeys()
    const features = { volume: '0x62', contrast: '0x12', '0xE0': '0xE0' }
    async function steps(target, limits, start, value, count, maximum = 100) {
        const vcp = features[target]
        context.settings.monitorFeaturesSettings.TEST[vcp] = limits
        monitor.features[vcp] = [start, maximum]
        // The display reports what was last sent to it
        context.getVCP = async (display, code) => display.features[`0x${code.toString(16).toUpperCase()}`][0]
        messages.length = 0
        for (let i = 0; i < count; i++) {
            await press(target, { type: 'offset', value })
            flush()
        }
        return messages.map(m => m.value)
    }
    assert.deepEqual(await steps('volume', { min: 0, max: 50 }, 30, '10', 5), [35, 40, 45, 50, 50])
    assert.deepEqual(await steps('volume', { min: 20, max: 100 }, 40, '-10', 4), [32, 24, 20, 20])
    assert.deepEqual(await steps('contrast', { min: 20, max: 80 }, 50, '10', 2), [56, 62])
    assert.deepEqual(await steps('0xE0', { min: 0, max: 50 }, 30, '10', 2), [35, 40])
    // Small steps don't get stuck, and a value outside the range returns to it
    assert.deepEqual(await steps('volume', { min: 0, max: 40 }, 20, '1', 3), [21, 22, 23])
    assert.deepEqual(await steps('volume', { min: 0, max: 40 }, 20, '-1', 3), [19, 18, 17])
    assert.deepEqual(await steps('volume', { min: 0, max: 50 }, 80, '-10', 1), [45])
    // Min and Max are percentages of the display's maximum
    assert.deepEqual(await steps('contrast', { min: 0, max: 50 }, 100, '10', 1, 200), [100])
    assert.deepEqual(await steps('volume', { min: 0, max: 50 }, 60, '10', 2, 200), [70, 80])
    // Without limits, the step is still added to the reading
    assert.deepEqual(await steps('volume', { min: 0, max: 100 }, 30, '10', 2), [40, 50])
})

test('invalid selector values and feature codes do not reach the worker', async () => {
    const { messages, press, flush } = hotkeys()
    for (const [target, value] of [['0x60', '-1'], ['0xD6', '65536'], ['', '12'], ['0x160', '12']]) {
        await press(target, { type: 'set', value })
    }
    flush()
    assert.deepEqual(messages, [])
})

test('an all-display input hotkey never changes brightness on other display types', async () => {
    const { context, messages, press } = hotkeys()
    for (const type of ['software', 'wmi', 'studio-display']) {
        context.monitors[type] = { id: 'DISPLAY#OTHER#' + type, key: type, type, brightness: 30 }
    }
    await press('0x60', { type: 'set', value: '17' })
    assert.deepEqual(messages.map(m => [m.type, m.code, m.value]), [['vcp', 0x60, 17]])
    for (const type of ['software', 'wmi', 'studio-display']) assert.equal(context.monitors[type].brightness, 30)
})

test('a custom feature slider at its far left sends Min, not 0 (#1371)', () => {
    const settings = { min: 1, max: 2 }
    const { context, monitor, messages } = createContext({ '0xDC': [3, 100] }, { '0xDC': settings })
    context.updateBrightness(monitor.id, scaleFeature(0, monitor.features['0xDC'], settings), false, 0xDC, true, true)
    context.updateBrightness(monitor.id, scaleFeature(100, monitor.features['0xDC'], settings), false, 0xDC, true, true)
    assert.deepEqual(messages.map(m => [m.code, m.value]), [[0xDC, 1], [0xDC, 2]])
    assert.equal(monitor.features['0xDC'][0], 2)
})

test('feature sliders write raw values without normalizing them again', () => {
    const settings = { min: 20, max: 80 }
    const { context, monitor, messages } = createContext({ '0x12': [0, 200], '0xE0': [0, 200] }, { '0x12': settings, '0xE0': settings })
    for (const vcp of [0x12, 0xE0]) {
        const raw = scaleFeature(25, [0, 200], settings)
        context.updateBrightness(monitor.id, raw, false, vcp, true, true)
        assert.equal(raw, 70)
        assert.equal(messages.at(-1).code, vcp)
        assert.equal(messages.at(-1).value, 70)
    }
})

test('linked features are scaled the same way as the feature sliders', () => {
    const settings = { linked: true, maxVisual: 100, min: 1, max: 2 }
    const contrast = { linked: true, maxVisual: 100, min: 20, max: 80 }
    const { context, monitor, messages } = createContext({ '0xDC': [3, 11], '0x12': [0, 200] }, { '0xDC': settings, '0x12': contrast })
    context.applyLinkedFeatures(monitor, 0)
    context.applyLinkedFeatures(monitor, 50)
    assert.deepEqual(messages.map(m => [m.code, m.value]), [
        [0xDC, scaleFeature(0, [0, 11], settings)], [0x12, 40],
        [0xDC, scaleFeature(50, [0, 11], settings)], [0x12, 100]
    ])
    assert.ok(messages.filter(m => m.code === 0xDC).every(m => m.value >= 1))
})

test('refreshed feature values stay raw', () => {
    const settings = { min: 20, max: 80 }
    const { context, monitor } = createContext({ '0x12': [150, 200], '0xDC': [3, 11] }, { '0x12': settings, '0xDC': settings })
    context.settleFeatureReadings(monitor, null, Date.now())
    assert.deepEqual(monitor.features, { '0x12': [150, 200], '0xDC': [3, 11] })
})
