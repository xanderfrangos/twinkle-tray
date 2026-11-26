// Compares WMI brightness between the Node module (src/modules/wmi-bridge)
// and ttctl (tt-wmi). Build ttctl first: cargo build -p ttctl.
//
// Reads only, except: when a display reports brightness through WMI, it is
// set to the level it already has, so nothing visible changes.
// Exits 1 on any difference.
const path = require('node:path')
const { execFileSync } = require('node:child_process')

const root = path.resolve(__dirname, '../../..')
// TTCTL picks another build, e.g. target/release/ttctl.exe
const ttctl = process.env.TTCTL || path.join(root, 'target', 'debug', 'ttctl.exe')
const wmi = require(path.join(root, 'src/modules/wmi-bridge'))

const rust = (...args) => JSON.parse(execFileSync(ttctl, ['wmi', ...args], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }))

let differences = 0
function compare(what, a, b) {
    // Key order is part of the shape: the worker walks the monitors in order
    const same = JSON.stringify(a) === JSON.stringify(b)
    if (!same) differences++
    console.log(`${same ? 'same' : 'DIFFERENT'}  ${what}\n  node ${JSON.stringify(a)}\n  rust ${JSON.stringify(b)}`)
}

async function main() {
    compare('monitors (WmiMonitorID)', await wmi.getMonitors(), rust('monitors'))
    const brightness = await wmi.getBrightness()
    compare('brightness (WmiMonitorBrightness)', brightness, rust('get'))

    for (const level of [-1, 101, 50.5]) {
        compare(`set rejects ${level}`, await wmi.setBrightness(level), rust('set', String(level)))
    }

    if (Number.isInteger(brightness?.Brightness)) {
        const level = brightness.Brightness
        compare(`set to the current level (${level})`, await wmi.setBrightness(level), rust('set', String(level)))
        compare('brightness afterwards', await wmi.getBrightness(), rust('get'))
    } else {
        console.log('No display reports brightness through WMI, so set to a valid level was not compared.')
    }

    console.log(differences ? `${differences} difference(s)` : 'No differences')
    process.exit(differences ? 1 : 0)
}
main()
