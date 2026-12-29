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
        monitors, module: {}, settings: { hideDisplays: { hidden: true } },
        require: name => ({ fs: { readFileSync: () => '{}' }, path: require('node:path') })[name],
        console: { log: line => logs.push(stripVTControlCharacters(String(line))) },
        updateBrightnessThrottle: (id, level) => writes.push([id, level]),
        monitorsThread: { send: data => writes.push([data.monitor, data.code, data.value]) }
    }
    vm.runInNewContext(utils, context)
    context.pipeSendCommand = context.udpSendCommand = async () => JSON.stringify(monitors)
    vm.runInNewContext(handlers.map(n => source.slice(n.start, n.end)).join('\n'), context)
    const cli = context.module.exports
    return {
        logs, writes,
        list: (...args) => cli.handleProcessedArgs(cli.processArgs(['--List', ...args])),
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
