const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const utils = require('../src/light-sensor/light-sensor.utilts')
const main = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const nodes = require('@babel/parser').parse(main, { allowReturnOutsideFunction: true }).program.body
const listeners = nodes.find(node => node.id?.name === 'addEventListeners')
const start = listeners.body.body.find(node => node.expression?.callee?.object?.name === 'lightSensor')

// Use the callback registered by the main process without starting Electron.
function registerBrightnessCallback(sensor, writes) {
    const context = {
        isWindowsUserIdle: true, userIdleDimmed: false,
        settings: {}, monitors: {}, sendToAllWindows() {}, writeSettings() {},
        lightSensor: { start(settings, monitors, send, update) { sensor.updateBrightnessThrottle = update } },
        updateBrightnessThrottle(id, level, useCap, sendUpdate) {
            // The throttle normally returns true on an immediate write, even
            // when updateBrightness rejects it because the displays are off.
            if (context.isWindowsUserIdle) return true
            writes.push([id, level, useCap, sendUpdate])
            return false // A queued write is also accepted.
        }
    }
    vm.runInNewContext(main.slice(start.start, start.end), context)
    return context
}

// Feed readings to the actual sensor controllers without loading device drivers.
function createSensor(file, name) {
    const source = fs.readFileSync(require.resolve('../src/light-sensor/sensors/' + file), 'utf8')
    const context = {
        module: { exports: {} },
        require: id => id === '../light-sensor.utilts' ? utils : {}
    }
    vm.runInNewContext(source, context)
    const sensor = new context.module.exports[name]()
    const writes = []
    const monitorSettings = {
        normal: { enabled: true },
        wide: { enabled: true, minLux: 0, maxLux: 600 }
    }
    sensor.initialize({ enabled: true, monitorSettings }, {}, null, (id, level) => writes.push([id, level]))
    sensor.sensorConnected = true
    function read(lux) {
        sensor.currentLux = lux
        sensor._applyBrightness()
    }
    return { sensor, writes, read }
}

for (const [file, name] of [
    ['windows-ambient-light-sensor', 'WindowsAmbientLightSensor'],
    ['yocto-light-sensor', 'YoctoLightSensor']
]) {
    test(name + ' retries an idle reading once after wake, even at unchanged lux', () => {
        const { sensor, writes, read } = createSensor(file, name)
        const app = registerBrightnessCallback(sensor, writes)
        sensor.monitors = { wide: { id: 'B' } }
        read(300)
        read(450)
        assert.deepEqual(writes, [])
        app.isWindowsUserIdle = false
        read(450)
        read(450)
        assert.deepEqual(writes, [['B', 75, true, false]])
    })

    test(name + ' keeps idle dimming in effect until brightness is restored', () => {
        const { sensor, writes, read } = createSensor(file, name)
        const app = registerBrightnessCallback(sensor, writes)
        sensor.monitors = { wide: { id: 'B' } }
        app.isWindowsUserIdle = false
        read(300)
        app.userIdleDimmed = true
        read(450)
        assert.deepEqual(writes, [['B', 50, true, false]])
        app.userIdleDimmed = false
        read(450)
        read(450)
        assert.deepEqual(writes, [['B', 50, true, false], ['B', 75, true, false]])
    })

    test(name + ' filters repeated brightness values using each display’s lux range', () => {
        const { sensor, writes, read } = createSensor(file, name)
        sensor.monitors = { normal: { id: 'A' }, wide: { id: 'B' } }
        read(300)
        read(450)
        read(451)
        assert.deepEqual(writes, [['A', 100], ['B', 50], ['B', 75]])
    })

    test(name + ' applies an unchanged reading when displays become available', () => {
        const { sensor, writes, read } = createSensor(file, name)
        read(5)
        sensor.monitors = { normal: { id: 'A' } }
        read(5)
        sensor.monitors = { normal: { id: 'A' }, wide: { id: 'B' } }
        read(5)
        sensor.monitors = { wide: { id: 'B' } }
        read(5)
        sensor.monitors = { normal: { id: 'A' }, wide: { id: 'B' } }
        read(5)
        assert.deepEqual(writes, [['A', 0], ['B', 1], ['A', 0]])
    })

    test(name + ' rechecks the configured range at constant lux', () => {
        const { sensor, writes, read } = createSensor(file, name)
        sensor.monitors = { wide: { id: 'B' } }
        const settings = sensor.settings.monitorSettings.wide
        read(300)
        settings.maxLux = 400
        read(300)
        settings.enabled = false
        read(300)
        settings.enabled = true
        read(300)
        read(300)
        assert.deepEqual(writes, [['B', 50], ['B', 75], ['B', 75]])
    })
}
