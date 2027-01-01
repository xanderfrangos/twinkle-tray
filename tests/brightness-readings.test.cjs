const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')

// Exercise both worker scan paths without loading the native display modules.
const source = fs.readFileSync(require.resolve('../src/Monitors.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const names = ['getAllMonitors', 'getBrightnessDDC', 'updateDisplay', 'determineBrightnessVCPCode',
    'applyDDCBrightness', 'applyRemap', 'normalizeBrightness', 'vcpStr', 'getDDCBlockedKeys', 'isDDCBlocked',
    'checkpointRefreshStart', 'checkpointStage', 'checkpointFile']
const functions = ast.program.body.filter(n => names.includes(n.id?.name || n.expression?.left?.name))

function setup(reading, { highLevel, override, timedOut = false } = {}) {
    const id = 'DISPLAY#TEST#ONE'
    const reads = []
    const context = {
        process: { hrtime: process.hrtime }, setTimeout, clearTimeout, console: { log() {} },
        settings: { disableHDR: true }, localization: {},
        canUseInternalBrightness: () => false, win32Failed: true, appleStudioUnavailable: true,
        gammaFeaturesActive: () => false, applySoftwareBrightness() {},
        getFeaturesDDC: () => ({ ONE: {
            id, hwid: id.split('#'), features: {}, ddcciSupported: true,
            highLevelSupported: { brightness: !!highLevel }, featureScanTimedOut: timedOut
        } }),
        ddcBrightnessVCPs: { TEST: override },
        checkIfVCPSupported: (_, code) => code === 0x10,
        checkVCP(_, code) { reads.push(code); return reading },
        getHighLevelBrightness() { reads.push('high-level'); return highLevel }
    }
    vm.runInNewContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    return { context, reads }
}

test('full discovery and current readings agree on the percentage for each DDC range (#903)', async () => {
    for (const [raw, max, percent] of [[25, 50, 50], [50, 50, 100], [150, 200, 75], [30, 100, 30], [20, 0, 20]]) {
        const { context } = setup([raw, max])
        const { ONE: display } = await context.getAllMonitors()
        const refreshed = await context.getBrightnessDDC(display)
        for (const monitor of [display, refreshed]) {
            assert.equal(monitor.brightness, percent, `${raw}/${max}`)
            assert.equal(monitor.brightnessRaw, raw)
            assert.equal(monitor.brightnessMax, max || 100)
        }
    }
})

test('high-level readings also use the reported maximum', async () => {
    const { context, reads } = setup([50, 100], { highLevel: [20, 50, 0] })
    const { ONE: display } = await context.getAllMonitors()
    assert.deepEqual(reads, ['high-level'])
    assert.equal(display.brightness, 40)
    assert.equal(display.brightnessRaw, 20)
})

test('a configured VCP supplies both the level and the range even if high-level brightness is available', async () => {
    for (const override of [0x10, 0x13]) {
        const { context, reads } = setup([30, 50], { highLevel: [80, 100, 0], override })
        const { ONE: display } = await context.getAllMonitors()
        assert.deepEqual(reads, [override])
        assert.equal(display.brightness, 60)
        assert.equal(display.brightnessMax, 50)
    }
})

test('a timed-out feature scan skips the override probe', async () => {
    const { context, reads } = setup([30, 50], { highLevel: [80, 100, 0], override: 0x10, timedOut: true })
    await context.getAllMonitors()
    assert.deepEqual(reads, ['high-level'])
})
