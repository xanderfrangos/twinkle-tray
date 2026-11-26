// Records monitor-worker sessions for the Rust replay tests (plan phase 3).
//
//   node fixtures/worker/record.cjs            every scripted-fake session
//   node fixtures/worker/record.cjs --real     the real-hardware sessions too
//   node fixtures/worker/record.cjs <name>...  only these sessions
//
// Each session starts src/Monitors.js with preload.cjs, sends it a scripted
// list of messages, and writes everything that happened, in order, to
// fixtures/worker/<name>.json. See README.md for the format.
"use strict"
const fs = require("node:fs")
const os = require("node:os")
const path = require("node:path")
const { fork } = require("node:child_process")

const root = path.resolve(__dirname, "../..")
const sessions = require("./sessions.cjs")

class Session {
    constructor(spec) {
        this.spec = spec
        this.events = []
        this.lastEventAt = Date.now()
        this.waiters = []
        this.quietMs = spec.real ? 1500 : 400
    }

    async start() {
        this.dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "tt-worker-record-"))
        for (const [name, text] of Object.entries(this.spec.files || {})) {
            fs.writeFileSync(path.join(this.dataDir, name), text)
        }
        const env = { ...process.env }
        delete env.TT_DDCCI_BACKEND
        if (this.spec.scenario) {
            this.scenarioPath = path.join(this.dataDir, "..", path.basename(this.dataDir) + "-scenario.json")
            fs.writeFileSync(this.scenarioPath, JSON.stringify(this.spec.scenario))
            env.TT_RECORD_SCENARIO = this.scenarioPath
        } else {
            delete env.TT_RECORD_SCENARIO
        }
        const args = [...this.args(), "--apppath=" + root, "--datapath=" + this.dataDir]
        this.child = fork(path.join(root, "src/Monitors.js"), args, {
            cwd: root, env, silent: true,
            execArgv: ["--require", path.join(__dirname, "preload.cjs")],
        })
        this.log = []
        this.child.stdout.on("data", d => this.log.push(String(d)))
        this.child.stderr.on("data", d => this.log.push(String(d)))
        this.child.on("message", m => {
            this.lastEventAt = Date.now()
            if (m?.type === "__record") this.events.push({ call: m.call })
            else this.events.push({ out: m })
            for (const w of [...this.waiters]) if (w.test(m)) { this.waiters.splice(this.waiters.indexOf(w), 1); w.resolve(m) }
        })
        this.exited = new Promise(resolve => this.child.once("exit", resolve))
        await this.waitFor(m => m?.type === "ready", "ready")
        await this.quiet()
    }

    args() {
        return this.spec.args || ["--isdev=false", "--skiptest=true"]
    }

    waitFor(test, what, timeoutMs = 180000) {
        return new Promise((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error(`${this.spec.name}: no ${what} within ${timeoutMs} ms\n${this.log.join("")}`)), timeoutMs)
            this.waiters.push({ test, resolve: m => { clearTimeout(timer); resolve(m) } })
        })
    }

    async quiet() {
        while (Date.now() - this.lastEventAt < this.quietMs) {
            await new Promise(r => setTimeout(r, 50))
        }
    }

    // Sends a message. With a reply type (or "getVCP::" prefix), waits for it.
    async send(message, reply) {
        this.events.push({ in: message })
        this.lastEventAt = Date.now()
        const waiting = reply ? this.waitFor(m => m?.type === reply || (reply.endsWith("::") && m?.type?.startsWith(reply)), reply) : null
        this.child.send(message)
        const answer = waiting ? await waiting : null
        await this.quiet()
        return answer
    }

    // Changes the fake hardware (hot-plug). Not part of the recording.
    async patch(scenarioPatch) {
        this.child.send({ type: "__scenario", patch: scenarioPatch })
        await new Promise(r => setTimeout(r, 100))
    }

    async close() {
        this.child.kill()
        await this.exited
        fs.rmSync(this.dataDir, { recursive: true, force: true })
        if (this.scenarioPath) fs.rmSync(this.scenarioPath, { force: true })
    }

    toJSON() {
        const out = {
            name: this.spec.name,
            description: this.spec.description,
            source: this.spec.source,
            args: this.args(),
            env: {},
        }
        if (this.spec.files) out.files = this.spec.files
        out.events = this.events
        return out
    }
}

async function record(spec) {
    const s = new Session(spec)
    const started = Date.now()
    await s.start()
    try {
        await spec.run(s)
    } finally {
        await s.close()
    }
    const file = path.join(__dirname, `${spec.name}.json`)
    fs.writeFileSync(file, JSON.stringify(s.toJSON(), null, "\t") + "\n")
    const count = type => s.events.filter(e => e[type]).length
    console.log(`fixtures/worker/${spec.name}.json: ${count("in")} in, ${count("call")} calls, ${count("out")} out (${((Date.now() - started) / 1000).toFixed(1)} s)`)
}

if (require.main === module) {
    (async () => {
        const argv = process.argv.slice(2)
        const names = argv.filter(a => !a.startsWith("--"))
        const chosen = sessions.filter(s => names.length ? names.includes(s.name) : (!s.real || argv.includes("--real")))
        if (!chosen.length) throw new Error(`No sessions match: ${names.join(", ")}`)
        for (const spec of chosen) await record(spec)
    })().catch(e => { console.error(e); process.exitCode = 1 })
}

module.exports = { record, Session }
