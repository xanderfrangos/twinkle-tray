const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const { EventEmitter } = require('node:events')

// Exercise the settings timers and the actual quit listener without Electron.
function setup() {
    const main = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
    const preload = fs.readFileSync(require.resolve('../src/settings-preload.js'), 'utf8')
    const app = new EventEmitter()
    const files = new Map([['settings.json', '{}']])
    const timers = new Map()
    const errors = []
    const context = {
        app, settings: {}, settingsPath: 'settings.json', debug: { error: (...args) => errors.push(args) },
        setTimeout(fn, ms) { timers.set(fn, ms); return fn },
        clearTimeout(fn) { timers.delete(fn) },
        processSettings() {}, restoreGammaRampsOnQuit() {}, logger: { closeLogger() {} },
        fs: {
            writeFileSync(path, data) { files.set(path, data) },
            promises: { async writeFile(path, data) { files.set(path, data) } },
            renameSync(from, to) { files.set(to, files.get(from)); files.delete(from) },
            unlinkSync(path) { files.delete(path) }
        }
    }
    const quit = main.indexOf("app.on('quit',")
    vm.runInNewContext(main.slice(main.indexOf('let writeSettingsTimeout'), main.indexOf('function processSettings('))
        + main.slice(quit, main.indexOf('\n})', quit) + 3), context)
    const sent = []
    const renderer = {
        window: { addEventListener: app.on.bind(app) },
        setTimeout: context.setTimeout, clearTimeout: context.clearTimeout,
        ipc: { send(event, data) {
            sent.push([event, data?.newSettings])
            if (event === 'send-settings') context.writeSettings(data.newSettings)
        } }
    }
    vm.runInNewContext(preload.slice(preload.indexOf('let sendSettingsThrottle'), preload.indexOf('function requestDDCSafetyStatus')), renderer)
    function fire(ms) {
        for (const [fn, delay] of timers) {
            if (ms === delay) {
                timers.delete(fn)
                return fn()
            }
        }
    }
    return { context, renderer, app, files, errors, timers, sent, fire, saved: () => JSON.parse(files.get('settings.json')) }
}

test('a single settings change does not trigger an empty update half a second later', async () => {
    const { renderer, fire, timers, saved, sent } = setup()
    renderer.sendSettings({ theme: 'dark' })
    await fire(333)
    fire(500)
    assert.deepEqual(saved(), { theme: 'dark' })
    assert.equal(sent.length, 1)
    assert.equal(timers.size, 0)
})

test('rapid edits queued during the renderer throttle still reach disk', async () => {
    const { renderer, fire, saved, sent } = setup()
    renderer.sendSettings({ theme: 'light' })
    renderer.sendSettings({ theme: 'dark' })
    renderer.sendSettings({ logging: true })
    await fire(333)
    fire(500)
    await fire(333)
    assert.equal(sent.length, 2)
    assert.deepEqual(saved(), { theme: 'dark', logging: true })
})

test('closing Settings flushes the final edit before the renderer timer stops', () => {
    const { renderer, app, saved, timers, sent } = setup()
    renderer.sendSettings({ theme: 'light' })
    renderer.sendSettings({ theme: 'dark' })
    app.emit('beforeunload')
    app.emit('quit')
    assert.equal(sent.length, 2)
    assert.deepEqual(saved(), { theme: 'dark' })
    assert.equal(timers.size, 0)
})

test('a newer immediate edit wins without losing unrelated pending changes', async () => {
    const { renderer, fire, saved } = setup()
    renderer.sendSettings({ theme: 'light' })
    renderer.sendSettings({ theme: 'dark', logging: true })
    renderer.sendSettingsImmediate({ theme: 'system' })
    fire(500)
    await fire(333)
    assert.deepEqual(saved(), { theme: 'system', logging: true })
})

test('reset discards edits that are still waiting to be sent', () => {
    const { renderer, app, sent, fire } = setup()
    renderer.sendSettings({ theme: 'dark' })
    renderer.sendSettings({ logging: true })
    renderer.resetSettings()
    fire(500)
    app.emit('beforeunload')
    assert.deepEqual(sent.map(([type]) => type), ['send-settings', 'reset-settings'])
})

test('quitting during the save delay writes the latest merged settings immediately', () => {
    const { app, context, saved, timers } = setup()
    context.writeSettings({ theme: 'dark', logging: true })
    context.writeSettings({ theme: 'light' })
    app.emit('quit')
    assert.deepEqual(saved(), { theme: 'light', logging: true })
    assert.equal(timers.size, 0)
})

test('a slow file write cannot overlap the next save', async () => {
    const { context, fire, saved } = setup()
    const write = context.fs.promises.writeFile
    let finish
    let writes = 0
    context.fs.promises.writeFile = (path, data) => new Promise(resolve => {
        writes++
        finish = () => resolve(write(path, data))
    })
    context.writeSettings({ theme: 'light' })
    const pending = fire(333)
    context.writeSettings({ theme: 'dark' })
    await fire(333)
    assert.equal(writes, 1)
    finish()
    await pending
    context.fs.promises.writeFile = write
    await fire(333)
    assert.deepEqual(saved(), { theme: 'dark' })
})

test('a delayed write cannot replace newer settings saved on exit', async () => {
    const { app, context, fire, saved, files } = setup()
    let finish
    context.fs.promises.writeFile = (path, data) => new Promise(resolve => {
        finish = () => { files.set(path, data); resolve() }
    })
    context.writeSettings({ theme: 'light' })
    const pending = fire(333)
    context.writeSettings({ theme: 'dark' })
    app.emit('quit')
    assert.deepEqual(saved(), { theme: 'dark' })
    finish()
    await pending
    assert.deepEqual(saved(), { theme: 'dark' })
    assert.equal(files.size, 1)
})

test('a failed save leaves the previous settings intact', async () => {
    const { context, fire, saved, errors, files } = setup()
    context.fs.renameSync = () => { throw new Error('Cannot replace file') }
    context.writeSettings({ theme: 'dark' })
    await fire(333)
    assert.deepEqual(saved(), {})
    assert.equal(files.size, 1)
    assert.equal(errors.length, 1)
})
