// A stand-in for tt-monitor-worker.exe that speaks its line protocol: sends
// ready, answers "echo" and "log", prints a non-JSON line on "garbage", and
// exits when stdin closes or on "exit".
const readline = require('node:readline')
const send = message => process.stdout.write(JSON.stringify(message) + '\n')
process.stderr.write(`fake worker started with ${process.argv.slice(2).join(' ')}\n`)
send({ type: 'ready' })
const lines = readline.createInterface({ input: process.stdin })
lines.on('line', line => {
    const message = JSON.parse(line)
    if (message.type === 'echo') send({ type: 'echo', data: message.data })
    else if (message.type === 'log') process.stderr.write(`log: ${message.text}\n`)
    else if (message.type === 'garbage') { process.stdout.write('this is not JSON\n'); send({ type: 'after-garbage' }) }
    else if (message.type === 'exit') process.exit(message.code)
})
lines.on('close', () => process.exit(0))
