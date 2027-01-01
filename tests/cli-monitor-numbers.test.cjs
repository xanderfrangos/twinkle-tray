const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const { stripVTControlCharacters } = require('node:util')

// Run both halves of the CLI without starting Electron or contacting a display.
const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const handlers = ast.program.body.filter(n => ['handleCommandLine', 'minMax'].includes(n.id?.name))
const utils = fs.readFileSync(require.resolve('../src/Utils.js'), 'utf8')

function setup(monitors) {
    const logs = [], writes = []
    const context = {
        monitors, module: {}, settings: { hideDisplays: { hidden: true }, disableDDCDisplays: { blocked: true } },
        require: name => ({ fs: { readFileSync: () => '{}' }, path: require('node:path') })[name],
        console: { log: line => logs.push(stripVTControlCharacters(String(line))) },
        updateBrightnessThrottle: (id, level) => writes.push([id, level]),
        monitorsThread: { send: data => writes.push([data.monitor, data.code, data.value]) }
    }
    vm.runInNewContext(utils, context)
    context.pipeSendCommand = context.udpSendCommand = async () => JSON.stringify(monitors)
    vm.runInNewContext(handlers.map(n => source.slice(n.start, n.end)).join('\n'), context)
    const cli = context.module.exports
    context.Utils = cli
    return {
        logs, writes,
        list: (...args) => cli.handleProcessedArgs(cli.processArgs(['--List', ...args])),
        report: (...args) => cli.handleProcessedArgs(cli.processArgs(args)),
        run: (...args) => context.handleCommandLine(null, null, null, args)
    }
}

test('numbers from --List select the same displays with --MonitorNum (#1051)', async () => {
    const { logs, writes, list, run } = setup({
        first: { id: 'A', num: 0, order: 1, key: 'first' },
        second: { id: 'B', num: 1, order: 0, key: 'second' }
    })
    await list()
    const numbers = logs.map(line => line.match(/MonitorNum: (\d+)/)[1])
    run('--MonitorNum=' + numbers[0], '--Set=0')
    run('--MonitorNum=' + numbers[1], '--Set=55')
    assert.deepEqual(writes, [['A', 0], ['B', 55]])
    assert.match(logs.at(-1), /Display #2 /)
})

test('hidden and unsupported displays keep their places when listing over UDP', async () => {
    const { logs, writes, list, run } = setup({
        hidden: { id: 'A', num: 0, key: 'hidden', hwid: ['DISPLAY', 'TEST', 'A'] },
        inactive: { id: 'B', num: 1, key: 'inactive', type: 'none', hwid: ['DISPLAY', 'TEST', 'B'] },
        active: { id: 'C', num: 2, key: 'active', type: 'ddcci', hwid: ['DISPLAY', 'TEST', 'C'] }
    })
    await list('--UDP')
    const number = logs[2].match(/MonitorNum: (\d+)/)[1]
    run('--MonitorNum=' + number, '--VCP=0x12:45')
    assert.deepEqual(writes, [['DISPLAY#TEST#C', 0x12, 45]])
})

test('the current list position takes precedence over stale discovery numbers', async () => {
    const { logs, writes, list, run } = setup({
        second: { id: 'B', num: 1, key: 'second' },
        first: { id: 'A', num: 0, key: 'first' }
    })
    await list()
    assert.match(logs[0], /MonitorNum: 1\s+MonitorID: second/)
    run('--MonitorID=second', '--Set=25')
    assert.match(logs.at(-1), /Display #1 /)
    assert.deepEqual(writes, [['B', 25]])
})

test('--All --VCP skips excluded and incomplete displays without losing later targets', () => {
    const monitors = {}
    for (const key of ['left', 'hidden', 'blocked', 'unsupported', 'internal', 'missing', 'empty', 'right']) {
        monitors[key] = { key, type: 'ddcci', hwid: ['DISPLAY', 'TEST', key] }
    }
    monitors.internal.type = 'wmi'
    monitors.unsupported.ddcciSupported = false
    monitors.missing.hwid = null
    monitors.empty.hwid = []
    const { run, writes } = setup(monitors)
    run('--All', '--VCP=0x60:17')
    assert.deepEqual(writes, [['DISPLAY#TEST#left', 0x60, 17], ['DISPLAY#TEST#right', 0x60, 17]])
})

test('quoted, decimal and hexadecimal VCP commands keep their exact values', async () => {
    const { run, writes, report, logs } = setup({ A: { key: 'A', type: 'ddcci', hwid: ['DISPLAY', 'TEST', 'A'] } })
    for (const arg of ['--VCP="0x62:0"', '--VCP=96:0x11', '--VCP=0xFF:65535']) {
        run('--MonitorNum=1', arg)
        await report('--MonitorNum=1', arg)
        assert.equal(logs.at(-1), 'OK')
    }
    assert.deepEqual(writes, [
        ['DISPLAY#TEST#A', 98, 0], ['DISPLAY#TEST#A', 96, 17], ['DISPLAY#TEST#A', 255, 65535]
    ])
})

test('malformed or out-of-range VCP commands cannot write or report success', async () => {
    const { run, writes, report, logs } = setup({ A: { key: 'A', type: 'ddcci', hwid: ['DISPLAY', 'TEST', 'A'] } })
    for (const value of ['0x62:', '0x60', '0xD6:5oops', '18x:42', '0:1', '0x100:0', '18:-1', '18:65536', '18:1:2', '18:1.5']) {
        const arg = '--VCP=' + value
        run('--All', arg)
        run('--MonitorNum=1', arg)
        assert.deepEqual(writes, [], arg)
        await report('--All', arg)
        assert.notEqual(logs.at(-1), 'OK', arg)
    }
})
