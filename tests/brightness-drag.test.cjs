const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const babel = require('@babel/core')
const { JSDOM } = require('jsdom')
const React = require('react')

// Exercise the real panel and range input without starting Electron.
function component(path, dependencies) {
    const source = fs.readFileSync(require.resolve('../src/components/' + path), 'utf8')
    const { code } = babel.transformSync(source, {
        configFile: false, babelrc: false,
        presets: [require('@babel/preset-react')],
        plugins: [require('@babel/plugin-transform-modules-commonjs')]
    })
    const exports = {}
    new Function('exports', 'require', code)(exports, id => dependencies[id])
    return exports
}

const dependencies = {
    react: React, 'prop-types': require('prop-types'),
    './DDCCISliders': () => null, './HDRSliders': () => null,
    '../TranslateReact': class { t(key) { return key } },
    '../utils/BrightnessPanel/getMonitorName': monitor => monitor.id
}
dependencies['./utilts/monitor.util'] = component('utilts/monitor.util.js', dependencies)
dependencies['./Slider'] = component('Slider.jsx', dependencies)
const Panel = component('BrightnessPanel.jsx', dependencies).default

function mount(t, updateInterval, readyAfter = 500) {
    const { window } = new JSDOM('<div id="root"></div>')
    global.window = window
    global.document = window.document
    global.IS_REACT_ACT_ENVIRONMENT = true
    const { createRoot } = require('react-dom/client')
    const root = createRoot(document.getElementById('root'))
    t.after(() => {
        React.act(() => root.unmount())
        window.close()
        delete global.window
        delete global.document
        delete global.IS_REACT_ACT_ENVIRONMENT
    })
    t.mock.timers.enable({ apis: ['setTimeout', 'setInterval', 'Date'] })
    const writes = []
    const monitors = { A: { id: 'A', key: 'A', hwid: ['D', 'M', 'A'], type: 'ddcci', brightnessType: 16, brightness: 30, features: {} } }
    const emit = (type, detail) => window.dispatchEvent(new window.CustomEvent(type, { detail }))
    Object.assign(window, {
        allMonitors: monitors, settings: { updateInterval }, showPanel: true, micaState: {},
        sendHeight() {}, pauseMonitorUpdates() {}, ipc: { send() {} },
        requestSettings() { emit('settingsUpdated', window.settings) },
        requestMonitors() { emit('monitorsUpdated', monitors) },
        updateBrightness(id, level) { writes.push([id, level]) }
    })
    React.act(() => root.render(React.createElement(Panel)))
    const tick = ms => React.act(() => t.mock.timers.tick(ms))
    tick(readyAfter)
    const input = document.querySelector('input[type=range]')
    const setValue = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value').set
    const drag = level => React.act(() => {
        setValue.call(input, String(level))
        input.dispatchEvent(new window.Event('input', { bubbles: true }))
    })
    const refresh = (brightness, id = 'A') => React.act(() => {
        window.allMonitors = brightness == null ? {} : { A: { ...monitors.A, id, brightness } }
        emit('monitorsUpdated', window.allMonitors)
    })
    const settings = changes => React.act(() => { emit('settingsUpdated', { updateInterval, ...changes }) })
    return { tick, drag, writes, refresh, settings, rate: ms => settings({ updateInterval: ms }) }
}

test('continuous dragging sends the latest level at the configured rate and the final level once (#1164)', t => {
    const { tick, drag, writes } = mount(t, 100)
    for (let level = 31; level <= 43; level++) {
        drag(level)
        tick(20)
    }
    assert.deepEqual(writes, [['A', 35], ['A', 40]])
    tick(40)
    tick(500)
    assert.deepEqual(writes, [['A', 35], ['A', 40], ['A', 43]])
})

test('changing the rate reschedules the pending level and keeps subsequent moves on time', t => {
    const { tick, drag, writes, rate } = mount(t, 2000)
    drag(50)
    tick(1000)
    assert.deepEqual(writes, [])
    rate(500)
    tick(250)
    drag(80)
    tick(250)
    assert.deepEqual(writes, [['A', 80]])
})

// Exercise the preload's visibility guard and the real panel listener together.
function visibility(writes) {
    const source = fs.readFileSync(require.resolve('../src/panel-preload.js'), 'utf8')
    const functions = babel.parseSync(source, { configFile: false, babelrc: false }).program.body
        .filter(n => n.type === 'FunctionDeclaration' && ['setPanelVisibility', 'updateBrightness'].includes(n.id.name))
        .map(n => source.slice(n.start, n.end)).join('\n')
    const ipc = { send(name, data) {
        if (name === 'update-brightness') writes.push([data.index, data.level])
    } }
    const setVisible = new Function('CustomEvent', 'setPriority', 'priority', 'settings', 'ipc',
        functions + '\nwindow.updateBrightness = updateBrightness; return setPanelVisibility'
    )(window.CustomEvent, () => {}, {}, { useNativeAnimation: true }, ipc)
    return visible => React.act(() => setVisible(visible))
}

test('dismissing the flyout before the next tick sends the final drag exactly once (#194)', t => {
    const { tick, drag, writes } = mount(t, 2000)
    const show = visibility(writes)
    drag(41)
    tick(50)
    drag(65)
    assert.deepEqual(writes, [])
    show(false)
    assert.deepEqual(writes, [['A', 65]])
    tick(2500)
    show(true)
    tick(2500)
    show(false)
    assert.deepEqual(writes, [['A', 65]])
})

test('dismissing an untouched panel before initialization writes nothing', t => {
    const { writes } = mount(t, 500, 0)
    visibility(writes)(false)
    assert.deepEqual(writes, [])
})

test('a quick change before initialization survives dismissal', t => {
    const { drag, writes } = mount(t, 500, 0)
    const show = visibility(writes)
    drag(38)
    show(false)
    assert.deepEqual(writes, [['A', 38]])
})

test('a monitor update cannot replace a pending slider change during a slow update interval', t => {
    const { tick, drag, writes, refresh } = mount(t, 2000)
    drag(75)
    tick(1100)
    refresh(30)
    assert.equal(document.querySelector('input[type=range]').value, '75')
    tick(900)
    assert.deepEqual(writes, [['A', 75]])
    refresh(42)
    assert.equal(document.querySelector('input[type=range]').value, '42')
})

test('a display reusing a key never receives the original slider change on dismissal', t => {
    const { drag, writes, refresh } = mount(t, 500)
    drag(70)
    refresh(40, 'replacement')
    visibility(writes)(false)
    assert.deepEqual(writes, [])
})

test('a removed display does not replay its edit on reconnect', t => {
    const { tick, drag, writes, refresh } = mount(t, 500)
    drag(70)
    refresh(null)
    refresh(45)
    tick(500)
    assert.deepEqual(writes, [])
})

test('a remap after a completed drag uses the latest reading', t => {
    const { tick, drag, writes, refresh, settings } = mount(t, 500)
    drag(70)
    tick(1200)
    settings({ remaps: { A: { min: 10, max: 90 } } })
    refresh(40)
    tick(500)
    assert.deepEqual(writes, [['A', 70], ['A', 40]])
})
