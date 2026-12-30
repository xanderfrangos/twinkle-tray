const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')

// Run the main process's native key handlers without starting Electron.
const source = fs.readFileSync(path.join(__dirname, '../src/electron.js'), 'utf8')
const handlers = source.slice(source.indexOf('const nativeBrightnessAccelerators'), source.indexOf('function syncNativeBrightnessKeys'))

function setup(t) {
    t.mock.timers.enable({ apis: ['Date', 'setTimeout', 'setInterval'] })
    const settings = { hideWindowsBrightnessPopup: false, hotkeys: [{ accelerator: 'BrightnessUp', actions: [{ type: 'offset', value: 5 }] }] }
    const hidePopup = t.mock.fn(() => true)
    const doHotkey = t.mock.fn()
    const send = t.mock.fn()
    const context = vm.createContext({
        settings, doHotkey, BrightnessKeys: { hidePopup }, isReallyWin11_22H2: true,
        settingsWindow: { isFocused: () => true, webContents: { send } },
        Date, setTimeout, clearTimeout, setInterval, clearInterval
    })
    vm.runInContext(handlers + '\nnativeBrightnessKeysRegistered = true', context)
    return { context, key: context.handleNativeBrightnessKey, settings, hidePopup, doHotkey, send }
}

// Advance in small steps so each retry sees its own time before the deadline.
function advanceSecond(t) {
    for (let i = 0; i < 100; i++) t.mock.timers.tick(10)
}

test('hiding the Windows popup is opt-in and preserves the configured hotkey', t => {
    const { key, settings, hidePopup, doHotkey } = setup(t)
    key('up')
    key('release')
    assert.equal(hidePopup.mock.callCount(), 0)
    settings.hideWindowsBrightnessPopup = true
    key('up')
    key('release')
    assert.equal(hidePopup.mock.callCount(), 1)
    assert.equal(hidePopup.mock.calls[0].arguments[0], true)
    assert.equal(doHotkey.mock.callCount(), 2)
    for (const { arguments: [hotkey, options] } of doHotkey.mock.calls) {
        assert.equal(hotkey, settings.hotkeys[0])
        assert.equal(options.skipInternalBrightnessOffset, true)
    }
})

test('unbound keys, unrelated input and recording leave the Windows popup alone', t => {
    const { context, key, settings, hidePopup, doHotkey, send } = setup(t)
    settings.hideWindowsBrightnessPopup = true
    key('other')
    key('down')
    key('release')
    vm.runInContext('nativeHotkeyRecording = true', context)
    key('up')
    assert.deepEqual([...send.mock.calls[0].arguments], ['native-brightness-key', 'BrightnessUp'])
    assert.equal(doHotkey.mock.callCount(), 0)
    assert.equal(hidePopup.mock.callCount(), 0)
})

test('a quick tap can hide a late popup and stops retrying after success', t => {
    const { key, settings, hidePopup, doHotkey } = setup(t)
    settings.hideWindowsBrightnessPopup = true
    hidePopup.mock.mockImplementationOnce(() => false)
    key('up')
    key('release')
    advanceSecond(t)
    assert.equal(hidePopup.mock.callCount(), 2)
    assert.equal(doHotkey.mock.callCount(), 1)
})

test('a missing popup never leaves retries running indefinitely', t => {
    const { key, settings, hidePopup } = setup(t)
    settings.hideWindowsBrightnessPopup = true
    hidePopup.mock.mockImplementation(() => false)
    key('up')
    key('release')
    advanceSecond(t)
    const attempts = hidePopup.mock.callCount()
    assert.ok(attempts > 1)
    advanceSecond(t)
    assert.equal(hidePopup.mock.callCount(), attempts)
})

test('a held brightness key repeats until release', t => {
    const { key, settings, hidePopup, doHotkey } = setup(t)
    settings.hideWindowsBrightnessPopup = true
    key('up')
    advanceSecond(t)
    const presses = doHotkey.mock.callCount()
    assert.ok(presses > 1)
    assert.equal(hidePopup.mock.callCount(), presses)
    key('other')
    advanceSecond(t)
    const afterOtherInput = doHotkey.mock.callCount()
    assert.ok(afterOtherInput > presses)
    key('release')
    advanceSecond(t)
    assert.equal(doHotkey.mock.callCount(), afterOtherInput)
    assert.equal(hidePopup.mock.callCount(), presses)
})

test('other input or disabling suppression cancels pending retries', t => {
    const { key, settings, hidePopup } = setup(t)
    hidePopup.mock.mockImplementation(() => false)
    settings.hideWindowsBrightnessPopup = true
    key('up')
    key('release')
    key('other')
    advanceSecond(t)
    assert.equal(hidePopup.mock.callCount(), 1)
    key('up')
    key('release')
    settings.hideWindowsBrightnessPopup = false
    advanceSecond(t)
    assert.equal(hidePopup.mock.callCount(), 2)
})
