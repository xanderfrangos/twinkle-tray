const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')

// Exercise the tray scroll and "all" command handler without touching displays.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const functions = ast.program.body.filter(n =>
    n.type === 'FunctionDeclaration' && ['updateAllBrightness', 'minMax', 'usesGammaSlider'].includes(n.id.name))

function setup(levels, settings = {}) {
    const monitors = {}
    for (const [key, brightness] of Object.entries(levels)) {
        monitors[key] = { id: key, key, type: 'ddcci', brightness }
    }
    const writes = []
    const context = {
        monitors, settings: { linkedLevelsActive: true, ...settings },
        canUseGammaRamp: () => true, sendToAllWindows() {},
        updateBrightnessThrottle(id, value) { writes.push([id, value]) }
    }
    vm.runInNewContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    return { monitors, writes, adjust: context.updateAllBrightness }
}

test('a hidden panel cannot set the brightness of the linked displays', () => {
    const { monitors, writes, adjust } = setup({ laptop: 0, left: 80, right: 60 }, { hideDisplays: { laptop: true } })
    monitors.laptop.type = 'wmi'
    adjust(2)
    assert.deepEqual(writes, [['left', 82], ['right', 82]])
    assert.equal(monitors.laptop.brightness, 0)
})

test('scrolling to zero keeps all displays linked', () => {
    const { writes, adjust } = setup({ left: 1, right: 80 })
    adjust(-2)
    adjust(2)
    assert.deepEqual(writes, [['left', 0], ['right', 0], ['left', 2], ['right', 2]])
})

test('the SDR slider only supplies and receives brightness when HDR is active', () => {
    const { monitors, writes, adjust } = setup({ left: 90, right: 80 }, {
        sdrAsMainSliderDisplays: { left: true, right: true }
    })
    Object.assign(monitors.left, { hdr: 'active', sdrLevel: 30 })
    Object.assign(monitors.right, { hdr: 'supported', sdrLevel: 70 })
    adjust(2)
    assert.deepEqual(writes, [['left', 32], ['right', 32]])
    assert.equal(monitors.left.sdrLevel, 32)
    assert.equal(monitors.right.sdrLevel, 70)
})

test('unlinked offsets and set-all skip hidden and unsupported displays but keep gamma sliders', () => {
    const { monitors, writes, adjust } = setup({ left: 10, right: 40, hidden: 50, unsupported: 0 }, {
        linkedLevelsActive: false, hideDisplays: { hidden: true }, gammaAsMainSliderDisplays: { right: true }
    })
    monitors.right.type = monitors.unsupported.type = 'none'
    monitors.right.gammaBrightness = 50
    adjust(5)
    adjust(60, 'set')
    assert.deepEqual(writes, [['left', 15], ['right', 45], ['left', 60], ['right', 60]])
    assert.equal(monitors.hidden.brightness, 50)
})
