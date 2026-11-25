// Fixtures for tt-protocol:
//   protocol-messages.json  one example of every worker message, pipe/UDP
//                           command and UI channel, shaped like the JS builds it
//   protocol-channels.json  every UI channel name found in the sources
//
// Messages go through JSON.stringify/parse, as Electron's IPC does, so
// undefined fields drop out and NaN becomes null. Monitor records start
// from the worker's real template (updateDisplay in src/Monitors.js).
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')
const { root, write } = require('./load.cjs')

const parser = require(path.join(root, 'node_modules/@babel/parser'))
const read = file => fs.readFileSync(path.join(root, file), 'utf8')

// updateDisplay is assigned (`updateDisplay = (...) => {}`), not declared,
// so load.cjs can't pull it out. Find the assignment and run it.
function loadUpdateDisplay() {
    const source = read('src/Monitors.js')
    const ast = parser.parse(source, { sourceType: 'unambiguous', allowReturnOutsideFunction: true })
    const node = ast.program.body.find(n => n.type === 'ExpressionStatement'
        && n.expression.type === 'AssignmentExpression'
        && n.expression.left.name === 'updateDisplay')
    if (!node) throw new Error('src/Monitors.js: updateDisplay not found')
    const context = {}
    vm.createContext(context)
    vm.runInContext('var ' + source.slice(node.start, node.end), context)
    return context.updateDisplay
}
const updateDisplay = loadUpdateDisplay()
const ipc = value => JSON.parse(JSON.stringify(value))

// A DDC/CI display after a full refresh (src/Monitors.js:876, :1392, :1213)
function ddcMonitor() {
    const monitors = {}
    const hwid = ['\\\\?\\DISPLAY', 'GSM7707', '5&7a9822e&1&UID4355']
    updateDisplay(monitors, hwid[2], { id: `${hwid[0]}#${hwid[1]}#${hwid[2]}`, key: hwid[2], hwid, serial: 'ABC123', name: 'LG HDR 4K' })
    updateDisplay(monitors, hwid[2], {
        id: `${hwid[0]}#${hwid[1]}#${hwid[2]}`, key: hwid[2], connector: 'displayport_external', hwid,
        sourceID: 0, scaling: 'identity', bounds: { width: 3840, height: 2160, pixelFormat: 4, position: { x: 0, y: 0 } },
        name: 'LG HDR 4K'
    })
    updateDisplay(monitors, hwid[2], {
        id: `${hwid[0]}#${hwid[1]}#${hwid[2]}`, key: hwid[2], hwid,
        path: '\\\\.\\DISPLAY1\\Monitor0', ddcciSupported: true,
        highLevelSupported: { brightness: true, contrast: true },
        features: { '0x10': [42, 100], '0x12': [70, 100], '0x62': [30, 65535], '0x60': [15, [15, 17, 18]], '0xD6': false },
        vcpCodes: { '0x10': [], '0x12': [], '0x60': [15, 17, 18], '0xD6': [1, 4, 5] },
        featuresPending: false, type: 'ddcci', min: 0, max: 100,
        brightnessType: 0x10, brightnessValues: [42, 100], brightnessRaw: 42, brightnessMax: 100, brightness: 42
    })
    updateDisplay(monitors, hwid[2], { key: hwid[2], id: hwid.join('#'), hwid, sdrNits: 240, sdrLevel: parseInt((240 - 80) / 4), hdr: 'supported' })
    const monitor = monitors[hwid[2]]
    monitor.num = 0
    // Host additions (src/electron.js:2162, :2186)
    monitor.order = 1
    monitor.calibration = [{ input: 15, output: 30 }]
    return monitor
}

// An internal panel (src/Monitors.js:1634) with HDR active and no name yet
function wmiMonitor() {
    const monitors = {}
    const hwid = ['DISPLAY', 'BOE0A1C', '4&2f1a7d4&0&UID8388688']
    updateDisplay(monitors, hwid[2], {
        id: `\\\\?\\${hwid[0]}#${hwid[1]}#${hwid[2]}`, brightness: 37.5, hwid, min: 0, max: 100, type: 'wmi', brightnessRaw: 75
    })
    updateDisplay(monitors, hwid[2], { key: hwid[2], hdr: 'active', sdrNits: 200, sdrLevel: 30, gammaBrightness: 100, softwarePath: '\\\\.\\DISPLAY2' })
    monitors[hwid[2]].num = 1
    return monitors[hwid[2]]
}

// A display found only by Win32, with a NaN that became null over IPC and
// a field this crate doesn't know
function bareMonitor() {
    const monitors = {}
    updateDisplay(monitors, 'UID1', { brightnessType: false, sdrLevel: NaN, someFutureField: { nested: [1, 'two'] } })
    return monitors.UID1
}

const ddc = ddcMonitor()
const wmi = wmiMonitor()
const bare = bareMonitor()
const monitorsMap = { [ddc.key]: ddc, [wmi.hwid[2]]: wmi, UID1: bare }

const cases = []
const add = (kind, name, message) => cases.push({ kind, name, message: ipc(message) })

// Host → worker (src/electron.js)
add('hostToWorker', 'refreshMonitors', { type: 'refreshMonitors', fullRefresh: true, generation: 7 })
add('hostToWorker', 'refreshMonitors with worker-only fields', { type: 'refreshMonitors', fullRefresh: false, generation: 8, clearCache: true, ddcciType: 'fast' })
add('hostToWorker', 'readKnownBrightness', { type: 'readKnownBrightness', requestId: `1764000000000-${0.25}`, readDDC: true, includeFeatures: false })
add('hostToWorker', 'readKnownBrightness shown features', { type: 'readKnownBrightness', requestId: '1764000000001-0.5', readDDC: true, includeFeatures: 'shown' })
add('hostToWorker', 'enrichMonitorCapabilities', { type: 'enrichMonitorCapabilities', generation: 7 })
add('hostToWorker', 'brightness ddcci', { type: 'brightness', brightness: 42 * (100 / 100), id: ddc.id })
add('hostToWorker', 'brightness fractional', { type: 'brightness', brightness: 37.5 * (255 / 100), id: ddc.id })
add('hostToWorker', 'brightness internal (no id)', { type: 'brightness', brightness: 60 })
add('hostToWorker', 'sdr', { type: 'sdr', brightness: 55, id: wmi.id })
add('hostToWorker', 'gamma', { type: 'gamma', brightness: 20, id: ddc.id })
add('hostToWorker', 'vcp', { type: 'vcp', monitor: ddc.hwid.join('#'), code: 0xD6, value: 5 })
add('hostToWorker', 'vcp with NaN value', { type: 'vcp', monitor: ddc.hwid.join('#'), code: 0x12, value: parseInt('x') })
add('hostToWorker', 'getVCP', { type: 'getVCP', code: parseInt(`0x${parseInt(0x60).toString(16).toUpperCase()}`), monitor: ddc.hwid.join('#') })
add('hostToWorker', 'getVCP with request id', { type: 'getVCP', code: 18, monitor: ddc.hwid.join('#'), requestId: 'r1' })
add('hostToWorker', 'flushvcp', { type: 'flushvcp' })
add('hostToWorker', 'settings', { type: 'settings', settings: { theme: 'default', updateInterval: 500, monitorFeatures: { GSM7707: { '0x12': true } } } })
add('hostToWorker', 'ddcBrightnessVCPs', { type: 'ddcBrightnessVCPs', ddcBrightnessVCPs: { GSM7707: 0x13, DELA0B8: 0x6B } })
add('hostToWorker', 'localization', { type: 'localization', localization: { GENERIC_DISPLAY_SINGLE: 'Display' } })
add('hostToWorker', 'wmi-bridge-ok', { type: 'wmi-bridge-ok', value: true })
add('hostToWorker', 'getReport', { type: 'getReport' })

// Worker → host (src/Monitors.js)
add('workerToHost', 'ready', { type: 'ready' })
add('workerToHost', 'ddcciModeTestResult', { type: 'ddcciModeTestResult', value: true })
add('workerToHost', 'refreshMonitors', { type: 'refreshMonitors', monitors: monitorsMap, generation: 7, canEnrichCapabilities: !!(true && true) })
add('workerToHost', 'refreshMonitors without generation', { type: 'refreshMonitors', monitors: {}, generation: undefined, canEnrichCapabilities: false })
add('workerToHost', 'knownBrightness', {
    type: 'knownBrightness',
    brightness: {
        [ddc.id]: { brightness: 42, brightnessRaw: 42, brightnessMax: 100, gammaBrightness: undefined, sdrLevel: 40, hdr: 'supported', features: { '0x12': [70, 100] } },
        [wmi.id]: { brightness: 37.5, brightnessRaw: 75, brightnessMax: undefined, gammaBrightness: 100, sdrLevel: 30, hdr: 'active' }
    },
    unreadable: ['\\\\?\\DISPLAY#DELA0B8#5&7a9822e&1&UID4641'],
    requestId: '1764000000000-0.25'
})
add('workerToHost', 'monitorsEnriched', { type: 'monitorsEnriched', monitors: { [ddc.key]: ddc }, generation: 7, failed: false })
add('workerToHost', 'monitorsEnriched failed', { type: 'monitorsEnriched', monitors: false, generation: 7, failed: true })
for (const [code, value] of [[0x10, [42, 100]], [0x60, [15, [15, 17, 18]]], [0xD6, false], [0x60, []]]) {
    const monitor = ddc.hwid.join('#')
    add('workerToHost', `getVCP legacy 0x${code.toString(16)}`, { type: `getVCP::${monitor}::${code}`, monitor, code, value })
}
add('workerToHost', 'getVCP with request id', { type: 'getVCP', monitor: ddc.hwid.join('#'), code: 18, value: [70, 100], requestId: 'r1' })
add('workerToHost', 'getReport', { type: 'getReport', report: { lastDDCCIList: [], lastWMI: {}, settings: {}, unstableDDC: {}, ddcSafetyFallback: false } })

// Pipe and UDP (src/electron.js:6368). The bundled client nests its
// arguments in `data` (src/Utils.js:38).
add('command', 'list from Utils.pipeSendCommand', { type: 'list', data: false, key: 'b8f0c7a4' })
add('command', 'list bare', { type: 'list' })
for (const property of ['brightness', 'maxbrightness', 'rawbrightness', 'brightnesstype', 'id', 'key', 'name', 'hwid', 'type',
    'connector', 'serial', 'order', 'contrast', 'maxcontrast', 'powerstate', 'maxpowerstate', 'volume', 'maxvolume']) {
    add('command', `get ${property}`, { type: 'get', monitor: 'UID4355', property, key: 'k' })
}
add('command', 'get vcp', { type: 'get', monitor: 'uid4355', property: 'vcp', code: '0x12' })
add('command', 'get vcp numeric code', { type: 'get', monitor: 'uid4355', property: 'vcp', code: 18 })
add('command', 'set brightness offset', { type: 'set', monitor: 'UID4355', vcp: 'brightness', value: -10, mode: 'offset', key: 'k' })
add('command', 'set all', { type: 'set', monitor: 'all', vcp: 'brightness', value: '50' })
add('command', 'setvcp numeric code', { type: 'setvcp', monitor: 'UID4355', vcp: 0xD6, value: 5 })
add('command', 'setvcp string code', { type: 'setvcp', monitor: 'UID4355', vcp: '0x12', value: '80' })
add('command', 'checktime', { type: 'checktime', key: 'k' })
add('command', 'refresh', { type: 'refresh' })

// UI channels: { channel, data } as the WebView2 bridge will carry them.
const page = (channel, data) => add('pageToHost', channel, data === undefined ? { channel } : { channel, data })
const host = (channel, data) => add('hostToPage', channel, data === undefined ? { channel } : { channel, data })

const latestVersion = {
    releaseURL: 'https://github.com/xanderfrangos/twinkle-tray/releases/tag/v1.18.0',
    version: 'v1.18.0',
    downloadURL: 'https://github.com/xanderfrangos/twinkle-tray/releases/download/v1.18.0/Twinkle.Tray.v1.18.0.exe',
    filesize: 98765432, changelog: '## Changes', show: true, error: false
}

// Page → host, with payloads as src/*-preload.js and src/components send them
page('request-localization')
page('send-settings', { newSettings: { theme: 'dark', hotkeys: [] }, sendUpdate: true })
page('request-ddc-safety-status')
page('retry-ddc-validation')
page('request-settings')
page('reset-settings')
page('open-settings-file')
page('request-colors')
page('update-brightness', { index: ddc.id, level: 55 })
page('request-monitors')
page('full-refresh', true)
page('full-refresh')
page('flush-vcp-cache')
page('get-sliders-locked')
page('open-settings')
page('log', 'Panel loaded')
page('log', { some: 'object' })
page('pause-updates')
page('open-url', 'privacy-policy')
page('get-update', latestVersion)
page('panel-height', 312)
page('panel-hidden')
page('blur-panel')
page('show-acrylic')
page('apply-last-known-monitors')
page('sleep-displays')
page('sleep-display', ddc.hwid.join('#'))
page('set-volume', { monitor: ddc.id, value: 19661 })
page('set-vcp', { monitor: ddc.id, code: parseInt('0x12'), value: 70, raw: true })
page('set-vcp', { monitor: ddc.id, code: 0xD6, value: 4, raw: false })
page('set-sdr-brightness', { monitor: wmi.id, value: 40 })
page('set-gamma-brightness', { monitor: ddc.id, value: 80 })
page('get-window-history')
page('save-report')
page('close-intro')
page('set-native-hotkey-recording', true)
page('sendSettingsWindowPos')
page('windowMinimize')
page('windowToggleMaximize')
page('windowClose')
page('check-for-updates')
page('ignore-update', 'v1.18.0')
page('clear-update', 'v1.18.0')
page('get-coordinates')
page('mica-wallpaper-data', 'data:image/jpeg;base64,/9j/4AAQ')
page('mica-wallpaper-same')
page('get-mica-wallpaper')

// Host → page (src/electron.js, src/light-sensor)
host('monitors-updated', monitorsMap)
host('settings-updated', { theme: 'default', order: [ddc.id] })
host('localization-updated', { detected: 'en', default: { LANGUAGE: 'English' }, desired: {}, all: [], languages: [{ id: 'en', name: 'English' }] })
host('theme-settings', { AppsUseLightTheme: 0, EnableTransparency: 1, SystemUsesLightTheme: 0, ColorPrevalence: 0, UseAcrylic: false })
host('theme-settings', { AppsUseLightTheme: 1, ColorPrevalence: false, UseAcrylic: true })
host('theme-settings', false)
host('update-colors', { accent: '#0078d7', lighter: '#b3d7f3', light: '#1a8cff', medium: '#0081f5', mediumDark: '#004f99', dark: '#00427f', transparent: 'rgb(0, 66, 127)', accentLight1: '#ff4cc2ff' })
host('latest-version', latestVersion)
host('latest-version', false)
host('updateProgress', Math.floor((12345 / 98765) * 100))
host('sliders-locked', true)
host('ddc-safety-status', { time: 1764000000000, stage: 'capabilities', monitor: ddc.hwid.join('#') })
host('ddc-safety-status', false)
host('display-mode', 'overlay')
host('panel-position', [1520, 640])
host('taskbar', { position: 'BOTTOM', gap: 48 })
host('request-height')
host('tray-clicked')
host('panelBlur')
host('panel-unsleep')
host('playPanelAnimation')
host('closePanelAnimation')
host('set-acrylic-show')
host('mica-wallpaper', { path: 'file://C:/Users/me/AppData/Roaming/twinkle-tray/mica.jpg?1764000000000', size: { width: 2560, height: 1392 } })
host('mica-wallpaper', { path: 'data:image/gif;base64,R0lGODlhAQABAAD/ACwAAAAAAQABAAACADs%3D', size: { width: 1280, height: 720, scale: 1 } })
host('mica-wallpaper-create', { path: 'file://C:/Windows/Web/Wallpaper/Windows/img0.jpg?1764000000000', size: { width: 2560, height: 1392 } })
host('window-history', [{ app: 'Code.exe', path: 'C:\\Program Files\\Microsoft VS Code\\Code.exe' }])
host('native-brightness-key', 'BrightnessUp')
host('settingsWindowMove', [200, 120])
host('light-sensor--windows', { sensorsAvailable: [], sensorCount: 0, currentLux: null })
host('light-sensor--yocto', { hubConnected: false, sensorConnected: false, lux: 120.5 })
host('force-refresh-monitors')

write('protocol-messages', 'src/electron.js, src/Monitors.js, src/*-preload.js', cases)

// Channel names as the sources use them, so the Rust lists can be checked.
const unique = list => [...new Set(list)]
const matches = (text, re) => [...text.matchAll(re)].map(m => m[1])
const electron = read('src/electron.js')
const pageToHost = unique(matches(electron, /ipcMain\.(?:on|handle|once)\(\s*['"]([^'"]+)['"]/g))
const preloads = ['src/panel-preload.js', 'src/settings-preload.js', 'src/intro-preload.js', 'src/settings.js']
const lightSensors = ['src/light-sensor/sensors/windows-ambient-light-sensor.js', 'src/light-sensor/sensors/yocto-light-sensor.js']
const hostToPage = unique([
    ...matches(electron, /(?:sendToAllWindows|webContents\.send)\(\s*['"]([^'"]+)['"]/g),
    ...lightSensors.flatMap(f => matches(read(f), /sendToAllWindows\(\s*['"]([^'"]+)['"]/g)),
    // Listened for by a page, sent by nobody (force-refresh-monitors)
    ...preloads.flatMap(f => matches(read(f), /ipc\.on\(\s*['"]([^'"]+)['"]/g))
])
write('protocol-channels', 'src/electron.js, src/*-preload.js, src/light-sensor', [
    { direction: 'pageToHost', channels: pageToHost.sort() },
    { direction: 'hostToPage', channels: hostToPage.sort() }
])
