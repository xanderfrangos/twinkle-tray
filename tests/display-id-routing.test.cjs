const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const { parse } = require('@babel/parser')

// Run the actual selectors with two displays whose IDs differ only at the end.
function handlers(file, names) {
    const source = fs.readFileSync(require.resolve(file), 'utf8')
    return parse(source, { allowReturnOutsideFunction: true }).program.body
        .filter(n => names.includes(n.id?.name ?? n.declarations?.[0]?.id.name))
        .map(n => source.slice(n.start, n.end)).join('\n')
}
const main = handlers('../src/electron.js', [
    'handleCommandLine', 'handleClientMessage', 'updateBrightness', 'minMax', 'queuedCommandTargetsCurrentMonitor'
])
const worker = handlers('../src/Monitors.js', ['setBrightness', 'setGammaBrightness'])

function setup() {
    const monitors = {}
    for (const key of ['UID1234', 'UID123']) {
        const hwid = ['DISPLAY', 'TEST', key]
        monitors[key] = { id: hwid.join('#'), hwid, key, type: 'ddcci', brightness: 60, brightnessType: 16 }
    }
    const writes = []
    const context = {
        monitors, console: { log() {} }, settings: {}, isWindowsUserIdle: false, currentTransition: null,
        debug: { error: (_, err) => { throw err } },
        usesGammaSlider: () => false, usesExtendedMinimum: () => false, shouldSkipDisplay: () => false,
        normalizeBrightness: level => level, recordMonitorWrite() {}, applyLinkedFeatures() {},
        setTrayPercent() {}, updateKnownDisplays() {}, ddcBrightnessVCPs: {},
        setVCP: (id, code, value) => writes.push([id, code, value]),
        setSoftwareBrightness: (display, value) => writes.push([display.id, 'gamma', value]),
        monitorsThread: { send: data => context.setBrightness(data.brightness, data.id) },
        updateBrightnessThrottle: (id, value) => context.updateBrightness(id, value)
    }
    const client = vm.runInNewContext(main + '\n' + worker + '\nhandleClientMessage', context)
    return { context, monitors, writes, client: data => client(JSON.stringify(data)) }
}

test('exact CLI IDs beat earlier partial matches through the brightness worker', () => {
    const { context, monitors, writes } = setup()
    const set = selector => context.handleCommandLine(null, null, null, [selector, '--Set=30'])
    set('--MonitorID=uid123')
    set('--MonitorNum=2')
    set('--MonitorID=234')
    set('--MonitorID=')
    set('--MonitorID=   ')
    assert.deepEqual(writes, [
        [monitors.UID123.id, 16, 30], [monitors.UID123.id, 16, 30], [monitors.UID1234.id, 16, 30]
    ])
})

test('client reads and writes agree on the exact display ID and still accept partial IDs', async () => {
    const { client, monitors, writes } = setup()
    const get = monitor => client({ type: 'get', monitor, property: 'id' })
    assert.equal(await get('uid123'), monitors.UID123.id)
    assert.equal(await get('234'), monitors.UID1234.id)
    await client({ type: 'set', monitor: 'UID123', vcp: 'brightness', value: 25 })
    assert.deepEqual(writes, [[monitors.UID123.id, 16, 25]])
})

test('gamma uses the exact display and a queued write cannot move to a similar display after refresh', () => {
    const { context, monitors, writes } = setup()
    const id = monitors.UID123.id
    context.setGammaBrightness(35, id)
    assert.deepEqual(writes, [[id, 'gamma', 35]])
    assert.equal(context.queuedCommandTargetsCurrentMonitor({ type: 'brightness', id }), true)
    delete monitors.UID123
    for (const type of ['brightness', 'gamma', 'sdr']) {
        assert.equal(context.queuedCommandTargetsCurrentMonitor({ type, id }), false)
    }
    assert.equal(context.queuedCommandTargetsCurrentMonitor({ type: 'brightness' }), true)
})
