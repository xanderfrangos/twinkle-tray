const APPLE_VENDOR_ID = 0x05ac
const STUDIO_DISPLAY_2022_PRODUCT_ID = 0x1114
const STUDIO_DISPLAY_XDR_2026_PRODUCT_ID = 0x1116
const STUDIO_DISPLAY_2026_PRODUCT_ID = 0x1118
const PRO_DISPLAY_XDR_PRODUCT_ID = 0x9243

const USB_CLASS_HID = 0x03
const USB_DESCRIPTOR_TYPE_HID = 0x21
const USB_DESCRIPTOR_TYPE_REPORT = 0x22
const USB_REQUEST_GET_DESCRIPTOR = 0x06

const HID_REQUEST_TYPE_CLASS_INTERFACE = 0x20 | 0x01
const HID_GET_REPORT = 0x01
const HID_SET_REPORT = 0x09
const HID_REPORT_TYPE_INPUT = 0x0100
const HID_REPORT_TYPE_FEATURE = 0x0300

const HID_USAGE_PAGE_SENSORS = 0x0020
const HID_USAGE_SENSOR_AMBIENT_LIGHT = 0x0041
const HID_USAGE_SENSOR_DATA_ILLUMINANCE = 0x04d1
const HID_USAGE_SENSOR_DATA_COLOR_TEMP = 0x04d2
const HID_USAGE_SENSOR_DATA_CHROMA_X = 0x04d4
const HID_USAGE_SENSOR_DATA_CHROMA_Y = 0x04d5
const HID_USAGE_PAGE_APPLE_SENSOR_VENDOR = 0xff15

const HID_USAGE_PAGE_VESA_VIRTUAL_CONTROLS = 0x0082
const HID_USAGE_BRIGHTNESS = 0x0010

const APPLE_ALS_MODEL_NAMES = Object.freeze({
    [STUDIO_DISPLAY_2022_PRODUCT_ID]: "Apple Studio Display",
    [STUDIO_DISPLAY_XDR_2026_PRODUCT_ID]: "Apple Studio Display XDR",
    [STUDIO_DISPLAY_2026_PRODUCT_ID]: "Apple Studio Display",
    [PRO_DISPLAY_XDR_PRODUCT_ID]: "Apple Pro Display XDR"
})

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
const alsInterfaceCacheByKey = new Map()
const alsInterfaceCacheByObject = new WeakMap()

function getDeviceCacheKey(dev) {
    const desc = dev?.deviceDescriptor
    if (typeof dev?.busNumber === "number" && typeof dev?.deviceAddress === "number" && desc) {
        return `${dev.busNumber}:${dev.deviceAddress}:${desc.idVendor}:${desc.idProduct}`
    }
    return null
}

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
    for (const key of alsInterfaceCacheByKey.keys()) {
        if (!activeKeys.has(key)) {
            alsInterfaceCacheByKey.delete(key)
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

function getCachedAlsSpecs(dev) {
    const key = getDeviceCacheKey(dev)
    return key ? alsInterfaceCacheByKey.get(key) : alsInterfaceCacheByObject.get(dev)
}

function setCachedAlsSpecs(dev, specs) {
    const key = getDeviceCacheKey(dev)
    if (key) alsInterfaceCacheByKey.set(key, specs)
    else alsInterfaceCacheByObject.set(dev, specs)
}

function clearCachedAlsSpecs(dev) {
    const key = getDeviceCacheKey(dev)
    if (key) alsInterfaceCacheByKey.delete(key)
    else alsInterfaceCacheByObject.delete(dev)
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

function isSupportedAlsAppleDisplay(deviceDescriptor) {
    return Boolean(
        deviceDescriptor &&
        deviceDescriptor.idVendor === APPLE_VENDOR_ID &&
        Object.prototype.hasOwnProperty.call(APPLE_ALS_MODEL_NAMES, deviceDescriptor.idProduct)
    )
}

function decodeHidUnitExponent(rawNibble) {
    const n = Number(rawNibble) & 0x0f
    return n > 7 ? n - 16 : n
}

function readUnsignedBitsLE(buffer, bitOffset, bitSize) {
    if (!Buffer.isBuffer(buffer) || bitSize <= 0 || bitSize > 32) {
        throw new RangeError(`Invalid HID bit slice (offset=${bitOffset}, size=${bitSize})`)
    }
    const endByte = Math.ceil((bitOffset + bitSize) / 8)
    if (endByte > buffer.length) {
        throw new RangeError(`HID report too short (need ${endByte} bytes, got ${buffer.length})`)
    }

    if ((bitOffset & 7) === 0) {
        const byteOffset = bitOffset >> 3
        if (bitSize === 8) return buffer[byteOffset]
        if (bitSize === 16) return buffer.readUInt16LE(byteOffset)
        if (bitSize === 32) return buffer.readUInt32LE(byteOffset)
    }

    let value = 0
    for (let i = 0; i < bitSize; i++) {
        const totalBit = bitOffset + i
        const bit = (buffer[totalBit >> 3] >> (totalBit & 7)) & 1
        if (bit) value += Math.pow(2, i)
    }
    return value >>> 0
}

function parseAmbientLightHidDescriptor(descriptor) {
    if (!Buffer.isBuffer(descriptor) || descriptor.length === 0) return []

    let offset = 0
    let usagePage = 0
    let reportSize = 0
    let reportCount = 0
    let reportId = 0
    let unitExponent = 0
    const globalStack = []

    let localUsages = []
    let usageMin = null
    let usageMax = null
    let usageMinPage = null
    let usageMaxPage = null

    const collectionStack = []
    const inputBitOffsets = new Map()
    const reportSpecs = new Map()

    const clearLocals = () => {
        localUsages = []
        usageMin = null
        usageMax = null
        usageMinPage = null
        usageMaxPage = null
    }

    const isInsideAmbientLightCollection = () =>
        collectionStack.some(c => c.page === HID_USAGE_PAGE_SENSORS && c.usage === HID_USAGE_SENSOR_AMBIENT_LIGHT)

    const currentAmbientLightCollection = () => {
        for (let i = collectionStack.length - 1; i >= 0; i--) {
            const c = collectionStack[i]
            if (c.page === HID_USAGE_PAGE_SENSORS && c.usage === HID_USAGE_SENSOR_AMBIENT_LIGHT) {
                return c
            }
        }
        return null
    }

    const getOrCreateReportSpec = (id, positionHint = null) => {
        let spec = reportSpecs.get(id)
        if (!spec) {
            spec = {
                reportId: id,
                reportByteLength: 0,
                positionHint,
                illuminance: null,
                colorTemp: null,
                chromaX: null,
                chromaY: null
            }
            reportSpecs.set(id, spec)
        } else if (!spec.positionHint && positionHint) {
            spec.positionHint = positionHint
        }
        return spec
    }

    const resolveFieldUsage = (index) => {
        if (localUsages.length > 0) {
            return localUsages[Math.min(index, localUsages.length - 1)]
        }
        if (usageMin !== null && usageMax !== null) {
            const page = usageMinPage ?? usageMaxPage ?? usagePage
            const usage = Math.min(usageMin + index, usageMax)
            return { page, usage }
        }
        return null
    }

    while (offset < descriptor.length) {
        const prefix = descriptor[offset]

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
        if (dataSize === 1) value = descriptor[offset + 1]
        else if (dataSize === 2) value = descriptor.readUInt16LE(offset + 1)
        else if (dataSize === 4) value = descriptor.readUInt32LE(offset + 1)

        if (type === 1) {
            // Global items
            if (tag === 0x00) {
                usagePage = value
            } else if (tag === 0x05) {
                unitExponent = value
            } else if (tag === 0x07) {
                reportSize = value
            } else if (tag === 0x08) {
                reportId = value
            } else if (tag === 0x09) {
                reportCount = value
            } else if (tag === 0x0a) {
                globalStack.push({ usagePage, reportSize, reportCount, reportId, unitExponent })
            } else if (tag === 0x0b && globalStack.length > 0) {
                const popped = globalStack.pop()
                usagePage = popped.usagePage
                reportSize = popped.reportSize
                reportCount = popped.reportCount
                reportId = popped.reportId
                unitExponent = popped.unitExponent
            }
        } else if (type === 2) {
            // Local items
            if (tag === 0x00) {
                const page = dataSize === 4 ? ((value >>> 16) & 0xffff) : usagePage
                const usage = dataSize === 4 ? (value & 0xffff) : value
                localUsages.push({ page, usage })
            } else if (tag === 0x01) {
                usageMinPage = dataSize === 4 ? ((value >>> 16) & 0xffff) : usagePage
                usageMin = dataSize === 4 ? (value & 0xffff) : value
            } else if (tag === 0x02) {
                usageMaxPage = dataSize === 4 ? ((value >>> 16) & 0xffff) : usagePage
                usageMax = dataSize === 4 ? (value & 0xffff) : value
            }
        } else if (type === 0) {
            // Main items
            if (tag === 0x0a) {
                // Collection
                const colUsage = localUsages[0] || { page: usagePage, usage: 0 }
                collectionStack.push({
                    page: colUsage.page,
                    usage: colUsage.usage,
                    positionHint: null
                })
            } else if (tag === 0x0c) {
                // End Collection
                if (collectionStack.length > 0) collectionStack.pop()
            } else if (tag === 0x0b) {
                // Feature item: detect Apple vendor front/rear selector (0xFF15: 0x0101 front, 0x0102 rear)
                const alsCol = currentAmbientLightCollection()
                if (alsCol && !alsCol.positionHint) {
                    for (const u of localUsages) {
                        if (u.page === HID_USAGE_PAGE_APPLE_SENSOR_VENDOR) {
                            if (u.usage === 0x0101) alsCol.positionHint = "front"
                            else if (u.usage === 0x0102) alsCol.positionHint = "rear"
                        }
                    }
                }
            } else if (tag === 0x08) {
                // Input item
                const totalBits = reportSize * reportCount
                const startBit = inputBitOffsets.has(reportId)
                    ? inputBitOffsets.get(reportId)
                    : (reportId > 0 ? 8 : 0)

                const isData = (value & 0x01) === 0
                if (isData && isInsideAmbientLightCollection() && reportSize > 0 && reportCount > 0) {
                    const alsCol = currentAmbientLightCollection()
                    const decodedExp = decodeHidUnitExponent(unitExponent)
                    for (let i = 0; i < reportCount; i++) {
                        const fieldUsage = resolveFieldUsage(i)
                        if (!fieldUsage || fieldUsage.page !== HID_USAGE_PAGE_SENSORS) continue

                        const fieldBitOffset = startBit + (i * reportSize)
                        const fieldInfo = {
                            bitOffset: fieldBitOffset,
                            bitSize: reportSize,
                            unitExponent: decodedExp
                        }

                        if (fieldUsage.usage === HID_USAGE_SENSOR_DATA_ILLUMINANCE) {
                            getOrCreateReportSpec(reportId, alsCol?.positionHint || null).illuminance = fieldInfo
                        } else if (fieldUsage.usage === HID_USAGE_SENSOR_DATA_COLOR_TEMP) {
                            getOrCreateReportSpec(reportId, alsCol?.positionHint || null).colorTemp = fieldInfo
                        } else if (fieldUsage.usage === HID_USAGE_SENSOR_DATA_CHROMA_X) {
                            getOrCreateReportSpec(reportId, alsCol?.positionHint || null).chromaX = fieldInfo
                        } else if (fieldUsage.usage === HID_USAGE_SENSOR_DATA_CHROMA_Y) {
                            getOrCreateReportSpec(reportId, alsCol?.positionHint || null).chromaY = fieldInfo
                        }
                    }
                }

                inputBitOffsets.set(reportId, startBit + totalBits)
            }

            clearLocals()
        }

        offset += 1 + dataSize
    }

    const results = []
    for (const [id, spec] of reportSpecs.entries()) {
        if (!spec.illuminance) continue
        const totalBits = inputBitOffsets.get(id) || (spec.illuminance.bitOffset + spec.illuminance.bitSize)
        spec.reportByteLength = Math.ceil(totalBits / 8)
        results.push(spec)
    }

    // If multiple ALS collections share one interface (e.g. Studio Display XDR MI_08
    // with Report ID 1 = front and Report ID 2 = rear) and lack vendor hints, infer them.
    if (results.length >= 2) {
        results.forEach((spec, idx) => {
            if (!spec.positionHint) {
                spec.positionHint = idx === 0 ? "front" : idx === 1 ? "rear" : null
            }
        })
    }

    return results
}

function parseAmbientLightReport(buffer, spec) {
    if (!Buffer.isBuffer(buffer) || !spec?.illuminance) {
        throw new Error("Invalid Apple ambient light input report")
    }

    const rawIlluminance = readUnsignedBitsLE(buffer, spec.illuminance.bitOffset, spec.illuminance.bitSize)
    const lux = rawIlluminance * Math.pow(10, spec.illuminance.unitExponent)

    let colorTemp = null
    let chromaX = null
    let chromaY = null

    if (spec.colorTemp) {
        const endByte = Math.ceil((spec.colorTemp.bitOffset + spec.colorTemp.bitSize) / 8)
        if (buffer.length >= endByte) {
            const rawTemp = readUnsignedBitsLE(buffer, spec.colorTemp.bitOffset, spec.colorTemp.bitSize)
            if (rawTemp > 0) colorTemp = rawTemp * Math.pow(10, spec.colorTemp.unitExponent)
        }
    }
    if (spec.chromaX) {
        const endByte = Math.ceil((spec.chromaX.bitOffset + spec.chromaX.bitSize) / 8)
        if (buffer.length >= endByte) {
            const rawX = readUnsignedBitsLE(buffer, spec.chromaX.bitOffset, spec.chromaX.bitSize)
            if (rawX > 0) chromaX = rawX * Math.pow(10, spec.chromaX.unitExponent)
        }
    }
    if (spec.chromaY) {
        const endByte = Math.ceil((spec.chromaY.bitOffset + spec.chromaY.bitSize) / 8)
        if (buffer.length >= endByte) {
            const rawY = readUnsignedBitsLE(buffer, spec.chromaY.bitOffset, spec.chromaY.bitSize)
            if (rawY > 0) chromaY = rawY * Math.pow(10, spec.chromaY.unitExponent)
        }
    }

    return {
        rawIlluminance,
        lux,
        colorTemp,
        chromaX,
        chromaY,
        hasColor: Boolean(colorTemp || chromaX || chromaY)
    }
}

function selectAmbientLightLux(sensors, mode = "max") {
    const valid = Array.isArray(sensors)
        ? sensors.filter(s => typeof s?.lux === "number" && Number.isFinite(s.lux) && s.lux >= 0)
        : []
    if (valid.length === 0) return null

    if (mode === "front" || mode === "rear") {
        const matching = valid.filter(s => s.position === mode)
        if (matching.length > 0) {
            return Math.max(...matching.map(s => s.lux))
        }
        return valid[0].lux
    }

    if (mode === "average") {
        const total = valid.reduce((sum, s) => sum + s.lux, 0)
        return total / valid.length
    }

    // Default ("max"): matches Apple Boot Camp behavior where the brighter of
    // front/rear sensors represents the unshadowed room illumination.
    return Math.max(...valid.map(s => s.lux))
}

async function discoverAlsInterfaceSpecs(dev, log = console.log) {
    const interfaces = Array.isArray(dev.interfaces) ? dev.interfaces : []
    const hidInterfaces = interfaces.filter(iface => iface?.descriptor?.bInterfaceClass === USB_CLASS_HID)
    const discovered = []

    for (const candidate of hidInterfaces) {
        const ifaceNumber = typeof candidate.interfaceNumber === "number"
            ? candidate.interfaceNumber
            : candidate.descriptor?.bInterfaceNumber
        if (typeof ifaceNumber !== "number") continue

        let claimed = false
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

            const specs = parseAmbientLightHidDescriptor(reportDesc)
            for (const spec of specs) {
                discovered.push({
                    interfaceNumber: ifaceNumber,
                    ...spec
                })
            }
        } catch (e) {
            log(`Apple ALS HID probe failed on interface ${ifaceNumber}`, e)
        } finally {
            if (claimed) {
                try {
                    await releaseInterfaceAsync(candidate)
                } catch (e) {
                    log(`Apple ALS interface ${ifaceNumber} release failed`, e)
                }
            }
        }
    }

    // Assign default front/rear positions when a device exposes multiple ALS
    // interfaces without vendor position hints.
    if (discovered.length >= 2) {
        discovered.forEach((entry, idx) => {
            if (!entry.positionHint) {
                entry.positionHint = idx === 0 ? "front" : idx === 1 ? "rear" : null
            }
        })
    } else if (discovered.length === 1 && !discovered[0].positionHint) {
        discovered[0].positionHint = "front"
    }

    return discovered
}

async function readDeviceAmbientLightSensors(dev, options = {}) {
    const log = options.log || console.log
    const runExclusive = options.mutex || getDeviceMutex(dev)
    const desc = dev.deviceDescriptor
    const productId = desc.idProduct
    const modelName = APPLE_ALS_MODEL_NAMES[productId] || "Apple Display"

    return runExclusive(async () => {
        let opened = false
        try {
            dev.open()
            opened = true

            let specs = options.skipCache ? null : getCachedAlsSpecs(dev)
            if (!specs) {
                specs = await discoverAlsInterfaceSpecs(dev, log)
                if (!options.skipCache) setCachedAlsSpecs(dev, specs)
            }

            const readings = []
            for (const spec of specs) {
                let iface = null
                try {
                    iface = dev.interface(spec.interfaceNumber)
                    iface.claim()

                    const report = await controlTransferAsync(
                        dev,
                        0x80 | HID_REQUEST_TYPE_CLASS_INTERFACE,
                        HID_GET_REPORT,
                        HID_REPORT_TYPE_INPUT | spec.reportId,
                        spec.interfaceNumber,
                        spec.reportByteLength
                    )
                    const parsed = parseAmbientLightReport(report, spec)
                    readings.push({
                        id: `${productId.toString(16)}:${dev.busNumber ?? 0}:${dev.deviceAddress ?? 0}:if${spec.interfaceNumber}:r${spec.reportId}`,
                        modelName,
                        productId,
                        interfaceNumber: spec.interfaceNumber,
                        reportId: spec.reportId,
                        position: spec.positionHint || "front",
                        lux: parsed.lux,
                        colorTemp: parsed.colorTemp,
                        chromaX: parsed.chromaX,
                        chromaY: parsed.chromaY,
                        hasColor: parsed.hasColor
                    })
                } catch (e) {
                    clearCachedAlsSpecs(dev)
                    log(`Apple ALS read failed on PID 0x${productId.toString(16)} interface ${spec.interfaceNumber}`, e)
                } finally {
                    if (iface) {
                        try {
                            await releaseInterfaceAsync(iface)
                        } catch (e) {
                            log(`Apple ALS interface ${spec.interfaceNumber} release failed`, e)
                        }
                    }
                }
            }
            return readings
        } catch (e) {
            clearCachedAlsSpecs(dev)
            log(`Apple ALS access failed on PID 0x${productId.toString(16)}`, e)
            return []
        } finally {
            if (opened) {
                try {
                    dev.close()
                } catch (e) {}
            }
        }
    })
}

async function readAppleAmbientLightSensors(options = {}) {
    const log = options.log || console.log
    try {
        const usb = options.usb || require("usb")
        const allDevices = usb.getDeviceList()
        pruneStaleDeviceCaches(allDevices)
        const devices = allDevices.filter(dev => isSupportedAlsAppleDisplay(dev?.deviceDescriptor))
        const allReadings = []
        for (const dev of devices) {
            const deviceReadings = await readDeviceAmbientLightSensors(dev, options)
            allReadings.push(...deviceReadings)
        }
        return allReadings
    } catch (e) {
        log("Apple ALS enumeration failed", e)
        return []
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
    STUDIO_DISPLAY_2022_PRODUCT_ID,
    STUDIO_DISPLAY_XDR_2026_PRODUCT_ID,
    STUDIO_DISPLAY_2026_PRODUCT_ID,
    PRO_DISPLAY_XDR_PRODUCT_ID,
    APPLE_ALS_MODEL_NAMES,
    USB_CLASS_HID,
    USB_DESCRIPTOR_TYPE_HID,
    USB_DESCRIPTOR_TYPE_REPORT,
    HID_REPORT_TYPE_INPUT,
    HID_USAGE_PAGE_SENSORS,
    HID_USAGE_SENSOR_AMBIENT_LIGHT,
    HID_USAGE_SENSOR_DATA_ILLUMINANCE,
    HID_USAGE_SENSOR_DATA_COLOR_TEMP,
    HID_USAGE_SENSOR_DATA_CHROMA_X,
    HID_USAGE_SENSOR_DATA_CHROMA_Y,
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
    isSupportedAlsAppleDisplay,
    percentToRawBrightness,
    rawBrightnessToPercent,
    buildBrightnessReport,
    parseBrightnessReport,
    getHidReportDescriptorLength,
    hidDescriptorHasBrightnessUsage,
    decodeHidUnitExponent,
    readUnsignedBitsLE,
    parseAmbientLightHidDescriptor,
    parseAmbientLightReport,
    selectAmbientLightLux,
    discoverAndClaimBrightnessInterface,
    createFallbackAppleDisplay,
    getFallbackAppleDisplays,
    readAppleAmbientLightSensors,
    isProDisplayXDRAlias,
    isStudioDisplayAlias,
    getAppleDisplayAliasKey
}
