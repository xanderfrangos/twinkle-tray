// Compares tt-displayconfig (through ttctl) with the win32-displayconfig
// Node module on this machine. Exits 1 on any difference.
//   cargo build -p ttctl && node crates/ttctl/compare/displayconfig.cjs
//
// Nothing here should legitimately differ between the two calls, unless the
// display configuration changes while the script runs (plugging a display,
// changing resolution); run it again in that case.
const path = require('node:path')
const { execFileSync } = require('node:child_process')

const root = path.resolve(__dirname, '../../..')
// TTCTL picks another build, e.g. target/release/ttctl.exe
const ttctl = process.env.TTCTL || path.join(root, 'target', 'debug', 'ttctl.exe')
const w32disp = require(path.join(root, 'src/modules/win32-displayconfig'))

function rust(...args) {
    return JSON.parse(execFileSync(ttctl, ['displayconfig', ...args], { encoding: 'utf8', maxBuffer: 64 << 20 }))
}

// JSON form, so Buffers compare as { type, data } on both sides
const plain = value => JSON.parse(JSON.stringify(value))

function diff(a, b, at, out) {
    if (typeof a !== typeof b || Array.isArray(a) !== Array.isArray(b) || (a === null) !== (b === null)) {
        out.push(`${at}: node ${JSON.stringify(a)} | rust ${JSON.stringify(b)}`)
    } else if (a && typeof a === 'object') {
        const keys = new Set([...Object.keys(a), ...Object.keys(b)])
        for (const k of keys) {
            if (!(k in a)) out.push(`${at}.${k}: missing in node`)
            else if (!(k in b)) out.push(`${at}.${k}: missing in rust`)
            else diff(a[k], b[k], `${at}.${k}`, out)
        }
    } else if (a !== b) {
        out.push(`${at}: node ${JSON.stringify(a)} | rust ${JSON.stringify(b)}`)
    }
    return out
}

function leafCount(v) {
    return v && typeof v === 'object' ? Object.values(v).reduce((n, x) => n + leafCount(x), 0) : 1
}

async function main() {
    let failed = false
    const report = (name, node, rustValue) => {
        const out = diff(node, rustValue, name, [])
        console.log(`${name}: ${leafCount(node)} values compared, ${out.length} differences`)
        for (const line of out.slice(0, 40)) console.log('  ' + line)
        if (out.length) failed = true
    }

    const query = plain(await w32disp.queryDisplayConfig())
    report('queryDisplayConfig', query, rust('query'))
    console.log(`  (${query.pathArray.length} paths, ${query.modeArray.length} modes, ${query.nameArray.length} names)`)

    const extract = plain(await w32disp.extractDisplayConfig())
    report('extractDisplayConfig', extract, rust('extract'))
    for (const e of extract.filter(e => e.inUse)) console.log(`  in use: ${e.displayName} ${e.devicePath}`)

    // The refresh rate at the centre of each display in use, and off-screen
    const ctx = new w32disp.VerticalRefreshRateContext()
    const points = extract.filter(e => e.inUse).map(e => [
        e.sourceMode.position.x + Math.floor(e.sourceMode.width / 2),
        e.sourceMode.position.y + Math.floor(e.sourceMode.height / 2),
    ])
    points.push([-100000, -100000])
    for (const [x, y] of points) {
        const node = await ctx.findVerticalRefreshRateForDisplayPoint(x, y)
        report(`refreshRate(${x},${y})`, node ?? null, rust('refresh-rate', String(x), String(y)))
    }
    ctx.close()

    console.log(failed ? 'DIFFERENCES FOUND' : 'identical')
    process.exit(failed ? 1 : 0)
}

main().catch(e => { console.error(e); process.exit(2) })
