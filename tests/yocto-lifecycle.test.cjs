const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const utils = require('../src/light-sensor/light-sensor.utilts')
const source = fs.readFileSync(require.resolve('../src/light-sensor/sensors/yocto-light-sensor.js'), 'utf8')

// Hold driver calls across disable/resume without connecting to a real hub.
function setup() {
    const writes = [], retries = new Set(), intervals = new Set()
    const device = { isOnline: () => true, get_currentRawValue: () => 300 }
    const api = {
        SUCCESS: 0, LogUnhandledPromiseRejections() {}, DisableExceptions() {},
        RegisterHub: () => 0, FreeAPI() {}, UpdateDeviceList: () => 0, HandleEvents() {},
        RegisterDeviceArrivalCallback(fn) { this.arrived = fn },
        RegisterDeviceRemovalCallback(fn) { this.removed = fn }
    }
    const context = {
        module: {}, require: id => id === '../light-sensor.utilts' ? utils : {},
        YAPI: api, YLightSensor: { FirstLightSensor: () => device },
        setInterval(fn) { intervals.add(fn); return fn }, clearInterval(fn) { intervals.delete(fn) },
        setTimeout(fn) { retries.add(fn); return fn }, clearTimeout(fn) { retries.delete(fn) }
    }
    vm.runInNewContext(source, context)
    const sensor = new context.module.exports.YoctoLightSensor()
    sensor.initialize({
        enabled: true, sensors: { yocto: { hubUrl: 'test' } },
        monitorSettings: { A: { enabled: true, minLux: 0, maxLux: 600 } }
    }, { A: { id: 'A' } }, null, (id, level) => writes.push([id, level]))
    return { sensor, api, device, writes, retries, intervals }
}

test('disabling while a poll is pending prevents writes, device callbacks and retries', async () => {
    for (const result of [0, -1]) {
        const { sensor, api, writes, retries, intervals } = setup()
        await sensor.connect()
        const pending = Promise.withResolvers()
        api.UpdateDeviceList = () => pending.promise
        const poll = sensor._update()
        await sensor.disconnect()
        pending.resolve(result)
        await poll
        api.arrived()
        assert.deepEqual(writes, [])
        assert.equal(sensor.hubConnected, false)
        assert.equal(sensor.sensorConnected, false)
        assert.equal(retries.size + intervals.size, 0)
    }
})

test('a polling failure from before resume cannot stop the new connection', async () => {
    const { sensor, api, writes, retries, intervals } = setup()
    await sensor.connect()
    const pending = Promise.withResolvers()
    api.UpdateDeviceList = () => pending.promise
    const poll = sensor._update()
    await sensor.reconnect()
    pending.reject(new Error('previous connection lost'))
    await poll
    assert.equal(retries.size, 0)
    assert.equal(intervals.size, 1)
    api.UpdateDeviceList = () => 0
    await sensor._update()
    assert.deepEqual(writes, [['A', 50]])
})

test('a late lux sample cannot override a reading from a replacement hub', async () => {
    const { sensor, device, writes } = setup()
    await sensor.connect()
    const started = Promise.withResolvers(), pending = Promise.withResolvers()
    device.get_currentRawValue = () => { started.resolve(); return pending.promise }
    const oldPoll = sensor._update()
    await started.promise
    await sensor.changeSettings({ ...sensor.settings, sensors: { yocto: { hubUrl: 'replacement' } } })
    device.get_currentRawValue = () => 450
    await sensor._update()
    pending.resolve(60)
    await oldPoll
    assert.equal(sensor.currentLux, 450)
    assert.deepEqual(writes, [['A', 75]])
})

test('a hub connection finishing after disable cannot restart polling', async () => {
    const { sensor, api, intervals, retries } = setup()
    const started = Promise.withResolvers(), pending = Promise.withResolvers()
    api.RegisterHub = () => { started.resolve(); return pending.promise }
    const connect = sensor.connect()
    await started.promise
    await sensor.disconnect()
    pending.resolve(0)
    await connect
    assert.equal(sensor.hubConnected, false)
    assert.equal(retries.size + intervals.size, 0)
})

test('a current failure still reconnects unless disabled during cleanup', async () => {
    for (const disable of [false, true]) {
        const { sensor, api, intervals, retries } = setup()
        await sensor.connect()
        api.UpdateDeviceList = () => -1
        await sensor._update()
        assert.equal(retries.size, 1)
        assert.equal(intervals.size, 0)
        const pending = Promise.withResolvers()
        api.FreeAPI = () => pending.promise
        const [retry] = retries
        const reconnect = retry()
        api.FreeAPI = () => {}
        if (disable) await sensor.disconnect()
        pending.resolve()
        await reconnect
        await new Promise(resolve => setImmediate(resolve))
        assert.equal(intervals.size, disable ? 0 : 1)
    }
})
