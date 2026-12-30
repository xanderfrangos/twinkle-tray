const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')

const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const { program } = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const functions = program.body.filter(n => n.type === 'FunctionDeclaration')
const script = new vm.Script(functions.map(n => source.slice(n.start, n.end)).join('\n'))

// Run the real transition and brightness handlers with a manual clock and worker.
function setup(levels, settings = {}) {
    const writes = []
    const timers = new Set()
    let broadcasts = 0
    const app = vm.createContext({
        settings: { updateInterval: 50, ...settings }, monitors: {},
        currentTransition: null, recentlyWokeUp: false, isWindowsUserIdle: false,
        monitorsThread: { send: ({ id, brightness }) => writes.push([id, brightness]) },
        setInterval(fn) { timers.add(fn); return fn },
        clearInterval(fn) { timers.delete(fn) },
        debug: { error: (_, e) => { throw e } }
    })
    script.runInContext(app)
    Object.assign(app, {
        shouldSkipDisplay: () => false, usesGammaSlider: () => false, usesExtendedMinimum: () => false,
        normalizeBrightness: value => value, applyLinkedFeatures() {}, recordMonitorWrite() {},
        setTrayPercent() {}, updateKnownDisplays() {}, sendToAllWindows() { broadcasts++ }
    })
    for (const [key, brightness] of Object.entries(levels)) {
        app.monitors[key] = { key, id: 'DISPLAY#' + key, type: 'ddcci', brightnessType: 0x10, brightness }
    }
    return { app, writes, timers, tick() { for (const fn of timers) fn() }, broadcasts: () => broadcasts }
}

test('a hidden or unsupported display cannot keep a transition writing to a finished display', () => {
    const { app, writes, timers, tick } = setup({ one: 21, hidden: 60, unsupported: 70 }, {
        hideDisplays: { hidden: true }
    })
    app.monitors.unsupported.type = 'none'
    app.transitionBrightness(20)
    tick()
    tick()
    assert.deepEqual(writes, [['DISPLAY#one', 20]])
    assert.equal(timers.size, 0)
    assert.equal(app.currentTransition, null)
})

test('finish each display once and send one update per tick while others are moving', () => {
    const { app, writes, tick, timers, broadcasts } = setup({ A: 10, B: 23 }, {
        adjustmentTimeIndividualDisplays: true
    })
    app.transitionBrightness(50, { 'DISPLAY#A': 11, 'DISPLAY#B': 20 })
    for (let i = 0; i < 5; i++) tick()
    assert.deepEqual(writes, [['DISPLAY#A', 11], ['DISPLAY#B', 22], ['DISPLAY#B', 21], ['DISPLAY#B', 20]])
    assert.equal(broadcasts(), 3)
    assert.equal(timers.size, 0)
})

test('a transition stops on wake or disconnect without writing to a replacement display', () => {
    for (const change of ['wake', 'off', 'disconnect', 'replace']) {
        const { app, writes, tick, timers } = setup({ A: 50 })
        app.transitionBrightness(20)
        if (change === 'wake') app.recentlyWokeUp = true
        if (change === 'off') app.isWindowsUserIdle = true
        if (change === 'disconnect') app.monitors = {}
        if (change === 'replace') app.monitors.A.id = 'DISPLAY#new'
        tick()
        assert.deepEqual(writes, [], change)
        assert.equal(timers.size, 0, change)
        assert.equal(app.currentTransition, null, change)
    }
})
