const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const { existsSync } = require('node:fs')
const { createRequire } = require('node:module')
const { transformFileSync } = require('@babel/core')
const { JSDOM } = require('jsdom')
const React = require('react')
const en = require('../src/localization/en.json')

// Render the actual panel in isolation, without Electron and its monitor IPC.
function load(file) {
    const { code } = transformFileSync(file, {
        babelrc: false, configFile: false, presets: ['@babel/preset-react'],
        plugins: ['@babel/plugin-transform-modules-commonjs']
    })
    const localRequire = createRequire(file)
    const module = { exports: {} }
    function get(name) {
        if (!name.startsWith('.')) return localRequire(name)
        const source = path.resolve(path.dirname(file), name)
        return load(existsSync(source + '.jsx') ? source + '.jsx' : localRequire.resolve(name))
    }
    new Function('require', 'module', 'exports', code)(get, module, module.exports)
    return module.exports
}

test('the flyout exposes keyboard controls with names and native actions (#1195)', t => {
    const dom = new JSDOM('<div id="root"></div>')
    global.window = dom.window
    global.document = window.document
    global.IS_REACT_ACT_ENVIRONMENT = true
    const root = require('react-dom/client').createRoot(document.querySelector('#root'))
    t.after(() => {
        React.act(() => root.unmount())
        window.close()
        delete global.window
        delete global.document
        delete global.IS_REACT_ACT_ENVIRONMENT
    })
    const actions = []
    const monitor = { type: 'ddcci', hwid: ['DISPLAY', 'TEST', 'A'], brightnessType: 16,
        key: 'A', id: 'left', name: 'Display', brightness: 40, hdr: 'active', sdrLevel: 45,
        features: { '0xD6': [1, 5], '0x12': [50, 100], '0x62': [50, 100], '0x99': [20, 100] } }
    Object.assign(window, {
        settings: { sleepAction: 'ddcci', ddcPowerOffValue: 4, names: { left: 'Left' },
            monitorFeatures: { TEST: { '0xD6': true, '0x12': true, '0x62': true, '0x99': true } } },
        allMonitors: { A: monitor, B: { key: 'B', type: 'wmi', hwid: ['DISPLAY', 'LCD', 'B'], name: 'Laptop', id: 'b', brightness: 30 } },
        micaState: {}, requestSettings() {}, requestMonitors() {}, sendHeight() {},
        ipc: { send(...args) { if (args[0] === 'sleep-display') actions.push(args) } },
        sendSettings: update => actions.push(update)
    })
    for (const name of ['openSettings', 'turnOffDisplays', 'installUpdate', 'dismissUpdate']) {
        window[name] = () => actions.push(name)
    }
    const Panel = load(require.resolve('../src/components/BrightnessPanel.jsx')).default
    React.act(() => root.render(React.createElement(Panel)))
    React.act(() => {
        window.dispatchEvent(new window.CustomEvent('settingsUpdated', { detail: window.settings }))
        window.dispatchEvent(new window.CustomEvent('localizationUpdated', { detail: { default: en } }))
        window.dispatchEvent(new window.CustomEvent('updateUpdated', { detail: { show: true, version: '2' } }))
    })
    const buttons = [...document.querySelectorAll('button')]
    assert.deepEqual(buttons.map(b => b.getAttribute('aria-label') || b.textContent.trim()), [
        'Link levels', 'Turn off displays', 'Settings', 'Power off, Left', 'Install', 'Dismiss'
    ])
    const inputs = [...document.querySelectorAll('input')]
    const names = ['Brightness, Left', 'Contrast, Left', 'Volume, Left', '0x99, Left', 'SDR Brightness, Left', 'Brightness, Laptop']
    assert.deepEqual(inputs.map(el => el.getAttribute('aria-label')), names.flatMap(name => [name, name]))
    for (const control of [...buttons, ...inputs]) {
        assert.equal(control.tabIndex, 0)
        control.focus()
        assert.equal(document.activeElement, control)
    }
    const [link, ...others] = buttons
    assert.equal(link.getAttribute('aria-pressed'), 'false')
    for (const action of [...others, link]) React.act(() => action.click())
    assert.equal(link.getAttribute('aria-pressed'), 'true')
    assert.deepEqual(actions, ['turnOffDisplays', 'openSettings', ['sleep-display', 'DISPLAY#TEST#A'],
        'installUpdate', 'dismissUpdate', { linkedLevelsActive: true }])
    assert.equal(document.querySelector('input').getAttribute('aria-label'), 'Brightness, All Displays')
})
