"use strict";

const vcp = require("./vcp");

// The functions both addons must export
const NATIVE_FUNCTIONS = [
    "getMonitorList", "getAllMonitors", "clearDisplayCache", "refresh", "setVCP", "getVCP",
    "getCapabilitiesString", "saveCurrentSettings", "getHighLevelBrightness", "setHighLevelBrightness",
    "getHighLevelContrast", "setHighLevelContrast", "setLogLevel", "getMonitorInputs"
];

// Picks the addon. With TT_DDCCI_BACKEND=rust (the useRustDDCCI setting) the
// Rust port (bindings/ddcci-node, built into rust/ddcci_rs.node) is loaded;
// if it is missing or incomplete, the C++ addon is used instead.
function loadNative() {
    if (process.env.TT_DDCCI_BACKEND === "rust") {
        try {
            const native = require("./rust/ddcci_rs.node");
            const missing = NATIVE_FUNCTIONS.filter(name => typeof native[name] !== "function");
            if (missing.length) throw new Error(`missing exports: ${missing.join(", ")}`);
            return { native, backend: "rust", fallbackReason: null };
        } catch (e) {
            return { native: require("bindings")("ddcci"), backend: "cpp", fallbackReason: String(e?.message || e) };
        }
    }
    return { native: require("bindings")("ddcci"), backend: "cpp", fallbackReason: null };
}
const { native: ddcci, backend, fallbackReason } = loadNative();

module.exports = {
    vcp

    // "rust" or "cpp", and why the Rust addon wasn't used when it was asked for
    , backend
    , backendFallbackReason: fallbackReason

    , _getVCP: ddcci.getVCP
    , _setVCP: ddcci.setVCP
    , _saveCurrentSettings: ddcci.saveCurrentSettings
    , _getHighLevelBrightness: ddcci.getHighLevelBrightness
    , _setHighLevelBrightness: ddcci.setHighLevelBrightness
    , _getHighLevelContrast: ddcci.getHighLevelContrast
    , _setHighLevelContrast: ddcci.setHighLevelContrast
    , _getAllMonitors: ddcci.getAllMonitors
    , _clearDisplayCache: ddcci.clearDisplayCache
    , _setLogLevel: ddcci.setLogLevel
    , _parseCapabilitiesString: parseCapabilitiesString
    , _refresh: (method = "accurate", usePreviousResults = true, checkHighLevel = true, excludedKeys = []) => ddcci.refresh(method, usePreviousResults, checkHighLevel, excludedKeys)
    , getMonitorList: (method = "accurate", usePreviousResults = true, checkHighLevel = true, excludedKeys = []) => {
        ddcci.refresh(method, usePreviousResults, checkHighLevel, excludedKeys);
        return ddcci.getMonitorList();
    }
    , getAllMonitors: (method = "accurate", usePreviousResults = true, checkHighLevel = true, excludedKeys = []) => {
        ddcci.refresh(method, usePreviousResults, checkHighLevel, excludedKeys);
        const monitors = ddcci.getAllMonitors();
        for (const monitor of monitors) {
            if (monitor.result && monitor.result != "ok" && monitor.result != "invalid" && monitor.result != "blocked") {
                monitor.capabilities = parseCapabilitiesString(monitor.result);
                monitor.capabilitiesRaw = monitor.result;
            }
            delete monitor.result;
        }
        return monitors;
    }
    // Uses the monitor list and capabilities string from the last refresh.
    // Pass the current 0x60 value when it was just read to skip another read.
    , getMonitorInputs: (monitorFullName, currentInput) => {
        return ddcci.getMonitorInputs(monitorFullName, currentInput)
    }

    , getVCP: ddcci.getVCP
    , setVCP: ddcci.setVCP

    , getBrightness(monitorId) {
        return ddcci.getVCP(monitorId, vcp.LUMINANCE)[0];
    }

    , getMaxBrightness(monitorId) {
        return ddcci.getVCP(monitorId, vcp.LUMINANCE)[1];
    }

    , getContrast(monitorId) {
        return ddcci.getVCP(monitorId, vcp.CONTRAST)[0];
    }

    , getMaxContrast(monitorId) {
        return ddcci.getVCP(monitorId, vcp.CONTRAST)[1];
    }

    , setBrightness(monitorId, level) {
        if (level < 0) {
            throw RangeError("Brightness level not within valid range");
        }

        ddcci.setVCP(monitorId, vcp.LUMINANCE, level);
    }

    , setContrast(monitorId, level) {
        if (level < 0) {
            throw RangeError("Contrast level not within valid range");
        }

        ddcci.setVCP(monitorId, vcp.CONTRAST, level);
    }

    // Returns an array where keys are valid VCP codes and the keys are an array of accepted values.
    // If the array of accepted values is empty, the VCP code either accepts a range of values or no values. Use getVCP to determine the range, if any.
    , getCapabilities(monitorId) {
        let report = ddcci.getCapabilitiesString(monitorId);
        return parseCapabilitiesString(report);
    }
    , getCapabilitiesRaw(monitorId) {
        return ddcci.getCapabilitiesString(monitorId);
    }
};

function parseCapabilitiesString(report = "") {
    // Find where VCP list starts. Some monitors report "VCP(" or "vcp (",
    // so match case-insensitively and allow whitespace before the parenthesis.
    const startMatch = report.match(/vcp\s*\(/i);

    // Only run if VCP list found
    if (startMatch) {
        let layers = 1;
        let output = "";
        let position = startMatch.index + startMatch[0].length;

        // Iterate through report string after the start of the list until we hit the end.
        // We'll check for nested parenthesis to correctly find the end of the list.
        while (layers > 0 && position + 1 < report.length) {
            const char = report[position];
            if (char === "(") {
                layers++;
            } else if (char === ")") {
                layers--;
                if (layers <= 0) break;
            }
            output += char;
            position++;
        }

        // Strip out unnecessary characters
        output = output.replaceAll('\0', '').replaceAll(' ', '').trim();

        // Iterate through the above string, alternating between parsing VCP codes and accepted values as needed
        const codeList = {};

        let pos = 0
        while (pos < output.length) {
            const cur = output[pos]
            pos++

            // Check for VCP codes
            if (cur !== "(") {
                let vcpCode = `${cur}${output[pos]}`
                const vcpValues = []
                pos++

                // Check for defined values
                if (output[pos] == "(") {
                    pos++
                    let depth = 0
                    while ((output[pos] != ")" && depth == 0) && pos < output.length) {

                        // Check for subdata
                        // I don't know what to do with this, so we'll just read through and ignore it.
                        if (output[pos] == "(") {
                            pos++
                            depth++
                            while (depth > 0 && pos < output.length) {
                                if (output[pos] == "(") {
                                    depth++
                                } else if (output[pos] == ")") {
                                    depth--
                                }
                                pos++
                            }
                        } else {
                            // Push defined value to list
                            vcpValues.push(parseInt(`0x${output[pos]}${output[pos + 1]}`))
                            pos += 2
                        }

                    }
                    pos++
                }
                // Add VCP code with defined values (if found)
                codeList[`0x${vcpCode.toUpperCase()}`] = vcpValues
            }
        }

        return codeList
    }
    return false;
}