// Compares tt-hdr (through ttctl) with the windows-hdr Node module on this
// machine. Exits 1 on any difference.
//   cargo build -p ttctl && node crates/ttctl/compare/hdr.cjs
//
// The only write is setting a display's SDR white level to the level it
// already has, so nothing visible changes. On a display without HDR active
// Windows refuses the call; both sides should then return false.
const path = require('node:path')
const { execFileSync } = require('node:child_process')

const root = path.resolve(__dirname, '../../..')
// TTCTL picks another build, e.g. target/release/ttctl.exe
const ttctl = process.env.TTCTL || path.join(root, 'target', 'debug', 'ttctl.exe')
const hdr = require(path.join(root, 'src/modules/windows-hdr'))

const rust = (...args) => JSON.parse(execFileSync(ttctl, ['hdr', ...args], { encoding: 'utf8' }))

function diff(a, b, at, out) {
    if (typeof a !== typeof b || Array.isArray(a) !== Array.isArray(b) || (a === null) !== (b === null)) {
        out.push(`${at}: node ${JSON.stringify(a)} | rust ${JSON.stringify(b)}`)
    } else if (a && typeof a === 'object') {
        for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
            if (!(k in a)) out.push(`${at}.${k}: missing in node`)
            else if (!(k in b)) out.push(`${at}.${k}: missing in rust`)
            else diff(a[k], b[k], `${at}.${k}`, out)
        }
    } else if (a !== b) {
        out.push(`${at}: node ${JSON.stringify(a)} | rust ${JSON.stringify(b)}`)
    }
    return out
}

let failed = false
const report = (name, node, rustValue) => {
    const out = diff(node, rustValue, name, [])
    console.log(`${name}: ${out.length ? out.length + ' differences' : 'same'}`)
    for (const line of out) console.log('  ' + line)
    if (out.length) failed = true
}

const displays = hdr.getDisplays()
report('getDisplays', displays, rust('displays'))
for (const d of displays) {
    console.log(`  ${d.name}: ${d.nits} nits, supported ${d.hdrSupported}, enabled ${d.hdrEnabled}, active ${d.hdrActive}, ${d.bits} bits`)
}

// Set each display to its current level (no visible change) with both
for (const d of displays) {
    const node = hdr.setSDRBrightness(d.path, d.nits)
    const rustResult = rust('set-sdr', d.path, String(d.nits))
    report(`setSDRBrightness(${d.name}, ${d.nits}) [HDR ${d.hdrActive ? 'active' : 'off'}]`, node, rustResult)
}
report('setSDRBrightness(unknown path)', hdr.setSDRBrightness('no such display', 80), rust('set-sdr', 'no such display', '80'))

// The levels must be unchanged afterwards
report('getDisplays after', displays, rust('displays'))

console.log(failed ? 'DIFFERENCES FOUND' : 'identical')
process.exit(failed ? 1 : 0)
