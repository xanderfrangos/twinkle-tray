const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const fs = require('node:fs')
const vm = require('node:vm')
const parser = require('@babel/parser')

// Connect the real hotkey and worker handlers with an in-memory message queue.
function extract(file, names) {
    const source = fs.readFileSync(require.resolve(file), 'utf8')
    const ast = parser.parse(source, { allowReturnOutsideFunction: true })
    return ast.program.body.filter(n => names.includes(n.id?.name ?? n.declarations?.[0]?.id?.name))
        .map(n => source.slice(n.start, n.end)).join('\n')
}
const main = extract('../src/electron.js', [
    'getVCP', 'vcpRequestId', 'vcpStr', 'doHotkey', 'turnOffDisplayDDC',
    'updateBrightnessThrottle', 'flushBrightnessThrottle', 'brightnessThrottleTargets'
])
const worker = extract('../src/Monitors.js', ['handleMonitorMessage', 'checkVCP', 'vcpStr'])

function setup() {
    let now = 1000
    const timers = new Map()
    const events = new EventEmitter()
    const monitor = { id: 'DISPLAY#TEST#ONE', key: 'ONE', hwid: ['DISPLAY', 'TEST', 'ONE'], features: { '0x12': [40, 100] } }
    const reads = [], writes = []
    const child = {
        settings: {}, vcpCache: {}, getDDCCI() {}, isDDCBlocked: () => false, wait: async () => {},
        classifyDDCError: e => e.message, process: { send: data => events.emit(data.type, data) },
        ddcci: { _getVCP: () => [monitor.features['0x12'][0], 100] }
    }
    vm.runInNewContext(worker, child)
    const context = {
        monitors: { ONE: monitor }, settings: { updateInterval: 500, ddcPowerOffValue: 5 },
        Date: { now: () => now }, lastRefreshMonitors: now, waitForMonitorWorkerIdle: async () => {},
        setTimeout(fn, delay) { timers.set(fn, now + delay); return fn },
        clearTimeout(fn) { timers.delete(fn) },
        monitorsEventEmitter: events, monitorsThreadReal: new EventEmitter(),
        monitorsThread: { once: events.once.bind(events), send(data) { reads.push(data); return true } },
        panelState: 'visible', doingHotkey: false, hotkeyThrottle: [], hotkeyCycleIndexes: [],
        recordMonitorWrite() {}, sendToAllWindows() {}, setRecentlyInteracted() {},
        updateBrightness(id, value, cap, code) {
            writes.push([code, value])
            monitor.features['0x12'][0] = value
        },
        console: { log: (...args) => assert.fail(args.join(' ')) }
    }
    vm.runInNewContext(main, context)
    function advance(ms) {
        now += ms
        for (const [fn, due] of timers) {
            if (due <= now) {
                timers.delete(fn)
                fn()
            }
        }
    }
    const press = () => context.doHotkey({ id: 'up', actions: [
        { type: 'offset', target: 'contrast', value: '1', allMonitors: true }
    ] })
    return { context, child, reads, writes, events, timers, monitor, press, advance }
}

test('rapid contrast steps accumulate while a write is throttled (#1055)', async () => {
    const { context, child, writes, press, advance } = setup()
    context.monitorsThread.send = async data => { await child.handleMonitorMessage(data); return true }
    for (let i = 0; i < 4; i++) {
        await press()
        advance(150)
    }
    assert.deepEqual(writes, [[18, 41], [18, 44]])
})

test('a timed-out offset makes no write and a late reply cannot satisfy the next read', async () => {
    const { child, reads, writes, events, monitor, press, advance } = setup()
    const first = press()
    await new Promise(setImmediate)
    advance(3000)
    await first
    assert.deepEqual(writes, [])
    assert.deepEqual(events.eventNames(), [])
    const second = press()
    await new Promise(setImmediate)
    child.ddcci._getVCP = () => [75, 100]
    await child.handleMonitorMessage(reads[0])
    assert.equal(monitor.features['0x12'][0], 40)
    child.ddcci._getVCP = () => [0, 100]
    await child.handleMonitorMessage(reads[1])
    await second
    assert.deepEqual(writes, [[18, 1]])
})

test('an unreadable control cannot use a stale cached value for an offset', async () => {
    const { context, child, monitor, writes, press } = setup()
    child.vcpCache[monitor.id] = { vcp_0x12: [80, 100] }
    child.ddcci._getVCP = () => { throw new Error('unavailable') }
    context.monitorsThread.send = async data => { await child.handleMonitorMessage(data); return true }
    await press()
    assert.deepEqual(writes, [])
    assert.equal(monitor.features['0x12'][0], 40)
})

test('a failed send releases the hotkey and removes the reply listener', async () => {
    const { context, writes, events, timers, press, advance } = setup()
    context.monitorsThread.send = async () => false
    const result = press()
    await new Promise(setImmediate)
    assert.equal(context.doingHotkey, false)
    advance(3000)
    await result
    assert.deepEqual(events.eventNames(), [])
    assert.equal(timers.size, 0)
    assert.deepEqual(writes, [])
})

test('worker termination cancels the outstanding read immediately', async () => {
    for (const event of ['error', 'exit']) {
        const { context, events, timers, press, writes } = setup()
        const result = press()
        await new Promise(setImmediate)
        context.monitorsThreadReal.emit(event)
        await result
        assert.deepEqual(events.eventNames(), [])
        assert.deepEqual(context.monitorsThreadReal.eventNames(), [])
        assert.equal(timers.size, 0)
        assert.deepEqual(writes, [])
    }
})

test('a pending contrast step cannot supply a different control or display', async () => {
    const { context, child, monitor, press, advance } = setup()
    context.monitorsThread.send = async data => { await child.handleMonitorMessage(data); return true }
    await press()
    advance(150)
    await press()
    child.ddcci._getVCP = () => [20, 100]
    assert.equal(await context.getVCP(monitor, 0x12, true), 42)
    assert.equal(await context.getVCP(monitor, 0x62, true), 20)
    const other = { id: 'DISPLAY#TEST#TWO', hwid: ['DISPLAY', 'TEST', 'TWO'] }
    assert.equal(await context.getVCP(other, 0x12, true), 20)
    assert.equal(await context.getVCP(monitor, 0x12), 20)
})

test('a failed power-state read never sends a power command for a toggle', async () => {
    const { context, child, monitor, reads } = setup()
    child.ddcci._getVCP = () => { throw new Error('unavailable') }
    context.monitorsThread.send = async data => {
        if (data.type === 'getVCP') await child.handleMonitorMessage(data)
        else reads.push(data)
        return true
    }
    await context.turnOffDisplayDDC(monitor.id, true)
    assert.deepEqual(reads, [])
})
