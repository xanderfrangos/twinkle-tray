// getAccentColors from electron.js with the real `color` library, merged
// with a palette made by the real windows-accent-colors module (its native
// addon replaced by the palette), over a spread of accents and palettes.
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const { root, load, write } = require('./load.cjs')

const Color = require(path.join(root, 'node_modules/color'))
const quiet = { log() {}, error() {} }

// node_modules/windows-accent-colors/index.js, with its addon answering `palette`
const accentSource = fs.readFileSync(path.join(root, 'node_modules/windows-accent-colors/index.js'), 'utf8')
function accentModule(palette) {
    const module = { exports: {} }
    const addon = { getAccentColors: () => Object.fromEntries(palette.map(([name, r, g, b]) => [name, { r, g, b }])) }
    const fakeRequire = name => {
        if (name === 'bindings') return () => addon
        if (name === 'os') return { release: () => '10.0.26300' }
        throw new Error(`accent-colors.cjs: unexpected require ${name}`)
    }
    vm.runInNewContext(accentSource, { require: fakeRequire, module, exports: module.exports, process: { platform: 'win32' }, console: quiet })
    return module.exports
}

const context = load('src/electron.js', ['getAccentColors'], { Color, console: quiet })

function accentColors(accent, palette) {
    context.AccentColors = accentModule(palette)
    context.systemPreferences = { getAccentColor: () => accent }
    return context.getAccentColors()
}

// What systemPreferences.getAccentColor() gives: rrggbbaa, or anything else
const accents = [
    '0078d7ff', 'ffffffff', '000000ff', '808080ff', '7f7f7fff', 'ff0000ff', '00ff00ff', '0000ffff',
    'ffff00ff', '00ffffff', 'ff00ffff', 'c30052ff', '744da9ff', '107c10ff', 'ffb900ff', 'e81123ff',
    '0063b1ff', '2d7d9aff', '7a7574ff', 'FF8C00FF', 'aBcDeF00', '0078d7', '', null, '0078d7ff00',
]
// A grid over the colour cube, and greys
const steps = [0, 1, 51, 102, 127, 128, 153, 204, 254, 255]
for (const r of steps) for (const g of steps) for (const b of steps) {
    if ((r + g * 3 + b * 7) % 4 === 0) accents.push([r, g, b].map(v => v.toString(16).padStart(2, '0')).join('') + 'ff')
}
for (let v = 0; v < 256; v += 5) accents.push(v.toString(16).padStart(2, '0').repeat(3) + 'ff')
// Pseudo-random colours from a fixed seed
let seed = 20261224
const next = () => (seed = (seed * 1103515245 + 12345) % 2147483648) % 256
for (let i = 0; i < 200; i++) accents.push([next(), next(), next()].map(v => v.toString(16).padStart(2, '0')).join('') + 'ff')

// Palettes as UISettings gives them: none (before Windows 10 or on an error),
// only the accent, and all nine
const palettes = [
    [],
    [['accent', 0, 120, 215]],
    [
        ['accent', 0, 120, 212], ['accentDark1', 0, 90, 158], ['accentDark2', 0, 66, 117], ['accentDark3', 0, 38, 66],
        ['accentLight1', 0, 153, 188], ['accentLight2', 96, 205, 255], ['accentLight3', 153, 235, 255],
        ['background', 0, 0, 0], ['foreground', 255, 255, 255],
    ],
    [['accent', 5, 10, 255], ['accentDark1', 15, 0, 1], ['background', 255, 255, 255], ['foreground', 0, 0, 0]],
]

// Every accent alone, then each palette merged over a few accents. The
// palette is an index into the `palette` cases.
const cases = palettes.map((palette, index) => ({ kind: 'palette', index, palette }))
for (const accent of accents) cases.push({ kind: 'colors', accent, palette: 0, colors: accentColors(accent, []) })
palettes.forEach((palette, index) => {
    for (const accent of ['0078d7ff', 'ffffffff', null]) {
        cases.push({ kind: 'colors', accent, palette: index, colors: accentColors(accent, palette) })
    }
})
write('accent-colors', 'src/electron.js getAccentColors with node_modules/color and windows-accent-colors', cases)
