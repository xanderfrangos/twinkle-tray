const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const root = path.resolve(__dirname, '..')
const { getVolumeMaximum, scaleVolume, unscaleVolume } = require(path.join(root, 'src/volume-utils'))

test('misreported volume maximum can be overridden and cleared', () => {
    const feature = [30, 65535]
    assert.equal(scaleVolume(30, feature, { maxRawValue: 100 }), 30)
    assert.equal(unscaleVolume(30, feature, { maxRawValue: 100 }), 30)
    for (const maxRawValue of [0, -1, 65536, 1.5, '', 'invalid']) {
        assert.equal(getVolumeMaximum([30000, 65535], { maxRawValue }), 65535)
    }
    assert.equal(getVolumeMaximum([0, 0]), 100)
})

test('a reported 65535 maximum is treated as 100 while the current value fits within 0-100', () => {
    assert.equal(getVolumeMaximum([30, 65535], {}), 100)
    assert.equal(getVolumeMaximum([100, 65535], {}), 100)
    assert.equal(getVolumeMaximum([101, 65535], {}), 65535)
    assert.equal(getVolumeMaximum([30, 255], {}), 255)
    assert.equal(getVolumeMaximum([30, 65535], { maxRawValue: 200 }), 200)
    assert.equal(unscaleVolume(30, [30, 65535], {}), 30)
    assert.equal(scaleVolume(30, [30, 65535], {}), 30)
})

test('raw values round-trip through percentage and range limits', () => {
    for (const maximum of [100, 200, 65535]) {
        for (const range of [{ min: 0, max: 100 }, { min: 20, max: 80 }]) {
            const settings = { ...range, maxRawValue: maximum }
            for (const percent of [0, 25, 50, 75, 100]) {
                const raw = scaleVolume(percent, [0, 65535], settings)
                const expected = Math.round((range.min + percent * (range.max - range.min) / 100) * maximum / 100)
                assert.equal(raw, expected)
                assert.ok(Math.abs(unscaleVolume(raw, [raw, 65535], settings) - percent) <= 10000 / maximum / (range.max - range.min))
            }
        }
    }
    assert.equal(unscaleVolume(100, [100, 255], { maxRawValue: 200 }), 50)
    assert.equal(unscaleVolume(30, [30, 100], { min: 30, max: 30 }), 0)
})

// Execute the actual main-process functions with only OS/IPC effects stubbed.
const source = fs.readFileSync(path.join(root, 'src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const names = ['applyLinkedFeatures', 'updateBrightness', 'normalizeBrightness']
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && names.includes(n.id.name))
function createContext(featureSettings) {
    const messages = []
    const monitor = { id: 'DISPLAY#TEST#ONE', hwid: ['DISPLAY', 'TEST', 'ONE'], key: 'ONE', type: 'ddcci', min: 0, max: 100, features: { '0x62': [0, 65535] } }
    const context = {
        scaleVolume, Utils: require(path.join(root, 'src/Utils')),
        settings: { monitorFeaturesSettings: { TEST: { '0x62': featureSettings } }, monitorFeatures: { TEST: { '0x62': true } } },
        monitors: { ONE: monitor }, monitorsThread: { send: message => messages.push(message) },
        isWindowsUserIdle: false, currentTransition: null,
        usesExtendedMinimum: () => false, shouldSkipDisplay: () => false,
        setTrayPercent() {}, updateKnownDisplays() {}, recordMonitorWrite() {},
        console: { log() {} }, debug: { error: (...args) => { throw new Error(args.join(' ')) } }
    }
    vm.createContext(context)
    vm.runInContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    context.updateBrightnessThrottle = (id, value, cap, send, vcp) => context.updateBrightness(id, value, cap, vcp)
    return { context, monitor, messages }
}

test('volume slider writes raw values without clipping or double normalization', () => {
    for (const maximum of [100, 200, 65535]) {
        const settings = { min: 20, max: 80, maxRawValue: maximum }
        const { context, monitor, messages } = createContext(settings)
        const expected = scaleVolume(75, monitor.features['0x62'], settings)
        context.updateBrightness(monitor.id, expected, false, 'volume-raw')
        assert.equal(messages.length, 1)
        assert.equal(messages[0].code, 0x62)
        assert.equal(messages[0].value, expected)
        assert.equal(monitor.features['0x62'][0], expected)
    }
})

test('linked volume is scaled the same way as the volume slider', () => {
    const settings = { linked: true, maxVisual: 100, min: 20, max: 80, maxRawValue: 200 }
    const { context, monitor, messages } = createContext(settings)
    context.applyLinkedFeatures(monitor, 50)
    assert.equal(messages[0].code, 0x62)
    assert.equal(messages[0].value, scaleVolume(50, monitor.features['0x62'], settings))
    assert.equal(messages[0].value, 100)
})

test('contrast and manual VCP requests retain their original normalization', () => {
    const { context, monitor, messages } = createContext({ min: 20, max: 80, maxRawValue: 200 })
    monitor.features['0x12'] = [0, 200]
    context.settings.monitorFeaturesSettings.TEST['0x12'] = { min: 20, max: 80 }
    context.updateBrightness(monitor.id, 25, false, 0x12)
    context.updateBrightness(monitor.id, 25, false, 0x62)
    assert.equal(messages[0].value, 35)
    assert.equal(messages[1].value, 35)
})

// Exercise the actual throttle and both types of linked writes on a manual clock.
function transition(linked = true) {
    const { context, monitor, messages } = createContext({ linked })
    const handlers = ast.program.body.filter(n => n.type === 'FunctionDeclaration' &&
        ['updateBrightnessThrottle', 'flushBrightnessThrottle', 'transitionBrightness', 'canRestoreBrightness'].includes(n.id.name))
    vm.runInContext(handlers.map(n => source.slice(n.start, n.end)).join('\n'), context)
    context.settings.updateInterval = 100
    context.settings.monitorFeatures.TEST['0x12'] = true
    context.settings.monitorFeaturesSettings.TEST['0x12'] = { linked }
    monitor.features['0x12'] = [20, 100]
    monitor.brightnessType = 0x10
    monitor.brightness = 20
    const timers = []
    let now = 1000
    let interval
    Object.assign(context, {
        scaleFeature: require('../src/feature-utils').scaleFeature,
        Date: { now: () => now }, brightnessThrottleTargets: new Map(),
        recentlyWokeUp: false, isUserIdle: false, usesGammaSlider: () => false,
        setInterval(fn) { interval = fn; return fn }, clearInterval() { interval = null },
        setTimeout(fn) { timers.push(fn); return fn }, sendToAllWindows() {}
    })
    return {
        context, monitor, messages,
        tick(ms = 100) { now += ms; interval?.() },
        flush(ms) { now += ms; timers.splice(0).forEach(fn => fn()) }
    }
}

test('linked volume and contrast follow every step without cancelling a brightness transition', () => {
    const { context, monitor, messages, tick } = transition()
    context.transitionBrightness(23)
    tick()
    tick()
    tick()
    assert.equal(monitor.brightness, 23)
    assert.equal(context.currentTransition, null)
    for (const code of [0x62, 0x12]) {
        assert.deepEqual(messages.filter(m => m.code === code).map(m => m.value), [21, 22, 23])
    }
})

test('delayed linked writes keep the transition running when the throttle flushes', () => {
    const { context, monitor, messages, tick, flush } = transition()
    context.applyLinkedFeatures(monitor, 20)
    context.transitionBrightness(23)
    tick(50)
    assert.equal(messages.length, 3)
    flush(50)
    assert.equal(messages.length, 5)
    tick(50)
    assert.equal(monitor.brightness, 22)
})

test('unlinked controls stay unchanged and a manual brightness edit still stops the transition', () => {
    const { context, monitor, messages, tick } = transition(false)
    context.transitionBrightness(23)
    tick()
    context.updateBrightnessThrottle(monitor.id, 40)
    tick()
    assert.equal(context.currentTransition, null)
    assert.deepEqual(messages.map(m => m.brightness), [21, 40])
})
