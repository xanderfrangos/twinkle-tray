const test = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const fs = require('node:fs')
const vm = require('node:vm')

// Exercise worker startup without spawning a child process or querying WMI.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const nodes = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true }).program.body
const extractedFunctions = ['doWMIBridgeTest', 'startMonitorThread', 'recoverMonitorThread', 'handleMonitorThreadFailure',
    'waitForMonitorThreadReady', 'monitorThreadEpisodeHealthy']
const extractedDeclarations = ['monitorsThread', 'MONITOR_THREAD_MAX_RETRY_DELAY_MS', 'MONITOR_THREAD_DIALOG_DELAY_MS',
    'monitorThreadFailures', 'monitorThreadRetryDelayMs', 'monitorThreadRetryNotBefore',
    'monitorThreadDialogTimer', 'monitorThreadDialogShown']
const script = new vm.Script(nodes.filter(n =>
    extractedDeclarations.includes(n.declarations?.[0]?.id.name) ||
    extractedFunctions.includes(n.id?.name))
    .map(n => source.slice(n.start, n.end)).join('\n') + '\nthis.worker = monitorsThread')

function denied() { throw Object.assign(new Error('spawn EPERM'), { code: 'EPERM' }) }

function setup(fork = denied) {
    const messages = [], dialogs = [], timers = new Set()
    const child = Object.assign(new EventEmitter(), {
        connected: true, exitCode: null, send: data => messages.push(data.type),
        kill() { this.connected = false }
    })
    const app = {
        __dirname, path: require('node:path'), isDev: false, settings: {},
        app: { getAppPath: () => '', getPath: () => '' },
        logger: { attachChild() {} }, fork: () => fork(child),
        require: () => ({ dialog: { showMessageBox(_, options) { dialogs.push(options.detail) } } }),
        monitorsThreadReal: undefined, monitorsThreadReady: false, monitorsThreadStarting: false,
        monitorsThreadStopTarget: false, monitorsThreadFailed: false, monitorsThreadFailedResetTimer: false,
        monitorThreadRecoveryPromise: false, monitorsEventEmitter: new EventEmitter(),
        isWindowsUserIdle: false, isAppQuitting: false, activeCapabilitiesEnrichmentPromise: false,
        Utils: { async wait() {} }, async stopMonitorThread() {}, scheduleMonitorInventoryRecovery() {},
        getDDCBrightnessVCPs() {}, sendDDCSafetyStatus() {}, getLocalization() {}, wmiBridgeOK: false,
        monitorCommandsThatMutateWorkerState: new Set(),
        setTimeout(fn) { timers.add(fn); return fn }, clearTimeout(fn) { timers.delete(fn) }
    }
    script.runInNewContext(app)
    return { app, child, messages, dialogs, timers }
}

test('a failed WMI test launch does not abort startup', async () => {
    const { app } = setup()
    assert.equal(await app.doWMIBridgeTest(), false)
    assert.equal(app.wmiBridgeOK, false)
})

test('an early probe exit or timeout ignores late replies and releases its timer', async () => {
    for (const outcome of ['exit', 'error', 'timeout', 'ok', 'failed']) {
        const { app, child, timers } = setup(child => child)
        const result = app.doWMIBridgeTest()
        if (outcome === 'timeout') [...timers][0]()
        else if (outcome === 'exit') child.emit('exit', 1)
        else if (outcome === 'error') child.emit('error', new Error('probe stopped'))
        else child.emit('message', { type: outcome })
        child.emit('message', { type: 'ok' })
        assert.equal(await result, outcome === 'ok')
        assert.equal(app.wmiBridgeOK, outcome === 'ok')
        assert.equal(timers.size, 0)
        assert.equal(child.listenerCount('message'), 0)
    }
})

test('a command is released when the worker cannot start or exits before ready', async () => {
    const { app, child, messages } = setup(child => child)
    app.isWindowsUserIdle = true
    assert.equal(await app.worker.sendNow({ type: 'refreshMonitors' }), false)
    app.isWindowsUserIdle = false
    const pending = app.worker.sendNow({ type: 'refreshMonitors' })
    app.isAppQuitting = true
    child.emit('exit', 1)
    assert.equal(await pending, false)
    assert.deepEqual(messages, [])
})

test('a synchronous worker launch failure allows a replacement to become ready', async () => {
    let calls = 0
    const { app, child, dialogs, messages, timers } = setup(child => ++calls === 1 ? denied() : child)
    assert.equal(app.startMonitorThread(), false)
    assert.equal(app.monitorsThreadStarting, false)
    const recovery = app.monitorThreadRecoveryPromise
    await new Promise(resolve => setImmediate(resolve))
    child.emit('message', { type: 'ready' })
    assert.equal(await recovery, true)
    assert.equal(calls, 2)
    // The dialog waits for proof of health; a completed refresh from the
    // replacement cancels it, so a transient failure stays silent.
    child.emit('message', { type: 'refreshMonitors' })
    ;[...timers].forEach(fn => fn())
    assert.deepEqual(dialogs, [])
    assert.equal(await app.worker.sendNow({ type: 'refreshMonitors' }), true)
    assert.equal(messages.at(-1), 'refreshMonitors')
})

test('persistent failure stops after the recovery attempt and leaves startup retryable', async () => {
    let calls = 0
    const { app, dialogs, timers } = setup(() => { calls++; denied() })
    assert.equal(await app.worker.sendNow({ type: 'refreshMonitors' }), false)
    await new Promise(resolve => setImmediate(resolve))
    assert.equal(calls, 2)
    assert.equal(app.monitorsThreadStarting, false)
    assert.equal(app.monitorThreadRecoveryPromise, false)
    // The dialog waits a beat; while failures keep coming it fires once.
    ;[...timers].forEach(fn => fn())
    assert.deepEqual(dialogs, ['spawn EPERM'])
})
