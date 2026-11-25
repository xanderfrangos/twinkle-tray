// settings.json loading: runs the real defaultSettings and readSettings from
// src/electron.js over sample files from each era and records the file the
// old app would write afterwards (processSettings stamps the version first).
const path = require('node:path')
const { root, load, extract, write } = require('./load.cjs')

const lightSensorDefaults = load('src/light-sensor/light-sensor.js', ['defaultSettings']).defaultSettings

function run({ text, appVersion, appBuild, isDev, isReallyWin11 }) {
    let uuids = 0
    const log = []
    const context = {
        isDev, appVersion, appBuild, isReallyWin11,
        appVersionTag: appVersion.split('-')[1],
        uuid: () => `uuid-${++uuids}`,
        defaultLightSensorSettings: JSON.parse(JSON.stringify(lightSensorDefaults)),
        settingsPath: 'settings.json',
        fs: {
            existsSync: () => text !== null,
            readFileSync: () => Buffer.from(text, 'utf8'),
            writeFileSync: () => { log.push('wrote {}') },
        },
        app: { commandLine: { hasSwitch: () => false }, getVersion: () => appVersion },
        Utils: require(path.join(root, 'src/Utils')),
        reopenAppWithConsole: () => log.push('relaunch with console'),
        lastKnownDisplays: 'unchanged',
        processSettings: () => {},
        console: { log: () => {}, error: () => {} },
        debug: { error: () => log.push('read error') },
        JSON, Object, Set, Array,
    }
    load('src/electron.js', ['defaultSettings', 'settings', 'normalizeMonitorOrder', 'readSettings'], context)
    context.readSettings(false)
    // processSettings stamps the version before the first save
    context.settings.settingsVer = 'v' + appVersion
    context.settings.settingsBuild = appBuild
    return {
        output: JSON.stringify(context.settings, null, '\t'),
        showConsole: log.includes('relaunch with console'),
        resetKnownDisplays: context.lastKnownDisplays !== 'unchanged',
        fileMissing: log.includes('wrote {}'),
        readError: log.includes('read error'),
    }
}

const file = obj => JSON.stringify(obj, null, '\t')
const pre115Hotkeys = {
    0: { accelerator: 'Ctrl+Alt+Up', monitor: 'all', direction: 1 },
    1: { accelerator: 'Ctrl+Alt+Down', monitor: '\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355', direction: -1 },
    2: { accelerator: 'Ctrl+Alt+O', monitor: 'turn_off_displays' },
    3: { monitor: 'all', direction: '1' },
}

const samples = [
    { name: 'no file', text: null },
    { name: 'empty object', text: '{}' },
    { name: 'invalid JSON', text: '{ "theme": "dark", ' },
    { name: 'not an object', text: '5' },
    {
        name: 'v1.14 era', text: file({
            settingsVer: 'v1.14.4', theme: 'dark', updateInterval: 999, hotkeyPercent: 10,
            adjustmentTimes: [
                { hour: '7', minute: 5, am: 'AM', brightness: 60, monitors: { GSM7707: 40 } },
                { hour: '12', minute: 30, am: 'PM', brightness: 0, monitors: {} },
                { hour: '12', minute: '0', am: 'am' },
                { hour: '9', minute: 45, am: 'pm', brightness: 20 },
            ],
            detectIdleTime: 125, hotkeys: pre115Hotkeys,
            monitorFeatures: { GSM7707: { contrast: true, volume: false, powerState: true, other: true } },
            disableOverlay: true, order: [{ id: 'b', order: 1 }, { id: 'a', order: 0 }, { id: 'b', order: 2 }],
            hdrDisplays: { GSM7707: true }, someOldKey: { kept: [1, 2.5, 'x'] }, remaps: { 'Display 1': { min: 10, max: 90 } },
        }),
    },
    {
        name: 'v1.14 era, adjustment time without am/pm', text: file({
            settingsVer: 'v1.14.0', adjustmentTimes: [{ hour: '7', minute: 5, am: 'AM' }, { hour: '8', minute: 0 }],
            detectIdleTime: '0', hotkeys: {},
        }),
    },
    {
        name: 'v1.15 era', text: file({
            settingsVer: 'v1.15.3', settingsBuild: 'old', hotkeyPercent: '5',
            adjustmentTimes: [{ brightness: 80, monitors: {}, time: '08:00' }, { brightness: 20, monitors: { GSM7707: 10 }, time: '21:30' }],
            hotkeys: pre115Hotkeys, monitorFeatures: { GSM7707: { contrast: true }, DELA0B8: {} },
            disableOverlay: false, detectIdleTimeEnabled: true,
        }),
    },
    {
        name: 'v1.16 era', text: file({
            settingsVer: 'v1.16.7',
            hotkeys: [{ accelerator: 'Control+Alt+Up', id: 'k1', actions: [{ type: 'offset', target: 'brightness', monitors: {}, allMonitors: true, value: '10', values: [0] }] }],
            adjustmentTimes: [{ brightness: 80, monitors: {}, time: '08:00', useSunCalc: true, sunCalc: 'sunrise', offset: -30 }],
            hdrDisplays: { GSM7707: true }, order: [{ id: 'x', order: '2' }, { id: 'y', order: '10' }, { order: 1 }],
            monitorFeatures: { GSM7707: { '0x12': true, '0x62': true } },
        }),
    },
    { name: 'v1.17.0-beta1', text: file({ settingsVer: 'v1.17.0-beta1', hdrDisplays: { GSM7707: true }, theme: 'light' }) },
    {
        name: 'v1.17 era', text: file({
            settingsVer: 'v1.17.2', hdrDisplays: { GSM7707: true }, autoDisabledWMI: true, disableWMI: true,
            rawSettings: { anything: true }, profiles: [{ name: 'Game', uuid: 'p1' }, { name: 'Movie' }, { name: 'Blank', uuid: '' }],
            linkedLevelsActive: true, useTaskbarRegistry: true,
        }),
    },
    {
        name: 'v1.18 era', text: file({
            isDev: true, settingsVer: 'v1.18.0-beta1', settingsBuild: 'x', userClosedIntro: true, theme: 'default', icon: 'mdl2',
            updateInterval: 500, openAtLogin: true, killWhenIdle: true, remaps: { GBT2729: { min: 0, max: 100, calibration: [{ input: 20, output: 30 }] } },
            hotkeys: [{ accelerator: 'Control+num9', actions: [{ type: 'offset', target: 'brightness', monitors: {}, allMonitors: true, value: '5', values: [0], id: 'a1' }], id: 'h1', active: true }],
            order: ['\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355', '\\\\?\\DISPLAY#GBT2729#5&7a9822e&1&UID4353'],
            monitorFeaturesSettings: { GBT2729: { '0x62': { icon: 'e897', iconType: 'windows', iconText: '', iconPath: '', min: 0, max: 100, maxVisual: 100, linked: false, maxRawValue: 100 } } },
            extendMinimumBreakpoints: { GBT2729: '30' }, showConsole: true, autoDisabledWMI: true, disableWMI: false,
            futureKey: { nested: { deeper: [true, null, 1.5] } }, udpPort: 9999, lightSensor: { enabled: true, active: 'windows', sensors: {}, monitorSettings: { GBT2729: { minLux: 1 } }, newField: 1 },
            profiles: [], udpKey: 'kkk', uuid: 'uuu', dismissedUpdate: false,
        }),
    },
    { name: 'v1.18 era in dev mode without a build id', text: file({ settingsVer: 'v1.18.0', showConsole: true }), isDev: true, appBuild: undefined },
    { name: 'no version', text: file({ hotkeys: pre115Hotkeys, hdrDisplays: { A: true } }) },
    { name: 'unreadable version', text: file({ settingsVer: 'v1.2', hotkeys: pre115Hotkeys, hdrDisplays: { A: true } }) },
    { name: 'downgrade to v1.15', text: file({ settingsVer: 'v1.16.2', hotkeys: [{ id: 'new' }], hotkeysPre1160: pre115Hotkeys }), appVersion: '1.15.0' },
    { name: 'downgrade without a saved list', text: file({ settingsVer: 'v1.16.2', hotkeys: [{ id: 'new' }] }), appVersion: '1.15.0', appBuild: undefined },
    {
        name: 'odd shapes before v1.16', text: file({
            settingsVer: 'v1.15.0', adjustmentTimes: null, hotkeys: 'ab', order: 'abc', profiles: ['x', { uuid: 'kept' }],
            monitorFeatures: { A: 'contrast', B: null }, disableOverlay: 'yes',
        }),
    },
    { name: 'object adjustment times before v1.16', text: file({ settingsVer: 'v1.15.9', adjustmentTimes: { a: 1 }, hotkeys: [null] }) },
    { name: 'Windows 10, beta tag absent', text: '{}', appVersion: '1.18.0', isReallyWin11: false },
    { name: 'float numbers', text: '{"updateInterval": 500.0, "hotkeyPercent": 2.50, "adjustmentTimeLatitude": -33.8688, "names": {"A": 1e2}}' },
]

const cases = samples.map(s => {
    const input = { appVersion: '1.18.0-beta2', appBuild: 'abc1234', isDev: false, isReallyWin11: true, ...s }
    const r = run(input)
    return {
        name: s.name,
        appVersion: input.appVersion, appBuild: input.appBuild ?? null, isDev: input.isDev, isReallyWin11: input.isReallyWin11,
        text: s.text, ...r,
    }
})
write('settings-load', 'src/electron.js readSettings + defaultSettings', cases)
