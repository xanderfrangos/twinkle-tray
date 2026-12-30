const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const fs = require('node:fs')
const path = require('node:path')
const { pathToFileURL } = require('node:url')
const vm = require('node:vm')
const { parse } = require('@babel/parser')

// Run the real startup and window creation code without starting Windows services.
const source = fs.readFileSync(path.join(__dirname, '../src/electron.js'), 'utf8')
const ast = parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const startup = ast.program.body.filter(node =>
    (node.type === 'VariableDeclaration' && node.declarations[0].id.name === 'rendererBaseURL') ||
    (node.type === 'FunctionDeclaration' && ['createPanel', 'showIntro', 'createSettings'].includes(node.id.name)) ||
    (node.type === 'ExpressionStatement' && node.expression.callee?.object?.name === 'app' &&
        node.expression.arguments[0]?.value === 'ready')
).map(node => source.slice(node.start, node.end)).join('\n')

class Window extends EventEmitter {
    webContents = Object.assign(new EventEmitter(), { setWindowOpenHandler() {} })
    hookWindowMessage() {}
    loadURL(url) { this.url = url }
}

function createApp(isDev, startParcel) {
    const context = {
        isDev, panelOnce: false, path, Buffer, URL, __dirname: path.resolve('Twinkle Tray #1', 'src'),
        require(name) { return name === './parcelAPI' ? startParcel : require(name) },
        app: { on(event, handler) { context.ready = handler } },
        BrowserWindow: Window, mainWindow: null, introWindow: null, settingsWindow: null,
        screen: { getPrimaryDisplay: () => ({ workAreaSize: { width: 1280, height: 800 } }) },
        settings: { isDev, disablePowerNotifications: true }, panelSize: {}, lastTheme: false,
        settingsPath: '', appVersion: '', appVersionTag: '', appBuildShort: '', isReallyWin11_22H2: false,
        getAllLanguages() {}, getThemeRegistry() {}, getLocalization() {}, applyNativeBrightnessKeys() {},
        doWMIBridgeTest() {}, startMonitorThread: () => true, monitorsThread: new EventEmitter(),
        sendSettingsBounds() {}, flushKnownDisplays() {}, sortAdjustmentTimes() {},
        shell: { openExternal(url) { context.external = url } }
    }
    vm.runInNewContext(startup, context)
    return context
}

function checkWindows(app, base) {
    app.createSettings()
    assert.equal(app.mainWindow.url, base + 'index.html')
    assert.equal(app.introWindow.url, base + 'intro.html')
    assert.equal(app.settingsWindow.url, base + 'settings.html')

    const navigate = url => {
        const event = { prevented: false, preventDefault() { this.prevented = true } }
        app.settingsWindow.webContents.emit('will-navigate', event, url)
        return event.prevented
    }
    assert.equal(navigate(app.settingsWindow.url), false)
    assert.equal(navigate('file:///unrelated.html'), true)
    assert.equal(app.external, undefined)
    assert.equal(navigate('http://localhost:3000/settings.html'), true)
    assert.equal(app.external, 'http://localhost:3000/settings.html')
}

test('development windows wait for Parcel and use its bound loopback address', async () => {
    const server = Promise.withResolvers()
    const app = createApp(true, (mode, logLevel, options) => {
        assert.equal(mode, 'dev')
        assert.equal(options.host, '127.0.0.1')
        assert.equal(options.port, 0)
        return server.promise
    })
    const ready = app.ready()
    await new Promise(resolve => setImmediate(resolve))
    assert.equal(app.introWindow, null)
    assert.equal(app.mainWindow, null)
    server.resolve({ address: () => ({ address: '127.0.0.1', port: 51234 }) })
    await ready
    checkWindows(app, 'http://127.0.0.1:51234/')
})

test('a failed Parcel start leaves both startup windows closed', async () => {
    const app = createApp(true, async () => { throw new Error('listen failed') })
    await assert.rejects(app.ready(), /listen failed/)
    assert.equal(app.introWindow, null)
    assert.equal(app.mainWindow, null)
})

test('packaged windows load the local build without starting Parcel', async () => {
    const app = createApp(false, () => assert.fail('unexpected Parcel startup'))
    await app.ready()
    checkWindows(app, pathToFileURL(path.join(app.__dirname, '../build/')).href)
})
