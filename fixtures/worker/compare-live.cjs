// Runs the real-hardware sessions' messages through the Rust worker
// executable, started by the same adapter electron.js uses, and compares its
// replies with the JavaScript worker's recording of the same session.
//
//   npm run rust-worker && node fixtures/worker/compare-live.cjs [session...]
//
// Record the sessions shortly before (node fixtures/worker/record.cjs --real),
// so the displays are in the same state. Writes the same values the
// recordings write (brightness and contrast +1 on one display, then back).
const fs = require("node:fs")
const os = require("node:os")
const path = require("node:path")
const root = path.resolve(__dirname, "../..")
const { findRustWorker, spawnRustWorker } = require(path.join(root, "src/monitor-worker/adapter"))
const { diff } = require(path.join(root, "crates/ttctl/compare/diff.cjs"))

// Messages the worker answers; for the rest, wait until it goes quiet
const REPLIES = { refreshMonitors: "refreshMonitors", readKnownBrightness: "knownBrightness", enrichMonitorCapabilities: "monitorsEnriched", getReport: "getReport" }

function strip(message) {
    const copy = JSON.parse(JSON.stringify(message))
    if (copy.report) {
        delete copy.report.ddcciBackend
        delete copy.report.ddcciBackendFallbackReason
    }
    return copy
}

async function run(session, exe) {
    const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "tt-live-"))
    for (const [name, text] of Object.entries(session.files || {})) fs.writeFileSync(path.join(dataDir, name), text)
    const worker = spawnRustWorker(exe, [...session.args, "--apppath=" + root, "--datapath=" + dataDir])
    const out = []
    let lastActivity = Date.now()
    worker.on("message", m => { out.push(m); lastActivity = Date.now() })
    worker.stdout.on("data", () => { lastActivity = Date.now() })
    const waitFor = predicate => new Promise((resolve, reject) => {
        const started = Date.now()
        const tick = () => {
            if (predicate()) return resolve()
            if (Date.now() - started > 120000) return reject(new Error("timed out"))
            setTimeout(tick, 20)
        }
        tick()
    })
    await waitFor(() => out.length > 0)
    for (const event of session.events) {
        if (!event.in) continue
        const message = event.in
        const before = out.length
        worker.send(message)
        const reply = message.type === "getVCP" ? `getVCP::${message.monitor}::${message.code}` : REPLIES[message.type]
        if (reply) await waitFor(() => out.slice(before).some(m => m.type === reply))
        else {
            lastActivity = Date.now()
            await waitFor(() => Date.now() - lastActivity > 1500)
        }
    }
    worker.kill()
    fs.rmSync(dataDir, { recursive: true, force: true })
    return out
}

;(async () => {
    const exe = findRustWorker(path.join(root, "src/monitor-worker"))
    if (!exe) throw new Error("Build the worker first: npm run rust-worker")
    const names = process.argv.slice(2)
    const files = fs.readdirSync(__dirname).filter(f => f.startsWith("real-") && f.endsWith(".json"))
        .filter(f => !names.length || names.includes(f.replace(/\.json$/, "")))
    let failed = 0
    for (const file of files) {
        const session = JSON.parse(fs.readFileSync(path.join(__dirname, file), "utf8"))
        const started = Date.now()
        const rust = await run(session, exe)
        const recorded = session.events.filter(e => e.out).map(e => e.out)
        const differences = diff(recorded.map(strip), rust.map(strip))
        const seconds = ((Date.now() - started) / 1000).toFixed(1)
        if (differences.length) {
            failed++
            console.log(`${file}: ${differences.length} difference(s) (${seconds} s)`)
            for (const d of differences.slice(0, 15)) console.log(`  ${d.path}\n    JS:   ${JSON.stringify(d.node)?.slice(0, 200)}\n    Rust: ${JSON.stringify(d.rust)?.slice(0, 200)}`)
        } else {
            console.log(`${file}: same ${recorded.length} messages (${seconds} s)`)
        }
    }
    process.exitCode = failed ? 1 : 0
})().catch(e => { console.error(e); process.exitCode = 1 })
