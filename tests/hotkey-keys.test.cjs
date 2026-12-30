const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const root = path.resolve(__dirname, '..')
const { cleanUpKeyboardKeys, getAccelerator } = require(path.join(root, 'src/hotkey-utils'))

// Records keydown events the same way the hotkey field does
function record(events) {
    const downKeys = {}
    for (const [key, keyCode] of events) {
        downKeys[cleanUpKeyboardKeys(key, keyCode)] = true
    }
    return getAccelerator(Object.keys(downKeys))
}

test('Ctrl+Alt+comma on US-International records the comma key', () => {
    // Ctrl+Alt types the AltGr character, "ç" for the comma key
    assert.equal(record([['Control', 17], ['Alt', 18], ['ç', 188]]), 'Control+Alt+,')
    assert.equal(record([['Control', 17], ['Alt', 18], [',', 188]]), 'Control+Alt+,')
    assert.equal(record([['Control', 17], ['Alt', 18], ['ä', 81]]), 'Control+Alt+Q')
    assert.equal(cleanUpKeyboardKeys('¡', 49), '1')
})

test('keys are named by key code, whatever the layout types', () => {
    // US-International dead keys
    assert.equal(cleanUpKeyboardKeys('Dead', 222), "'")
    assert.equal(cleanUpKeyboardKeys('Dead', 192), '`')
    // German
    assert.equal(cleanUpKeyboardKeys('ß', 219), '[')
    assert.equal(cleanUpKeyboardKeys('ü', 186), ';')
    assert.equal(cleanUpKeyboardKeys('@', 81), 'Q')
    // French AZERTY number row
    assert.equal(cleanUpKeyboardKeys('&', 49), '1')
    // Russian
    assert.equal(cleanUpKeyboardKeys('ф', 65), 'A')
    // Shifted characters are named by their key, Shift is recorded on its own
    assert.equal(cleanUpKeyboardKeys('!', 49), '1')
    assert.equal(record([['Control', 17], ['Shift', 16], ['<', 188]]), 'Control+Shift+,')
})

test('keydown and keyup name the key the same way', () => {
    // Releasing Alt before the comma key changes the character
    assert.equal(cleanUpKeyboardKeys('ç', 188), cleanUpKeyboardKeys(',', 188))
    assert.equal(cleanUpKeyboardKeys('!', 49), cleanUpKeyboardKeys('1', 49))
})

test('the minus key is named "-", as Electron has no "Minus"', () => {
    assert.equal(cleanUpKeyboardKeys('-', 189), '-')
    assert.equal(cleanUpKeyboardKeys('_', 189), '-')
})

test('other keys keep their names', () => {
    assert.equal(cleanUpKeyboardKeys('a', 65), 'A')
    assert.equal(cleanUpKeyboardKeys('5', 53), '5')
    assert.equal(cleanUpKeyboardKeys(',', 188), ',')
    assert.equal(cleanUpKeyboardKeys('=', 187), '=')
    assert.equal(cleanUpKeyboardKeys('Control', 17), 'Control')
    assert.equal(cleanUpKeyboardKeys('Alt', 18), 'Alt')
    assert.equal(cleanUpKeyboardKeys('Shift', 16), 'Shift')
    assert.equal(cleanUpKeyboardKeys('Meta', 91), 'Super')
    assert.equal(cleanUpKeyboardKeys(' ', 32), 'Space')
    assert.equal(cleanUpKeyboardKeys('ArrowUp', 38), 'Up')
    assert.equal(cleanUpKeyboardKeys('F5', 116), 'F5')
    assert.equal(cleanUpKeyboardKeys('Home', 36), 'Home')
    assert.equal(cleanUpKeyboardKeys('1', 97), 'num1')
    assert.equal(cleanUpKeyboardKeys('*', 106), 'nummult')
    assert.equal(cleanUpKeyboardKeys('+', 107), 'numadd')
    assert.equal(cleanUpKeyboardKeys('-', 109), 'numsub')
})

test('modifiers come before the key', () => {
    assert.equal(record([['Control', 17], ['Alt', 18], ['1', 49]]), 'Control+Alt+1')
    assert.equal(record([['Control', 17], ['Shift', 16], ['!', 49]]), 'Control+Shift+1')
    assert.equal(record([['Meta', 91], ['Alt', 18], ['ArrowUp', 38]]), 'Super+Alt+Up')
    assert.equal(record([['Shift', 16], ['Control', 17], ['F5', 116]]), 'Shift+Control+F5')
})

test('audio and track keys use Electron accelerator names', () => {
    for (const [key, code, name] of [
        ['AudioVolumeMute', 173, 'VolumeMute'],
        ['AudioVolumeDown', 174, 'VolumeDown'],
        ['AudioVolumeUp', 175, 'VolumeUp'],
        ['MediaTrackNext', 176, 'MediaNextTrack'],
        ['MediaTrackPrevious', 177, 'MediaPreviousTrack'],
        ['MediaPlayPause', 179, 'MediaPlayPause']
    ]) {
        assert.equal(record([['Control', 17], [key, code]]), 'Control+' + name)
    }
})

test('only register the full shortcut, including for previously saved hotkeys', () => {
    const source = require('node:fs').readFileSync(path.join(root, 'src/electron.js'), 'utf8')
    const { program } = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
    const fn = program.body.find(node => node.id?.name === 'applyHotkeys')
    const hotkeys = [
        'Alt+Z+Up', 'O+num8', 'Alt+K+L', 'Control+Shift', 'Ctrl++A',
        'Alt+Up', 'num8', 'Ctrl+Alt+Shift+W', 'Super+Plus', 'Control+AudioVolumeMute',
        'BrightnessUp', 'BrightnessUp'
    ].map(accelerator => ({ accelerator, active: true }))
    const registered = []
    const context = {
        ...require('../src/hotkey-utils'),
        settings: { hotkeys }, monitors: {}, panelOnce: false, sendToAllWindows() {},
        syncNativeBrightnessKeys() {}, nativeBrightnessKeysRegistered: true,
        nativeBrightnessAccelerators: { up: 'BrightnessUp', down: 'BrightnessDown' },
        globalShortcut: {
            unregisterAll() {},
            register(key) { registered.push(key); return true }
        }
    }
    require('node:vm').runInNewContext(source.slice(fn.start, fn.end), context)
    context.applyHotkeys()
    assert.deepEqual(registered, ['Alt+Up', 'num8', 'Ctrl+Alt+Shift+W', 'Super+Plus', 'Control+VolumeMute'])
    assert.deepEqual(hotkeys.filter(h => h.active).map(h => h.accelerator),
        ['Alt+Up', 'num8', 'Ctrl+Alt+Shift+W', 'Super+Plus', 'Control+AudioVolumeMute', 'BrightnessUp'])
})
