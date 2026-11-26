// The recorded sessions. `real: true` ones talk to the monitors on the
// recording machine; the others run against fakes.cjs and can be re-recorded
// anywhere with identical results.
"use strict"
const fs = require("node:fs")
const path = require("node:path")
const { GUID } = require("./fakes.cjs")

const localization = { type: "localization", localization: { GENERIC_DISPLAY_SINGLE: "Display" } }

// ---- Real hardware -------------------------------------------------------------

// The user's settings file as a realistic template, with private values removed
function realSettings(overrides = {}) {
    const file = path.join(process.env.APPDATA || "", "twinkle-tray", "settings.json")
    const settings = JSON.parse(fs.readFileSync(file, "utf8"))
    for (const key of ["uuid", "udpKey"]) if (key in settings) settings[key] = "scrubbed"
    return { ...settings, preferredDDCCIMethod: "accurate", getDDCBrightnessUpdates: false, disableDDCDisplays: {},
        userDDCBrightnessVCPs: {}, disableHighLevel: false, disableHDR: false, disableWin32: false, disableWMI: false,
        useSoftwareBrightnessFallback: false, hideClosedLid: false, ...overrides }
}

const GBT = "\\\\?\\DISPLAY#GBT2729#5&7a9822e&1&UID4353"
const GSM = "\\\\?\\DISPLAY#GSM7707#5&7a9822e&1&UID4355"
const DEL = "\\\\?\\DISPLAY#DELA0B8#5&7a9822e&1&UID4641"

async function startup(s, settings) {
    await s.send({ type: "settings", settings })
    await s.send({ type: "ddcBrightnessVCPs", ddcBrightnessVCPs: {} })
    await s.send({ type: "wmi-bridge-ok", value: true })
    await s.send(localization)
}

const real = [
    {
        name: "real-startup-accurate",
        description: "Startup with Accurate detection: full refresh, capabilities enrichment, a brightness read with the shown features, one VCP read and the diagnostics report.",
        source: "real hardware (3 DDC/CI monitors)",
        real: true,
        async run(s) {
            await startup(s, realSettings())
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            await s.send({ type: "enrichMonitorCapabilities", generation: 1 }, "monitorsEnriched")
            await s.send({ type: "readKnownBrightness", requestId: "r1", readDDC: true, includeFeatures: "shown" }, "knownBrightness")
            await s.send({ type: "getVCP", monitor: GBT, code: 0x10 }, "getVCP::")
            await s.send({ type: "getReport" }, "getReport")
        },
    },
    {
        name: "real-fast-and-no-validation",
        description: "Fast detection, quick refreshes with and without reading DDC/CI brightness, then No validation and a brightness read without features.",
        source: "real hardware (3 DDC/CI monitors)",
        real: true,
        async run(s) {
            await startup(s, realSettings({ preferredDDCCIMethod: "fast" }))
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            await s.send({ type: "settings", settings: realSettings({ preferredDDCCIMethod: "fast", getDDCBrightnessUpdates: true }) })
            await s.send({ type: "refreshMonitors", fullRefresh: false, generation: 2 }, "refreshMonitors")
            await s.send({ type: "settings", settings: realSettings({ preferredDDCCIMethod: "fast", getDDCBrightnessUpdates: false }) })
            await s.send({ type: "refreshMonitors", fullRefresh: false, generation: 3 }, "refreshMonitors")
            await s.send({ type: "settings", settings: realSettings({ preferredDDCCIMethod: "no-validation" }) })
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 4 }, "refreshMonitors")
            await s.send({ type: "readKnownBrightness", requestId: "r2", readDDC: true, includeFeatures: false }, "knownBrightness")
        },
    },
    {
        name: "real-writes",
        description: "Brightness and contrast on one monitor moved up by one and back, then the VCP cache flushed and a refresh.",
        source: "real hardware (3 DDC/CI monitors)",
        real: true,
        async run(s) {
            await startup(s, realSettings({ preferredDDCCIMethod: "fast" }))
            const { monitors } = await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            const monitor = Object.values(monitors).find(m => m.hwid?.[1] === "GBT2729")
            const brightness = monitor.brightnessRaw
            await s.send({ type: "brightness", brightness: brightness + 1, id: monitor.id })
            await s.send({ type: "brightness", brightness, id: monitor.id })
            const { value: contrast } = await s.send({ type: "getVCP", monitor: GBT, code: 0x12 }, "getVCP::")
            await s.send({ type: "vcp", monitor: GBT, code: 0x12, value: contrast[0] + 1 })
            await s.send({ type: "vcp", monitor: GBT, code: 0x12, value: contrast[0] })
            await s.send({ type: "flushvcp" })
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 2 }, "refreshMonitors")
        },
    },
    {
        name: "real-settings-changes",
        description: "Settings changes that affect detection, each followed by a full refresh: a blocked display, a brightness VCP override, extra features, then turning off high-level DDC/CI, HDR and Win32 detection.",
        source: "real hardware (3 DDC/CI monitors)",
        real: true,
        async run(s) {
            let settings = realSettings({ preferredDDCCIMethod: "fast", monitorFeatures: {} })
            await startup(s, settings)
            let generation = 1
            const refresh = () => s.send({ type: "refreshMonitors", fullRefresh: true, generation: generation++ }, "refreshMonitors")
            await refresh()
            const change = async overrides => {
                settings = { ...settings, ...overrides }
                await s.send({ type: "settings", settings })
            }
            await change({ disableDDCDisplays: { "5&7a9822e&1&UID4641": true } })
            await refresh()
            await change({ disableDDCDisplays: {}, userDDCBrightnessVCPs: { GBT2729: "10" } })
            await s.send({ type: "ddcBrightnessVCPs", ddcBrightnessVCPs: { GBT2729: 0x10 } })
            await refresh()
            await change({ monitorFeatures: { GSM7707: { "0x12": true, "0x62": true } } })
            await refresh()
            await s.send({ type: "readKnownBrightness", requestId: "r3", readDDC: true, includeFeatures: true }, "knownBrightness")
            await change({ disableHighLevel: true })
            await refresh()
            await change({ disableHDR: true })
            await refresh()
            await change({ disableWin32: true })
            await refresh()
        },
    },
]

// ---- Scripted fakes ------------------------------------------------------------------

// Settings with every key Monitors.js reads
function fakeSettings(overrides = {}) {
    return {
        order: [], remaps: {}, names: {}, monitorFeatures: {}, monitorFeaturesSettings: {}, userDDCBrightnessVCPs: {},
        disableDDCDisplays: {}, hideDisplays: {}, gammaAsMainSliderDisplays: {}, extendMinimumDisplays: {}, sdrAsMainSliderDisplays: {},
        preferredDDCCIMethod: "accurate", getDDCBrightnessUpdates: false, disableHighLevel: false, disableHDR: false,
        disableWin32: false, disableWMI: false, disableWMIC: false, disableAppleStudio: false, hideClosedLid: false,
        useSoftwareBrightnessFallback: false, checkVCPWaitMS: 20, ...overrides,
    }
}

const CAPS = "(prot(monitor)type(LCD)model(FAKE)cmds(01 02 03 07 0C E3 F3)vcp(02 04 05 08 10 12 14(05 08 0B) 16 18 1A 52 60(0F 11 12) 62 AC AE B2 B6 C6 C8 C9 D6(01 04) DF)mswhql(1)mccs_ver(2.1))"

// A monitor on GDI display `n`, with its matching display-config entry
function monitor(n, model, instance, extra = {}) {
    const deviceKey = `\\\\?\\DISPLAY#${model}#${instance}`
    return {
        ddcci: {
            deviceKey, name: `\\\\.\\DISPLAY${n}`, fullName: `\\\\.\\DISPLAY${n}\\Monitor0`, physicalName: `\\\\.\\DISPLAY${n}\\Monitor0`,
            ddcci: true, highLevel: { brightness: [40, 100, 0], contrast: [50, 100, 0] }, capabilities: CAPS,
            vcp: { "0x10": [40, 100], "0x12": [50, 100], "0x60": [15, 18], "0x62": [20, 100], "0xD6": [1, 5], "0x02": [2, 2] },
            ...extra.ddcci,
        },
        displayConfig: {
            displayName: extra.displayName ?? `Fake ${model}`,
            devicePath: deviceKey + GUID,
            sourceConfigId: { adapterId: { LowPart: 1000, HighPart: 0 }, id: n - 1 },
            targetConfigId: { adapterId: { LowPart: 1000, HighPart: 0 }, id: 4352 + n },
            inUse: true,
            outputTechnology: extra.outputTechnology || "displayport_external",
            rotation: 0,
            scaling: "identity",
            sourceMode: { width: 2560, height: 1440, pixelFormat: 32, position: { x: (n - 1) * 2560, y: 0 } },
        },
        hdr: { name: extra.displayName ?? `Fake ${model}`, path: deviceKey, nits: 80, hdrSupported: true, hdrEnabled: false, hdrActive: false, bits: 10, ...extra.hdr },
    }
}

function scenarioOf(monitors, rest = {}) {
    return {
        ddcci: { monitors: monitors.filter(m => m.ddcci).map(m => m.ddcci) },
        displayConfig: monitors.map(m => m.displayConfig),
        hdr: monitors.map(m => m.hdr),
        ...rest,
    }
}

async function fakeStartup(s, settings) {
    await s.send({ type: "settings", settings })
    await s.send({ type: "ddcBrightnessVCPs", ddcBrightnessVCPs: {} })
    await s.send({ type: "wmi-bridge-ok", value: true })
    await s.send(localization)
}

const A = monitor(1, "FAK0001", "4&1&0&UID1")
const B = monitor(2, "FAK0002", "4&1&0&UID2")
const C = monitor(3, "FAK0003", "4&1&0&UID3")

const laptopKey = "4&2b1&0&UID8388688"
const panel = monitor(1, "BOE0900", laptopKey, {
    outputTechnology: "displayport_embedded", displayName: "",
    ddcci: { ddcci: false, highLevel: null, capabilities: null, vcp: {} },
})
const external = monitor(2, "FAK0002", "4&1&0&UID2")
const wmiInstance = `DISPLAY\\BOE0900\\${laptopKey}_0`

const failing = monitor(1, "ERR0001", "4&1&0&UID11", {
    ddcci: { highLevel: null, vcp: { "0x10": { win32Code: 0xC0262584 }, "0x13": [70, 100], "0x12": { win32Code: 0xC0262584 }, "0x02": [2, 2] } },
})
const flaky = monitor(2, "ERR0002", "4&1&0&UID12", {
    ddcci: {
        capabilitiesFails: true,
        vcp: {
            "0x10": [{ win32Code: 0xC0262582 }, [35, 100], { win32Code: 0xC0262582 }, { win32Code: 0xC0262582 }, { win32Code: 0xC0262582 }, [36, 100]],
            "0x12": [50, 100], "0x02": [2, 2],
        },
    },
})

const software = monitor(2, "SOF0001", "4&1&0&UID21", { ddcci: { ddcci: false, highLevel: null, capabilities: null, vcp: {} } })

const fake = [
    {
        name: "fake-laptop",
        description: "A laptop panel controlled through WMI next to a DDC/CI monitor. Brightness is set through WMI, then the lid closes with hideClosedLid on.",
        source: "scripted fake: laptop panel over WMI plus one DDC/CI monitor",
        scenario: scenarioOf([panel, external], {
            wmi: {
                monitors: { [wmiInstance]: { InstanceName: wmiInstance, UserFriendlyName: "" } },
                brightness: { InstanceName: wmiInstance, Brightness: 60 },
            },
        }),
        async run(s) {
            await fakeStartup(s, fakeSettings({ preferredDDCCIMethod: "fast" }))
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            await s.send({ type: "brightness", brightness: 55.4 })
            await s.send({ type: "readKnownBrightness", requestId: "r1", readDDC: true, includeFeatures: false }, "knownBrightness")
            await s.send({ type: "settings", settings: fakeSettings({ preferredDDCCIMethod: "fast", hideClosedLid: true }) })
            await s.patch({ displayConfig: [external.displayConfig], hdr: [external.hdr] })
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 2 }, "refreshMonitors")
            await s.send({ type: "refreshMonitors", fullRefresh: false, generation: 3 }, "refreshMonitors")
            await s.send({ type: "getReport" }, "getReport")
        },
    },
    {
        name: "fake-hdr",
        description: "One display with HDR on: its SDR brightness is set, then brightness is read back with HDR state.",
        source: "scripted fake: two DDC/CI monitors, one with HDR on",
        scenario: scenarioOf([A, monitor(2, "FAK0002", "4&1&0&UID2", { hdr: { hdrEnabled: true, hdrActive: true, nits: 200 } })]),
        async run(s) {
            await fakeStartup(s, fakeSettings({ preferredDDCCIMethod: "fast", sdrAsMainSliderDisplays: { "4&1&0&UID2": true } }))
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            await s.send({ type: "sdr", brightness: 50, id: "\\\\?\\DISPLAY#FAK0002#4&1&0&UID2" })
            await s.send({ type: "sdr", brightness: 30, id: "\\\\?\\DISPLAY#FAK0001#4&1&0&UID1" })
            await s.send({ type: "readKnownBrightness", requestId: "r1", readDDC: true, includeFeatures: "shown" }, "knownBrightness")
            await s.send({ type: "settings", settings: fakeSettings({ preferredDDCCIMethod: "fast", disableHDR: true }) })
            await s.send({ type: "sdr", brightness: 50, id: "\\\\?\\DISPLAY#FAK0002#4&1&0&UID2" })
            await s.send({ type: "refreshMonitors", fullRefresh: false, generation: 2 }, "refreshMonitors")
        },
    },
    {
        name: "fake-errors",
        description: "DDC/CI failures: a monitor without VCP 0x10 or high-level support, one whose reads fail transiently and whose capabilities can't be read, and a null handle on the first scan.",
        source: "scripted fake: two misbehaving DDC/CI monitors",
        scenario: { ...scenarioOf([failing, flaky]), ddcci: { nullHandleOnFirstRefresh: true, monitors: [failing.ddcci, flaky.ddcci] } },
        async run(s) {
            await fakeStartup(s, fakeSettings({ preferredDDCCIMethod: "accurate", monitorFeatures: { ERR0002: { "0x12": true } } }))
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            await s.send({ type: "enrichMonitorCapabilities", generation: 1 }, "monitorsEnriched")
            await s.send({ type: "readKnownBrightness", requestId: "r1", readDDC: true, includeFeatures: true }, "knownBrightness")
            await s.send({ type: "readKnownBrightness", requestId: "r2", readDDC: true, includeFeatures: false }, "knownBrightness")
            await s.send({ type: "getVCP", monitor: "\\\\?\\DISPLAY#ERR0001#4&1&0&UID11", code: 0x10 }, "getVCP::")
            await s.send({ type: "getVCP", monitor: "\\\\?\\DISPLAY#ERR0002#4&1&0&UID12", code: 0x60 }, "getVCP::")
            await s.send({ type: "vcp", monitor: "\\\\?\\DISPLAY#ERR0001#4&1&0&UID11", code: 0x12, value: 40 })
            await s.send({ type: "brightness", brightness: 75, id: "\\\\?\\DISPLAY#ERR0001#4&1&0&UID11" })
            await s.send({ type: "vcp", monitor: "\\\\?\\DISPLAY#NOPE0001#4&1&0&UID99", code: 0x10, value: 1 })
            await s.send({ type: "getReport" }, "getReport")
        },
    },
    {
        name: "fake-hot-plug",
        description: "Two monitors at startup; before the second full refresh one is unplugged and another plugged in.",
        source: "scripted fake: DDC/CI monitors changing between refreshes",
        scenario: scenarioOf([A, B]),
        async run(s) {
            await fakeStartup(s, fakeSettings({ preferredDDCCIMethod: "accurate" }))
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            await s.send({ type: "enrichMonitorCapabilities", generation: 1 }, "monitorsEnriched")
            await s.patch(scenarioOf([A, monitor(2, "FAK0003", "4&1&0&UID3")]))
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 2 }, "refreshMonitors")
            await s.send({ type: "enrichMonitorCapabilities", generation: 2 }, "monitorsEnriched")
            await s.send({ type: "readKnownBrightness", requestId: "r1", readDDC: true, includeFeatures: "shown" }, "knownBrightness")
            await s.send({ type: "brightness", brightness: 41, id: "\\\\?\\DISPLAY#FAK0002#4&1&0&UID2" })
            await s.send({ type: "refreshMonitors", fullRefresh: true, clearCache: true, generation: 3 }, "refreshMonitors")
        },
    },
    {
        name: "fake-crash-evidence",
        description: "A probe sentinel left by a crashed worker: Auto detection downgrades to Fast and skips capabilities for that monitor.",
        source: "scripted fake: two DDC/CI monitors and a leftover ddc-probe.lock",
        files: { "ddc-probe.lock": JSON.stringify({ stage: "capabilities", monitor: "\\\\?\\DISPLAY#FAK0001#4&1&0&UID1", time: 1700000000000 }) },
        scenario: scenarioOf([A, B]),
        async run(s) {
            await fakeStartup(s, fakeSettings({ preferredDDCCIMethod: "auto" }))
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            await s.send({ type: "enrichMonitorCapabilities", generation: 1 }, "monitorsEnriched")
            await s.send({ type: "settings", settings: fakeSettings({ preferredDDCCIMethod: "accurate" }) })
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 2 }, "refreshMonitors")
            await s.send({ type: "enrichMonitorCapabilities", generation: 2 }, "monitorsEnriched")
        },
    },
    {
        name: "fake-software-brightness",
        description: "A display without DDC/CI dimmed through its gamma ramp with the fallback on, a direct gamma level, then the fallback turned off, which restores the ramp.",
        source: "scripted fake: one DDC/CI monitor and one without DDC/CI",
        scenario: scenarioOf([A, software], { gamma: { "\\\\.\\DISPLAY2": 100, "\\\\.\\DISPLAY1": 100 } }),
        async run(s) {
            await fakeStartup(s, fakeSettings({ preferredDDCCIMethod: "fast", useSoftwareBrightnessFallback: true }))
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 1 }, "refreshMonitors")
            await s.send({ type: "brightness", brightness: 60, id: "\\\\?\\DISPLAY#SOF0001#4&1&0&UID21" })
            await s.send({ type: "brightness", brightness: 5, id: "\\\\?\\DISPLAY#SOF0001#4&1&0&UID21" })
            await s.send({ type: "gamma", brightness: 40, id: "\\\\?\\DISPLAY#FAK0001#4&1&0&UID1" })
            await s.send({ type: "readKnownBrightness", requestId: "r1", readDDC: true, includeFeatures: false }, "knownBrightness")
            await s.send({ type: "settings", settings: fakeSettings({ preferredDDCCIMethod: "fast", useSoftwareBrightnessFallback: false }) })
            await s.send({ type: "refreshMonitors", fullRefresh: true, generation: 2 }, "refreshMonitors")
        },
    },
]

module.exports = [...real, ...fake]
