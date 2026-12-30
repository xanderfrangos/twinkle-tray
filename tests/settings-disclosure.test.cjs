const test = require('node:test')
const assert = require('node:assert/strict')
const { transformFileSync } = require('@babel/core')
const { JSDOM } = require('jsdom')
const React = require('react')
const sass = require('sass')

function load(component) {
    const { code } = transformFileSync(require.resolve('../src/components/' + component + '.jsx'), {
        babelrc: false, configFile: false, presets: ['@babel/preset-react'],
        plugins: ['@babel/plugin-transform-modules-commonjs']
    })
    const exports = {}
    new Function('require', 'exports', code)(name => name === './SafeRender' ? load('SafeRender') : require(name), exports)
    return exports
}

test('expandable settings expose named buttons and control their own children (#1331)', t => {
    const dom = new JSDOM('<body data-is-win11="true"><div id="root"></div></body>')
    global.window = dom.window
    global.document = window.document
    global.IS_REACT_ACT_ENVIRONMENT = true
    const root = require('react-dom/client').createRoot(document.getElementById('root'))
    t.after(() => {
        React.act(() => root.unmount())
        window.close()
        delete global.window
        delete global.document
        delete global.IS_REACT_ACT_ENVIRONMENT
    })
    const style = document.createElement('style')
    style.textContent = sass.compile(require.resolve('../src/css/settings-option.scss')).css
    document.head.appendChild(style)
    const { SettingsOption } = load('SettingsOption')
    const row = props => React.createElement(SettingsOption, props, React.createElement('input'))
    React.act(() => root.render(React.createElement(React.Fragment, null,
        row({ title: 'Rename displays', expandable: true }),
        row({ description: 'VCP codes', expandable: true, forceExpandable: true }),
        row({ expandLabel: 'Control+F2', expandable: true, startExpanded: true }),
        row({ title: 'Always visible' })
    )))

    const buttons = [...document.querySelectorAll('button.expand')]
    const panels = [...document.querySelectorAll('.settings-option-children')]
    assert.deepEqual(buttons.map(b => b.getAttribute('aria-label') || document.getElementById(b.getAttribute('aria-labelledby')).textContent),
        ['Rename displays', 'VCP codes', 'Control+F2'])
    buttons.forEach((button, i) => {
        assert.equal(button.type, 'button')
        assert.equal(button.tabIndex, 0)
        assert.equal(document.getElementById(button.getAttribute('aria-controls')), panels[i])
    })
    const display = element => window.getComputedStyle(element).display
    assert.equal(buttons[2].getAttribute('aria-expanded'), 'true')
    assert.equal(display(panels[0]), 'none')
    const button = buttons[0]
    button.focus()
    React.act(() => button.click())
    assert.equal(document.activeElement, button)
    assert.equal(button.getAttribute('aria-expanded'), 'true')
    assert.equal(display(panels[0]), 'block')
    assert.equal(display(panels[1]), 'none')
    React.act(() => button.click())
    assert.equal(button.getAttribute('aria-expanded'), 'false')
    assert.equal(display(panels[0]), 'none')

    // Windows 10 normally shows all children and only collapses forced sections.
    document.body.dataset.isWin11 = 'false'
    assert.equal(display(button), 'none')
    assert.equal(display(panels[0]), 'block')
    assert.equal(display(buttons[1]), 'flex')
    assert.equal(display(panels[1]), 'none')
})
