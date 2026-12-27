// Field-by-field JSON diff for the comparison scripts.

// Every path where `a` (the Node module) and `b` (the Rust crate) differ,
// including key order in arrays.
function diff(a, b, at = '') {
    if (Object.is(a, b)) return []
    const kind = v => (v === null ? 'null' : Array.isArray(v) ? 'array' : typeof v)
    if (kind(a) !== kind(b)) return [{ path: at || '/', node: a, rust: b }]
    if (kind(a) === 'array') {
        const out = []
        for (let i = 0; i < Math.max(a.length, b.length); i++) {
            if (i >= a.length) out.push({ path: `${at}/${i}`, node: undefined, rust: b[i] })
            else if (i >= b.length) out.push({ path: `${at}/${i}`, node: a[i], rust: undefined })
            else out.push(...diff(a[i], b[i], `${at}/${i}`))
        }
        return out
    }
    if (kind(a) === 'object') {
        const out = []
        for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
            if (!(k in a)) out.push({ path: `${at}/${k}`, node: undefined, rust: b[k] })
            else if (!(k in b)) out.push({ path: `${at}/${k}`, node: a[k], rust: undefined })
            else out.push(...diff(a[k], b[k], `${at}/${k}`))
        }
        if (!out.length && Object.keys(a).join('\0') !== Object.keys(b).join('\0')) {
            out.push({ path: `${at} (key order)`, node: Object.keys(a), rust: Object.keys(b) })
        }
        return out
    }
    return [{ path: at || '/', node: a, rust: b }]
}

// Prints the differences; returns the exit code.
function report(differences, what) {
    if (!differences.length) {
        console.log(`No differences (${what}).`)
        return 0
    }
    console.log(`${differences.length} difference(s):`)
    for (const d of differences.slice(0, 50)) {
        console.log(`  ${d.path}\n    node: ${JSON.stringify(d.node)}\n    rust: ${JSON.stringify(d.rust)}`)
    }
    return 1
}

module.exports = { diff, report }
