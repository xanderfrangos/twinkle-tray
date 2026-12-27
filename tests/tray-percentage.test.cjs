const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')

// Run the main-process tooltip and settings handlers without starting Electron.
const source = fs.readFileSync(path.join(__dirname, '../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const names = ['isVisibleBrightnessMonitor', 'usesGammaSlider', 'canUseGammaRamp', 'setTrayPercent', 'createTray', 'processSettings']
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && names.includes(n.id.name))

function createContext(monitors, settings = {}) {
    class Tray {
        setToolTip(text) { this.tooltip = text }
        on() {}
    }
    const context = {
        monitors, settings, isDev: false, tray: null,
        require: () => ({ Tray }), getTrayIconPath() {}, setTrayMenu() {},
        appVersion: '', appBuild: '', app: { isReady: () => true },
        mainWindow: null, monitorsThreadReady: false, analyticsInterval: false,
        handleAccentChange() {}, updateStartupOption() {}, applyOrder() {}, applyRemaps() {},
        getGammaOptIns() {}, sendToAllWindows() {},
        console: { log: (...args) => assert.fail(args.join(' ')) }
    }
    vm.runInNewContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    context.createTray()
    return context
}

test('hiding and unhiding a display updates the tooltip without a brightness change (#1016)', () => {
    const context = createContext({
        left: { key: 'left', type: 'ddcci', brightness: 54 },
        right: { key: 'right', type: 'ddcci', brightness: 54 },
        laptop: { key: 'laptop', type: 'wmi', brightness: 0 }
    })
    context.setTrayPercent()
    assert.equal(context.tray.tooltip, 'Twinkle Tray (36%)')
    for (const [hidden, expected] of [[true, 54], [false, 36]]) {
        context.settings.hideDisplays = { laptop: hidden }
        context.processSettings({ hideDisplays: context.settings.hideDisplays })
        assert.equal(context.tray.tooltip, `Twinkle Tray (${expected}%)`)
    }
})

test('the tooltip includes Studio Display, software and usable gamma sliders', () => {
    const context = createContext({
        studio: { key: 'studio', type: 'studio-display', brightness: 80 },
        software: { key: 'software', type: 'software', brightness: 20 },
        gamma: { key: 'gamma', type: 'none', gammaBrightness: 50, brightness: 30 },
        unsupported: { key: 'unsupported', type: 'none', brightness: 0 }
    }, { gammaAsMainSliderDisplays: { gamma: true } })
    assert.equal(context.tray.tooltip, 'Twinkle Tray (43%)')
})

test('cycle hotkey values count as numbers, including zero, while missing readings are ignored', () => {
    const context = createContext({
        left: { key: 'left', type: 'ddcci', brightness: '0' },
        blank: { key: 'blank', type: 'ddcci', brightness: ' ' },
        missing: { key: 'missing', type: 'wmi', brightness: null }
    })
    assert.equal(context.tray.tooltip, 'Twinkle Tray (0%)')
    context.monitors.left.brightness = '54'
    context.monitors.right = { key: 'right', type: 'ddcci', brightness: 26 }
    context.setTrayPercent()
    assert.equal(context.tray.tooltip, 'Twinkle Tray (40%)')
})

test('the tooltip drops its percentage when no visible displays remain', () => {
    const context = createContext({ laptop: { key: 'laptop', type: 'wmi', brightness: 0 } })
    context.setTrayPercent()
    assert.equal(context.tray.tooltip, 'Twinkle Tray (0%)')
    context.settings.hideDisplays = { laptop: true }
    context.setTrayPercent()
    assert.equal(context.tray.tooltip, 'Twinkle Tray')
    context.monitors = {}
    context.isDev = true
    context.setTrayPercent()
    assert.equal(context.tray.tooltip, 'Twinkle Tray (Dev)')
})
