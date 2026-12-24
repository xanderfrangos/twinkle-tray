// Compares tt-ddcci with the node-ddcci addon on this machine (plan phase 2,
// step 2). Runs the same read-only sequence through both and diffs the result.
//
//   cargo build -p ttctl && node crates/ttctl/compare/ddcci.cjs
//
// With --binding, compares the C++ addon with the Rust addon
// (bindings/ddcci-node) instead, both loaded into this Node process:
//
//   cargo build -p ddcci-node && node crates/ttctl/compare/ddcci.cjs --binding
//
// Pass --exclude <key part> (repeatable) to leave a display out of both.
//
// Nothing is written to the monitors. Each side takes 10-30 seconds; they run
// one after the other so they don't compete for the DDC/CI bus.
const path = require('node:path')
const { execFileSync } = require('node:child_process')
const { diff, report } = require('./diff.cjs')

const root = path.resolve(__dirname, '../../..')
const cpp = require(path.join(root, 'src/modules/node-ddcci/build/Release/ddcci.node'))
let native = cpp
const { _parseCapabilitiesString: parse } = require(path.join(root, 'src/modules/node-ddcci'))

// index.js's getAllMonitors, without its refresh
function monitors() {
    return native.getAllMonitors().map(monitor => {
        if (monitor.result && !['ok', 'invalid', 'blocked'].includes(monitor.result)) {
            monitor.capabilities = parse(monitor.result)
            monitor.capabilitiesRaw = monitor.result
        }
        delete monitor.result
        return monitor
    })
}
const error = e => ({ error: String(e.message).split('\n')[0], win32Code: e.win32Code ?? null })
const attempt = f => { try { return f() } catch (e) { return error(e) } }
// --exclude <key part>, as ttctl takes it: those displays are never probed or read
const excluded = process.argv.flatMap((a, i, all) => (a === '--exclude' && all[i + 1] ? [all[i + 1]] : []))
const isExcluded = key => excluded.some(part => part && key.includes(part))

function nodeReport(extra = false) {
    const out = {}
    native.refresh('accurate', true, true, excluded)
    out.accurate = monitors()
    out.list = native.getMonitorList()
    const keys = native.getMonitorList()
    out.vcp = {}
    out.inputs = {}
    out.capabilitiesRaw = {}
    for (const key of keys.filter(k => !isExcluded(k))) {
        const read = code => attempt(() => native.getVCP(key, code))
        out.vcp[key] = { '0x10': read(0x10), '0x12': read(0x12), '0x60': read(0x60), '0x02': read(0x02) }
        out.inputs[key] = attempt(() => native.getMonitorInputs(key))
        out.capabilitiesRaw[key] = attempt(() => native.getCapabilitiesString(key))
    }
    out.missing = attempt(() => (native.getVCP('no such monitor', 0x10), 'found'))
    if (extra) {
        // Error objects, high-level reads and the input list with a known current value
        out.extra = {}
        for (const key of keys.filter(k => !isExcluded(k))) {
            out.extra[key] = {
                code00: attempt(() => native.getVCP(key, 0x00)),
                codeFE: attempt(() => native.getVCP(key, 0xFE)),
                codeWraps: attempt(() => native.getVCP(key, 0x110)),
                hlBrightness: attempt(() => native.getHighLevelBrightness(key)),
                hlContrast: attempt(() => native.getHighLevelContrast(key)),
                inputsGiven: attempt(() => native.getMonitorInputs(key, 17)),
                inputsBadArg: attempt(() => native.getMonitorInputs(key, 'x')),
            }
        }
        out.extra.inputsMissing = attempt(() => native.getMonitorInputs('nothing'))
        out.extra.capsMissing = attempt(() => native.getCapabilitiesString('nothing'))
        out.extra.saveMissing = attempt(() => native.saveCurrentSettings('nothing'))
    }
    native.refresh('accurate', true, true, excluded)
    out.again = monitors()
    native.clearDisplayCache()
    const block = excluded.length ? excluded : keys.length ? [keys[0].split('#').pop()] : []
    native.refresh('fast', false, false, block)
    out.blocked = block
    out.fastWithBlock = monitors()
    out.listAfterBlock = native.getMonitorList()
    native.refresh('legacy', false, false, excluded)
    out.legacy = monitors()
    return out
}

if (process.argv.includes('--binding')) {
    const fs = require('node:fs')
    const built = path.join(root, 'target/debug/ddcci_node.dll')
    const copy = path.join(root, 'target/debug/ddcci_node.node')
    fs.copyFileSync(built, copy)
    let t = Date.now()
    const a = nodeReport(true)
    console.log(`C++ addon:  ${((Date.now() - t) / 1000).toFixed(1)} s`)
    native = require(copy)
    t = Date.now()
    const b = nodeReport(true)
    console.log(`Rust addon: ${((Date.now() - t) / 1000).toFixed(1)} s`)
    for (const r of [a, b]) for (const m of r.legacy) delete m.handleIsValid
    process.exitCode = report(diff(a, b), `${a.accurate.length} monitors, exports: ${Object.keys(native).sort().join(' ')}`)
    // 'path' is added by the bindings loader, not the addon
    const missing = Object.keys(cpp).filter(k => k !== 'path' && !(k in native))
    if (missing.length) { console.log('Missing exports:', missing); process.exitCode = 1 }
    return
}

let t = Date.now()
const node = nodeReport()
console.log(`node-ddcci: ${((Date.now() - t) / 1000).toFixed(1)} s`)
t = Date.now()
const ttctl = process.env.TTCTL || path.join(root, 'target/debug/ttctl.exe')
const rust = JSON.parse(execFileSync(ttctl, ['ddcci', 'report', ...excluded.flatMap(e => ['--exclude', e])], { encoding: 'utf8', maxBuffer: 1 << 26 }))
console.log(`tt-ddcci:   ${((Date.now() - t) / 1000).toFixed(1)} s`)

// The legacy method leaves handleIsValid uninitialized in the C++
// (ddcci.cc:755), so its value there is whatever was in memory
for (const m of node.legacy) delete m.handleIsValid
for (const m of rust.legacy) delete m.handleIsValid

process.exitCode = report(diff(node, rust), `${node.accurate.length} monitors`)
