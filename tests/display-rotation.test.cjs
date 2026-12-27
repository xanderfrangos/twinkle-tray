const test = require('node:test')
const assert = require('node:assert/strict')
const Module = require('node:module')

// Stub the native binding so these tests can exercise the JavaScript rotation logic without loading the Windows-only addon.
const originalLoad = Module._load
Module._load = function (request, parent, isMain) {
    if (request === 'bindings') {
        return () => ({
            win32_queryDisplayConfig(callback) {
                callback(null, { pathArray: [], modeArray: [], nameArray: [] })
                return true
            }
        })
    }
    return originalLoad.call(this, request, parent, isMain)
}

const displayConfig = require('../src/modules/win32-displayconfig')
Module._load = originalLoad

function makeDisplay(devicePath, rotation, width, height) {
    const pathBuffer = Buffer.alloc(60)
    const sourceModeBuffer = Buffer.alloc(40)
    const targetModeBuffer = Buffer.alloc(40)
    // Match the source-mode width and height fields in DISPLAYCONFIG_MODE_INFO.
    sourceModeBuffer.writeUInt32LE(width, 16)
    sourceModeBuffer.writeUInt32LE(height, 20)
    return {
        devicePath,
        inUse: true,
        rotation,
        pathBuffer,
        sourceModeBuffer,
        targetModeBuffer
    }
}

test('rotateDisplay advances and preserves other active displays', async () => {
    let restoredConfig
    displayConfig.restoreDisplayConfig = async (config) => { restoredConfig = config }

    // Cover all quarter-turns, including wraparound. Each turn changes portrait to landscape or vice versa, so the source dimensions must swap.
    for (const [rotation, expectedNativeRotation] of [[0, 4], [90, 1], [180, 2], [270, 3]]) {
        const display = makeDisplay('DISPLAY#ONE', rotation, 1920, 1080)
        const otherDisplay = makeDisplay('DISPLAY#TWO', 0, 2560, 1440)
        displayConfig.extractDisplayConfig = async () => [display, otherDisplay]

        await displayConfig.rotateDisplay(display.devicePath)

        const [rotated, unchanged] = restoredConfig.config
        assert.equal(rotated.devicePath, display.devicePath)
        assert.equal(
            Buffer.from(rotated.pathBuffer, 'base64').readUInt32LE(40),
            expectedNativeRotation
        )
        assert.deepEqual(
            [
                Buffer.from(rotated.sourceModeBuffer, 'base64').readUInt32LE(16),
                Buffer.from(rotated.sourceModeBuffer, 'base64').readUInt32LE(20)
            ],
            [1080, 1920]
        )
        assert.equal(Buffer.from(unchanged.pathBuffer, 'base64').readUInt32LE(40), 0)
        assert.equal(restoredConfig.persistent, false)
        assert.equal(restoredConfig.allowChanges, true)
    }
})

test('rotateDisplay rejects an unknown active display', async () => {
    displayConfig.extractDisplayConfig = async () => []
    await assert.rejects(displayConfig.rotateDisplay('DISPLAY#MISSING'), /Active display configuration not found/)
})

test('hotkey rotation targets only selected displays with a device path', async () => {
    const firstDisplay = makeDisplay('DISPLAY#ONE', 0, 1920, 1080)
    const secondDisplay = makeDisplay('DISPLAY#TWO', 0, 2560, 1440)
    const displays = {
        first: { id: 'DISPLAY#ONE', devicePath: firstDisplay.devicePath },
        second: { id: 'DISPLAY#TWO', devicePath: secondDisplay.devicePath },
        third: { id: 'DISPLAY#THREE' }
    }
    const action = {
        allMonitors: false,
        monitors: { 'DISPLAY#ONE': true, 'DISPLAY#TWO': false, 'DISPLAY#THREE': true }
    }
    const restoredConfigs = []
    displayConfig.extractDisplayConfig = async () => [firstDisplay, secondDisplay]
    displayConfig.restoreDisplayConfig = async ({ config }) => restoredConfigs.push(config)

    // Mirror the hotkey target filter: selected entries need a device path, while unselected and non-rotatable entries should be skipped.
    const targets = Object.values(displays).filter(
        (monitor) => monitor.devicePath &&
            (action.allMonitors || action.monitors[monitor.id])
    )
    for (const monitor of targets) {
        await displayConfig.rotateDisplay(monitor.devicePath)
    }

    assert.equal(restoredConfigs.length, 1)
    assert.equal(restoredConfigs[0][0].devicePath, 'DISPLAY#ONE')
    assert.equal(
        Buffer.from(restoredConfigs[0][0].pathBuffer, 'base64').readUInt32LE(40),
        4
    )
    assert.equal(
        Buffer.from(restoredConfigs[0][1].pathBuffer, 'base64').readUInt32LE(40),
        0
    )
})

test('hotkey rotation targets every display with a device path when all are selected', async () => {
    const firstDisplay = makeDisplay('DISPLAY#ONE', 0, 1920, 1080)
    const secondDisplay = makeDisplay('DISPLAY#TWO', 0, 2560, 1440)
    const displays = {
        first: { id: 'DISPLAY#ONE', devicePath: firstDisplay.devicePath },
        second: { id: 'DISPLAY#TWO', devicePath: secondDisplay.devicePath },
        third: { id: 'DISPLAY#THREE' }
    }
    const action = { allMonitors: true, monitors: {} }
    const restoredConfigs = []
    displayConfig.extractDisplayConfig = async () => [firstDisplay, secondDisplay]
    displayConfig.restoreDisplayConfig = async ({ config }) => restoredConfigs.push(config)

    // "All displays" still excludes entries without a Windows device path.
    const targets = Object.values(displays).filter(
        (monitor) => monitor.devicePath &&
            (action.allMonitors || action.monitors[monitor.id])
    )
    for (const monitor of targets) {
        await displayConfig.rotateDisplay(monitor.devicePath)
    }

    assert.equal(restoredConfigs.length, 2)
    // Each call changes only its requested display's path buffer.
    assert.deepEqual(
        restoredConfigs.map((config) => config.find(
            (entry) => Buffer.from(entry.pathBuffer, 'base64').readUInt32LE(40) !== 0
        ).devicePath),
        ['DISPLAY#ONE', 'DISPLAY#TWO']
    )
})