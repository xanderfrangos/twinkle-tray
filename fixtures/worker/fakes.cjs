// Scripted stand-ins for the hardware modules, driven by a scenario object.
// They return the same shapes as the real modules (src/modules/*), so the
// worker can be recorded in situations this machine can't produce: a laptop
// panel, HDR on, failing monitors, hot-plug.
//
// Scenario shape (every part optional):
// {
//   ddcci: {
//     nullHandleOnFirstRefresh: false,
//     monitors: [{
//       deviceKey, name, fullName, physicalName,   // deviceID is deviceKey + the GUID
//       ddcci: true,                // answers DDC/CI
//       highLevel: { brightness: [cur, max, min], contrast: [cur, max, min] } | null,
//       capabilities: "<capabilities string>" | null,
//       capabilitiesFails: false,   // reading the string fails
//       vcp: { "0x10": [cur, max] | { win32Code } | [step, step, ...] }
//     }]
//   },
//   displayConfig: [ <extractDisplayConfig entries> ],
//   wmi: { monitors: {...} | null, brightness: { InstanceName, Brightness } | null },
//   hdr: [ { name, path, nits, hdrSupported, hdrEnabled, hdrActive, bits } ],
//   gamma: { "<path>": level }
// }
"use strict"
const path = require("node:path")
const { load } = require("../gen/load.cjs")

const GUID = "#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}"
const TRANSIENT = [0xC0262582, 0xC0262583, 0xC0262585, 0xC0262589, 0xC026258A, 0xC026258B]
const MESSAGES = {
    0xC0262582: "An error occurred while transmitting data to the device on the I2C bus.",
    0xC0262583: "An error occurred while receiving data from the device on the I2C bus.",
    0xC0262584: "The monitor does not support the specified VCP code.",
}

// The real parser, loaded from index.js without loading the native addon
const { parseCapabilitiesString } = load("src/modules/node-ddcci/index.js", ["parseCapabilitiesString"])

const copy = v => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)))
const vcpStr = code => `0x${parseInt(code).toString(16).toUpperCase()}`

function ddcError(message, code) {
    const e = new Error(`${message}\n${MESSAGES[code] || ""}`)
    e.win32Code = code
    return e
}

function create(initial) {
    const scenario = copy(initial)

    // ---- node-ddcci: the native addon's state and index.js on top ---------
    const native = {
        refreshes: 0,
        physical: new Map(),   // fullName -> entry (std::map, sorted)
        handles: new Set(),    // device keys
        capabilities: {},      // device key -> string
    }
    const byKey = key => (scenario.ddcci?.monitors || []).find(m => m.deviceKey === key)

    // One VCP read with the native retry: transient errors are tried 3 times
    function readStep(monitor, code) {
        const entry = monitor.vcp?.[vcpStr(code)]
        if (entry === undefined) return { error: 0xC0262584 }
        if (Array.isArray(entry) && entry.length && (Array.isArray(entry[0]) || typeof entry[0] === "object")) {
            const step = entry.length > 1 ? entry.shift() : entry[0]
            return Array.isArray(step) ? { value: step } : { error: step.win32Code }
        }
        return Array.isArray(entry) ? { value: entry } : { error: entry.win32Code }
    }
    function getVCPWithRetry(monitor, code) {
        let last
        for (let attempt = 1; attempt <= 3; attempt++) {
            last = readStep(monitor, code)
            if (last.value) return last.value.slice(0, 2)
            if (!TRANSIENT.includes(last.error)) break
        }
        throw ddcError("Failed to get VCP code value", last.error)
    }
    function setVCPValue(monitor, code, value) {
        const key = vcpStr(code)
        const entry = monitor.vcp?.[key]
        if (entry === undefined || (!Array.isArray(entry) && entry.win32Code)) throw ddcError("Failed to set VCP code value", entry?.win32Code || 0xC0262584)
        const target = Array.isArray(entry[0]) ? entry[entry.length - 1] : entry
        if (Array.isArray(target)) target[0] = value
    }

    function refresh(method, usePrevious, checkHighLevel, excluded = []) {
        native.refreshes++
        const previous = native.physical
        const physical = new Map()
        const handles = new Set()
        for (const m of scenario.ddcci?.monitors || []) {
            const blocked = excluded.some(k => k && m.deviceKey.indexOf(k) >= 0)
            const entry = {
                ddcciSupported: false,
                hlBrightnessSupported: false,
                hlContrastSupported: false,
                handleIsValid: !(scenario.ddcci.nullHandleOnFirstRefresh && native.refreshes === 1),
                name: m.name,
                fullName: m.fullName,
                physicalName: m.physicalName || m.fullName,
                result: "",
                deviceKey: m.deviceKey,
                deviceID: m.deviceKey + GUID,
            }
            const old = previous.get(m.fullName)
            if (blocked) {
                entry.result = "blocked"
            } else {
                let reused = false
                if (usePrevious && old && old.ddcciSupported && old.result !== "invalid") {
                    entry.result = old.result
                    entry.ddcciSupported = true
                    entry.hlBrightnessSupported = old.hlBrightnessSupported
                    entry.hlContrastSupported = old.hlContrastSupported
                    reused = true
                }
                if (!reused || !(entry.hlBrightnessSupported || entry.hlContrastSupported)) {
                    if (checkHighLevel) {
                        entry.hlBrightnessSupported = !!m.highLevel?.brightness
                        entry.hlContrastSupported = !!m.highLevel?.contrast
                    }
                }
                if (!entry.ddcciSupported) {
                    let result = "invalid"
                    if (native.capabilities[m.deviceKey]) {
                        result = native.capabilities[m.deviceKey]
                    } else if (m.ddcci && method !== "legacy") {
                        result = "ok"
                        if (method === "accurate" && m.capabilities && !m.capabilitiesFails) {
                            result = m.capabilities
                            native.capabilities[m.deviceKey] = result
                        }
                    }
                    entry.result = result
                    entry.ddcciSupported = result !== "invalid"
                }
            }
            if (handles.has(m.deviceKey)) continue
            handles.add(m.deviceKey)
            if (!physical.has(entry.fullName)) physical.set(entry.fullName, entry)
        }
        native.physical = new Map([...physical.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
        native.handles = handles
    }
    function requireHandle(key) {
        if (!native.handles.has(key) || !byKey(key)) throw new Error("Monitor not found")
        return byKey(key)
    }
    function findPhysical(key) {
        for (const [full, m] of native.physical) {
            if (full === key || m.name === key || m.fullName === key || m.physicalName === key || m.deviceKey === key || m.deviceID === key) return m
        }
        return null
    }

    const ddcci = {
        backend: "cpp",
        backendFallbackReason: null,
        _parseCapabilitiesString: parseCapabilitiesString,
        _setLogLevel() {},
        _clearDisplayCache() {
            native.physical = new Map()
            native.capabilities = {}
        },
        _refresh(method = "accurate", usePrevious = true, checkHighLevel = true, excluded = []) {
            refresh(method, usePrevious, checkHighLevel, excluded)
        },
        getAllMonitors(method = "accurate", usePrevious = true, checkHighLevel = true, excluded = []) {
            refresh(method, usePrevious, checkHighLevel, excluded)
            return [...native.physical.values()].map(e => {
                const m = copy(e)
                if (m.result && m.result !== "ok" && m.result !== "invalid" && m.result !== "blocked") {
                    m.capabilities = parseCapabilitiesString(m.result)
                    m.capabilitiesRaw = m.result
                }
                delete m.result
                return m
            })
        },
        _getVCP(key, code) {
            return getVCPWithRetry(requireHandle(key), code)
        },
        _setVCP(key, code, value) {
            setVCPValue(requireHandle(key), code, value | 0)
        },
        _getHighLevelBrightness(key) {
            const m = requireHandle(key)
            if (!m.highLevel?.brightness) throw ddcError("Failed to get high level brightness", 0xC0262584)
            return m.highLevel.brightness.slice()
        },
        _setHighLevelBrightness(key, value) {
            const m = requireHandle(key)
            if (!m.highLevel?.brightness) throw ddcError("Failed to set high level brightness", 0xC0262584)
            m.highLevel.brightness[0] = value | 0
        },
        getCapabilitiesRaw(key) {
            const entry = findPhysical(key)
            const cacheKey = entry?.deviceKey || key
            if (native.capabilities[cacheKey]) {
                if (entry) { entry.result = native.capabilities[cacheKey]; entry.ddcciSupported = true }
                return native.capabilities[cacheKey]
            }
            const m = requireHandle(cacheKey)
            if (!m.ddcci || !m.capabilities || m.capabilitiesFails) throw new Error("Monitor not responding.")
            native.capabilities[cacheKey] = m.capabilities
            if (entry) { entry.result = m.capabilities; entry.ddcciSupported = true }
            return m.capabilities
        },
        getMonitorInputs(key, currentInput) {
            const entry = findPhysical(key)
            if (!entry) throw new Error(`Monitor not found. Search key: ${key}`)
            const start = entry.result.indexOf("60(")
            if (start < 0) return []
            const end = entry.result.indexOf(")", start)
            if (end < 0) return []
            const codes = entry.result.slice(start + 3, end).split(" ").filter(Boolean).map(c => parseInt(c, 16) || 0)
            if (!codes.length) return []
            let current = 0
            if (typeof currentInput === "number") current = currentInput >>> 0
            else {
                const step = readStep(byKey(entry.deviceKey), 0x60)
                if (step.value) current = step.value[0]
            }
            return [current, codes]
        },
    }

    // ---- the other modules ---------------------------------------------------
    const modules = {
        "@hensm/ddcci": ddcci,
        "win32-displayconfig": {
            async extractDisplayConfig() {
                return copy(scenario.displayConfig || [])
            },
        },
        "wmi-bridge": {
            async getMonitors() {
                return scenario.wmi?.monitors ? copy(scenario.wmi.monitors) : { failed: true }
            },
            async getBrightness() {
                return scenario.wmi?.brightness ? copy(scenario.wmi.brightness) : { failed: true, unsupported: true }
            },
            async setBrightness(level) {
                if (!scenario.wmi?.brightness || !Number.isInteger(level) || level < 0 || level > 100) return false
                scenario.wmi.brightness.Brightness = level
                return true
            },
        },
        "windows-hdr": {
            getDisplays() {
                return copy(scenario.hdr || [])
            },
            setSDRBrightness(id, nits) {
                const display = (scenario.hdr || []).find(d => d.path === id)
                if (!display || !display.hdrActive) return false
                display.nits = Math.ceil(Math.trunc(nits) / 4) * 4
                return true
            },
        },
        "tt-windows-utils": {
            DisplayBrightness: {
                getBrightness(p) {
                    if (typeof p !== "string") return -1
                    const level = scenario.gamma?.[p.replace(/\\Monitor\d+$/, "")] ?? scenario.gamma?.[p]
                    return level === undefined ? -1 : level
                },
                setBrightness(p, level) {
                    if (typeof p !== "string" || typeof level !== "number" || !Number.isInteger(level) || level < 0 || level > 100) return false
                    const display = p.replace(/\\Monitor\d+$/, "")
                    if (scenario.gamma?.[display] === undefined && scenario.gamma?.[p] === undefined) return false
                    scenario.gamma[scenario.gamma[display] !== undefined ? display : p] = Math.max(20, level)
                    return true
                },
            },
        },
        "studio-display-control": { getDisplays: () => [] },
        "usb": {
            getDeviceList: () => [],
            Device: { prototype: { controlTransfer() {}, getStringDescriptor() {} } },
            Interface: { prototype: { release() {} } },
        },
    }

    // Shallow merge per top-level part; `ddcci.monitors` and the arrays are replaced
    function update(patch) {
        for (const [k, v] of Object.entries(patch || {})) {
            if (k === "ddcci") scenario.ddcci = Object.assign(scenario.ddcci || {}, copy(v))
            else scenario[k] = copy(v)
        }
    }

    return { modules, update }
}

module.exports = { create, GUID }
