const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')

const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const functions = ast.program.body.filter(n =>
    n.type === 'FunctionDeclaration' && ['doHotkey', 'minMax', 'updateAllBrightness'].includes(n.id.name))

function setup() {
    let now = 1000
    const writes = []
    const monitor = { id: 'DISPLAY#TEST#ONE', key: 'ONE', type: 'ddcci', brightness: 30 }
    const context = {
        monitors: { ONE: monitor }, settings: {}, panelState: 'visible',
        Date: { now: () => now }, lastRefreshMonitors: now,
        doingHotkey: false, hotkeyThrottle: [], hotkeyCycleIndexes: [],
        setRecentlyInteracted() {}, sendToAllWindows() {}, pauseMonitorUpdates() {},
        updateBrightnessThrottle(id, level) { writes.push(level) },
        console: { log: (...args) => assert.fail(args.join(' ')) }
    }
    vm.runInNewContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    async function press(action) {
        now += 150
        await context.doHotkey({ id: action.type, actions: [{ allMonitors: true, target: 'brightness', ...action }] })
    }
    return { context, monitor, writes, press }
}

test('brightness offsets use the level selected by the cycle hotkey (#1236)', async () => {
    const { monitor, writes, press } = setup()
    const cycle = { type: 'cycle', values: ['20', '50'] }
    await press(cycle)
    await press({ type: 'offset', value: '5' })
    await press(cycle)
    await press({ type: 'offset', value: '-5' })
    assert.deepEqual(writes, [50, 55, 20, 15])
    assert.equal(monitor.brightness, 15)
})

test('a tray scroll after cycling adds to the selected brightness', async () => {
    const { context, writes, press } = setup()
    await press({ type: 'cycle', values: ['40'] })
    context.updateAllBrightness(2)
    assert.deepEqual(writes, [40, 42])
})

test('a brightness level stored as text still supports offsets', async () => {
    const { monitor, writes, press } = setup()
    monitor.brightness = '60'
    await press({ type: 'offset', value: '-5' })
    assert.deepEqual(writes, [55])
})

test('invalid values leave brightness alone and old zero entries still work', async () => {
    const { monitor, writes, press } = setup()
    for (const value of ['', ' ', null, 'invalid', 'Infinity']) {
        await press({ type: 'cycle', values: [value] })
    }
    assert.equal(monitor.brightness, 30)
    await press({ type: 'cycle', values: [[0]] })
    await press({ type: 'offset', value: '5' })
    assert.deepEqual(writes, [0, 5])
})
