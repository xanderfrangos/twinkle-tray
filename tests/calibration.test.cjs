const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const Utils = require('../src/Utils')

// Exercise gamma conversion and refresh without starting Electron or writing a ramp.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const names = ['normalizeBrightness', 'minMax', 'sliderLevelToGammaLevel', 'gammaLevelToSliderLevel',
    'settleBrightnessReading', 'usesGammaSlider', 'canUseGammaRamp', 'usesExtendedMinimum', 'brightnessOnModeChange']
const nodes = ast.program.body.filter(n => names.includes(n.id?.name) ||
    n.declarations?.[0]?.id?.name === 'GAMMA_BRIGHTNESS_MIN')
const app = { Utils, settings: { gammaAsMainSliderDisplays: { A: true } } }
vm.runInNewContext(nodes.map(n => source.slice(n.start, n.end)).join('\n'), app)

test('rounded gamma readings keep the slider at its configured minimum and maximum', () => {
    const levels = [0, 50, 100].map(level => {
        const monitor = { id: 'DISPLAY#A', key: 'A', min: 18, max: 82 }
        const output = app.normalizeBrightness(level, false, monitor.min, monitor.max)
        monitor.gammaBrightness = app.sliderLevelToGammaLevel(output)
        // The endpoints read back as 17.5 and 82.5 after integer ramp rounding.
        app.settleBrightnessReading(monitor)
        return monitor.brightness
    })
    assert.deepEqual(levels, [0, 50, 100])
})

test('readings outside a descending curve map to the corresponding slider end', () => {
    const curve = [{ input: 0, output: 80 }, { input: 100, output: 20 }]
    assert.equal(Utils.getCalibratedValue(19, curve, true), 100)
    assert.equal(Utils.getCalibratedValue(81, curve, true), 0)
    assert.equal(Utils.getCalibratedValue(65, curve, true), 25)
})

test('the closest reachable outputs can be interior calibration points', () => {
    const points = [{ input: 25, output: 10 }, { input: 75, output: 90 }]
    assert.equal(app.normalizeBrightness(9, true, 20, 80, points), 25)
    assert.equal(app.normalizeBrightness(91, true, 20, 80, points), 75)
    assert.equal(app.normalizeBrightness(15, true, 20, 80, points), 12.5)
    assert.equal(app.normalizeBrightness(25, false, 20, 80, points), 10)
})

test('invalid readings and malformed calibration gaps retain the original fallback', () => {
    const curve = [{ input: 0, output: 80 }, { input: 100, output: 20 }]
    assert.ok(Number.isNaN(Utils.getCalibratedValue(NaN, curve, true)))
    assert.equal(Utils.getCalibratedValue(Infinity, curve, true), 100)
    assert.equal(Utils.getCalibratedValue(null, curve, true), 0)
    assert.equal(app.normalizeBrightness(35, true, 20, 80, [{ input: 50, output: NaN }]), 35)
})
