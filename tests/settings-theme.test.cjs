const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')

const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const preload = fs.readFileSync(require.resolve('../src/settings-preload.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const functions = ['processSettings', 'getThemeRegistry', 'determineTheme', 'updateNativeTheme', 'getTrayIconPath', 'getPanelAcrylicColor']
const main = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && functions.includes(n.id.name))

// Run the Settings preload and theme IPC without Electron or the Windows registry.
function createSettings(lastTheme, overrides = {}) {
    const settings = { theme: 'default', isWin11: true, ...overrides }
    const ipc = new EventEmitter()
    ipc.send = () => {}
    const events = new EventEmitter()
    const dataset = {}
    const window = {
        document: { body: { dataset } }, addEventListener: events.on.bind(events),
        dispatchEvent() {}, CustomEvent: class {}, require: () => ({ ipcRenderer: ipc }),
        process: { argv: ['jsVars' + btoa(JSON.stringify({ settings, lastTheme }))] }, atob
    }
    window.window = window
    vm.runInNewContext(preload, window)
    events.emit('DOMContentLoaded')

    const sources = []
    const context = {
        settings, lastTheme: { ...lastTheme }, dataset, sources, path, __dirname, tray: null,
        nativeTheme: {
            get themeSource() { return sources.at(-1) },
            set themeSource(source) { sources.push(source) }
        },
        reg: { Access: {}, openKey() {}, getValue: (_, __, name) => name === 'Settings' ? [] : lastTheme[name] },
        getAccentColors: () => ({ dark: '#123456' }),
        sendToAllWindows(name, data) { ipc.emit(name, {}, structuredClone(data)) },
        appVersion: '', appBuild: '', app: { isReady: () => true },
        mainWindow: null, monitorsThreadReady: false, analyticsInterval: false,
        handleAccentChange() {}, updateStartupOption() {}, applyOrder() {}, applyRemaps() {}, getGammaOptIns() {}
    }
    vm.runInNewContext(main.map(n => source.slice(n.start, n.end)).join('\n'), context)
    return context
}

test('Settings follows the app theme at startup and on changes, independently of the taskbar (#663)', async () => {
    for (const system of [0, 1]) {
        const registry = { AppsUseLightTheme: 1 - system, SystemUsesLightTheme: system }
        const app = createSettings(registry)
        const taskbar = system ? 'light' : 'dark'
        assert.equal(app.dataset.theme, system ? 'dark' : 'light')
        assert.equal(app.dataset.systemTheme, taskbar)
        app.processSettings()
        assert.ok(app.getTrayIconPath().endsWith(path.join(taskbar, 'icon.ico')))
        assert.equal(app.getPanelAcrylicColor(), system ? '#DBDBDBDD' : '#292929DD')
        registry.AppsUseLightTheme = system
        await app.getThemeRegistry()
        assert.equal(app.dataset.theme, taskbar)
        app.processSettings()
        assert.deepEqual(app.sources, ['system'])
    }
})

test('explicit choices apply immediately and switching back restores the app theme', () => {
    const app = createSettings({ AppsUseLightTheme: 0, SystemUsesLightTheme: 1 })
    for (const theme of ['dark', 'light', 'default']) {
        app.settings.theme = theme
        app.processSettings({ theme })
        assert.equal(app.dataset.theme, theme === 'default' ? 'dark' : theme)
        assert.equal(app.getPanelAcrylicColor(), theme === 'dark' ? '#292929DD' : '#DBDBDBDD')
    }
    assert.deepEqual(app.sources, ['dark', 'light', 'system'])
})

test('a colored taskbar keeps its accent in automatic mode', () => {
    const app = createSettings({ AppsUseLightTheme: 1, SystemUsesLightTheme: 0, ColorPrevalence: 1 })
    assert.equal(app.getPanelAcrylicColor(), '#123456D0')
    assert.equal(app.dataset.theme, 'light')
})

test('disabled change detection keeps the native theme fixed and missing app preferences fall back to Windows mode', async () => {
    const registry = { AppsUseLightTheme: 1, SystemUsesLightTheme: 0 }
    const app = createSettings(registry, { disableThemeChanges: true })
    app.processSettings()
    assert.deepEqual(app.sources, ['light'])
    delete registry.AppsUseLightTheme
    await app.getThemeRegistry()
    assert.equal(app.dataset.theme, 'dark')
    assert.deepEqual(app.sources, ['light', 'dark'])
})
