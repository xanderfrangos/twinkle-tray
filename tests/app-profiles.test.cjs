const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const source = fs.readFileSync(path.resolve(__dirname, '../src/electron.js'), 'utf8')

// Run the real focus handler from electron.js with one fake display
function setup(profiles) {
    const start = source.indexOf('let currentProfile')
    const end = source.indexOf('function getMainWindowHandle()')
    assert.ok(start > 0 && end > start)
    const context = vm.createContext({
        console: { log() { } },
        path: path.win32,
        settings: { profiles },
        monitors: { DISPLAY_A: { id: 'a', brightness: 40 } },
        WindowUtils: { getForegroundWindow: () => 1n },
        ActiveWindow: { subscribe(handler) { context.focus = handler; return 1 } },
        sendToAllWindows() { },
        async updateKnownDisplays() { context.lastKnownDisplays = structuredClone(context.monitors) },
        updateBrightness(id, level) { context.monitors.DISPLAY_A.brightness = level },
        applyProfile(saved) { if (saved.DISPLAY_A) context.monitors.DISPLAY_A.brightness = saved.DISPLAY_A.brightness }
    })
    vm.runInContext(`let forcedFocusID = 0n\n${source.slice(start, end)}\nstartFocusTracking()`, context)
    return {
        open: name => context.focus({ application: name, path: `C:\\Apps\\${name}.exe` }),
        set: level => { context.monitors.DISPLAY_A.brightness = level },
        level: () => context.monitors.DISPLAY_A.brightness
    }
}
const video = { name: 'Video', path: 'video.exe', setBrightness: true, monitors: { a: 85 } }
const game = { name: 'Game', path: 'game.exe', setBrightness: true, monitors: { a: 10 } }

test('leaving a profile app restores the previous brightness', async () => {
    const app = setup([video])
    await app.open('video')
    assert.equal(app.level(), 85)
    await app.open('notepad')
    assert.equal(app.level(), 40)
})

test('repeated focus events for the same app keep the original brightness', async () => {
    const app = setup([video])
    await app.open('video')
    await app.open('video')
    await app.open('notepad')
    assert.equal(app.level(), 40)
})

test('switching between two profile apps still restores the original brightness', async () => {
    const app = setup([video, game])
    await app.open('video')
    await app.open('game')
    assert.equal(app.level(), 10)
    await app.open('notepad')
    assert.equal(app.level(), 40)
})

test('a new visit saves the brightness again', async () => {
    const app = setup([video])
    await app.open('video')
    await app.open('notepad')
    app.set(60)
    await app.open('video')
    await app.open('notepad')
    assert.equal(app.level(), 60)
})
