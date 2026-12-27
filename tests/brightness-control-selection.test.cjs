const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')

// Load the worker's discovery and write functions without starting native modules.
const source = fs.readFileSync(require.resolve('../src/Monitors.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const assignments = ['determineBrightnessVCPCode', 'getAllMonitors', 'updateDisplay']
const worker = ast.program.body.filter(n =>
    n.type === 'FunctionDeclaration' || assignments.includes(n.expression?.left?.name)
).map(n => source.slice(n.start, n.end)).join('\n')

async function scan(codes, { override, highLevel = false, blocked = false, timedOut = false } = {}) {
    const id = 'DISPLAY#TEST#ONE'
    const writes = []
    const probes = []
    const ctx = { process: { hrtime: process.hrtime }, console: { log() {} } }
    vm.runInNewContext(worker, ctx)
    Object.assign(ctx, {
        settings: { disableHDR: true }, localization: {}, ddcBrightnessVCPs: { TEST: override },
        canUseInternalBrightness: () => false, win32Failed: true, appleStudioUnavailable: true,
        gammaFeaturesActive: () => false, applySoftwareBrightness() {}, isDDCBlocked: () => blocked,
        getFeaturesDDC: () => ({ ONE: {
            id, hwid: id.split('#'), features: { '0x12': [75, 100] }, ddcciSupported: true,
            highLevelSupported: { brightness: highLevel }, featureScanTimedOut: timedOut
        } }),
        checkIfVCPSupported(_, code) { probes.push(code); return codes.includes(code) },
        checkVCP: (_, code) => codes.includes(code) ? [75, 100] : false,
        getHighLevelBrightness: () => [40, 100],
        setHighLevelBrightness: (_, level) => writes.push(['high-level', level]),
        setVCP: (_, code, level) => writes.push([code, level])
    })
    ctx.monitors = await ctx.getAllMonitors()
    const display = ctx.monitors.ONE
    const initialBrightness = display.brightnessRaw
    ctx.setBrightness(8, id)
    return { display, initialBrightness, writes, probes }
}

test('lost brightness support must not redirect a pending write to contrast (#995, #1175)', async () => {
    const { display, writes } = await scan([0x12])
    assert.deepEqual(writes, [])
    assert.equal(display.type, 'none')
    assert.equal(display.brightnessType, false)
    assert.equal(display.features['0x12'][0], 75)
})

test('high-level brightness still works when only contrast responds over VCP', async () => {
    const { display, initialBrightness, writes } = await scan([0x12], { highLevel: true })
    assert.equal(display.type, 'ddcci')
    assert.equal(display.brightnessType, 0x10)
    assert.equal(initialBrightness, 40)
    assert.deepEqual(writes, [['high-level', 8]])
})

test('brightness detection retains standard codes and explicit contrast overrides', async () => {
    for (const code of [0x10, 0x13, 0x6B]) {
        const { writes } = await scan([0x12, code])
        assert.deepEqual(writes, [[code, 8]])
    }
    const { writes } = await scan([0x10, 0x12], { override: 0x12, highLevel: true })
    assert.deepEqual(writes, [[0x12, 8]])
})

test('blocked or timed-out displays do not start new brightness probes', async () => {
    for (const options of [{ blocked: true }, { timedOut: true }]) {
        const { probes, writes } = await scan([0x12], options)
        assert.deepEqual(probes, [])
        assert.deepEqual(writes, [])
    }
})
