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
    async function press(action, ...rest) {
        now += 150
        const actions = [action, ...rest].map(item => ({ allMonitors: true, target: 'brightness', ...item }))
        await context.doHotkey({ id: action.type, actions })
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

test('new hotkey actions do not inherit monitor selections or cycle values', () => {
    const settings = fs.readFileSync(require.resolve('../src/components/SettingsWindow.jsx'), 'utf8')
    const { program } = require('@babel/parser').parse(settings, { sourceType: 'module', plugins: ['jsx'] })
    const factory = program.body.find(n => n.declarations?.[0]?.id.name === 'createDefaultAction')
    const create = vm.runInNewContext(settings.slice(factory.start, factory.end) + '\ncreateDefaultAction',
        { uuid: require('node:crypto').randomUUID })
    const first = create()
    first.monitors.ONE = true
    first.values.push(75)
    const second = create()
    assert.notEqual(second.id, first.id)
    assert.deepEqual(Object.keys(second.monitors), [])
    assert.deepEqual([...second.values], [0])
})

test('cycle actions on the same hotkey wrap at their own lengths even with duplicate action IDs', async () => {
    for (const [levels, volume, expected] of [
        [[10, 20, 30], [1, 2], [20, 2, 30, 1, 10, 2, 20, 1]],
        [[10, 20], [1, 2, 3], [20, 2, 10, 3, 20, 1, 10, 2]]
    ]) {
        const { context, writes, press } = setup()
        let reads = 0
        context.getVCP = async () => { reads++; return 0 }
        for (let i = 0; i < 4; i++) {
            await press({ id: 'shared', type: 'cycle', values: levels },
                { id: 'shared', type: 'cycle', target: 'volume', values: volume })
        }
        assert.deepEqual(writes, expected)
        assert.equal(reads, 0)
    }
})

test('a cycle advances once per press across all linked displays', async () => {
    const { context, monitor, writes, press } = setup()
    context.monitors.TWO = { ...monitor, id: 'DISPLAY#TEST#TWO', key: 'TWO' }
    context.settings.linkedLevelsActive = true
    const cycle = { type: 'cycle', allMonitors: false, monitors: { [monitor.id]: true }, values: [10, 20, 30] }
    await press(cycle)
    await press(cycle)
    assert.deepEqual(writes, [20, 20, 30, 30])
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
