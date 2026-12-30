const APPLE_VENDOR_ID = 0x05ac
const STUDIO_DISPLAY_2026_PRODUCT_ID = 0x1118
const PRO_DISPLAY_XDR_PRODUCT_ID = 0x9243

const USB_CLASS_HID = 0x03
const USB_DESCRIPTOR_TYPE_HID = 0x21
const USB_DESCRIPTOR_TYPE_REPORT = 0x22
const USB_REQUEST_GET_DESCRIPTOR = 0x06

const HID_REQUEST_TYPE_CLASS_INTERFACE = 0x20 | 0x01
const HID_GET_REPORT = 0x01
const HID_SET_REPORT = 0x09
const HID_REPORT_TYPE_FEATURE = 0x0300

const HID_USAGE_PAGE_VESA_VIRTUAL_CONTROLS = 0x0082
const HID_USAGE_BRIGHTNESS = 0x0010

const BRIGHTNESS_REPORT_ID = 0x01
const BRIGHTNESS_REPORT_LENGTH = 7
const DEFAULT_HID_REPORT_DESCRIPTOR_LENGTH = 1024

const APPLE_DISPLAY_PROFILES = Object.freeze({
    [STUDIO_DISPLAY_2026_PRODUCT_ID]: Object.freeze({
        productId: STUDIO_DISPLAY_2026_PRODUCT_ID,
        modelName: "Apple Studio Display",
        defaultPnpId: "APPAE3A",
        minBrightness: 400,
        maxBrightness: 60000,
        brightnessInterface: 0x07,
        reportId: BRIGHTNESS_REPORT_ID,
        reportLength: BRIGHTNESS_REPORT_LENGTH
    }),
    [PRO_DISPLAY_XDR_PRODUCT_ID]: Object.freeze({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        modelName: "Apple Pro Display XDR",
        defaultPnpId: "APPAE2D",
        minBrightness: 400,
        maxBrightness: 50000,
        brightnessInterface: null,
        reportId: BRIGHTNESS_REPORT_ID,
        reportLength: BRIGHTNESS_REPORT_LENGTH
    })
})

const deviceMutexesByKey = new Map()
const deviceMutexesByObject = new WeakMap()

function getDeviceCacheKey(dev) {
    const desc = dev?.deviceDescriptor
    if (typeof dev?.busNumber === "number" && typeof dev?.deviceAddress === "number" && desc) {
        return `${dev.busNumber}:${dev.deviceAddress}:${desc.idVendor}:${desc.idProduct}`
    }
    return null
}

function pruneStaleDeviceCaches(activeDevices = []) {
    const activeKeys = new Set()
    for (const dev of activeDevices) {
        const key = getDeviceCacheKey(dev)
        if (key) activeKeys.add(key)
    }
    for (const key of deviceMutexesByKey.keys()) {
        if (!activeKeys.has(key)) {
            deviceMutexesByKey.delete(key)
        }
    }
}

function createAsyncMutex() {
    let tail = Promise.resolve()
    return function runExclusive(task) {
        const next = tail.then(task, task)
        tail = next.catch(() => {})
        return next
    }
}

function getDeviceMutex(dev) {
    const key = getDeviceCacheKey(dev)
    if (key) {
        let mutex = deviceMutexesByKey.get(key)
        if (!mutex) {
            mutex = createAsyncMutex()
            deviceMutexesByKey.set(key, mutex)
        }
        return mutex
    }

    let mutex = deviceMutexesByObject.get(dev)
    if (!mutex) {
        mutex = createAsyncMutex()
        deviceMutexesByObject.set(dev, mutex)
    }
    return mutex
}

function isWinUsbDriverMissingError(err) {
    if (!err) return false
    if (err.errno === -12 || err.errno === -3) return true
    const message = String(err.message || err)
    return /LIBUSB_ERROR_NOT_SUPPORTED|LIBUSB_ERROR_ACCESS/i.test(message)
}

function getAppleDisplayProfile(productId) {
    return Object.prototype.hasOwnProperty.call(APPLE_DISPLAY_PROFILES, productId)
        ? APPLE_DISPLAY_PROFILES[productId]
        : null
}

function isSupportedFallbackAppleDisplay(deviceDescriptor) {
    return Boolean(
        deviceDescriptor &&
        deviceDescriptor.idVendor === APPLE_VENDOR_ID &&
        getAppleDisplayProfile(deviceDescriptor.idProduct)
    )
}

function percentToRawBrightness(percent, profile) {
    const numeric = Number(percent)
    if (!Number.isFinite(numeric)) {
        throw new RangeError(`Expected finite brightness percent, received ${percent}`)
    }
    const clamped = Math.max(0, Math.min(100, numeric))
    const { minBrightness, maxBrightness } = profile
    return Math.round(minBrightness + ((maxBrightness - minBrightness) * (clamped / 100)))
}

function rawBrightnessToPercent(raw, profile) {
    const numeric = Number(raw)
    if (!Number.isFinite(numeric)) return 0
    const { minBrightness, maxBrightness } = profile
    if (maxBrightness === minBrightness) return 0
    const percent = ((numeric - minBrightness) / (maxBrightness - minBrightness)) * 100
    return Math.max(0, Math.min(100, percent))
}

function buildBrightnessReport(percent, profile, currentReport = null) {
    const reportLength = profile.reportLength || BRIGHTNESS_REPORT_LENGTH
    const reportId = profile.reportId ?? BRIGHTNESS_REPORT_ID
    const bytes = Buffer.alloc(reportLength)

    // Preserve trailing bytes (5-6) from the existing feature report so
    // firmware-owned fields are not overwritten when updating brightness.
    if (Buffer.isBuffer(currentReport) && currentReport.length > 5) {
        const copyEnd = Math.min(reportLength, currentReport.length)
        currentReport.copy(bytes, 5, 5, copyEnd)
    }

    bytes[0] = reportId
    bytes.writeUInt32LE(percentToRawBrightness(percent, profile), 1)
    return bytes
}

function parseBrightnessReport(response, profile) {
    if (!Buffer.isBuffer(response) || response.length < 5) {
        throw new Error(`Invalid Apple display brightness report (length ${response?.length ?? 0})`)
    }
    return rawBrightnessToPercent(response.readUInt32LE(1), profile)
}

function getHidReportDescriptorLength(extra) {
    if (!Buffer.isBuffer(extra) || extra.length < 2) {
        return DEFAULT_HID_REPORT_DESCRIPTOR_LENGTH
    }

    let offset = 0
    while (offset + 2 <= extra.length) {
        const bLength = extra[offset]
        const bDescriptorType = extra[offset + 1]
        if (bLength < 2 || offset + bLength > extra.length) break

        if (bDescriptorType === USB_DESCRIPTOR_TYPE_HID && bLength >= 9) {
            const numDescriptors = extra[offset + 5]
            for (let i = 0; i < numDescriptors; i++) {
                const entryOffset = offset + 6 + (i * 3)
                if (entryOffset + 3 > offset + bLength) break
                if (extra[entryOffset] === USB_DESCRIPTOR_TYPE_REPORT) {
                    const reportLength = extra.readUInt16LE(entryOffset + 1)
                    if (reportLength > 0) return reportLength
                }
            }
        }
        offset += bLength
    }

    return DEFAULT_HID_REPORT_DESCRIPTOR_LENGTH
}

function hidDescriptorHasBrightnessUsage(
    descriptor,
    targetUsagePage = HID_USAGE_PAGE_VESA_VIRTUAL_CONTROLS,
    targetUsage = HID_USAGE_BRIGHTNESS
) {
    if (!Buffer.isBuffer(descriptor) || descriptor.length === 0) return false

    let offset = 0
    let usagePage = 0
    const usagePageStack = []
    let usageMin = null
    let usageMax = null
    let usageMinPage = null
    let usageMaxPage = null

    const rangeMatchesTarget = () => {
        if (usageMin === null || usageMax === null) return false
        const page = usageMinPage ?? usageMaxPage ?? usagePage
        return page === targetUsagePage && usageMin <= targetUsage && targetUsage <= usageMax
    }

    while (offset < descriptor.length) {
        const prefix = descriptor[offset]

        // HID 1.11 Long Item (0xFE)
        if (prefix === 0xfe) {
            if (offset + 3 > descriptor.length) break
            const dataSize = descriptor[offset + 1]
            if (offset + 3 + dataSize > descriptor.length) break
            offset += 3 + dataSize
            continue
        }

        const sizeCode = prefix & 0x03
        const dataSize = sizeCode === 3 ? 4 : sizeCode
        const type = (prefix >> 2) & 0x03
        const tag = (prefix >> 4) & 0x0f

        if (offset + 1 + dataSize > descriptor.length) break

        let value = 0
        if (dataSize === 1) {
            value = descriptor[offset + 1]
        } else if (dataSize === 2) {
            value = descriptor.readUInt16LE(offset + 1)
        } else if (dataSize === 4) {
            value = descriptor.readUInt32LE(offset + 1)
        }

        if (type === 1) {
            // Global items
            if (tag === 0x00) {
                usagePage = value
            } else if (tag === 0x0a) {
                usagePageStack.push(usagePage)
            } else if (tag === 0x0b && usagePageStack.length > 0) {
                usagePage = usagePageStack.pop()
            }
        } else if (type === 2) {
            // Local items
            if (tag === 0x00) {
                const itemPage = dataSize === 4 ? ((value >>> 16) & 0xffff) : usagePage
                const itemUsage = dataSize === 4 ? (value & 0xffff) : value
                if (itemPage === targetUsagePage && itemUsage === targetUsage) {
                    return true
                }
            } else if (tag === 0x01) {
                usageMinPage = dataSize === 4 ? ((value >>> 16) & 0xffff) : usagePage
                usageMin = dataSize === 4 ? (value & 0xffff) : value
                if (rangeMatchesTarget()) return true
            } else if (tag === 0x02) {
                usageMaxPage = dataSize === 4 ? ((value >>> 16) & 0xffff) : usagePage
                usageMax = dataSize === 4 ? (value & 0xffff) : value
                if (rangeMatchesTarget()) return true
            }
        } else if (type === 0) {
            // Main items consume and clear local state
            if (rangeMatchesTarget()) return true
            usageMin = null
            usageMax = null
            usageMinPage = null
            usageMaxPage = null
        }

        offset += 1 + dataSize
    }

    return false
}

function controlTransferAsync(dev, bmRequestType, bRequest, wValue, wIndex, dataOrLength) {
    return new Promise((resolve, reject) => {
        dev.controlTransfer(bmRequestType, bRequest, wValue, wIndex, dataOrLength, (err, data) => {
            if (err) reject(err)
            else resolve(data)
        })
    })
}

function getStringDescriptorAsync(dev, index) {
    return new Promise((resolve, reject) => {
        dev.getStringDescriptor(index, (err, data) => {
            if (err) reject(err)
            else resolve(data)
        })
    })
}

function releaseInterfaceAsync(iface) {
    return new Promise((resolve, reject) => {
        iface.release((err) => {
            if (err) reject(err)
            else resolve()
        })
    })
}

async function discoverAndClaimBrightnessInterface(dev, productId, log = console.log) {
    const interfaces = Array.isArray(dev.interfaces) ? dev.interfaces : []
    const hidInterfaces = interfaces.filter(iface => iface?.descriptor?.bInterfaceClass === USB_CLASS_HID)

    for (const candidate of hidInterfaces) {
        const ifaceNumber = typeof candidate.interfaceNumber === "number"
            ? candidate.interfaceNumber
            : candidate.descriptor?.bInterfaceNumber
        if (typeof ifaceNumber !== "number") continue

        let claimed = false
        let matched = false
        try {
            candidate.claim()
            claimed = true

            const reportDescLength = getHidReportDescriptorLength(candidate.descriptor?.extra)
            const reportDesc = await controlTransferAsync(
                dev,
                0x81,
                USB_REQUEST_GET_DESCRIPTOR,
                (USB_DESCRIPTOR_TYPE_REPORT << 8),
                ifaceNumber,
                reportDescLength
            )

            if (hidDescriptorHasBrightnessUsage(reportDesc)) {
                matched = true
                return { iface: candidate, interfaceNumber: ifaceNumber }
            }
        } catch (e) {
            log(`Fallback Apple display HID probe failed on interface ${ifaceNumber}`, e)
        } finally {
            if (claimed && !matched) {
                try {
                    await releaseInterfaceAsync(candidate)
                } catch (e) {
                    log(`Fallback Apple display interface ${ifaceNumber} release failed`, e)
                }
            }
        }
    }

    throw new Error(
        `Could not find HID brightness interface (Usage Page 0x0082, Usage 0x0010) for Apple display PID 0x${productId.toString(16)}`
    )
}

function createFallbackAppleDisplay(dev, profile, existingSerials = [], options = {}) {
    const log = options.log || console.log
    const runExclusive = options.mutex || getDeviceMutex(dev)
    const reportId = profile.reportId ?? BRIGHTNESS_REPORT_ID
    const reportLength = profile.reportLength || BRIGHTNESS_REPORT_LENGTH
    const reportValue = HID_REPORT_TYPE_FEATURE | reportId
    let cachedInterfaceNumber = typeof profile.brightnessInterface === "number"
        ? profile.brightnessInterface
        : null

    async function withBrightnessInterface(callback) {
        return runExclusive(async () => {
            let opened = false
            let iface = null
            let interfaceNumber = cachedInterfaceNumber

            try {
                dev.open()
                opened = true

                if (typeof interfaceNumber === "number") {
                    iface = dev.interface(interfaceNumber)
                    iface.claim()
                } else {
                    const discovered = await discoverAndClaimBrightnessInterface(dev, profile.productId, log)
                    iface = discovered.iface
                    interfaceNumber = discovered.interfaceNumber
                    cachedInterfaceNumber = interfaceNumber
                }

                return await callback(dev, interfaceNumber)
            } finally {
                if (iface) {
                    try {
                        await releaseInterfaceAsync(iface)
                    } catch (e) {
                        log("Fallback Apple display interface release failed", e)
                    }
                }
                if (opened) {
                    try {
                        dev.close()
                    } catch (e) {}
                }
            }
        })
    }

    return {
        withBrightnessInterface,
        getProductId() {
            return profile.productId
        },
        getModelName() {
            return profile.modelName
        },
        getDefaultPnpId() {
            return profile.defaultPnpId
        },
        async getSerialNumber() {
            const rawSerial = await withBrightnessInterface(display => {
                return getStringDescriptorAsync(display, display.deviceDescriptor.iSerialNumber)
            })
            const serial = typeof rawSerial === "string" ? rawSerial.replace(/\0/g, "").trim() : rawSerial
            if (!serial) return undefined
            return existingSerials.indexOf(serial) >= 0 ? undefined : serial
        },
        async getBrightness() {
            const response = await withBrightnessInterface((display, interfaceNumber) => {
                return controlTransferAsync(
                    display,
                    0x80 | HID_REQUEST_TYPE_CLASS_INTERFACE,
                    HID_GET_REPORT,
                    reportValue,
                    interfaceNumber,
                    reportLength
                )
            })
            return parseBrightnessReport(response, profile)
        },
        async setBrightness(percent) {
            // Validate percent eagerly before claiming the USB device.
            percentToRawBrightness(percent, profile)
            await withBrightnessInterface(async (display, interfaceNumber) => {
                const currentReport = await controlTransferAsync(
                    display,
                    0x80 | HID_REQUEST_TYPE_CLASS_INTERFACE,
                    HID_GET_REPORT,
                    reportValue,
                    interfaceNumber,
                    reportLength
                )
                const updatedReport = buildBrightnessReport(percent, profile, currentReport)
                await controlTransferAsync(
                    display,
                    HID_REQUEST_TYPE_CLASS_INTERFACE,
                    HID_SET_REPORT,
                    reportValue,
                    interfaceNumber,
                    updatedReport
                )
            })
        }
    }
}

function getFallbackAppleDisplays(existingSerials = [], options = {}) {
    const log = options.log || console.log
    try {
        const usb = options.usb || require("usb")
        const allDevices = usb.getDeviceList()
        pruneStaleDeviceCaches(allDevices)
        return allDevices
            .filter(dev => isSupportedFallbackAppleDisplay(dev?.deviceDescriptor))
            .map(dev => {
                const profile = getAppleDisplayProfile(dev.deviceDescriptor.idProduct)
                return createFallbackAppleDisplay(dev, profile, existingSerials, options)
            })
    } catch (e) {
        log("Fallback Apple display detection failed", e)
    }
    return []
}

function normalizeDisplayName(name) {
    return typeof name === "string" ? name.replace(/\s+/g, "").toLowerCase() : ""
}

function getMonitorPnpId(monitor) {
    return typeof monitor?.hwid?.[1] === "string" ? monitor.hwid[1].toUpperCase() : ""
}

function isProDisplayXDRAlias(monitor) {
    const pnpId = getMonitorPnpId(monitor)
    const normalizedName = normalizeDisplayName(monitor?.name)
    return pnpId === "APPAE2D" || normalizedName.includes("prodisplayxdr")
}

function isStudioDisplayAlias(monitor) {
    const pnpId = getMonitorPnpId(monitor)
    const normalizedName = normalizeDisplayName(monitor?.name)
    return pnpId.startsWith("APPAE") || normalizedName.includes("studiodisplay") || normalizedName.includes("prodisplayxdr")
}

function matchesExpectedAppleModel(monitor, displayInfo = {}) {
    const productId = displayInfo?.productId
    const normalizedModel = normalizeDisplayName(displayInfo?.modelName)
    const isProXDR = productId === PRO_DISPLAY_XDR_PRODUCT_ID || normalizedModel.includes("prodisplayxdr")

    if (isProXDR) {
        return isProDisplayXDRAlias(monitor)
    }

    const pnpId = getMonitorPnpId(monitor)
    const normalizedName = normalizeDisplayName(monitor?.name)
    return normalizedName.includes("studiodisplay") || (pnpId.startsWith("APPAE") && pnpId !== "APPAE2D")
}

function getAppleDisplayAliasKey(monitors, usedKeys = [], serial = "", displayInfo = {}) {
    if (!monitors || typeof monitors !== "object") return undefined
    const keys = Object.keys(monitors)

    if (serial) {
        const existingStudioKey = keys.find(key => {
            const monitor = monitors[key]
            return usedKeys.indexOf(key) === -1 && monitor?.type === "studio-display" && monitor?.serial === serial
        })
        if (existingStudioKey) return existingStudioKey

        // DDC/CI runs between Apple display passes and may reset type to "none"
        // while keeping the paired serial on the monitor entry.
        const existingPairedAliasKey = keys.find(key => {
            const monitor = monitors[key]
            return usedKeys.indexOf(key) === -1 && monitor?.serial === serial && isStudioDisplayAlias(monitor)
        })
        if (existingPairedAliasKey) return existingPairedAliasKey
    }

    const preferredModelKey = keys.find(key => {
        const monitor = monitors[key]
        return usedKeys.indexOf(key) === -1 && monitor?.type !== "studio-display" && matchesExpectedAppleModel(monitor, displayInfo)
    })
    if (preferredModelKey) return preferredModelKey

    return keys.find(key => {
        const monitor = monitors[key]
        return usedKeys.indexOf(key) === -1 && isStudioDisplayAlias(monitor) && monitor?.type !== "studio-display"
    })
}

module.exports = {
    APPLE_VENDOR_ID,
    STUDIO_DISPLAY_2026_PRODUCT_ID,
    PRO_DISPLAY_XDR_PRODUCT_ID,
    USB_CLASS_HID,
    USB_DESCRIPTOR_TYPE_HID,
    USB_DESCRIPTOR_TYPE_REPORT,
    HID_USAGE_PAGE_VESA_VIRTUAL_CONTROLS,
    HID_USAGE_BRIGHTNESS,
    BRIGHTNESS_REPORT_ID,
    BRIGHTNESS_REPORT_LENGTH,
    APPLE_DISPLAY_PROFILES,
    createAsyncMutex,
    getDeviceCacheKey,
    pruneStaleDeviceCaches,
    isWinUsbDriverMissingError,
    getAppleDisplayProfile,
    isSupportedFallbackAppleDisplay,
    percentToRawBrightness,
    rawBrightnessToPercent,
    buildBrightnessReport,
    parseBrightnessReport,
    getHidReportDescriptorLength,
    hidDescriptorHasBrightnessUsage,
    discoverAndClaimBrightnessInterface,
    createFallbackAppleDisplay,
    getFallbackAppleDisplays,
    isProDisplayXDRAlias,
    isStudioDisplayAlias,
    getAppleDisplayAliasKey
}
