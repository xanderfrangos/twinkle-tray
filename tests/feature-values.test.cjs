const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const root = path.resolve(__dirname, '..')
const { getFeatureRawRange, scaleFeature, unscaleFeature } = require(path.join(root, 'src/feature-utils'))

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
const ast = require(path.join(root, 'node_modules/@babel/parser')).parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const names = ['applyLinkedFeatures', 'updateBrightness', 'normalizeBrightness', 'settleFeatureReadings',
    'applyDisplayProfile', 'cancelPendingLevel', 'hasProfileLevels', 'getProfilesMenuItem', 'applyPanelProfile']
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && names.includes(n.id.name))
function createContext(features, featureSettings) {
    const messages = []
    const monitor = { id: 'DISPLAY#TEST#ONE', hwid: ['DISPLAY', 'TEST', 'ONE'], key: 'ONE', type: 'ddcci', min: 0, max: 100, features }
    const enabled = Object.fromEntries(Object.keys(features).map(vcp => [vcp, true]))
    const context = {
        ...require('../src/profile-utils'),
        preProfileLevels: new Map(), profileRequest: 0, currentProfile: undefined, brightnessThrottleTargets: new Map(),
        usesGammaSlider: () => false, sendToAllWindows() {}, clearTimeout,
        mainWindow: { webContents: {} }, setRecentlyInteracted() {},
        Menu: { buildFromTemplate: items => items }, T: { t: key => key },
        scaleVolume() { throw new Error('unexpected volume') }, scaleFeature, Utils: require(path.join(root, 'src/Utils')),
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

test('tray presets set brightness and contrast independently per display, including 0%', async () => {
    const { context, monitor, messages } = createContext({ '0x12': [93, 200] }, { '0x12': { min: 20, max: 80 } })
    const second = { ...monitor, id: 'DISPLAY#OTHER#TWO', hwid: ['DISPLAY', 'OTHER', 'TWO'], key: 'TWO', features: { '0x12': [77, 255] } }
    context.monitors.TWO = second
    context.settings.profiles = [
        { showInMenu: true, name: 'Legacy', setBrightness: true, monitors: { [monitor.id]: 0 } },
        { showInMenu: true, name: 'Contrast', setContrast: true, contrast: { [monitor.id]: 25, [second.id]: 0 } },
        { showInMenu: false, name: 'Hidden', setContrast: true },
        { showInMenu: true, name: 'Overlay only' }
    ]
    const { submenu } = context.getProfilesMenuItem()
    assert.deepEqual(Array.from(submenu, item => item.label), ['Legacy', 'Contrast'])
    await submenu[0].click()
    await submenu[1].click()
    assert.deepEqual(messages.map(m => [m.id || m.monitor, m.type, m.brightness ?? m.value]), [
        [monitor.id, 'brightness', 0], [second.id, 'brightness', 50],
        [monitor.id, 'vcp', 70], [second.id, 'vcp', 0]
    ])
    assert.equal(context.preProfileLevels.size, 0)
})

test('unsupported, hidden and brightness-mapped displays receive no separate contrast writes', async () => {
    const { context, monitor, messages } = createContext({ '0x12': [80, 100] }, {})
    const profile = { setContrast: true }
    for (const type of ['wmi', 'software', 'studio-display', 'none']) {
        monitor.type = type
        await context.applyDisplayProfile(profile)
    }
    monitor.type = 'ddcci'
    monitor.brightnessType = 0x12
    await context.applyDisplayProfile(profile)
    monitor.brightnessType = 0x10
    context.settings.hideDisplays = { ONE: true }
    await context.applyDisplayProfile(profile)
    context.settings.hideDisplays = {}
    monitor.features['0x12'] = false
    await context.applyDisplayProfile(profile)
    assert.deepEqual(messages, [])
})

test('app presets release each control separately and restore the original raw contrast', async () => {
    const { context, monitor, messages } = createContext({ '0x12': [131, 255] }, {})
    monitor.brightness = 71
    const both = { setBrightness: true, monitors: { [monitor.id]: 12 }, setContrast: true, contrast: { [monitor.id]: 100 } }
    await context.applyDisplayProfile(both, true)
    await context.applyDisplayProfile(both, true)
    await context.applyDisplayProfile({ setContrast: true, contrast: { [monitor.id]: 0 } }, true)
    assert.equal(monitor.brightness, 71)
    assert.equal(monitor.features['0x12'][0], 0)
    await context.applyDisplayProfile(undefined, true)
    assert.equal(messages.at(-1).value, 131)
    assert.equal(context.preProfileLevels.size, 0)
})

test('explicit profile contrast wins over the brightness link without losing the pre-app level', async () => {
    const { context, monitor, messages } = createContext({ '0x12': [72, 100] }, { '0x12': { linked: true } })
    monitor.brightness = 70
    const dim = { setBrightness: true, monitors: { [monitor.id]: 20 } }
    await context.applyDisplayProfile(dim, true)
    await context.applyDisplayProfile({ ...dim, setContrast: true, contrast: { [monitor.id]: 90 } }, true)
    await context.applyDisplayProfile(dim, true)
    await context.applyDisplayProfile(undefined, true)
    assert.deepEqual(messages.filter(m => m.code === 0x12).map(m => m.value), [20, 90, 20, 72])
    assert.equal(monitor.brightness, 70)
})

test('scheduled brightness leaves a contrast-only app preset in place', async () => {
    const { context, monitor, messages } = createContext({ '0x12': [70, 100] }, { '0x12': { linked: true } })
    context.currentProfile = { setContrast: true, contrast: { [monitor.id]: 42 } }
    await context.applyDisplayProfile(context.currentProfile, true)
    context.updateBrightness(monitor.id, 23)
    assert.equal(monitor.brightness, 23)
    assert.equal(monitor.features['0x12'][0], 42)
    assert.equal(messages.length, 2)
})

test('a later preset supersedes one waiting for contrast detection', async () => {
    const { context, monitor, messages } = createContext({}, {})
    monitor.featuresPending = true
    let finish
    context.waitForActiveMonitorWork = () => new Promise(resolve => { finish = resolve })
    const pending = context.applyDisplayProfile({ setContrast: true, contrast: { [monitor.id]: 100 } })
    monitor.featuresPending = false
    monitor.features['0x12'] = [20, 200]
    await context.applyDisplayProfile({ setContrast: true })
    finish()
    await pending
    assert.deepEqual(messages.map(m => m.value), [100])
})

test('flyout applies a saved preset by UUID without adding it to the tray menu', async () => {
    const { context, monitor, messages } = createContext({ '0x12': [70, 100] }, {})
    context.settings.profiles = [
        { uuid: 'first', name: 'Evening', setBrightness: true, monitors: { [monitor.id]: 65 } },
        { uuid: 'second', name: 'Evening', setBrightness: true, setContrast: true,
            monitors: { [monitor.id]: 20 }, contrast: { [monitor.id]: 40 }, showInMenu: false },
        { uuid: 'app-only', overlayType: 'disabled' }
    ]
    const panel = { sender: context.mainWindow.webContents }
    await context.applyPanelProfile({ sender: {} }, 'second')
    await context.applyPanelProfile(panel, 'removed')
    await context.applyPanelProfile(panel, 'app-only')
    await context.applyPanelProfile(panel, { uuid: 'second' })
    assert.deepEqual(messages, [])
    await context.applyPanelProfile(panel, 'second')
    assert.deepEqual(messages.map(m => [m.type, m.brightness ?? m.value]), [['brightness', 20], ['vcp', 40]])
    assert.equal(context.getProfilesMenuItem().visible, false)
    assert.equal(context.preProfileLevels.size, 0)
})
