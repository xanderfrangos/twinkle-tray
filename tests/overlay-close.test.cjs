const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')

// Exercise the real overlay close path with a fake window and fake timers.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const names = ['hotkeyOverlayTimeout', 'hotkeyOverlayCloseTimeout', 'hotkeyOverlayCloseDelay',
    'hotkeyOverlayStart', 'hotkeyOverlayHide', 'hotkeyOverlayFinishHide', 'toggleTray']
const nodes = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true }).program.body
const script = new vm.Script(nodes.filter(n => names.includes(n.id?.name ?? n.declarations?.[0]?.id.name))
    .map(n => source.slice(n.start, n.end)).join('\n') + '\n;({ hotkeyOverlayStart, hotkeyOverlayHide, toggleTray })')

function setup({ isWin11 = true, devTools = false } = {}) {
    const calls = []
    const timers = new Map()
    const app = {
        canReposition: false, panelState: 'overlay', isRefreshing: false, latestVersion: null,
        panelSize: { height: 300 }, settings: { isWin11 },
        mainWindow: {
            isFocused: () => false, setSize() {}, setBackgroundColor() {}, focus() {}, setSkipTaskbar() {},
            webContents: { isDevToolsOpened: () => devTools, send() {} }
        },
        currentOverlayType: () => 'normal', hotkeyOverlayShow: () => calls.push('show overlay'),
        showPanel: show => calls.push(show ? 'show panel' : 'hide window'),
        sendToAllWindows: (...message) => calls.push(message.join(' ')),
        setAlwaysOnTop() {}, pauseMouseEvents() {}, tryVibrancy() {}, tryEagerUpdate() {}, getThemeRegistry() {},
        getSettings() {}, getAccentColors() {}, sendMicaWallpaper() {}, refreshPanelInputs() {},
        setTimeout(fn, ms) { const id = {}; timers.set(id, { fn, ms }); return id },
        clearTimeout: id => timers.delete(id)
    }
    const api = script.runInNewContext(app)
    return {
        app, calls, ...api,
        runTimer(ms) {
            const [id, timer] = [...timers].find(([, t]) => t.ms === ms) ?? []
            assert.ok(timer, `no ${ms}ms timer`)
            timers.delete(id)
            timer.fn()
        },
        count: () => timers.size
    }
}

test('the overlay animates before its contents and window are hidden', () => {
    const t = setup()
    t.hotkeyOverlayHide()
    assert.deepEqual(t.calls, ['overlay-closing true'])
    assert.equal(t.app.canReposition, false)
    t.runTimer(450)
    assert.deepEqual(t.calls.slice(1), ['panelBlur', 'hide window', 'display-mode normal'])
    assert.equal(t.app.canReposition, true)
})

test('repeated close requests do not restart the animation', () => {
    const t = setup()
    t.hotkeyOverlayHide()
    t.hotkeyOverlayHide()
    assert.deepEqual(t.calls, ['overlay-closing true'])
    assert.equal(t.count(), 1)
})

test('adjusting brightness while closing keeps the same overlay open', () => {
    const t = setup()
    t.hotkeyOverlayHide()
    t.hotkeyOverlayStart()
    assert.deepEqual(t.calls, ['overlay-closing true', 'overlay-closing false'])
    assert.equal(t.count(), 1)
    t.runTimer(3000)
    assert.equal(t.calls.at(-1), 'overlay-closing true')
})

test('clicking the tray while the overlay is closing still opens the panel', async () => {
    const t = setup()
    t.hotkeyOverlayHide()
    await t.toggleTray()
    assert.ok(t.calls.indexOf('hide window') < t.calls.indexOf('show panel'))
    assert.ok(t.calls.includes('show panel'))
    assert.equal(t.app.panelState, 'visible')
    assert.equal(t.count(), 0)
})

test('the Windows 10 overlay and open DevTools skip the animation', () => {
    for (const options of [{ isWin11: false }, { devTools: true }]) {
        const t = setup(options)
        t.hotkeyOverlayHide()
        assert.equal(t.calls.includes('overlay-closing true'), false)
        assert.equal(t.app.canReposition, true)
        assert.equal(t.count(), 0)
    }
})

test('a window destroyed during the animation does not break the next overlay', () => {
    const t = setup()
    t.hotkeyOverlayHide()
    t.app.mainWindow = null
    t.runTimer(450)
    assert.equal(t.app.canReposition, true)
})
