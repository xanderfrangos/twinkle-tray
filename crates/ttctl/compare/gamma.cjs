// Compares gamma-ramp brightness between the Node module
// (src/modules/tt-windows-utils DisplayBrightness) and ttctl (tt-windows-utils).
//
//   node crates/ttctl/compare/gamma.cjs          reads only
//   node crates/ttctl/compare/gamma.cjs --set    also sets one display to 95
//                                                for about a second with each,
//                                                compares the ramps, restores 100
//
// Build ttctl first: cargo build -p ttctl. Exits 1 on any difference.
const path = require('node:path')
const { execFileSync } = require('node:child_process')

const root = path.resolve(__dirname, '../../..')
// TTCTL picks another build, e.g. target/release/ttctl.exe
const ttctl = process.env.TTCTL || path.join(root, 'target', 'debug', 'ttctl.exe')
const { DisplayBrightness: node } = require(path.join(root, 'src/modules/tt-windows-utils'))

const rust = (...args) => JSON.parse(execFileSync(ttctl, ['gamma', ...args], { encoding: 'utf8' }))
const displayName = n => '\\\\.\\DISPLAY' + n

let differences = 0
function compare(what, a, b) {
    const same = JSON.stringify(a) === JSON.stringify(b)
    if (!same) differences++
    const show = v => (Array.isArray(v) && v.length > 8 ? `[${v.slice(0, 4).join(',')} … ${v.length} values]` : JSON.stringify(v))
    console.log(`${same ? 'same' : 'DIFFERENT'}  ${what}: node ${show(a)}, rust ${show(b)}`)
}

// Displays come and go by number, so try the usual range
const readable = []
for (let n = 1; n <= 16; n++) {
    const name = displayName(n)
    const a = node.getBrightness(name)
    const b = rust('get', name)
    if (a === -1 && b === -1) continue
    compare(`get ${name}`, a, b)
    if (a !== -1) readable.push(name)
}
compare('get on a missing display', node.getBrightness(displayName(99)), rust('get', displayName(99)))
compare('get with a Monitor suffix', node.getBrightness(displayName(1) + '\\Monitor0'), rust('get', displayName(1) + '\\Monitor0'))
for (const level of [-1, 50.5, 101]) {
    compare(`set rejects ${level}`, node.setBrightness(displayName(1), level), rust('set', displayName(1), String(level)))
}

if (process.argv.includes('--set')) {
    const name = readable[0]
    if (!name) {
        console.log('No display with a readable ramp; nothing to set.')
    } else {
        const original = rust('ramp', name)
        const startLevel = node.getBrightness(name)
        if (startLevel !== 100) {
            console.log(`${name} is already at ${startLevel}; not touching it.`)
        } else {
            let nodeRamp, rustRamp
            try {
                compare('node set 95', node.setBrightness(name, 95), true)
                nodeRamp = rust('ramp', name)
                compare('rust reads node\'s 95', rust('get', name), 95)
                compare('node set 100', node.setBrightness(name, 100), true)

                compare('rust set 95', rust('set', name, '95'), true)
                rustRamp = rust('ramp', name)
                compare('node reads rust\'s 95', node.getBrightness(name), 95)
                compare('rust set 100', rust('set', name, '100'), true)
            } finally {
                // Never leave the display dimmed
                node.setBrightness(name, 100)
                rust('set', name, '100')
            }
            compare('the 95% ramps', nodeRamp, rustRamp)
            compare('ramp after restoring 100 is the original', rust('ramp', name), original)
        }
    }
}

console.log(differences ? `${differences} difference(s)` : 'No differences')
process.exit(differences ? 1 : 0)
