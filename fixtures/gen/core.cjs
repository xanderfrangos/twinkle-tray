// Pure functions ported to tt-core: brightness maths, feature scaling, the
// schedule, command-line parsing, language and taskbar detection.
const path = require('node:path')
const { root, load, write } = require('./load.cjs')

const Utils = require(path.join(root, 'src/Utils'))
const featureUtils = require(path.join(root, 'src/feature-utils'))
const volumeUtils = require(path.join(root, 'src/volume-utils'))
const copy = v => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)))
const quiet = { log() {}, error() {} }

// ---- Brightness ------------------------------------------------------------

const values = [-10, 0, 0.5, 1, 4, 15, 20, 33.3, 50, 75.5, 99, 100, 120, NaN]
const pointSets = [
    [], [{ input: 15, output: 30 }, { input: 50, output: 60 }], [{ input: 0, output: 10 }], [{ input: 100, output: 90 }],
    [{ input: 0, output: 10 }, { input: 100, output: 90 }], [{ input: 50, output: 50 }, { input: 50, output: 70 }],
    [{ input: 20, output: 80 }, { input: 60, output: 30 }], [{ input: -5, output: 10 }, { input: 150, output: 90 }],
    [{ input: 70, output: 20 }, { input: 30, output: 60 }], [{ input: 40, output: 40 }, { input: 60, output: 40 }],
]
const calibrated = []
for (const points of pointSets) for (const value of values) for (const reverse of [false, true]) {
    calibrated.push({ value, points, reverse, result: Utils.getCalibratedValue(value, copy(points), reverse) })
}
write('calibrated-value', 'src/Utils.js getCalibratedValue', calibrated)

const brightnessNames = [
    'GAMMA_BRIGHTNESS_MIN', 'EXTENDED_MINIMUM_BREAKPOINT_DEFAULT', 'EXTENDED_MINIMUM_BREAKPOINT_MAX', 'EXTENDED_MINIMUM_FLOOR_TOLERANCE',
    'minMax', 'normalizeBrightness', 'sliderLevelToGammaLevel', 'gammaLevelToSliderLevel', 'canUseGammaRamp', 'usesGammaSlider',
    'usesExtendedMinimum', 'getExtendedMinimumBreakpoint', 'extendedMinimumPinned', 'isAtExtendedMinimumFloor',
    'getExtendedMinimumLevel', 'setTrackedGammaLevel', 'usesGammaRamp', 'updateBrightness',
]
function brightnessContext(settings = {}) {
    const sent = []
    const context = load('src/electron.js', brightnessNames, {
        Utils, settings, sent, monitors: {}, isWindowsUserIdle: false, currentTransition: null,
        monitorsThread: { send: m => sent.push(m) }, setGammaBrightnessThrottle: (id, level) => sent.push({ type: 'gamma-throttle', level }),
        shouldSkipDisplay: () => false, recordMonitorWrite() {}, deferFeatureUpdate() {}, deferLinkedFeatureUpdate() {},
        hasEnabledLinkedFeaturesForMonitor: () => false, applyLinkedFeatures() {}, setTrayPercent() {}, updateKnownDisplays() {},
        setTimeout: () => 0, clearTimeout() {}, clearInterval() {}, ignoreBrightnessEvent: false, ignoreBrightnessEventTimeout: false,
        console: quiet, debug: { error: (...a) => { throw new Error(a.join(' ')) } }, parseInt, parseFloat, Number, Math, Object, Set,
    })
    return context
}

const normalize = []
const ranges = [[0, 100], [10, 100], [0, 80], [20, 60], [50, 50], [5, 95]]
const c = brightnessContext()
for (const [min, max] of ranges) for (const points of [[], pointSets[1], pointSets[2]]) for (const value of values) for (const n of [false, true]) {
    normalize.push({ value, normalize: n, min, max, points, result: c.normalizeBrightness(value, n, min, max, copy(points)) })
}
write('normalize-brightness', 'src/electron.js normalizeBrightness', normalize)

const gamma = []
for (const level of [-5, 0, 1, 10, 33.3, 50, 99, 100, 110, NaN]) gamma.push({ fn: 'sliderToGamma', input: level, result: c.sliderLevelToGammaLevel(level) })
for (const level of [0, 10, 20, 21, 33, 60, 99.9, 100, 120, NaN]) gamma.push({ fn: 'gammaToSlider', input: level, result: c.gammaLevelToSliderLevel(level) })
for (const level of [0, 19.4, 20, 20.5, 55.5, 100, 130, NaN]) {
    const m = { id: 'M', gammaBrightness: -1 }
    c.setTrackedGammaLevel(m, level)
    gamma.push({ fn: 'trackedGamma', input: level, result: m.gammaBrightness })
}
for (const setting of [undefined, null, '30', 30, 'abc', 0, -5, 90, 91, '45.7', 45.7, true, '0x20', ' 25px']) {
    const ctx = brightnessContext({ extendMinimumBreakpoints: setting === undefined ? {} : { K: setting } })
    gamma.push({ fn: 'breakpoint', input: setting, result: ctx.getExtendedMinimumBreakpoint({ key: 'K' }) })
}
write('gamma', 'src/electron.js gamma slider and extended minimum helpers', gamma)

// Which mode each display ends up in
const modes = []
for (const type of ['ddcci', 'wmi', 'studio-display', 'software', 'none']) for (const hdr of [undefined, 'active', 'supported'])
    for (const gammaBrightness of [undefined, -1, 0, 100]) for (const gammaOpt of [false, true]) for (const extOpt of [false, 1]) {
        const ctx = brightnessContext({ gammaAsMainSliderDisplays: { K: gammaOpt }, extendMinimumDisplays: { K: extOpt } })
        const monitor = { key: 'K', type, hdr, gammaBrightness }
        modes.push({ monitor, gammaOpt, extOpt, gammaSlider: ctx.usesGammaSlider(monitor), extendedMinimum: ctx.usesExtendedMinimum(monitor), gammaRamp: ctx.usesGammaRamp(monitor) })
    }
write('brightness-modes', 'src/electron.js usesGammaSlider, usesExtendedMinimum, usesGammaRamp', modes)

// The slider level shown for a display in the extended range
const levels = []
for (const breakpoint of [20, 35]) for (const hardware of [0, 1, 4, 5, 50, 100]) for (const gammaBrightness of [20, 37, 60, 100]) for (const pinned of [false, true]) {
    const ctx = brightnessContext({ extendMinimumBreakpoints: { K: breakpoint } })
    if (pinned) ctx.extendedMinimumPinned.add('M')
    const monitor = { id: 'M', key: 'K', gammaBrightness }
    levels.push({ breakpoint, hardware, gammaBrightness, pinned, atFloor: ctx.isAtExtendedMinimumFloor(monitor, hardware), level: ctx.getExtendedMinimumLevel(monitor, hardware) })
}
write('extended-minimum-level', 'src/electron.js getExtendedMinimumLevel', levels)

// What updateBrightness sends for a slider move on the brightness control
const writes = []
const monitorsUnderTest = [
    { type: 'ddcci', min: 0, max: 100, brightnessMax: 100 }, { type: 'ddcci', min: 10, max: 90, brightnessMax: 255 },
    { type: 'wmi', min: 0, max: 100 }, { type: 'studio-display', min: 0, max: 100, brightnessMax: 60000 },
    { type: 'ddcci', min: 0, max: 100, calibration: [{ input: 50, output: 30 }] }, { type: 'software', min: 0, max: 100 },
]
for (const base of monitorsUnderTest) for (const mode of ['plain', 'extended', 'gamma']) for (const breakpoint of [20, '40'])
    for (const level of [0, 5, 19, 20, 21, 40, 63.7, 100]) for (const before of [{ gamma: 100, raw: 50, pinned: false }, { gamma: 40, raw: 0, pinned: true }])
        for (const useCap of [true, false]) {
            if (mode === 'plain' && breakpoint !== 20) continue
            const ctx = brightnessContext({
                extendMinimumDisplays: { K: mode === 'extended' }, gammaAsMainSliderDisplays: { K: mode === 'gamma' },
                extendMinimumBreakpoints: { K: breakpoint }, hideDisplays: {}, sdrAsMainSliderDisplays: {},
            })
            const monitor = { id: 'M', key: 'K', hwid: ['DISPLAY', 'K', 'M'], ...copy(base), gammaBrightness: before.gamma, brightnessRaw: before.raw, brightness: 50 }
            ctx.monitors = { M: monitor }
            if (before.pinned) ctx.extendedMinimumPinned.add('M')
            ctx.updateBrightness('M', level, useCap)
            writes.push({
                monitor: { ...copy(base), gammaBrightness: before.gamma, brightnessRaw: before.raw }, mode, breakpoint, level, useCap, pinnedBefore: before.pinned,
                sent: ctx.sent.map(m => ({ type: m.type, brightness: m.brightness, level: m.level })),
                after: { brightness: monitor.brightness, brightnessRaw: monitor.brightnessRaw, gammaBrightness: monitor.gammaBrightness, pinned: ctx.extendedMinimumPinned.has('M') },
            })
        }
write('brightness-writes', 'src/electron.js updateBrightness, brightness control only', writes)

// ---- Features --------------------------------------------------------------

const features = []
const featureTuples = [[50, 100], [30, 255], [0, 0], [500, 255], [30, 65535], [101, 65535], [7, 11], ['20', '200'], null, [30]]
const featureSettings = [{}, null, { min: 20, max: 80 }, { min: '10', max: '90' }, { min: 80, max: 20 }, { min: -5, max: 120 }, { min: 30, max: 30 },
    { maxRawValue: 100 }, { maxRawValue: '200' }, { maxRawValue: 0 }, { maxRawValue: 1.5 }, { min: 1, max: 2 }, { min: '', max: 'x' }]
for (const feature of featureTuples) for (const settings of featureSettings) {
    for (const value of [-10, 0, 1, 25, 50, 99.5, 100, 150, NaN]) {
        features.push({ fn: 'scaleFeature', value, feature, settings, result: featureUtils.scaleFeature(value, feature, settings) })
        features.push({ fn: 'scaleVolume', value, feature, settings, result: volumeUtils.scaleVolume(value, feature, settings) })
    }
    for (const value of [0, 1, 30, 100, 255, 1000, 65535, NaN]) {
        features.push({ fn: 'unscaleFeature', value, feature, settings, result: featureUtils.unscaleFeature(value, feature, settings) })
        features.push({ fn: 'unscaleVolume', value, feature, settings, result: volumeUtils.unscaleVolume(value, feature, settings) })
    }
    features.push({ fn: 'featureRawRange', feature, settings, result: featureUtils.getFeatureRawRange(feature, settings) })
    features.push({ fn: 'volumeMaximum', feature, settings, result: volumeUtils.getVolumeMaximum(feature, settings) })
}
write('feature-scaling', 'src/feature-utils.js and src/volume-utils.js', features)

const linked = []
const linkedSetups = [
    { features: { '0x12': [50, 100], '0x62': [30, 65535], '0x10': [1, 2] }, settings: { '0x12': { linked: true, maxVisual: 100 }, '0x62': { linked: true, maxVisual: 80, maxRawValue: 200 }, '0x10': { linked: false } }, enabled: { '0x12': true, '0x62': true, '0x10': true } },
    { features: { '0x12': [50, 255] }, settings: { '0x12': { linked: 1, maxVisual: '60', min: 10, max: 90 } }, enabled: { '0x12': true } },
    { features: { '0x12': [50, 100] }, settings: { '0x12': { linked: true } }, enabled: { '0x12': false } },
    { features: { '0x62': [10, 100], '0xE0': [3, 11] }, settings: { '0x62': { linked: true, maxVisual: 'abc' }, '0xE0': { linked: true, maxVisual: 50, min: 1, max: 2 } }, enabled: { '0x62': true, '0xE0': true } },
    { features: { '0x12': [50, 100] }, settings: null, enabled: { '0x12': true } },
]
for (const setup of linkedSetups) for (const level of [0, 10, 33, 50, 60, 79.6, 100]) {
    const calls = []
    const ctx = load('src/electron.js', ['applyLinkedFeatures', 'normalizeBrightness'], {
        Utils, scaleVolume: volumeUtils.scaleVolume, scaleFeature: featureUtils.scaleFeature, parseInt,
        settings: { monitorFeaturesSettings: setup.settings === null ? {} : { K: copy(setup.settings) }, monitorFeatures: { K: setup.enabled } },
        updateBrightnessThrottle: (id, value, useCap, send, vcp) => calls.push({ vcp: vcp === 'volume-raw' ? '0x62' : vcp, raw: value }),
    })
    ctx.applyLinkedFeatures({ id: 'M', hwid: ['DISPLAY', 'K', 'M'], features: copy(setup.features) }, level)
    linked.push({ ...setup, level, writes: calls })
}
write('linked-features', 'src/electron.js applyLinkedFeatures', linked)

// ---- Schedule --------------------------------------------------------------

// getSunCalcTime is replaced by a fixed table here; sun times have their own fixture
const sunBase = { sunrise: 6 * 60 + 12, sunset: 19 * 60 + 45, solarNoon: 12 * 60 + 58, dusk: 20 * 60 + 15 }
function sunTime(name, offset) {
    if (!(name in sunBase)) return 'NaN:NaN'
    const m = sunBase[name] + (parseInt(offset) || 0)
    const wrapped = ((m % 1440) + 1440) % 1440
    return `${Math.floor(wrapped / 60)}:${wrapped % 60}`
}
const t = (time, brightness, monitors = {}) => ({ time, brightness, monitors })
const sun = (sunCalc, offset, brightness, monitors = {}) => ({ useSunCalc: true, sunCalc, offset, brightness, monitors, time: '00:00' })
const scheduleLists = [
    [],
    [t('08:00', 80)],
    [t('08:00', 80), t('20:00', 20)],
    [t('20:00', 20), t('08:00', 80), t('12:30', '60')],
    [t('08:00', 80), t('08:00', 90), t('22:00', 10)],
    [sun('sunrise', -30, 70), sun('sunset', '15', 30), t('23:59', 5)],
    [sun('nope', 0, 70), t('09:00', 50)],
    [t('08:00', 80), { brightness: 5, monitors: {} }, t('21:00', 20)],
    [{ time: 830, brightness: 1 }, t('09:00', 50)],
    [t('7', 40), t('10:00', 60)],
    [t('06:00', 10, { A: 10, B: '20', C: null, D: -1 }), t('18:00', 90, { A: 90, B: 80, C: 50, E: 70 })],
    [t('06:00', 10, 'abc'), t('18:00', 90, [1, 2])],
    [t('00:00', 0, { A: 0 }), t('23:00', 100, { A: 100 })],
]
const schedule = []
for (const events of scheduleLists) for (const now of [0, 359, 360, 479, 480, 600, 750, 1080, 1199, 1200, 1320, 1439]) for (const individual of [false, true]) {
    const marked = copy(events).map((e, i) => ({ ...e, __i: i }))
    const [h, m] = [Math.floor(now / 60), now % 60]
    const ctx = load('src/electron.js', ['getCurrentAdjustmentEvent', 'getNextAdjustmentEvent', 'getCurrentAdjustmentEventLERP'], {
        Utils, console: quiet, getSunCalcTime: sunTime, Object, Math,
        Date: function () { return { getHours: () => h, getMinutes: () => m } },
        settings: { adjustmentTimes: marked, adjustmentTimeIndividualDisplays: individual },
    })
    const pick = e => (e ? { index: e.__i, minutes: e.value } : null)
    const lerp = ctx.getCurrentAdjustmentEventLERP()
    if (lerp && typeof lerp === 'object') delete lerp.__i
    schedule.push({ events, now, individual, current: pick(ctx.getCurrentAdjustmentEvent()), next: pick(ctx.getNextAdjustmentEvent()), blend: lerp })
}
write('schedule', 'src/electron.js getCurrentAdjustmentEvent, getNextAdjustmentEvent, getCurrentAdjustmentEventLERP', schedule)

// ---- Command line ----------------------------------------------------------

const argLists = [
    [], ['--List'], ['--MonitorNum=2', '--Set=95'], ['--MonitorID="UID2353"', '--Offset=-20'], ['--All', '--Set=50', '--Overlay'],
    ['--all-displays'], ['--ALL'], ['--Set='], ['--Set=abc'], ['--Set=0x10'], ['--Set= 7 '], ['--MonitorNum=x'],
    ['--Set=10', '--Offset=5'], ['--Offset=5', '--Set=10'], ['--VCP="0xD6:5"', '--All'], ['--vcp=16'], ['--UseTime', '--Panel'],
    ['--UDP', '--list'], ['--udpX'], ['--MonitorID=DISPLAY#GSM7707#ABC'], ['C:\\Program Files\\Twinkle Tray\\Twinkle Tray.exe', '--dev', '--panel'],
    ['--Set=1e2'], ['--Set=-0'], ['--monitornum=3.5', '--monitornum=4'],
]
write('process-args', 'src/Utils.js processArgs', argLists.map(args => ({ args, result: Utils.processArgs(args) })))

// ---- Language --------------------------------------------------------------

const languages = []
for (const locale of ['en-US', 'en-GB', 'en', 'zh-CN', 'zh-TW', 'zh-HK', 'zh-MO', 'zh-SG', 'pt-BR', 'pt-PT', 'pt', 'de-DE', 'fil', 'sr-Latn-RS', ''])
    for (const language of ['system', 'fr', 'zh_Hans', 'pt-BR', undefined, null, 5]) {
        const ctx = load('src/electron.js', ['getLocalization'], {
            app: { getLocale: () => locale }, settings: { language }, localization: {}, path: require('node:path'), __dirname: 'src',
            fs: { readFileSync: () => '{}', existsSync: () => false }, Translate: function () {}, sendToAllWindows() {},
            monitorsThreadReady: false, console: quiet, JSON,
        })
        ctx.getLocalization()
        languages.push({ locale, language, detected: ctx.localization.detected })
    }
write('language', 'src/electron.js getLocalization', languages)

// ---- Taskbar ---------------------------------------------------------------

const taskbar = []
const stuck = (edge, height, flags) => { const b = Buffer.alloc(48); b[8] = flags; b[12] = edge; b[20] = height; return b }
for (const bytes of [stuck(3, 48, 2), stuck(3, 48, 3), stuck(0, 62, 0), stuck(1, 40, 1), stuck(2, 255, 2), stuck(7, 48, 2), Buffer.alloc(4), Buffer.alloc(13)]) {
    const ctx = load('src/electron.js', ['getThemeRegistry'], {
        console: quiet, sendToAllWindows() {}, lastTheme: false, settings: {}, tray: null, parseInt,
        reg: { HKCU: 0, Access: { ALL_ACCESS: 0 }, openKey: (k, p) => p, getValue: (key, _, name) => (name === 'Settings' ? bytes : 0) },
        taskbarPos: null, detectedTaskbarHeight: null, detectedTaskbarHide: null, detectedTaskbarPos: 'unchanged',
    })
    ctx.getThemeRegistry()
    taskbar.push({ bytes: [...bytes], edge: ctx.detectedTaskbarPos, height: ctx.detectedTaskbarHeight, autoHide: ctx.detectedTaskbarHide })
}
write('taskbar-registry', 'src/electron.js getThemeRegistry', taskbar)

// ---- Small helpers ---------------------------------------------------------

const helpers = []
const h = load('src/electron.js', ['minMax', 'determineTheme', 'parseBrightnessVCP'], { lastTheme: false, theme: null, Number, parseInt })
for (const v of ['13', '0x10', 16, '100', 'zz', 0, 1.5, true, null, 'ff', 'FF', '1g', ' 1A', '-5', '0x', 255, 256, '256']) {
    helpers.push({ fn: 'parseBrightnessVCP', input: v, result: h.parseBrightnessVCP(v) })
}
for (const name of ['dark', 'Light', 'DARK', 'default', 'system', '']) for (const light of [false, true]) {
    h.lastTheme = light ? { SystemUsesLightTheme: 1 } : { SystemUsesLightTheme: 0 }
    helpers.push({ fn: 'determineTheme', input: name, systemUsesLight: light, result: h.determineTheme(name) })
}
for (const [v, min, max] of [[5, 0, 100], [-1, 0, 100], [101, 0, 100], [NaN, 0, 100], [50, 60, 40], [20, 20, 100]]) {
    helpers.push({ fn: 'minMax', input: [v, min, max], result: h.minMax(v, min, max) })
}
for (const v of ['v1.18.0-beta2', 'v1.2.3', 'v1.2', '', '1.16.0', 'v10.0.1-x', 'vv1.0.0']) helpers.push({ fn: 'getVersionValue', input: v, result: Utils.getVersionValue(v) })
for (const v of ['07:05', '7:5', '23:59', '0:0', '7', '', 'a:b', '12:30:45', ' 8 : 9 ']) helpers.push({ fn: 'parseTime', input: v, result: Utils.parseTime(v) })
write('helpers', 'src/electron.js and src/Utils.js helpers', helpers)
