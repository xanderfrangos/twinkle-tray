const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const { format } = require('node:util')
const vm = require('node:vm')
const { parse } = require('@babel/parser')

// Evaluate the handlers with synthetic data, without Electron, drivers or sockets.
function sourceFor(file) {
    const source = fs.readFileSync(require.resolve(file), 'utf8')
    const body = parse(source, { allowReturnOutsideFunction: true }).program.body
    return name => {
        const node = body.find(n => n.id?.name === name || n.declarations?.[0].id.name === name ||
            n.expression?.arguments?.[0]?.value === name)
        return source.slice(node.start, node.end)
    }
}
const worker = sourceFor('../src/Monitors.js')
const main = sourceFor('../src/electron.js')
const settings = {
    udpKey: 'TEST_KEY', udpEnabled: true, theme: 'dark',
    lightSensor: { sensors: { yocto: { hubUrl: 'TEST_HUB', enabled: true } } }
}

function capture() {
    const logs = []
    const record = (...args) => logs.push(format(...args))
    return { logs, console: { log: record, error: record, warn: record } }
}

test('a support report hides connection settings without modifying the live settings', async () => {
    const context = {
        settings: structuredClone(settings), process: { send: data => { context.report = data.report } },
        lastDDCCIList: [], lastWMI: {}, lastWin32: {}, lastHDR: {}, monitorsAppleStudio: {},
        monitorReports: {}, monitorReportsRaw: {}, lastRefresh: {}, unstableDDC: {}, getDDCSafetyReport: () => ({})
    }
    vm.runInNewContext(worker('deepCopy') + '\n' + worker('handleMonitorMessage'), context)
    await context.handleMonitorMessage({ type: 'getReport' })
    const expected = structuredClone(settings)
    expected.udpKey = expected.lightSensor.sensors.yocto.hubUrl = '[redacted]'
    assert.deepEqual(structuredClone(context.report.settings), expected)
    assert.deepEqual(context.settings, settings)
    context.settings = { theme: 'light' }
    await context.handleMonitorMessage({ type: 'getReport' })
    assert.deepEqual(structuredClone(context.report.settings), context.settings)
})

test('settings changes and command errors do not log input or keys', async () => {
    const context = {
        ...capture(), settings, monitors: {}, ipcMain: { on: (_, fn) => { context.receive = fn } },
        writeSettings: data => { context.received = data }
    }
    vm.runInNewContext(main('send-settings') + '\n' + main('handleClientMessage') + '\nthis.handle = handleClientMessage', context)
    context.receive(null, { newSettings: settings })
    assert.equal(context.received, settings)
    const remote = { address: 'test', port: 0 }
    const message = JSON.stringify({ type: 'list', key: 'TEST_KEY', note: 'TEST_MESSAGE' })
    assert.equal(await context.handle(message, remote), '{}')
    assert.equal(await context.handle(message), '{}')
    assert.equal(await context.handle(JSON.stringify({ type: 'list', key: 'TEST_WRONG_KEY' }), remote), undefined)
    await context.handle('TEST_MALFORMED')
    assert.doesNotMatch(context.logs.join('\n'), /TEST_/)
})

test('a malformed settings file does not put JSON fragments in the log', () => {
    const { logs, console } = capture()
    const source = main('readSettings')
    // Run only the load step, before migrations and application startup.
    const load = parse(source).program.body[0].body.body[0]
    vm.runInNewContext(source.slice(load.start, load.end), {
        settings: {}, settingsPath: 'test.json', debug: console,
        fs: { existsSync: () => true, readFileSync: () => 'TEST_MALFORMED' }
    })
    assert.equal(logs.length, 1)
    assert.doesNotMatch(logs[0], /TEST_MALFORMED/)
})

test('Yocto uses the configured hub without printing it on connection failure', async () => {
    const context = {
        ...capture(), module: {}, require: () => ({}), setTimeout() {},
        YAPI: {
            LogUnhandledPromiseRejections() {}, DisableExceptions() {},
            RegisterHub(url) { context.url = url; throw new Error('Could not reach ' + url) }
        }
    }
    const source = fs.readFileSync(require.resolve('../src/light-sensor/sensors/yocto-light-sensor.js'), 'utf8')
    vm.runInNewContext(source, context)
    const sensor = new context.module.exports.YoctoLightSensor()
    sensor.initialize(settings.lightSensor)
    await sensor.connect()
    assert.equal(context.url, 'TEST_HUB')
    assert.doesNotMatch(context.logs.join('\n'), /TEST_HUB/)
})
