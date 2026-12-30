const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const parser = require('@babel/parser')

function loadPanelVisibility(context) {
    const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
    const names = ['showPanel', 'startHideTimeout', 'startHidePanel']
    const nodes = parser.parse(source, { allowReturnOutsideFunction: true }).program.body
    const code = nodes.filter(n => names.includes(n.id?.name ?? n.declarations?.[0]?.id.name))
        .map(n => source.slice(n.start, n.end)).join('\n')
    return vm.runInNewContext(code + '\n;({ showPanel, startHidePanel })', context)
}

function setup({ visible = true, minimized = false } = {}) {
    const calls = []
    const timers = new Map()
    let nextTimerId = 1
    let isVisible = visible
    let isMinimized = minimized

    const mainWindow = {
        isVisible() { return isVisible },
        isMinimized() { return isMinimized },
        setOpacity(value) { calls.push(['setOpacity', value]) },
        hide() { isVisible = false; calls.push(['hide']) },
        minimize() { isMinimized = true; isVisible = true; calls.push(['minimize']) },
        restore() { isMinimized = false; calls.push(['restore']) },
        show() { isVisible = true; calls.push(['show']) },
        focus() { calls.push(['focus']) },
        setBackgroundColor() {},
        setBounds() {},
        getBounds: () => ({ x: 100, y: 200, width: 356, height: 300 }),
        getPosition: () => [100, 200],
        getNativeWindowHandle: () => Buffer.alloc(8)
    }

    const context = {
        mainWindow,
        settings: { useNativeAnimation: false, useAcrylic: false },
        lastTheme: { EnableTransparency: 0 },
        panelSize: { visible: isVisible, taskbar: { position: 'BOTTOM' }, bounds: {} },
        panelHeight: 0,
        primaryDPI: 1,
        mainWindowHandle: 0n,
        panelAnimationInterval: false,
        shouldAnimatePanel: false,
        isAnimatingPanel: false,
        panelState: isVisible ? 'visible' : 'hidden',
        screen: {
            dipToScreenRect: (_, bounds) => bounds,
            getPrimaryDisplay: () => ({ scaleFactor: 1 })
        },
        setAlwaysOnTop: () => {},
        repositionPanel: () => calls.push(['repositionPanel']),
        tryVibrancy: () => {},
        sendToAllWindows: () => {},
        pauseMouseEvents: () => {},
        setTimeout(fn, delay) {
            const id = nextTimerId++
            timers.set(id, { fn, delay })
            return id
        },
        clearTimeout(id) {
            timers.delete(id)
        },
        clearInterval: () => {}
    }

    const api = loadPanelVisibility(context)
    function flushTimers() {
        for (const [id, { fn }] of [...timers.entries()]) {
            timers.delete(id)
            fn()
        }
    }

    return { api, calls, timers, flushTimers, mainWindow }
}

test('hiding the panel fades it out and hides the window instead of minimizing (#1433)', () => {
    const { api, calls, flushTimers, mainWindow } = setup({ visible: true })
    api.showPanel(false)
    assert.deepEqual(calls, [['setOpacity', 0]])
    assert.equal(mainWindow.isVisible(), true)

    flushTimers()
    assert.deepEqual(calls, [['setOpacity', 0], ['hide']])
    assert.equal(mainWindow.isVisible(), false)
    assert.equal(mainWindow.isMinimized(), false)
})

test('startup hide on an already hidden window zeros opacity without calling hide or minimize', () => {
    const { api, calls, flushTimers, mainWindow } = setup({ visible: false })
    api.showPanel(false)
    flushTimers()
    assert.deepEqual(calls, [['setOpacity', 0]])
    assert.equal(mainWindow.isVisible(), false)
    assert.equal(mainWindow.isMinimized(), false)
})

test('reopening the panel cancels a pending hide and skips restore unless minimized', () => {
    const { api, calls, timers, flushTimers } = setup({ visible: true, minimized: false })
    api.showPanel(false)
    assert.equal(timers.size, 1)

    api.showPanel(true, 300)
    assert.equal(timers.size, 0)
    flushTimers()

    assert.equal(calls.some(([name]) => name === 'hide'), false)
    assert.equal(calls.some(([name]) => name === 'restore'), false)
    assert.ok(calls.some(([name]) => name === 'show'))
    assert.ok(calls.some(([name]) => name === 'setOpacity'))
})

test('reopening a manually minimized panel still restores it before repositioning', () => {
    const { api, calls, mainWindow } = setup({ visible: true, minimized: true })
    api.showPanel(true, 300)

    assert.equal(mainWindow.isMinimized(), false)
    const restoreIndex = calls.findIndex(([name]) => name === 'restore')
    const repositionIndex = calls.findIndex(([name]) => name === 'repositionPanel')
    assert.ok(restoreIndex >= 0 && restoreIndex < repositionIndex)
})
