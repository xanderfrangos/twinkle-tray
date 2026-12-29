const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')
const { matchesAppPath, appendAppPath } = require('../src/profile-utils')

// Exercise the focus subscription without opening windows or changing real displays.
const source = fs.readFileSync(path.join(__dirname, '../src/electron.js'), 'utf8')
const tracking = source.slice(source.indexOf('let forcedFocusID'), source.indexOf('function getMainWindowHandle'))
const player = { path: 'C:\\Video\\VLC.exe', application: 'VLC' }
const editor = { path: 'C:\\Tools\\editor.exe', application: 'Editor' }

function setup(initialWindow = editor, start = true) {
    let notify
    const writes = []
    const monitors = {
        a: { id: 'a', brightness: 35, type: 'wmi' },
        b: { id: 'b', brightness: 60, type: 'ddcci', brightnessType: 0x10 }
    }
    const profiles = [
        { path: 'vlc.exe', setBrightness: true, monitors: { a: 85, b: 0 } },
        { path: 'game.exe', setBrightness: true, monitors: { a: 90, b: 20 } },
        { path: 'chat.exe', setBrightness: false, overlayType: 'disabled' }
    ]
    const context = {
        path: path.win32, settings: { profiles }, monitors,
        ActiveWindow: {
            subscribe(callback) { notify = callback; return 1 },
            unsubscribe() { notify = undefined },
            getActiveWindow() {
                if (!initialWindow) throw new Error('No foreground window')
                return initialWindow
            }
        },
        WindowUtils: { getForegroundWindow: () => 1n },
        sendToAllWindows() {},
        matchesAppPath,
        updateBrightness(id, level) {
            monitors[id].brightness = level
            writes.push([id, level])
        },
        applyOrder() {}, applyRemaps() {}, shouldSkipDisplay: () => false,
        structuredClone
    }
    // Include the display snapshot and restore helpers used by applyProfile.
    vm.runInNewContext(source.slice(source.indexOf('async function updateKnownDisplays('), source.indexOf('function applyHotkeys(')), context)
    vm.runInNewContext(tracking, context)
    if (start) context.startFocusTracking()
    return { context, profiles, writes, focus: window => notify(window), levels: () => [monitors.a.brightness, monitors.b.brightness] }
}

test('a player that already has focus gets its profile at startup', () => {
    const { levels } = setup(player)
    assert.deepEqual(levels(), [85, 0])
})

test('a replacement worker finishes display detection before the current profile starts', async () => {
    const { context, writes, focus, levels } = setup(player, false)
    let available = false
    Object.assign(context, {
        isWindowsUserIdle: false, monitorsThreadReady: true, pausedMonitorUpdates: false,
        activeCapabilitiesEnrichmentPromise: false, queuedRefreshPromise: false,
        isRefreshing: false, lastCompletedRefresh: 0, monitorRefreshGeneration: 0,
        shouldShowPanel: false, startupBrightnessPending: false,
        setIsRefreshing(value) { context.isRefreshing = value }, flushQueuedMonitorCommands() {},
        async refreshMonitorsJob() {
            if (!available) throw new Error('worker stopped')
            return { monitors: context.monitors, canEnrichCapabilities: true }
        },
        commitRefreshedMonitors() { context.lastCompletedRefresh = Date.now() },
        async queueCapabilitiesEnrichment() {
            await new Promise(resolve => setImmediate(resolve))
            context.monitors.a.brightness = 22
            context.isRefreshing = false
        }
    })
    const refresh = source.slice(source.indexOf('async function refreshMonitors('), source.indexOf('let pausedMonitorUpdates'))
    vm.runInNewContext(refresh, context)
    await context.refreshMonitors(true)
    vm.runInNewContext('focusTrackingReady = true', context)
    assert.deepEqual(writes, [])
    available = true
    await context.refreshMonitors(true)
    assert.deepEqual(levels(), [85, 0])
    focus(editor)
    assert.deepEqual(levels(), [22, 60])
})

test('a video title change does not reapply brightness or replace the original levels', () => {
    const { focus, levels, writes } = setup()
    focus(player)
    assert.deepEqual(levels(), [85, 0])
    focus({ ...player, title: 'Next track' })
    assert.equal(writes.length, 2)
    focus(editor)
    assert.deepEqual(levels(), [35, 60])
})

test('switching profiles keeps the original levels until an overlay-only app takes focus', () => {
    const { context, focus, levels } = setup()
    focus(player)
    focus({ path: 'game.exe' })
    assert.deepEqual(levels(), [90, 20])
    focus({ path: 'chat.exe' })
    assert.deepEqual(levels(), [35, 60])
    context.monitors.a.brightness = 42
    focus(player)
    focus(editor)
    assert.deepEqual(levels(), [42, 60])
})

test('empty entries in a list of apps never match unrelated programs', () => {
    const { profiles, focus, levels } = setup()
    profiles[0].path = ' , mpv.exe, VLC.EXE, '
    focus(player)
    assert.deepEqual(levels(), [85, 0])
    focus(editor)
    assert.deepEqual(levels(), [35, 60])
})

test('a missing foreground window is transient, a different app with no path ends the profile', () => {
    const { focus, levels } = setup(null)
    focus(player)
    focus(null)
    assert.deepEqual(levels(), [85, 0])
    focus({ path: '' })
    assert.deepEqual(levels(), [35, 60])
})

test('editing and removing active profiles updates brightness without waiting for a focus change', () => {
    const { profiles, context, levels } = setup(player)
    profiles.push({ path: 'video/vlc', setBrightness: true, monitors: { a: 70 } })
    context.startFocusTracking()
    assert.deepEqual(levels(), [70, 50])
    profiles.length = 0
    context.stopFocusTracking()
    assert.deepEqual(levels(), [35, 60])
})

test('recent apps append to manual triggers and preserve paths with commas', () => {
    const path = 'C:\\Video, Inc\\Player.exe'
    const triggers = appendAppPath('mpv.exe, ', path)
    assert.equal(triggers, 'mpv.exe, "C:\\Video, Inc\\Player.exe"')
    assert.equal(appendAppPath(triggers, path.toLowerCase()), triggers)
    assert.equal(matchesAppPath(path, triggers), true)
    assert.equal(matchesAppPath('C:\\Video\\other.exe', triggers), false)
    assert.equal(matchesAppPath('D:\\MPV.exe', triggers), true)
    assert.equal(matchesAppPath(player.path, '  , "", '), false)
    assert.equal(appendAppPath(undefined, player.path), player.path)
})
