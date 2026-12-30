const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')

const root = path.resolve(__dirname, '..')
const appleDisplayUtils = require(path.join(root, 'src/apple-display-utils'))
const {
    APPLE_VENDOR_ID,
    STUDIO_DISPLAY_2026_PRODUCT_ID,
    PRO_DISPLAY_XDR_PRODUCT_ID,
    USB_CLASS_HID,
    USB_DESCRIPTOR_TYPE_HID,
    USB_DESCRIPTOR_TYPE_REPORT,
    getAppleDisplayProfile,
    isSupportedFallbackAppleDisplay,
    percentToRawBrightness,
    rawBrightnessToPercent,
    buildBrightnessReport,
    parseBrightnessReport,
    getHidReportDescriptorLength,
    hidDescriptorHasBrightnessUsage,
    getFallbackAppleDisplays,
    isWinUsbDriverMissingError,
    pruneStaleDeviceCaches,
    isProDisplayXDRAlias,
    isStudioDisplayAlias,
    getAppleDisplayAliasKey
} = appleDisplayUtils

function buildHidClassExtra(reportDescriptorLength, extraSubDescriptors = []) {
    const subDescriptors = [...extraSubDescriptors, { type: USB_DESCRIPTOR_TYPE_REPORT, length: reportDescriptorLength }]
    const buf = Buffer.alloc(6 + subDescriptors.length * 3)
    buf[0] = buf.length
    buf[1] = USB_DESCRIPTOR_TYPE_HID
    buf.writeUInt16LE(0x0111, 2)
    buf[4] = 0
    buf[5] = subDescriptors.length
    subDescriptors.forEach((sub, idx) => {
        const off = 6 + idx * 3
        buf[off] = sub.type
        buf.writeUInt16LE(sub.length, off + 1)
    })
    return buf
}

// Realistic Apple Monitor / VESA Virtual Controls Brightness HID Report Descriptor
const PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR = Buffer.from([
    0x05, 0x80,             // Usage Page (Monitor / 0x0080)
    0x09, 0x01,             // Usage (Monitor Control / 0x01)
    0xa1, 0x01,             // Collection (Application)
    0x85, 0x01,             //   Report ID (1)
    0x05, 0x82,             //   Usage Page (VESA Virtual Controls / 0x0082)
    0x09, 0x10,             //   Usage (Brightness / 0x10)
    0x16, 0x90, 0x01,       //   Logical Minimum (400)
    0x27, 0x50, 0xc3, 0x00, 0x00, // Logical Maximum (50000) - 4-byte short item!
    0x75, 0x20,             //   Report Size (32)
    0x95, 0x01,             //   Report Count (1)
    0xb1, 0x02,             //   Feature (Data, Var, Abs)
    0xc0                    // End Collection
])

const NON_BRIGHTNESS_HID_DESCRIPTOR = Buffer.from([
    0x05, 0x0c,             // Usage Page (Consumer)
    0x09, 0x01,             // Usage (Consumer Control)
    0xa1, 0x01,             // Collection (Application)
    0x09, 0xe9,             //   Usage (Volume Increment)
    0x81, 0x02,             //   Input
    0xc0                    // End Collection
])

function createMockUsbDevice({
    vendorId = APPLE_VENDOR_ID,
    productId = PRO_DISPLAY_XDR_PRODUCT_ID,
    serial = 'C021343007CJLC0AW',
    busNumber = 1,
    deviceAddress = 2,
    initialReport = Buffer.from([0x01, 0x70, 0x62, 0x00, 0x00, 0x5a, 0xa5]), // raw 25200 (50% on Pro Display XDR)
    interfaces = [],
    delayMs = 0,
    openError = null,
    onEvent = null
} = {}) {
    let report = Buffer.from(initialReport)
    let isOpen = false
    const claimed = new Set()
    const calls = {
        open: 0,
        close: 0,
        descriptorProbes: [],
        getReports: [],
        setReports: []
    }

    const record = (ev) => {
        if (onEvent) onEvent(ev)
    }

    const ifaceObjs = interfaces.map(cfg => ({
        interfaceNumber: cfg.interfaceNumber,
        descriptor: {
            bInterfaceNumber: cfg.interfaceNumber,
            bInterfaceClass: cfg.bInterfaceClass,
            extra: cfg.extra || Buffer.alloc(0)
        },
        claim() {
            if (!isOpen) throw new Error('Device not open')
            if (cfg.claimError) throw cfg.claimError
            if (claimed.has(cfg.interfaceNumber)) throw new Error(`Interface ${cfg.interfaceNumber} already claimed`)
            claimed.add(cfg.interfaceNumber)
            record({ type: 'claim', iface: cfg.interfaceNumber })
        },
        release(cb) {
            const done = () => {
                claimed.delete(cfg.interfaceNumber)
                record({ type: 'release', iface: cfg.interfaceNumber })
                cb(null)
            }
            if (delayMs > 0) setTimeout(done, delayMs)
            else queueMicrotask(done)
        }
    }))

    const ifaceByNum = new Map(ifaceObjs.map(i => [i.interfaceNumber, i]))
    const reportDescByNum = new Map(interfaces.map(cfg => [cfg.interfaceNumber, cfg.reportDescriptor]))

    const dev = {
        busNumber,
        deviceAddress,
        deviceDescriptor: {
            idVendor: vendorId,
            idProduct: productId,
            iSerialNumber: 3
        },
        interfaces: undefined,
        open() {
            if (openError) throw openError
            if (isOpen) throw new Error('Device already open')
            isOpen = true
            calls.open++
            dev.interfaces = ifaceObjs
            record({ type: 'open' })
        },
        close() {
            if (!isOpen) throw new Error('Device is not opened')
            if (claimed.size > 0) throw new Error('Cannot close with claimed interfaces')
            isOpen = false
            calls.close++
            record({ type: 'close' })
        },
        interface(num) {
            if (!isOpen) throw new Error('Device not open')
            const found = ifaceByNum.get(num)
            if (!found) throw new Error(`Unknown interface ${num}`)
            return found
        },
        getStringDescriptor(index, cb) {
            if (!isOpen) return cb(new Error('Device not open'))
            const run = () => {
                if (index !== 3) return cb(new Error(`Unexpected string index ${index}`))
                cb(null, serial)
            }
            if (delayMs > 0) setTimeout(run, delayMs)
            else queueMicrotask(run)
        },
        controlTransfer(bmRequestType, bRequest, wValue, wIndex, dataOrLength, cb) {
            if (!isOpen) return cb(new Error('Device not open'))
            if (!claimed.has(wIndex)) return cb(new Error(`Interface ${wIndex} is not claimed`))

            const run = () => {
                // Standard GET_DESCRIPTOR for HID Report Descriptor
                if (bmRequestType === 0x81 && bRequest === 0x06 && wValue === 0x2200) {
                    calls.descriptorProbes.push({ wIndex, length: dataOrLength })
                    const desc = reportDescByNum.get(wIndex)
                    if (!desc) return cb(new Error(`No report descriptor on interface ${wIndex}`))
                    return cb(null, desc.subarray(0, dataOrLength))
                }

                // HID GET_REPORT (Feature, Report ID 1)
                if (bmRequestType === 0xa1 && bRequest === 0x01 && wValue === 0x0301) {
                    calls.getReports.push({ wIndex, length: dataOrLength })
                    return cb(null, Buffer.from(report))
                }

                // HID SET_REPORT (Feature, Report ID 1)
                if (bmRequestType === 0x21 && bRequest === 0x09 && wValue === 0x0301) {
                    const written = Buffer.from(dataOrLength)
                    calls.setReports.push({ wIndex, data: written })
                    report = written
                    return cb(null, written.length)
                }

                cb(new Error(`Unexpected controlTransfer: ${bmRequestType}, ${bRequest}, ${wValue}, ${wIndex}`))
            }

            if (delayMs > 0) setTimeout(run, delayMs)
            else queueMicrotask(run)
        },
        _calls: calls,
        _getCurrentReport: () => Buffer.from(report)
    }

    return dev
}

test('package.json build.files includes src/apple-display-utils.js', () => {
    const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'))
    assert.ok(pkg.build.files.includes('src/apple-display-utils.js'))
})

test('profiles define Studio Display 2026 (0x1118) and Pro Display XDR (0x9243)', () => {
    const studio2026 = getAppleDisplayProfile(STUDIO_DISPLAY_2026_PRODUCT_ID)
    assert.equal(studio2026.minBrightness, 400)
    assert.equal(studio2026.maxBrightness, 60000)
    assert.equal(studio2026.brightnessInterface, 0x07)
    assert.equal(studio2026.modelName, 'Apple Studio Display')

    const proXdr = getAppleDisplayProfile(PRO_DISPLAY_XDR_PRODUCT_ID)
    assert.equal(proXdr.minBrightness, 400)
    assert.equal(proXdr.maxBrightness, 50000)
    assert.equal(proXdr.brightnessInterface, null)
    assert.equal(proXdr.modelName, 'Apple Pro Display XDR')

    assert.equal(getAppleDisplayProfile(0x1114), null)
    assert.equal(isSupportedFallbackAppleDisplay({ idVendor: APPLE_VENDOR_ID, idProduct: 0x1118 }), true)
    assert.equal(isSupportedFallbackAppleDisplay({ idVendor: APPLE_VENDOR_ID, idProduct: 0x9243 }), true)
    assert.equal(isSupportedFallbackAppleDisplay({ idVendor: 0x1234, idProduct: 0x9243 }), false)
    assert.equal(isSupportedFallbackAppleDisplay({ idVendor: APPLE_VENDOR_ID, idProduct: 0x1114 }), false)
})

test('brightness scaling and uint32LE report encoding preserve bytes 5-6', () => {
    const studioProfile = getAppleDisplayProfile(0x1118)
    const xdrProfile = getAppleDisplayProfile(0x9243)

    assert.equal(percentToRawBrightness(0, studioProfile), 400)
    assert.equal(percentToRawBrightness(50, studioProfile), 30200)
    assert.equal(percentToRawBrightness(100, studioProfile), 60000)

    assert.equal(percentToRawBrightness(0, xdrProfile), 400)
    assert.equal(percentToRawBrightness(50, xdrProfile), 25200)
    assert.equal(percentToRawBrightness(100, xdrProfile), 50000)
    assert.equal(percentToRawBrightness(-15, xdrProfile), 400)
    assert.equal(percentToRawBrightness(150, xdrProfile), 50000)
    assert.throws(() => percentToRawBrightness(NaN, xdrProfile), RangeError)

    assert.equal(rawBrightnessToPercent(400, xdrProfile), 0)
    assert.equal(rawBrightnessToPercent(25200, xdrProfile), 50)
    assert.equal(rawBrightnessToPercent(50000, xdrProfile), 100)
    assert.equal(rawBrightnessToPercent(200, xdrProfile), 0)
    assert.equal(rawBrightnessToPercent(80000, xdrProfile), 100)

    const existing = Buffer.from([0x01, 0x90, 0x01, 0x00, 0x00, 0xab, 0xcd])
    const reportMax = buildBrightnessReport(100, xdrProfile, existing)
    assert.deepEqual(reportMax, Buffer.from([0x01, 0x50, 0xc3, 0x00, 0x00, 0xab, 0xcd]))
    assert.equal(parseBrightnessReport(reportMax, xdrProfile), 100)

    const reportNoPrior = buildBrightnessReport(0, xdrProfile)
    assert.deepEqual(reportNoPrior, Buffer.from([0x01, 0x90, 0x01, 0x00, 0x00, 0x00, 0x00]))
    assert.equal(parseBrightnessReport(reportNoPrior, xdrProfile), 0)

    // Verify full 32-bit LE decoding (value > 65535 clamps cleanly to 100%, not truncated to uint16)
    const high32Report = Buffer.from([0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00]) // 65536
    assert.equal(parseBrightnessReport(high32Report, xdrProfile), 100)

    assert.throws(() => parseBrightnessReport(Buffer.from([0x01, 0x00]), xdrProfile))
})

test('HID class descriptor length and report descriptor parser match Usage Page 0x0082 / Usage 0x0010', () => {
    const extra = buildHidClassExtra(142, [{ type: 0x23, length: 16 }])
    assert.equal(getHidReportDescriptorLength(extra), 142)

    // Preceded by another class descriptor
    const combined = Buffer.concat([Buffer.from([0x04, 0x24, 0x00, 0x01]), buildHidClassExtra(88)])
    assert.equal(getHidReportDescriptorLength(combined), 88)
    assert.equal(getHidReportDescriptorLength(Buffer.alloc(0)), 1024)

    // Standard Apple Pro Display XDR brightness descriptor (includes 4-byte short item)
    assert.equal(hidDescriptorHasBrightnessUsage(PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR), true)
    assert.equal(hidDescriptorHasBrightnessUsage(NON_BRIGHTNESS_HID_DESCRIPTOR), false)

    // 2-byte Usage Page (0x0082) + 2-byte Usage (0x0010)
    assert.equal(hidDescriptorHasBrightnessUsage(Buffer.from([
        0x06, 0x82, 0x00,
        0x0a, 0x10, 0x00,
        0xb1, 0x02
    ])), true)

    // Extended 4-byte Usage (0x00820010)
    assert.equal(hidDescriptorHasBrightnessUsage(Buffer.from([
        0x0b, 0x10, 0x00, 0x82, 0x00,
        0xb1, 0x02
    ])), true)

    // Global Push/Pop preserves Usage Page 0x0082
    assert.equal(hidDescriptorHasBrightnessUsage(Buffer.from([
        0x05, 0x82, // Usage Page 0x0082
        0xa4,       // Push
        0x05, 0x0c, // Usage Page 0x000C
        0x09, 0x10, // Usage 0x0010 under 0x000C (must not match)
        0xb4,       // Pop (back to 0x0082)
        0x09, 0x10  // Usage 0x0010 under 0x0082 (matches!)
    ])), true)

    // Usage Min / Usage Max range containing 0x0010
    assert.equal(hidDescriptorHasBrightnessUsage(Buffer.from([
        0x05, 0x82,
        0x19, 0x08,
        0x29, 0x20,
        0xb1, 0x02
    ])), true)

    // Long item (0xFE) skipped without losing alignment
    assert.equal(hidDescriptorHasBrightnessUsage(Buffer.from([
        0xfe, 0x02, 0x01, 0xaa, 0xbb,
        0x05, 0x82,
        0x09, 0x10
    ])), true)

    // Usage Page 0x0082 with non-brightness Usage (0x0012 Contrast) does not match
    assert.equal(hidDescriptorHasBrightnessUsage(Buffer.from([
        0x05, 0x82,
        0x09, 0x12,
        0xb1, 0x02
    ])), false)

    // Truncated descriptor does not throw
    assert.equal(hidDescriptorHasBrightnessUsage(Buffer.from([0x06, 0x82])), false)
    assert.equal(hidDescriptorHasBrightnessUsage(null), false)
})

test('Pro Display XDR (0x9243) dynamically discovers HID interface, caches it, and preserves bytes 5-6 on write', async () => {
    const mockDev = createMockUsbDevice({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        serial: 'C021343007CJLC0AW\0 ',
        busNumber: 2,
        deviceAddress: 10,
        initialReport: Buffer.from([0x01, 0x70, 0x62, 0x00, 0x00, 0x5a, 0xa5]),
        interfaces: [
            { interfaceNumber: 0, bInterfaceClass: 0x01 }, // Audio (not HID)
            {
                interfaceNumber: 2,
                bInterfaceClass: USB_CLASS_HID,
                extra: buildHidClassExtra(NON_BRIGHTNESS_HID_DESCRIPTOR.length),
                reportDescriptor: NON_BRIGHTNESS_HID_DESCRIPTOR
            },
            {
                interfaceNumber: 3,
                bInterfaceClass: USB_CLASS_HID,
                claimError: new Error('LIBUSB_ERROR_ACCESS')
            },
            {
                interfaceNumber: 5,
                bInterfaceClass: USB_CLASS_HID,
                extra: buildHidClassExtra(PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR.length),
                reportDescriptor: PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR
            }
        ]
    })

    const displays = getFallbackAppleDisplays([], {
        usb: { getDeviceList: () => [mockDev] },
        log: () => {}
    })
    assert.equal(displays.length, 1)
    const display = displays[0]

    assert.equal(display.getProductId(), PRO_DISPLAY_XDR_PRODUCT_ID)
    assert.equal(display.getModelName(), 'Apple Pro Display XDR')
    assert.equal(await display.getSerialNumber(), 'C021343007CJLC0AW')
    assert.equal(await display.getBrightness(), 50)

    await display.setBrightness(100)
    assert.equal(await display.getBrightness(), 100)

    // Interface discovery probed interface 2 then matched interface 5, and cached it (no re-probing)
    assert.deepEqual(mockDev._calls.descriptorProbes.map(p => p.wIndex), [2, 5])
    assert.equal(mockDev._calls.setReports.length, 1)
    assert.equal(mockDev._calls.setReports[0].wIndex, 5)
    assert.deepEqual(
        mockDev._calls.setReports[0].data,
        Buffer.from([0x01, 0x50, 0xc3, 0x00, 0x00, 0x5a, 0xa5])
    )
    assert.equal(mockDev._calls.open, mockDev._calls.close)
})

test('Studio Display 2026 (0x1118) uses static interface 0x07 without HID descriptor discovery', async () => {
    const mockDev = createMockUsbDevice({
        productId: STUDIO_DISPLAY_2026_PRODUCT_ID,
        serial: 'STUDIO2026SERIAL',
        busNumber: 2,
        deviceAddress: 11,
        initialReport: Buffer.from([0x01, 0xf8, 0x75, 0x00, 0x00, 0x11, 0x22]), // 30200 = 50%
        interfaces: [
            { interfaceNumber: 0x07, bInterfaceClass: USB_CLASS_HID }
        ]
    })

    const displays = getFallbackAppleDisplays(['ALREADY_HANDLED'], {
        usb: { getDeviceList: () => [mockDev] },
        log: () => {}
    })
    assert.equal(displays.length, 1)
    const display = displays[0]

    assert.equal(display.getModelName(), 'Apple Studio Display')
    assert.equal(await display.getSerialNumber(), 'STUDIO2026SERIAL')
    assert.equal(await display.getBrightness(), 50)

    await display.setBrightness(100)
    assert.equal(mockDev._calls.descriptorProbes.length, 0)
    assert.equal(mockDev._calls.setReports[0].wIndex, 0x07)
    assert.deepEqual(
        mockDev._calls.setReports[0].data,
        Buffer.from([0x01, 0x60, 0xea, 0x00, 0x00, 0x11, 0x22])
    )

    // Deduplicates serials already handled by studio-display-control
    const dupDisplays = getFallbackAppleDisplays(['STUDIO2026SERIAL'], {
        usb: { getDeviceList: () => [mockDev] },
        log: () => {}
    })
    assert.equal(await dupDisplays[0].getSerialNumber(), undefined)
})

test('failed HID discovery closes device cleanly and failed open does not close', async () => {
    const noMatchDev = createMockUsbDevice({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        busNumber: 3,
        deviceAddress: 1,
        interfaces: [
            {
                interfaceNumber: 1,
                bInterfaceClass: USB_CLASS_HID,
                extra: buildHidClassExtra(NON_BRIGHTNESS_HID_DESCRIPTOR.length),
                reportDescriptor: NON_BRIGHTNESS_HID_DESCRIPTOR
            }
        ]
    })

    const [noMatchDisplay] = getFallbackAppleDisplays([], {
        usb: { getDeviceList: () => [noMatchDev] },
        log: () => {}
    })
    await assert.rejects(() => noMatchDisplay.getBrightness(), /Could not find HID brightness interface/)
    assert.equal(noMatchDev._calls.open, 1)
    assert.equal(noMatchDev._calls.close, 1)

    const openFailDev = createMockUsbDevice({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        busNumber: 3,
        deviceAddress: 2,
        openError: new Error('LIBUSB_ERROR_NOT_SUPPORTED')
    })
    const [openFailDisplay] = getFallbackAppleDisplays([], {
        usb: { getDeviceList: () => [openFailDev] },
        log: () => {}
    })
    await assert.rejects(() => openFailDisplay.getBrightness(), /LIBUSB_ERROR_NOT_SUPPORTED/)
    assert.equal(openFailDev._calls.close, 0)
})

test('per-device async mutex serializes same-device calls, recovers after errors, and isolates different devices', async () => {
    const events = []
    let activeCount = 0
    let maxConcurrentSameDevice = 0

    const devA = createMockUsbDevice({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        serial: 'XDR-A',
        busNumber: 4,
        deviceAddress: 1,
        delayMs: 10,
        interfaces: [
            {
                interfaceNumber: 5,
                bInterfaceClass: USB_CLASS_HID,
                extra: buildHidClassExtra(PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR.length),
                reportDescriptor: PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR
            }
        ],
        onEvent(ev) {
            if (ev.type === 'open') {
                activeCount++
                maxConcurrentSameDevice = Math.max(maxConcurrentSameDevice, activeCount)
            } else if (ev.type === 'close') {
                activeCount--
            }
            events.push(`A:${ev.type}`)
        }
    })

    // Second wrapper targeting the same busNumber/deviceAddress must share the same mutex
    const [displayA1] = getFallbackAppleDisplays([], { usb: { getDeviceList: () => [devA] }, log: () => {} })
    const [displayA2] = getFallbackAppleDisplays([], { usb: { getDeviceList: () => [devA] }, log: () => {} })

    const results = await Promise.allSettled([
        displayA1.setBrightness(25),
        displayA1.withBrightnessInterface(async () => { throw new Error('transient usb error') }),
        displayA2.setBrightness(75),
        displayA1.getBrightness()
    ])

    assert.equal(results[0].status, 'fulfilled')
    assert.equal(results[1].status, 'rejected')
    assert.equal(results[2].status, 'fulfilled')
    assert.equal(results[3].status, 'fulfilled')
    assert.equal(results[3].value, 75)
    assert.equal(maxConcurrentSameDevice, 1)

    // Two distinct devices run concurrently without blocking each other
    let simultaneousActive = 0
    let maxSimultaneousAcrossDevices = 0
    const makeConcurrentDev = (address) => createMockUsbDevice({
        productId: STUDIO_DISPLAY_2026_PRODUCT_ID,
        serial: `SD-${address}`,
        busNumber: 5,
        deviceAddress: address,
        delayMs: 25,
        interfaces: [{ interfaceNumber: 0x07, bInterfaceClass: USB_CLASS_HID }],
        onEvent(ev) {
            if (ev.type === 'open') {
                simultaneousActive++
                maxSimultaneousAcrossDevices = Math.max(maxSimultaneousAcrossDevices, simultaneousActive)
            } else if (ev.type === 'close') {
                simultaneousActive--
            }
        }
    })

    const [d1, d2] = getFallbackAppleDisplays([], {
        usb: { getDeviceList: () => [makeConcurrentDev(1), makeConcurrentDev(2)] },
        log: () => {}
    })
    await Promise.all([d1.getBrightness(), d2.getBrightness()])
    assert.equal(maxSimultaneousAcrossDevices, 2)
})

test('alias matching binds APPAE2D / prodisplayxdr without duplicating or swapping sliders', () => {
    const proDisplayWin32 = {
        id: '\\\\?\\DISPLAY#APPAE2D#5&871A489&0&UID4353',
        key: '5&871A489&0&UID4353',
        hwid: ['\\\\?\\DISPLAY', 'APPAE2D', '5&871A489&0&UID4353'],
        name: 'Generic Monitor (ProDisplayXDR)',
        type: 'none'
    }
    const studioDisplayWin32 = {
        id: '\\\\?\\DISPLAY#APPAE3A#5&1111111&0&UID4352',
        key: '5&1111111&0&UID4352',
        hwid: ['\\\\?\\DISPLAY', 'APPAE3A', '5&1111111&0&UID4352'],
        name: 'Studio Display',
        type: 'none'
    }
    const dellWin32 = {
        id: '\\\\?\\DISPLAY#DEL419A#5&2222222&0&UID4354',
        key: '5&2222222&0&UID4354',
        hwid: ['\\\\?\\DISPLAY', 'DEL419A', '5&2222222&0&UID4354'],
        name: 'DELL U2723QE',
        type: 'ddcci'
    }

    assert.equal(isProDisplayXDRAlias(proDisplayWin32), true)
    assert.equal(isProDisplayXDRAlias({ name: 'Pro Display XDR', hwid: ['DISPLAY', 'UNKNOWN', 'K1'] }), true)
    assert.equal(isProDisplayXDRAlias(studioDisplayWin32), false)
    assert.equal(isStudioDisplayAlias(proDisplayWin32), true)
    assert.equal(isStudioDisplayAlias({ name: 'ProDisplayXDR' }), true)
    assert.equal(isStudioDisplayAlias(dellWin32), false)

    // Mixed Studio Display + Pro Display XDR: each binds to its matching Windows display key
    const monitors = {
        [dellWin32.key]: { ...dellWin32 },
        [studioDisplayWin32.key]: { ...studioDisplayWin32 },
        [proDisplayWin32.key]: { ...proDisplayWin32 }
    }
    const xdrKey = getAppleDisplayAliasKey(monitors, [], 'C021343007CJLC0AW', {
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        modelName: 'Apple Pro Display XDR'
    })
    assert.equal(xdrKey, proDisplayWin32.key)

    const studioKey = getAppleDisplayAliasKey(monitors, [xdrKey], 'STUDIO_SERIAL', {
        productId: STUDIO_DISPLAY_2026_PRODUCT_ID,
        modelName: 'Apple Studio Display'
    })
    assert.equal(studioKey, studioDisplayWin32.key)

    // Re-pairing after DDC/CI resets type to "none" while serial remains on the monitor
    monitors[proDisplayWin32.key].serial = 'C021343007CJLC0AW'
    monitors[proDisplayWin32.key].type = 'none'
    assert.equal(
        getAppleDisplayAliasKey(monitors, [], 'C021343007CJLC0AW', { productId: PRO_DISPLAY_XDR_PRODUCT_ID }),
        proDisplayWin32.key
    )
})

function loadMonitorsAppleFunctions({ sdctl, usb }) {
    const source = fs.readFileSync(path.join(root, 'src/Monitors.js'), 'utf8')
    const startIdx = source.indexOf('let appleStudioUnavailable = false')
    const endIdx = source.indexOf('getHDRDisplays = async')
    assert.ok(startIdx > 0 && endIdx > startIdx, 'Could not locate Apple display section in src/Monitors.js')
    const snippet = source.slice(startIdx, endIdx)

    const ipcMessages = []
    const context = {
        monitors: {},
        monitorsAppleStudio: {},
        ipcMessages,
        process: { send: (msg) => ipcMessages.push(msg) },
        console: { log() {} },
        updateDisplay(target, key, info) {
            if (!target[key]) target[key] = {}
            Object.assign(target[key], info)
            return true
        },
        require(specifier) {
            if (specifier === './apple-display-utils') {
                return {
                    ...appleDisplayUtils,
                    getFallbackAppleDisplays: (existingSerials) =>
                        appleDisplayUtils.getFallbackAppleDisplays(existingSerials, { usb, log: () => {} })
                }
            }
            if (specifier === 'studio-display-control') return sdctl
            throw new Error(`Unexpected require in Monitors Apple test: ${specifier}`)
        }
    }
    vm.createContext(context)
    vm.runInContext(snippet, context)
    return context
}

test('Monitors.js isolates per-display USB errors and avoids duplicating APPAE2D sliders across DDC/CI passes', async () => {
    const workingXdrDev = createMockUsbDevice({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        serial: 'C021343007CJLC0AW',
        busNumber: 6,
        deviceAddress: 1,
        initialReport: Buffer.from([0x01, 0x70, 0x62, 0x00, 0x00, 0x33, 0x44]),
        interfaces: [
            {
                interfaceNumber: 4,
                bInterfaceClass: USB_CLASS_HID,
                extra: buildHidClassExtra(PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR.length),
                reportDescriptor: PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR
            }
        ]
    })

    const brokenFallbackDev = createMockUsbDevice({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        busNumber: 6,
        deviceAddress: 2,
        openError: new Error('LIBUSB_ERROR_ACCESS')
    })

    const brokenSdctlDisplay = {
        async getSerialNumber() { throw new Error('broken studio display') },
        async getBrightness() { throw new Error('broken studio display') },
        async setBrightness() { throw new Error('broken studio display') },
        getModelName() { return 'Apple Studio Display' }
    }

    const ctx = loadMonitorsAppleFunctions({
        sdctl: { getDisplays: () => [brokenSdctlDisplay] },
        usb: { getDeviceList: () => [brokenFallbackDev, workingXdrDev] }
    })

    const monitors = {
        '5&871A489&0&UID4353': {
            id: '\\\\?\\DISPLAY#APPAE2D#5&871A489&0&UID4353',
            key: '5&871A489&0&UID4353',
            hwid: ['\\\\?\\DISPLAY', 'APPAE2D', '5&871A489&0&UID4353'],
            name: 'Generic Monitor (ProDisplayXDR)',
            type: 'none'
        }
    }
    ctx.monitors = monitors

    // Pass 1 (before DDC/CI)
    ctx.monitorsAppleStudio = await ctx.getStudioDisplay(monitors)
    assert.deepEqual(Object.keys(monitors), ['5&871A489&0&UID4353'])
    assert.equal(monitors['5&871A489&0&UID4353'].type, 'studio-display')
    assert.equal(monitors['5&871A489&0&UID4353'].serial, 'C021343007CJLC0AW')
    assert.equal(monitors['5&871A489&0&UID4353'].brightness, 50)

    // Simulate DDC/CI marking the monitor as unsupported
    monitors['5&871A489&0&UID4353'].type = 'none'

    // Pass 2 (after DDC/CI) — must re-attach to the exact same key without duplicating sliders
    ctx.monitorsAppleStudio = await ctx.getStudioDisplay(monitors)
    assert.deepEqual(Object.keys(monitors), ['5&871A489&0&UID4353'])
    assert.equal(monitors['5&871A489&0&UID4353'].type, 'studio-display')

    // Setting brightness via cached display succeeds and preserves trailing bytes
    assert.equal(await ctx.setStudioDisplayBrightness('C021343007CJLC0AW', 100), true)
    assert.deepEqual(
        workingXdrDev._getCurrentReport(),
        Buffer.from([0x01, 0x50, 0xc3, 0x00, 0x00, 0x33, 0x44])
    )

    // Setting brightness when cache is missing/broken falls back to rediscovery and isolates broken devices
    ctx.monitorsAppleStudio = {
        '5&871A489&0&UID4353': {
            async setBrightness() { throw new Error('stale usb handle') }
        }
    }
    assert.equal(await ctx.setStudioDisplayBrightness('C021343007CJLC0AW', 0), true)
    assert.deepEqual(
        workingXdrDev._getCurrentReport(),
        Buffer.from([0x01, 0x90, 0x01, 0x00, 0x00, 0x33, 0x44])
    )
})

test('WinUSB driver missing detection and Monitors.js warning IPC emit/clear cleanly', async () => {
    assert.equal(isWinUsbDriverMissingError(new Error('LIBUSB_ERROR_NOT_SUPPORTED')), true)
    assert.equal(isWinUsbDriverMissingError(new Error('LIBUSB_ERROR_ACCESS')), true)
    assert.equal(isWinUsbDriverMissingError({ errno: -12 }), true)
    assert.equal(isWinUsbDriverMissingError({ errno: -3 }), true)
    assert.equal(isWinUsbDriverMissingError(new Error('LIBUSB_ERROR_TIMEOUT')), false)
    assert.equal(isWinUsbDriverMissingError(null), false)

    // Stale mutex cache pruning succeeds without throwing
    pruneStaleDeviceCaches([])

    const missingWinUsbDev = createMockUsbDevice({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        busNumber: 8,
        deviceAddress: 1,
        openError: Object.assign(new Error('LIBUSB_ERROR_NOT_SUPPORTED'), { errno: -12 })
    })
    const workingXdrDev = createMockUsbDevice({
        productId: PRO_DISPLAY_XDR_PRODUCT_ID,
        serial: 'C021343007CJLC0AW',
        busNumber: 8,
        deviceAddress: 2,
        interfaces: [
            {
                interfaceNumber: 2,
                bInterfaceClass: USB_CLASS_HID,
                extra: buildHidClassExtra(PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR.length),
                reportDescriptor: PRO_DISPLAY_BRIGHTNESS_HID_DESCRIPTOR
            }
        ]
    })

    let currentDevices = [missingWinUsbDev]
    const ctx = loadMonitorsAppleFunctions({
        sdctl: { getDisplays: () => [] },
        usb: { getDeviceList: () => currentDevices }
    })

    // First scan with missing WinUSB emits warning status
    await ctx.getStudioDisplay({})
    assert.equal(ctx.ipcMessages.length, 1)
    assert.equal(ctx.ipcMessages[0].type, 'appleDisplayWinUsbStatus')
    assert.equal(ctx.ipcMessages[0].missing.length, 1)
    assert.equal(ctx.ipcMessages[0].missing[0].deviceId, 'USB\\VID_05AC&PID_9243')

    // Second scan with same missing state does NOT spam duplicate IPC messages
    await ctx.getStudioDisplay({})
    assert.equal(ctx.ipcMessages.length, 1)

    // Once WinUSB is installed and device opens cleanly, warning clears back to []
    currentDevices = [workingXdrDev]
    await ctx.getStudioDisplay({})
    assert.equal(ctx.ipcMessages.length, 2)
    assert.equal(ctx.ipcMessages[1].type, 'appleDisplayWinUsbStatus')
    assert.equal(ctx.ipcMessages[1].missing.length, 0)
})
