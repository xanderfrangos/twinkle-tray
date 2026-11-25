// Loads top-level functions and constants from the real JavaScript sources
// into a sandbox, so fixtures come from the shipping code and not a copy.
// Same approach as tests/feature-values.test.cjs: nothing in src/ changes.
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')

const root = path.resolve(__dirname, '../..')
const parser = require(path.join(root, 'node_modules/@babel/parser'))

const sources = {}
function parse(file) {
    if (!sources[file]) {
        const source = fs.readFileSync(path.join(root, file), 'utf8')
        const plugins = file.endsWith('.jsx') ? ['jsx', 'classProperties'] : []
        const ast = parser.parse(source, { sourceType: 'unambiguous', allowReturnOutsideFunction: true, plugins })
        sources[file] = { source, ast }
    }
    return sources[file]
}

// Source text of the named top-level function and const/let declarations.
function extract(file, names) {
    const { source, ast } = parse(file)
    const found = new Map()
    for (const node of ast.program.body) {
        if (node.type === 'FunctionDeclaration' && names.includes(node.id.name)) {
            found.set(node.id.name, source.slice(node.start, node.end))
        } else if (node.type === 'VariableDeclaration') {
            for (const d of node.declarations) {
                if (d.id.type === 'Identifier' && names.includes(d.id.name)) {
                    // Declare with var so the sandbox exposes it as a property
                    found.set(d.id.name, 'var ' + source.slice(d.start, d.end) + ';')
                }
            }
        }
    }
    const missing = names.filter(n => !found.has(n))
    if (missing.length) throw new Error(`${file}: not found: ${missing.join(', ')}`)
    return names.map(n => found.get(n)).join('\n')
}

// Runs the named declarations from `file` in a fresh sandbox built on `context`.
function load(file, names, context = {}) {
    vm.createContext(context)
    vm.runInContext(extract(file, names), context, { filename: file })
    return context
}

// Writes a fixture: { source, generatedBy, cases: [...] }. Values that JSON
// can't hold (NaN, Infinity, undefined) are tagged so the Rust side can tell
// them apart from null.
function tag(value) {
    if (value === undefined) return { $js: 'undefined' }
    if (typeof value === 'number' && !Number.isFinite(value)) return { $js: String(value) }
    if (Array.isArray(value)) return value.map(tag)
    if (value && typeof value === 'object') {
        return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, tag(v)]))
    }
    return value
}

function write(name, source, cases) {
    const file = path.join(root, 'fixtures', name + '.json')
    const body = { source, generatedBy: 'fixtures/generate.cjs', cases: tag(cases) }
    fs.writeFileSync(file, JSON.stringify(body, null, '\t') + '\n')
    console.log(`fixtures/${name}.json: ${cases.length} cases`)
}

module.exports = { root, extract, load, write, tag }
