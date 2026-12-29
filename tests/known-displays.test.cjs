const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const { EventEmitter } = require('node:events')

// Run the known-displays timers and exit handlers without starting Electron.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const nodes = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true }).program.body
const panel = nodes.find(n => n.id?.name === 'createPanel')
// Load the display snapshot helpers together, without pulling in the settings writer.
const helpers = nodes.slice(nodes.findIndex(n => n.id?.name === 'flushKnownDisplays'),
    nodes.findIndex(n => n.id?.name === 'setKnownBrightness'))
const handlers = [...nodes, ...panel.body.body].filter(n =>
    n.expression?.callee?.property?.name === 'on' &&
    ['before-quit', 'session-end', 'reset-settings'].includes(n.expression.arguments[0]?.value))
const script = new vm.Script([...helpers, ...handlers].map(n => source.slice(n.start, n.end)).join('\n'))

function setup() {
    const writes = []
    const timers = new Set()
    const ctx = {
        app: new EventEmitter(), mainWindow: new EventEmitter(), ipcMain: new EventEmitter(),
        monitorInventoryRecoveryTimer: null, settings: {}, defaultSettings: {}, writeSettings() {},
        currentProfile: undefined, preProfileBrightness: undefined,
        isUserIdle: false, lastKnownDisplays: null, updateKnownDisplaysTimeout: null,
        monitors: { A: { brightness: 0 } }, knownDisplaysPath: 'known-displays.json',
        fs: {
            readFileSync: () => '{"A":{"brightness":0},"B":{"brightness":65}}',
            writeFileSync: (_, data) => writes.push(JSON.parse(data))
        },
        setTimeout(fn) { timers.add(fn); return fn },
        clearTimeout(fn) { timers.delete(fn) }
    }
    script.runInNewContext(ctx)
    return { ctx, writes, timers }
}

for (const [emitter, event] of [['mainWindow', 'session-end'], ['app', 'before-quit']]) {
    test(event + ' saves the last pending brightness before the delay expires (#1176)', async () => {
        const { ctx, writes, timers } = setup()
        for (const level of [20, 100]) {
            ctx.monitors.A.brightness = level
            await ctx.updateKnownDisplays()
        }
        assert.equal(timers.size, 1)
        assert.deepEqual(writes, [])
        ctx[emitter].emit(event)
        ctx.app.emit('before-quit')
        assert.deepEqual(writes, [{ A: { brightness: 100 }, B: { brightness: 65 } }])
        assert.equal(timers.size, 0)
    })
}

test('completed or immediate saves leave nothing to flush when dimmed', async () => {
    for (const immediate of [false, true]) {
        const { ctx, writes, timers } = setup()
        ctx.monitors.A.brightness = 80
        await ctx.updateKnownDisplays()
        if (immediate) await ctx.updateKnownDisplays(true, true)
        else for (const fn of timers) fn()
        ctx.monitors.A.brightness = 0
        ctx.app.emit('before-quit')
        assert.deepEqual(writes.map(snapshot => snapshot.A.brightness), [80])
    }
})

test('a reset discards the pending save even when quitting immediately', async () => {
    const { ctx, writes, timers } = setup()
    await ctx.updateKnownDisplays()
    ctx.ipcMain.emit('reset-settings')
    ctx.mainWindow.emit('session-end')
    assert.deepEqual(writes, [{}])
    assert.equal(timers.size, 0)
})
