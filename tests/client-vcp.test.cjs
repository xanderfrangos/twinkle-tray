const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')

// Exercise the shared command handler without opening a pipe or socket.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const code = ast.program.body.filter(n =>
    ['handleClientMessage', 'updateAllBrightness', 'minMax'].includes(n.id?.name ?? n.declarations?.[0]?.id.name)
).map(n => source.slice(n.start, n.end)).join('\n')

function setup() {
    const monitors = {}
    for (const key of ['left', 'hidden', 'blocked', 'internal', 'unsupported', 'incomplete', 'right']) {
        monitors[key] = { key, id: key, type: 'ddcci', brightness: 40, hwid: ['DISPLAY', 'TEST', key] }
    }
    monitors.internal.type = 'wmi'
    monitors.unsupported.ddcciSupported = false
    monitors.incomplete.hwid = null
    const writes = []
    const handle = vm.runInNewContext(code + '\nhandleClientMessage', {
        monitors, settings: { udpKey: 'test', hideDisplays: { hidden: true }, disableDDCDisplays: { blocked: true } },
        monitorsThread: { send: data => writes.push(structuredClone(data)) },
        updateBrightnessThrottle: (id, value) => writes.push({ type: 'brightness', id, value }),
        sendToAllWindows() {}
    })
    const send = (options, remote) => handle(JSON.stringify({ type: 'set', monitor: 'all', ...options }), remote)
    return { send, monitors, writes }
}

test('pipe and UDP property reads use the current and maximum values reported by the display', async () => {
    const { send, monitors, writes } = setup()
    // Display discovery stores these pairs by VCP code, in raw display units.
    monitors.left.features = { '0x12': [41, 99], '0x62': [0, 255], '0xD6': [1, 5] }
    for (const remote of [undefined, {}]) {
        const read = property => send({ type: 'get', monitor: 'left', property, key: 'test' }, remote)
        assert.deepEqual(await Promise.all([
            'contrast', 'maxcontrast', 'volume', 'maxvolume', 'powerstate', 'maxpowerstate'
        ].map(read)), [41, 99, 0, 255, 1, 5])
    }
    assert.deepEqual(writes, [])
})

test('missing readings return -1 and legacy names remain a fallback', async () => {
    const { send, monitors } = setup()
    const read = property => send({ type: 'get', monitor: 'left', property })
    assert.equal(await read('volume'), -1)
    monitors.left.features = { contrast: [14, 90], '0x62': false, '0xD6': [4] }
    assert.equal(await read('maxcontrast'), 90)
    assert.equal(await read('volume'), -1)
    assert.equal(await read('maxpowerstate'), -1)
    monitors.left.features['0x12'] = [0, 100]
    assert.equal(await read('contrast'), 0)
})

test('all-display commands send the requested VCP without changing brightness', async () => {
    for (const [vcp, code, value] of [
        ['contrast', 0x12, 42], ['volume', 0x62, 0], ['power', 0xD6, 1],
        ['input', 0x60, 15], ['98', 0x62, 200], [0xE0, 0xE0, 65535]
    ]) {
        const { send, monitors, writes } = setup()
        assert.equal(await send({ vcp, value }), true)
        assert.deepEqual(writes, ['left', 'right'].map(key => ({
            type: 'vcp', monitor: 'DISPLAY#TEST#' + key, code, value
        })))
        assert.ok(Object.values(monitors).every(m => m.brightness === 40))
    }
})

test('setvcp accepts hexadecimal values and keeps a specific target separate', async () => {
    const { send, writes } = setup()
    await send({ type: 'setvcp', monitor: 'right', vcp: '0x60', value: '0x12' })
    await send({ type: 'setvcp', vcp: '0x60', value: '0x0F' })
    assert.deepEqual(writes, [
        { type: 'vcp', monitor: 'DISPLAY#TEST#right', code: 96, value: 18 },
        { type: 'vcp', monitor: 'DISPLAY#TEST#left', code: 96, value: 15 },
        { type: 'vcp', monitor: 'DISPLAY#TEST#right', code: 96, value: 15 }
    ])
})

test('invalid all-display commands leave all controls untouched', async () => {
    const { send, writes, monitors } = setup()
    for (const vcp of ['unknown', '18oops', '0x100', 0, -1]) await send({ vcp, value: 1 })
    for (const value of [null, undefined, '', '12oops', -1, 65536]) await send({ vcp: 'volume', value })
    await send({ vcp: 'volume', mode: 'offset', value: 2 })
    await send({ vcp: 'brightness' })
    assert.deepEqual(writes, [])
    assert.ok(Object.values(monitors).every(m => m.brightness === 40))
})

test('ordinary brightness commands still use the normal set and offset path', async () => {
    const { send, monitors, writes } = setup()
    await send({ vcp: 'brightness', value: '75' })
    await send({ vcp: 'brightness', mode: 'offset', value: -10 })
    assert.deepEqual(writes.filter(w => w.id === 'left').map(w => w.value), [75, 65])
    assert.equal(monitors.internal.brightness, 65)
    assert.equal(monitors.hidden.brightness, 40)
    assert.ok(writes.every(w => w.type === 'brightness'))
})
