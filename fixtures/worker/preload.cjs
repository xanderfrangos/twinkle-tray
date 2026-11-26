// Loaded into the monitor worker with `node --require` by record.cjs.
//
// Replaces the hardware modules Monitors.js requires with proxies that report
// every call (arguments and result) to the harness, in the order they happen.
// The proxies wrap either the real modules or, when TT_RECORD_SCENARIO names a
// scenario file, the scripted fakes in fakes.cjs.
"use strict"
const Module = require("node:module")
const fs = require("node:fs")

// The Rust port drops the WMIC fallback (plan 5.3), so every recording runs
// as if WMIC.exe were missing.
const realExistsSync = fs.existsSync
fs.existsSync = function (p) {
    if (typeof p === "string" && /\\wbem\\wmic\.exe$/i.test(p)) return false
    return realExistsSync.apply(this, arguments)
}

// JSON as process.send would carry it, with undefined and non-finite numbers
// tagged the way fixtures/gen/load.cjs does.
function clean(value, top = true) {
    if (value === undefined) return top ? { $js: "undefined" } : undefined
    if (typeof value === "number" && !Number.isFinite(value)) return { $js: String(value) }
    if (value === null || typeof value !== "object") return value
    if (Buffer.isBuffer(value)) return value.toJSON()
    if (Array.isArray(value)) return value.map(v => (v === undefined ? null : clean(v, false)))
    const out = {}
    for (const [k, v] of Object.entries(value)) {
        if (v === undefined || typeof v === "function") continue
        out[k] = clean(v, false)
    }
    return out
}

function report(call) {
    process.send({ type: "__record", call })
}

function errorOf(e) {
    return {
        message: String(e?.message ?? e).split("\n")[0],
        win32Code: (typeof e?.win32Code === "number" ? e.win32Code : null)
    }
}

// Calls made from inside a recorded call (studio-display-control uses usb
// itself) are the module's own business, not Monitors.js's: not reported.
let depth = 0

// Wraps one function so each call is reported once it has a result.
function wrap(module, path, fn, self) {
    return function (...args) {
        if (depth > 0) return fn.apply(self, args)
        const call = { module, fn: path, args: clean(args) }
        let result
        depth++
        try {
            result = fn.apply(self, args)
        } catch (e) {
            depth--
            report({ ...call, error: errorOf(e) })
            throw e
        }
        depth--
        if (result && typeof result.then === "function") {
            return result.then(value => {
                report({ ...call, async: true, result: clean(value) })
                return value
            }, e => {
                report({ ...call, async: true, error: errorOf(e) })
                throw e
            })
        }
        report({ ...call, result: clean(result) })
        return result
    }
}

// The calls Monitors.js makes, per module. Nothing else is reported.
const RECORDED = {
    "@hensm/ddcci": ["getAllMonitors", "_refresh", "_getVCP", "_setVCP", "_getHighLevelBrightness",
        "_setHighLevelBrightness", "getCapabilitiesRaw", "getMonitorInputs", "_clearDisplayCache", "_setLogLevel"],
    "win32-displayconfig": ["extractDisplayConfig"],
    "wmi-bridge": ["getMonitors", "getBrightness", "setBrightness"],
    "windows-hdr": ["getDisplays", "setSDRBrightness"],
    "tt-windows-utils": ["DisplayBrightness.getBrightness", "DisplayBrightness.setBrightness"],
    "studio-display-control": ["getDisplays"],
    "usb": ["getDeviceList"],
}

function proxyFor(name, target) {
    const out = Object.assign(Object.create(Object.getPrototypeOf(target)), target)
    for (const path of RECORDED[name]) {
        const parts = path.split(".")
        if (parts.length === 1) {
            if (typeof target[path] === "function") out[path] = wrap(name, path, target[path], target)
        } else {
            const [group, fn] = parts
            if (target[group] && typeof target[group][fn] === "function") {
                out[group] = Object.assign({}, out[group] === target[group] ? target[group] : out[group])
                out[group][fn] = wrap(name, path, target[group][fn], target[group])
            }
        }
    }
    return out
}

// Apple Studio Displays are not supported in recordings: the replay only
// knows how to say there are none.
const APPLE = { vendor: 0x05ac, products: [0x1118] }
function noStudioDisplays(name, real) {
    if (name === "studio-display-control") {
        return Object.assign({}, real, {
            getDisplays() {
                const displays = real.getDisplays()
                if (displays.length) {
                    console.error("Recording stopped: an Apple Studio Display is attached, which recordings don't support.")
                    process.exit(3)
                }
                return displays
            }
        })
    }
    return Object.assign(Object.create(Object.getPrototypeOf(real)), real, {
        getDeviceList() {
            const apple = real.getDeviceList().filter(d =>
                d.deviceDescriptor.idVendor === APPLE.vendor && APPLE.products.includes(d.deviceDescriptor.idProduct))
            if (apple.length) {
                console.error("Recording stopped: an Apple Studio Display is attached, which recordings don't support.")
                process.exit(3)
            }
            return apple
        }
    })
}

let fakes = null
if (process.env.TT_RECORD_SCENARIO) {
    const scenario = JSON.parse(fs.readFileSync(process.env.TT_RECORD_SCENARIO, "utf8"))
    fakes = require("./fakes.cjs").create(scenario)
    // The harness changes the fake hardware mid-session (hot-plug) with
    // messages Monitors.js ignores, because their type is unknown to it.
    process.on("message", m => {
        if (m?.type === "__scenario") fakes.update(m.patch)
    })
}

const cache = {}
const realLoad = Module._load
Module._load = function (request, parent, isMain) {
    if (!RECORDED[request]) return realLoad.apply(this, arguments)
    if (!cache[request]) {
        let target
        if (fakes) {
            target = fakes.modules[request]
        } else {
            target = realLoad.apply(this, arguments)
            if (request === "studio-display-control" || request === "usb") target = noStudioDisplays(request, target)
        }
        cache[request] = proxyFor(request, target)
    }
    return cache[request]
}
