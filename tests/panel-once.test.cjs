const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')
const { parse } = require('@babel/parser')
const { processArgs } = require('../src/Utils')

test('only an exact --PanelOnce opts into quitting on dismissal', () => {
    assert.deepEqual(processArgs(['Twinkle Tray.exe', '--pAnElOnCe']), { ShowPanel: true, PanelOnce: true })
    assert.deepEqual(processArgs(['--Panel']), { ShowPanel: true })
    assert.equal(processArgs(['--PanelOnceMore']).PanelOnce, undefined)
    assert.deepEqual(processArgs([]), {})
})

// Run the main process handlers without starting Electron or accessing a display.
const source = fs.readFileSync(path.join(__dirname, '../src/electron.js'), 'utf8')
const { program } = parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const handlers = program.body.filter(node => {
    if (node.type === 'FunctionDeclaration') {
        return ['handleCommandLine', 'dismissPanel', 'quitAfterPanel', 'getSettings'].includes(node.id.name)
    }
    const call = node.expression
    return call?.callee?.object?.name === 'app' && call.callee.property.name === 'on' &&
        ['ready', 'window-all-closed'].includes(call.arguments[0].value)
}).map(node => source.slice(node.start, node.end)).join('\n')

function launch(args) {
    const events = []
    const context = {
        app: new EventEmitter(), panelOnce: !!processArgs(args).PanelOnce, isAppQuitting: false,
        isDev: false,
        getAllLanguages() {}, getThemeRegistry() {}, getLocalization() {},
        showIntro: () => events.push('intro'),
        createPanel: (show, locked, hide = true) => events.push(['panel', show, locked, hide]),
        doWMIBridgeTest() {}, startMonitorThread: () => true, monitorsThread: new EventEmitter(),
        panelState: 'hidden', panelSize: { visible: false }, mainWindow: { close: () => events.push('close') },
        toggleTray: () => events.push('open'), showPanel: show => events.push(['visible', show]),
        sendToAllWindows: name => events.push(name), processSettings: () => events.push('processSettings'),
        settings: { theme: 'dark' }, nativeTheme: {}, determineTheme: theme => theme,
        brightnessThrottleTargets: new Map(), updateKnownDisplaysTimeout: false,
        monitorsThreadReady: false, setTimeout, clearTimeout, quitApp: () => events.push('quit')
    }
    vm.runInNewContext(handlers, context)
    return { context, events }
}

test('a fresh --PanelOnce starts visible and quits only after dismissal', async () => {
    const { context, events } = launch(['--PanelOnce'])
    await context.app.listeners('ready')[0]()
    context.getSettings()
    context.dismissPanel() // Spurious blur before the panel is shown.
    assert.deepEqual(events, [['panel', true, true, false], 'settings-updated'])
    context.panelSize.visible = true
    context.dismissPanel()
    context.dismissPanel() // Windows can report both a click outside and a blur.
    context.app.emit('window-all-closed')
    assert.deepEqual(events.slice(2), ['close', 'quit'])
})

test('a second --PanelOnce opens the resident panel without taking it down', async () => {
    const { context, events } = launch([])
    await context.app.listeners('ready')[0]()
    context.handleCommandLine(null, [], '', ['Twinkle Tray.exe', '--PanelOnce'])
    context.dismissPanel()
    context.app.emit('window-all-closed')
    assert.deepEqual(events, ['intro', ['panel', false, true, true], 'open', 'panelBlur', ['visible', false]])
})

test('quit waits for pending writes and the monitor worker acknowledgement', async () => {
    const { context, events } = launch(['--PanelOnce'])
    context.brightnessThrottleTargets.set('ONE', { pending: true })
    context.flushBrightnessThrottle = () => events.push('write')
    context.updateKnownDisplaysTimeout = true
    context.updateKnownDisplays = (force, immediate) => events.push(['save', force, immediate])
    context.monitorsThreadReady = true
    context.waitForMonitorWorkerIdle = () => events.push('idle')
    context.flushQueuedMonitorCommands = () => events.push('drain')
    context.monitorsEventEmitter = new EventEmitter()
    context.monitorsThreadReal = { connected: true, send: message => events.push(message.type) }
    const result = context.quitAfterPanel()
    await new Promise(resolve => setImmediate(resolve))
    assert.deepEqual(events, ['write', ['save', true, true], 'idle', 'drain', 'flush-writes'])
    context.monitorsEventEmitter.emit('writes-complete')
    await result
    assert.equal(events.at(-1), 'quit')
})

test('the worker finishes asynchronous brightness writes before reporting completion', async () => {
    const worker = fs.readFileSync(path.join(__dirname, '../src/Monitors.js'), 'utf8')
    const functions = parse(worker).program.body.filter(node => node.type === 'FunctionDeclaration' &&
        ['handleMonitorMessage', 'setBrightness'].includes(node.id.name))
    const events = []
    const context = {
        monitors: { ONE: { id: 'ONE', type: 'studio-display' } },
        async setStudioDisplayBrightness(serial, level) {
            await new Promise(resolve => setImmediate(resolve))
            events.push(level)
        },
        process: { send: message => events.push(message.type) }
    }
    vm.runInNewContext(functions.map(node => worker.slice(node.start, node.end)).join('\n'), context)
    await context.handleMonitorMessage({ type: 'brightness', brightness: 76, id: 'ONE' })
    await context.handleMonitorMessage({ type: 'flush-writes' })
    assert.deepEqual(events, [76, 'writes-complete'])
})
