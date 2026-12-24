const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs')
const os = require('node:os')
const { once } = require('node:events')
const { spawnRustWorker, findRustWorker } = require(path.resolve(__dirname, '../src/monitor-worker/adapter'))

const fake = path.join(__dirname, 'fixtures-worker/fake-monitor-worker.cjs')
const start = () => spawnRustWorker(process.execPath, ['--isdev=false', '--datapath=x'], { leadingArgs: [fake] })
const nextMessage = (worker, type) => new Promise(resolve => {
    const listener = message => {
        if (message.type !== type) return
        worker.removeListener('message', listener)
        resolve(message)
    }
    worker.on('message', listener)
})
const collect = stream => {
    let text = ''
    stream.on('data', d => { text += d })
    return () => text
}

test('sends ready, round-trips messages and passes the arguments', async () => {
    const worker = start()
    const logs = collect(worker.stdout)
    assert.equal(worker.connected, true)
    assert.equal(worker.exitCode, null)
    await nextMessage(worker, 'ready')
    assert.equal(worker.send({ type: 'echo', data: { a: [1, 'b'] } }), true)
    assert.deepEqual(await nextMessage(worker, 'echo'), { type: 'echo', data: { a: [1, 'b'] } })
    worker.send({ type: 'log', text: 'hello' })
    // Killing at once could end the fake before it writes the line
    for (let waited = 0; !/log: hello/.test(logs()) && waited < 5000; waited += 20) {
        await new Promise(resolve => setTimeout(resolve, 20))
    }
    worker.kill()
    await once(worker, 'close')
    assert.match(logs(), /fake worker started with --monitor-worker --isdev=false --datapath=x/)
    assert.match(logs(), /log: hello/)
    assert.equal(worker.stderr, null)
})

test('a stdout line that is not JSON goes to the log, not to messages', async () => {
    const worker = start()
    const logs = collect(worker.stdout)
    const seen = []
    worker.on('message', m => seen.push(m.type))
    await nextMessage(worker, 'ready')
    worker.send({ type: 'garbage' })
    await nextMessage(worker, 'after-garbage')
    assert.deepEqual(seen, ['ready', 'after-garbage'])
    worker.kill()
    await once(worker, 'close')
    assert.match(logs(), /isn't a message: this is not JSON/)
})

test('kill ends it with a signal, like a forked process', async () => {
    const worker = start()
    await nextMessage(worker, 'ready')
    assert.equal(worker.kill(), true)
    const [code, signal] = await once(worker, 'exit')
    assert.equal(code, null)
    assert.equal(signal, 'SIGTERM')
    assert.equal(worker.exitCode, null)
    assert.equal(worker.signalCode, 'SIGTERM')
    assert.equal(worker.connected, false)
})

test('closing stdin or an exit code ends it, and sending afterwards reports an error', async () => {
    const worker = start()
    await nextMessage(worker, 'ready')
    worker.send({ type: 'exit', code: 3 })
    const [code] = await once(worker, 'exit')
    assert.equal(code, 3)
    assert.equal(worker.exitCode, 3)
    const errored = once(worker, 'error')
    assert.equal(worker.send({ type: 'echo' }), false)
    const [error] = await errored
    assert.equal(error.code, 'ERR_IPC_CHANNEL_CLOSED')

    const second = start()
    await nextMessage(second, 'ready')
    second.child.stdin.end()
    const [secondCode] = await once(second, 'exit')
    assert.equal(secondCode, 0)
})

test('a missing exe reports an error and counts as exited', async () => {
    const worker = spawnRustWorker(path.join(os.tmpdir(), 'no-such-dir', 'tt-monitor-worker.exe'), [])
    const [error] = await once(worker, 'error')
    assert.equal(error.code, 'ENOENT')
    assert.equal(worker.connected, false)
    assert.notEqual(worker.exitCode, null)
    await once(worker, 'close')
})

test('finds the exe in the folder, preferring app.asar.unpacked', () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tt-worker-'))
    try {
        const packed = path.join(dir, 'app.asar', 'src', 'monitor-worker')
        const unpacked = path.join(dir, 'app.asar.unpacked', 'src', 'monitor-worker')
        assert.equal(findRustWorker(packed), false)
        fs.mkdirSync(path.join(unpacked, 'bin'), { recursive: true })
        fs.writeFileSync(path.join(unpacked, 'bin', 'tt-monitor-worker.exe'), '')
        assert.equal(findRustWorker(packed), path.join(unpacked, 'bin', 'tt-monitor-worker.exe'))
        fs.mkdirSync(path.join(dir, 'dev', 'bin'), { recursive: true })
        fs.writeFileSync(path.join(dir, 'dev', 'bin', 'tt-monitor-worker.exe'), '')
        assert.equal(findRustWorker(path.join(dir, 'dev')), path.join(dir, 'dev', 'bin', 'tt-monitor-worker.exe'))
    } finally {
        fs.rmSync(dir, { recursive: true, force: true })
    }
})
