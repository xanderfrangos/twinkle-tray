const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const fs = require('node:fs')
const vm = require('node:vm')

const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const job = ast.program.body.find(node => node.expression?.left?.name === 'refreshMonitorsJob')

function setup() {
    const worker = Object.assign(new EventEmitter(), { connected: true, exitCode: null, signalCode: null })
    const events = new EventEmitter()
    const timers = new Set()
    const context = {
        monitorsThreadReal: worker, monitorsEventEmitter: events,
        startMonitorThread: () => false,
        setTimeout(fn) { timers.add(fn); return fn },
        clearTimeout(fn) { timers.delete(fn) }
    }
    worker.send = () => true
    vm.runInNewContext(source.slice(job.start, job.end), context)
    function checkCleanup() {
        assert.equal(events.listenerCount('refreshMonitors'), 0)
        assert.deepEqual(worker.eventNames(), [])
        assert.equal(timers.size, 0)
    }
    return { context, worker, events, timers, checkCleanup, refresh: context.refreshMonitorsJob }
}

test('a refresh finishes as soon as its worker stops', async () => {
    for (const event of ['exit', 'disconnect', 'error']) {
        const { worker, refresh, timers, checkCleanup } = setup()
        const pending = refresh(true, 1)
        worker.emit(event, new Error('worker stopped'))
        for (const timeout of timers) timeout()
        await assert.rejects(pending, /stopped/)
        checkCleanup()
    }
})

test('only a matching reply finishes a refresh, even with IPC backpressure', async () => {
    const { worker, events, refresh, checkCleanup } = setup()
    worker.send = message => {
        assert.deepEqual({ ...message }, { type: 'refreshMonitors', fullRefresh: false, generation: 2 })
        return false
    }
    const pending = refresh(false, 2)
    events.emit('refreshMonitors', { generation: 1 })
    const result = { generation: 2, monitors: {} }
    events.emit('refreshMonitors', result)
    assert.equal(await pending, result)
    checkCleanup()
})

test('a channel closed before the send can be replaced', async () => {
    const { context, worker, events, refresh, checkCleanup } = setup()
    worker.connected = false
    const replacement = new EventEmitter()
    context.startMonitorThread = () => context.monitorsThreadReal = replacement
    context.waitForMonitorThreadReady = async thread => {
        assert.equal(thread, replacement)
        thread.connected = true
    }
    replacement.send = message => events.emit('refreshMonitors', { generation: message.generation })
    assert.equal((await refresh(true, 3)).generation, 3)
    assert.deepEqual(replacement.eventNames(), [])
    checkCleanup()
})

test('failed sends and timeouts release the refresh listener', async () => {
    const { worker, timers, refresh, checkCleanup } = setup()
    worker.send = () => { throw new Error('send failed') }
    await assert.rejects(refresh(), /send/)
    checkCleanup()
    worker.send = () => true
    const pending = refresh()
    for (const timeout of timers) timeout()
    await assert.rejects(pending, /timed out/)
    checkCleanup()
    worker.connected = false
    await assert.rejects(refresh(), /not available/)
    checkCleanup()
})

test('startup brightness waits for a successful inventory and runs only once', async () => {
    const nodes = ast.program.body.filter(n =>
        n.expression?.arguments?.[0]?.value === 'ready' ||
        ['refreshMonitors', 'applyStartupBrightness', 'setRecentlyInteracted'].includes(n.id?.name))
    const code = nodes.map(n => source.slice(n.start, n.end)).join('\n')
    for (const interact of [false, true]) {
        let start, ready, available = false
        const timers = [], restores = []
        const context = {
            app: { on: (_, fn) => start = fn },
            isDev: false, panelOnce: false, focusTrackingReady: false, startFocusTracking() {},
            monitorsThread: { once: (_, fn) => ready = fn, send() {} },
            getAllLanguages() {}, getThemeRegistry() {}, getLocalization() {}, showIntro() {},
            createPanel() {}, doWMIBridgeTest() {}, startMonitorThread: () => true, T: { getString() {} },
            settings: { brightnessAtStartup: true, checkTimeAtStartup: true },
            monitors: {}, lastCompletedRefresh: 0, monitorRefreshGeneration: 0, monitorsThreadReady: true,
            isWindowsUserIdle: false, pausedMonitorUpdates: false, activeCapabilitiesEnrichmentPromise: false,
            queuedRefreshPromise: false, shouldShowPanel: false, hasEnabledLinkedFeatures: () => false,
            startupBrightnessPending: false, hasRecentlyInteracted: false, isRefreshing: true,
            setIsRefreshing(value) { context.isRefreshing = value }, flushQueuedMonitorCommands() {},
            async refreshMonitorsJob() {
                if (!available) throw new Error('worker exited')
                return { monitors: { display: {} } }
            },
            commitRefreshedMonitors(monitors) { context.monitors = monitors; context.lastCompletedRefresh = Date.now() },
            setKnownBrightness() { restores.push(Object.keys(context.monitors)) },
            restartBackgroundUpdate() {}, addEventListeners() {}, setTimeout(fn, delay) { timers.push(delay) }
        }
        vm.runInNewContext(code, context)
        await start()
        await ready()
        assert.deepEqual(restores, [])
        assert.ok(timers.includes(5000)) // Event listeners can still start.
        assert.ok(!timers.includes(3500)) // The startup schedule check needs displays.
        if (interact) context.setRecentlyInteracted(true)
        available = true
        await context.refreshMonitors(true)
        await context.refreshMonitors(true)
        assert.deepEqual(restores, interact ? [] : [['display']])
        assert.equal(timers.filter(delay => delay === 3500).length, interact ? 0 : 1)
    }
})
