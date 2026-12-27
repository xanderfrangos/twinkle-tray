const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const { getHotkeyAccelerationMultiplier } = require(path.resolve(__dirname, '../src/hotkey-utils.js'))

test('hotkey acceleration is disabled when the setting is off', () => {
    assert.equal(getHotkeyAccelerationMultiplier(0, false), 1)
    assert.equal(getHotkeyAccelerationMultiplier(5000, false), 1)
})

test('hotkey acceleration increases with hold time and caps at x8', () => {
    assert.equal(getHotkeyAccelerationMultiplier(0, true), 1)
    assert.equal(getHotkeyAccelerationMultiplier(499, true), 1)
    assert.equal(getHotkeyAccelerationMultiplier(500, true), 2)
    assert.equal(getHotkeyAccelerationMultiplier(1499, true), 2)
    assert.equal(getHotkeyAccelerationMultiplier(1500, true), 4)
    assert.equal(getHotkeyAccelerationMultiplier(2999, true), 4)
    assert.equal(getHotkeyAccelerationMultiplier(3000, true), 8)
    assert.equal(getHotkeyAccelerationMultiplier(60000, true), 8)
})

test('invalid hold durations stay at x1', () => {
    assert.equal(getHotkeyAccelerationMultiplier(undefined, true), 1)
    assert.equal(getHotkeyAccelerationMultiplier(null, true), 1)
    assert.equal(getHotkeyAccelerationMultiplier(-100, true), 1)
    assert.equal(getHotkeyAccelerationMultiplier('not-a-number', true), 1)
})
