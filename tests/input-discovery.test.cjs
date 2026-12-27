const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const parser = require('@babel/parser')

// Load the worker's scan and the JS capabilities parser without starting
// the worker or loading the native DDC/CI module.
function extract(file, names) {
    const source = fs.readFileSync(require.resolve(file), 'utf8')
    return parser.parse(source, { allowReturnOutsideFunction: true }).program.body
        .filter(node => names.includes(node.id?.name ?? node.expression?.left?.name))
        .map(node => source.slice(node.start, node.end)).join('\n')
}
const scan = extract('../src/Monitors.js', [
    'checkMonitorFeatures', 'checkVCPIfEnabled', 'checkVCP', 'getMonitorInputs', 'vcpStr'
])
const parse = extract('../src/modules/node-ddcci/index.js', ['parseCapabilitiesString'])
const id = 'DISPLAY#TEST#ONE'

function setup(report) {
    const calls = []
    const context = {
        settings: {}, monitorReports: {}, unstableDDC: {}, ddcBrightnessVCPs: {}, vcpCache: {},
        isDDCBlocked: () => false, wait: async () => {}, classifyDDCError: e => e.message,
        ddcci: {
            _getVCP(monitor, code) {
                calls.push(code)
                return code === 0x60 ? [49, 49] : [35, 100]
            },
            getMonitorInputs() {
                calls.push('native input lookup')
                throw new Error('Input lookup unavailable')
            }
        }
    }
    vm.runInNewContext(parse + '\n' + scan, context)
    if (report) context.monitorReports[id] = context.parseCapabilitiesString(report)
    return { context, calls }
}

test('input discovery uses the parsed report and a single current-value read (#1365)', async () => {
    const { context, calls } = setup('(vcp(10 12 60(0F 11 31 FF 0F 11 31) F7(04 14(00 02 03) 15)))')
    const features = await context.checkMonitorFeatures(id, false, 'fast')
    assert.deepEqual(calls, [0x10, 0x12, 0x60])
    assert.deepEqual(features['0x10'], [35, 100])
    assert.deepEqual(features['0x12'], [35, 100])
    assert.deepEqual(structuredClone(features['0x60']), [49, [15, 17, 49, 255]])
    assert.equal(context.monitorReports[id]['0x60'].length, 7)
})

test('input readings stay fresh and use the list for the requested display', async () => {
    const { context } = setup('(vcp(60(0F 11)))')
    const second = 'DISPLAY#TEST#TWO'
    context.monitorReports[second] = { '0x60': [18, 21] }
    for (const [monitor, current, codes] of [[id, 15, [15, 17]], [second, 21, [18, 21]], [id, 17, [15, 17]]]) {
        context.ddcci._getVCP = () => [current, 255]
        assert.deepEqual(structuredClone(await context.checkVCP(monitor, 0x60)), [current, codes])
    }
})

test('enabling the input control does not read the same VCP twice during a scan', async () => {
    const { context, calls } = setup('(vcp(60(0F 11 31)))')
    context.settings.monitorFeatures = { TEST: { '0x60': true } }
    for (const current of [15, 17]) {
        context.ddcci._getVCP = (_, code) => {
            calls.push(code)
            return [current, 255]
        }
        const features = await context.checkMonitorFeatures(id, false, 'fast')
        assert.equal(features['0x60'][0], current)
    }
    assert.deepEqual(calls, [0x60, 0x60])
})

test('missing or unusable input lists leave the other controls available', async () => {
    for (const list of [undefined, [], false, [NaN, -1, 65536]]) {
        const { context, calls } = setup()
        if (list !== undefined) context.monitorReports[id] = { '0x10': [], '0x60': list }
        const features = await context.checkMonitorFeatures(id, false, 'fast')
        assert.equal(features['0x60'], false)
        assert.deepEqual(features['0x10'], [35, 100])
        assert.ok(!calls.includes('native input lookup'))
    }
})
