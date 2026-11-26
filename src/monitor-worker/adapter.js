// Runs the Rust monitor worker (crates/tt-monitors, tt-monitor-worker.exe)
// behind the same ChildProcess surface electron.js uses for the forked
// Monitors.js: send(), "message", "error", "exit" and "close" events, kill(),
// connected, exitCode and signalCode.
//
// The worker speaks newline-delimited JSON: one message per line on stdin and
// stdout. Its log lines arrive on stderr. The logger reads `stdout` and
// `stderr` of the object it is given, so `stdout` here is the log stream
// (the worker's stderr, plus any stdout line that isn't a message), and
// `stderr` is null.
const { EventEmitter } = require("events")
const { PassThrough } = require("stream")
const { spawn } = require("child_process")
const fs = require("fs")
const path = require("path")
const readline = require("readline")

const EXE_NAME = "tt-monitor-worker.exe"

// Where the build script puts the exe (src/monitor-worker/bin). In a packaged
// app this folder is inside app.asar, which can't run programs, so the exe is
// unpacked next to it in app.asar.unpacked.
function findRustWorker(baseDir = __dirname) {
    const inAsar = path.join(baseDir, "bin", EXE_NAME)
    const unpacked = inAsar.replace(/app\.asar([\\/])/, "app.asar.unpacked$1")
    for (const candidate of [unpacked, inAsar]) {
        try {
            if (fs.statSync(candidate).isFile()) return candidate
        } catch (e) { }
    }
    return false
}

class RustWorker extends EventEmitter {
    constructor(exePath, args = [], options = {}) {
        super()
        this.isRustWorker = true
        this.exePath = exePath
        this.connected = true
        this.stdout = new PassThrough()
        this.stderr = null

        // leadingArgs come before --monitor-worker. Only the tests use it, to
        // run a fake worker script with node.
        const { leadingArgs = [], ...spawnOptions } = options
        const child = spawn(exePath, [...leadingArgs, "--monitor-worker", ...args], {
            ...spawnOptions,
            stdio: ["pipe", "pipe", "pipe"],
            windowsHide: true
        })
        this.child = child

        // Messages on stdout, one JSON object per line
        const lines = readline.createInterface({ input: child.stdout, crlfDelay: Infinity })
        lines.on("line", line => {
            if (!line.trim()) return
            let message
            try {
                message = JSON.parse(line)
            } catch (e) {
                this.stdout.write(`Ignored a line from the worker that isn't a message: ${line}\n`)
                return
            }
            this.emit("message", message)
        })

        // Logs on stderr. Don't end the log stream when it ends: a non-JSON
        // stdout line can still arrive.
        child.stderr.pipe(this.stdout, { end: false })

        // Writing to a worker that has gone away mustn't crash the app
        child.stdin.on("error", () => this._disconnect())
        child.stdout.on("error", () => { })
        child.stderr.on("error", () => { })

        child.on("error", error => {
            this._disconnect()
            this.emit("error", error)
        })
        child.on("exit", (code, signal) => {
            this._disconnect()
            this.emit("exit", code, signal)
        })
        child.on("close", (code, signal) => {
            this._disconnect()
            this.stdout.end()
            this.emit("close", code, signal)
        })
    }

    get pid() { return this.child.pid }
    get exitCode() { return this.child.exitCode }
    get signalCode() { return this.child.signalCode }
    get killed() { return this.child.killed }

    _disconnect() {
        if (!this.connected) return
        this.connected = false
        this.emit("disconnect")
    }

    // Like ChildProcess.send without a callback: false and an "error" event
    // when the channel is closed, instead of throwing.
    send(message) {
        if (!this.connected || !this.child.stdin.writable) {
            const error = new Error("Channel closed")
            error.code = "ERR_IPC_CHANNEL_CLOSED"
            process.nextTick(() => this.emit("error", error))
            return false
        }
        let line
        try {
            line = JSON.stringify(message)
        } catch (e) {
            process.nextTick(() => this.emit("error", e))
            return false
        }
        // undefined (e.g. send(undefined)) has no JSON form
        if (line === undefined) return true
        return this.child.stdin.write(line + "\n")
    }

    kill(signal) {
        return this.child.kill(signal)
    }
}

function spawnRustWorker(exePath, args, options) {
    return new RustWorker(exePath, args, options)
}

module.exports = { findRustWorker, spawnRustWorker, RustWorker, EXE_NAME }
