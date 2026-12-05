const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')

const root = path.resolve(__dirname, '..')
const {
    APPLE_VENDOR_ID,
    PRO_DISPLAY_XDR_PRODUCT_ID,
    STUDIO_DISPLAY_XDR_2026_PRODUCT_ID,
    USB_CLASS_HID,
    USB_DESCRIPTOR_TYPE_HID,
    USB_DESCRIPTOR_TYPE_REPORT,
    decodeHidUnitExponent,
    readUnsignedBitsLE,
    parseAmbientLightHidDescriptor,
    parseAmbientLightReport,
    selectAmbientLightLux,
    readAppleAmbientLightSensors,
    getFallbackAppleDisplays
} = require(path.join(root, 'src/apple-display-utils'))
const { AppleDisplayLightSensor } = require(path.join(root, 'src/light-sensor/sensors/apple-display-light-sensor'))

// Real captured HID Report Descriptors from Apple Pro Display XDR (PID 0x9243)
const REAL_XDR_FRONT_ALS_DESCRIPTOR = Buffer.from(
    '05200941a101850105200a16031501250275089501a1020a40080a4108b100c00a0e0316c80026102775109501b102' +
    '0a09031501250175089501a1020a3108b100c00615ff0a0001350045001501250175089501a1020a0101b100c00520' +
    '0a19031501250475089501a1020a50080a51080a52080a5508b100c00a180316018026ff7f7510950a5500b1020a01' +
    '021501250775089501a1020a00080a01080a02080a03080a04080a05080a0608b100c00a0403150026102775109501' +
    'b1020ad1e4550e150026102775209501b1420ad114550d15002700e1f50575209501b1420ad3145500350045011500' +
    '2700e1f50575209501b14205200a0202350045001501250175089501a1020a11080a13088100c00ad10467e1000001' +
    '550d15002700e1f5057520950181020ad2046701000100550015002740420f007520950181020ad404650015002700' +
    'e1f50555087520950181020ad50415002700e1f5055508752095018102c0',
    'hex'
)

const REAL_XDR_REAR_ALS_DESCRIPTOR = Buffer.from(
    '05200941a101850105200a16031501250275089501a1020a40080a4108b100c00a0e0316c80026102775109501b102' +
    '0a09031501250175089501a1020a3108b100c00615ff0a0001350045001501250175089501a1020a0201b100c00520' +
    '0a19031501250475089501a1020a50080a51080a52080a5508b100c00a180316018026ff7f7510950a5500b1020a01' +
    '021501250775089501a1020a00080a01080a02080a03080a04080a05080a0608b100c00a0403150026102775109501' +
    'b1020ad1e4550e150026102775209501b1420ad114550d15002700e1f50575209501b1420ad3145500350045011500' +
    '2700e1f50575209501b14205200a0202350045001501250175089501a1020a11080a13088100c00ad10467e1000001' +
    '550d15002700e1f5057520950181020ad2046701000100550015002740420f007520950181020ad404650015002700' +
    'e1f50555087520950181020ad50415002700e1f5055508752095018102c0',
    'hex'
)

const REAL_XDR_BRIGHTNESS_DESCRIPTOR = Buffer.from(
    '05800901a101850106820009101690012750c3000067e1000001550e75209501b142050f0950150026204e661001550d7510b14206820009101690012750c3000067e1000001550e752095018102c0',
    'hex'
)

const REAL_XDR_ORIENTATION_DESCRIPTOR = Buffer.from(
    '0520098aa1018501466801342668011465140a7f040a80040a8104950375098102950175058105c0',
    'hex'
)

function buildHidClassExtra(reportDescriptorLength) {
    const buf = Buffer.alloc(9)
    buf[0] = 9
    buf[1] = USB_DESCRIPTOR_TYPE_HID
    buf.writeUInt16LE(0x0111, 2)
    buf[4] = 0
    buf[5] = 1
    buf[6] = USB_DESCRIPTOR_TYPE_REPORT
    buf.writeUInt16LE(reportDescriptorLength, 7)
    return buf
}

test('HID unit exponent decoding and bit slicing match HID 1.11 spec', () => {
    assert.equal(decodeHidUnitExponent(0x00), 0)
    assert.equal(decodeHidUnitExponent(0x07), 7)
    assert.equal(decodeHidUnitExponent(0x08), -8)
    assert.equal(decodeHidUnitExponent(0x0d), -3)
    assert.equal(decodeHidUnitExponent(0x0e), -2)
    assert.equal(decodeHidUnitExponent(0x0f), -1)

    const buf = Buffer.from([0x01, 0x01, 0x7c, 0x60, 0x00, 0x00])
    assert.equal(readUnsignedBitsLE(buf, 16, 32), 24700)
    assert.equal(readUnsignedBitsLE(Buffer.from([0b10110100, 0b00000110]), 2, 9), 0b110101101)
    assert.throws(() => readUnsignedBitsLE(Buffer.from([0x01]), 8, 8), RangeError)
})

test('parses real Pro Display XDR front and rear ALS descriptors and live reports accurately', () => {
    const frontSpecs = parseAmbientLightHidDescriptor(REAL_XDR_FRONT_ALS_DESCRIPTOR)
    assert.equal(frontSpecs.length, 1)
    assert.equal(frontSpecs[0].reportId, 1)
    assert.equal(frontSpecs[0].reportByteLength, 18)
    assert.equal(frontSpecs[0].positionHint, 'front')
    assert.deepEqual(frontSpecs[0].illuminance, { bitOffset: 16, bitSize: 32, unitExponent: -3 })
    assert.deepEqual(frontSpecs[0].colorTemp, { bitOffset: 48, bitSize: 32, unitExponent: 0 })
    assert.deepEqual(frontSpecs[0].chromaX, { bitOffset: 80, bitSize: 32, unitExponent: -8 })
    assert.deepEqual(frontSpecs[0].chromaY, { bitOffset: 112, bitSize: 32, unitExponent: -8 })

    const rearSpecs = parseAmbientLightHidDescriptor(REAL_XDR_REAR_ALS_DESCRIPTOR)
    assert.equal(rearSpecs.length, 1)
    assert.equal(rearSpecs[0].positionHint, 'rear')

    // Non-ALS interfaces return empty
    assert.deepEqual(parseAmbientLightHidDescriptor(REAL_XDR_BRIGHTNESS_DESCRIPTOR), [])
    assert.deepEqual(parseAmbientLightHidDescriptor(REAL_XDR_ORIENTATION_DESCRIPTOR), [])

    // Live captured reports from Pro Display XDR
    const frontReading = parseAmbientLightReport(Buffer.from('01017c600000760a0000686cbf02e8d36b02', 'hex'), frontSpecs[0])
    assert.ok(Math.abs(frontReading.lux - 24.7) < 0.001)
    assert.equal(frontReading.colorTemp, 2678)
    assert.ok(Math.abs(frontReading.chromaX - 0.4610) < 0.0002)
    assert.ok(Math.abs(frontReading.chromaY - 0.4062) < 0.0002)
    assert.equal(frontReading.hasColor, true)

    const rearReading = parseAmbientLightReport(Buffer.from('01015f7b02009a08000048e10f0314477202', 'hex'), rearSpecs[0])
    assert.ok(Math.abs(rearReading.lux - 162.655) < 0.001)
    assert.equal(rearReading.colorTemp, 2202)
    assert.equal(rearReading.hasColor, true)

    // Darkness (0 lux, 0 color) is a valid reading of darkness, not a fault
    const darkReport = Buffer.alloc(18)
    darkReport[0] = 1
    const darkReading = parseAmbientLightReport(darkReport, frontSpecs[0])
    assert.equal(darkReading.lux, 0)
    assert.equal(darkReading.colorTemp, null)
    assert.equal(darkReading.hasColor, false)
})

test('parses dual-collection single-interface ALS descriptor (Studio Display XDR style)', () => {
    const dualDescriptor = Buffer.from([
        0x06, 0x00, 0xff, 0x09, 0x1a, 0xa1, 0x01, 0xc0, // Empty vendor collection without report ID
        0x05, 0x20, 0x09, 0x41, 0xa1, 0x01,
        0x85, 0x01, // Report ID 1 (Front)
        0x0a, 0xd1, 0x04, 0x55, 0x0d, 0x75, 0x20, 0x95, 0x01, 0x81, 0x02,
        0xc0,
        0x05, 0x20, 0x09, 0x41, 0xa1, 0x01,
        0x85, 0x02, // Report ID 2 (Rear)
        0x0a, 0xd1, 0x04, 0x55, 0x0d, 0x75, 0x20, 0x95, 0x01, 0x81, 0x02,
        0xc0
    ])
    const specs = parseAmbientLightHidDescriptor(dualDescriptor)
    assert.equal(specs.length, 2)
    assert.equal(specs[0].reportId, 1)
    assert.equal(specs[0].positionHint, 'front')
    assert.equal(specs[0].reportByteLength, 5)
    assert.equal(specs[1].reportId, 2)
    assert.equal(specs[1].positionHint, 'rear')
    assert.equal(specs[1].reportByteLength, 5)
})

test('selectAmbientLightLux supports max (default), front, rear, average, and darkness (0 lux)', () => {
    const dual = [
        { position: 'front', lux: 24.7 },
        { position: 'rear', lux: 162.655 }
    ]
    assert.equal(selectAmbientLightLux(dual), 162.655)
    assert.equal(selectAmbientLightLux(dual, 'max'), 162.655)
    assert.equal(selectAmbientLightLux(dual, 'front'), 24.7)
    assert.equal(selectAmbientLightLux(dual, 'rear'), 162.655)
    assert.ok(Math.abs(selectAmbientLightLux(dual, 'average') - 93.6775) < 0.0001)

    // Single-sensor display falls back gracefully even if rear is selected
    const single = [{ position: 'front', lux: 42 }]
    assert.equal(selectAmbientLightLux(single, 'rear'), 42)

    // Darkness (0 lux) is valid
    assert.equal(selectAmbientLightLux([{ position: 'front', lux: 0 }, { position: 'rear', lux: 0 }], 'max'), 0)
    assert.equal(selectAmbientLightLux([], 'max'), null)
})

test('readAppleAmbientLightSensors discovers, caches, and shares per-device mutex with brightness control', async () => {
    let openCount = 0
    let maxConcurrent = 0
    let active = 0
    const probes = []
    let brightnessReport = Buffer.from([0x01, 0x70, 0x62, 0x00, 0x00, 0x12, 0x34])
    const alsReports = new Map([
        [0, Buffer.from('01017c600000760a0000686cbf02e8d36b02', 'hex')],
        [1, Buffer.from('01015f7b02009a08000048e10f0314477202', 'hex')]
    ])
    const descriptors = new Map([
        [0, REAL_XDR_FRONT_ALS_DESCRIPTOR],
        [1, REAL_XDR_REAR_ALS_DESCRIPTOR],
        [2, REAL_XDR_BRIGHTNESS_DESCRIPTOR],
        [3, REAL_XDR_ORIENTATION_DESCRIPTOR]
    ])

    const claimed = new Set()
    let isOpen = false
    const makeIface = (num) => ({
        interfaceNumber: num,
        descriptor: {
            bInterfaceNumber: num,
            bInterfaceClass: USB_CLASS_HID,
            extra: buildHidClassExtra(descriptors.get(num).length)
        },
        claim() {
            if (!isOpen) throw new Error('not open')
            if (claimed.has(num)) throw new Error(`iface ${num} already claimed`)
            claimed.add(num)
        },
        release(cb) {
            setTimeout(() => {
                claimed.delete(num)
                cb(null)
            }, 5)
        }
    })

    const ifaceObjs = [0, 1, 2, 3].map(makeIface)
    const dev = {
        busNumber: 12,
        deviceAddress: 34,
        deviceDescriptor: {
            idVendor: APPLE_VENDOR_ID,
            idProduct: PRO_DISPLAY_XDR_PRODUCT_ID,
            iSerialNumber: 3
        },
        interfaces: undefined,
        open() {
            if (isOpen) throw new Error('already open')
            isOpen = true
            openCount++
            active++
            maxConcurrent = Math.max(maxConcurrent, active)
            dev.interfaces = ifaceObjs
        },
        close() {
            if (!isOpen) throw new Error('not open')
            isOpen = false
            active--
        },
        interface(num) {
            return ifaceObjs[num]
        },
        controlTransfer(bmRequestType, bRequest, wValue, wIndex, dataOrLen, cb) {
            setTimeout(() => {
                if (!isOpen || !claimed.has(wIndex)) return cb(new Error('invalid usb state'))
                if (bmRequestType === 0x81 && bRequest === 0x06 && wValue === 0x2200) {
                    probes.push(wIndex)
                    return cb(null, descriptors.get(wIndex).subarray(0, dataOrLen))
                }
                if (bmRequestType === 0xa1 && bRequest === 0x01 && wValue === 0x0101) {
                    return cb(null, Buffer.from(alsReports.get(wIndex)))
                }
                if (bmRequestType === 0xa1 && bRequest === 0x01 && wValue === 0x0301) {
                    return cb(null, Buffer.from(brightnessReport))
                }
                if (bmRequestType === 0x21 && bRequest === 0x09 && wValue === 0x0301) {
                    brightnessReport = Buffer.from(dataOrLen)
                    return cb(null, dataOrLen.length)
                }
                cb(new Error('unexpected transfer'))
            }, 5)
        }
    }

    const usbMock = { getDeviceList: () => [dev] }
    const [brightnessDisplay] = getFallbackAppleDisplays([], { usb: usbMock, log: () => {} })

    // Run ALS poll concurrently with brightness setBrightness — must strictly serialize!
    const [sensors1] = await Promise.all([
        readAppleAmbientLightSensors({ usb: usbMock, log: () => {} }),
        brightnessDisplay.setBrightness(80)
    ])

    assert.equal(maxConcurrent, 1)
    assert.equal(sensors1.length, 2)
    assert.equal(sensors1[0].position, 'front')
    assert.ok(Math.abs(sensors1[0].lux - 24.7) < 0.001)
    assert.equal(sensors1[1].position, 'rear')
    assert.ok(Math.abs(sensors1[1].lux - 162.655) < 0.001)

    const probeCountAfterFirst = probes.length
    // Second ALS poll reuses cached interface specs without re-probing descriptors
    const sensors2 = await readAppleAmbientLightSensors({ usb: usbMock, log: () => {} })
    assert.equal(sensors2.length, 2)
    assert.equal(probes.length, probeCountAfterFirst)
    assert.ok(openCount >= 3)
})

test('AppleDisplayLightSensor honors sensorMode overrides, custom minLux/maxLux, and darkness (0 lux)', async () => {
    const sentStatus = []
    const applied = []
    let mockSensors = [
        { id: 'front', modelName: 'Apple Pro Display XDR', position: 'front', lux: 25 },
        { id: 'rear', modelName: 'Apple Pro Display XDR', position: 'rear', lux: 250 }
    ]

    const sensor = new AppleDisplayLightSensor()
    const monitors = {
        'XDR_KEY': { id: '\\\\?\\DISPLAY#APPAE2D#XDR_KEY', key: 'XDR_KEY', type: 'studio-display' }
    }
    const baseSettings = {
        enabled: true,
        active: 'apple',
        sensorPollingInterval: 60,
        sensors: { apple: { sensorMode: 'max' } },
        monitorSettings: {
            XDR_KEY: { enabled: true, minLux: 0, maxLux: 500 }
        }
    }

    sensor.initialize(
        baseSettings,
        monitors,
        (channel, payload) => sentStatus.push({ channel, payload }),
        (id, brightness) => applied.push({ id, brightness })
    )
    let readCount = 0
    sensor.setReader(async () => {
        readCount++
        return mockSensors
    })

    await sensor.connect()
    // Wait a tick for async _pollSensors to complete
    await new Promise(r => setTimeout(r, 15))

    // Default max mode: 250 lux on 0..500 range => 50%
    assert.equal(readCount, 1)
    assert.equal(applied.length, 1)
    assert.equal(applied[0].brightness, 50)
    assert.equal(sentStatus.at(-1).channel, 'light-sensor--apple')
    assert.equal(sentStatus.at(-1).payload.currentLux, 250)
    assert.equal(sentStatus.at(-1).payload.sensorMode, 'max')

    // Override to front sensor with same polling interval: updates immediately without redundant USB re-poll
    await sensor.changeSettings({
        ...baseSettings,
        sensors: { apple: { sensorMode: 'front' } }
    })
    assert.equal(readCount, 1)
    assert.equal(applied.at(-1).brightness, 5)
    assert.equal(sentStatus.at(-1).payload.currentLux, 25)

    // Changing polling interval cleanly restarts the timer and triggers a fresh poll
    await sensor.changeSettings({
        ...baseSettings,
        sensorPollingInterval: 30,
        sensors: { apple: { sensorMode: 'front' } }
    })
    await new Promise(r => setTimeout(r, 15))
    assert.equal(readCount, 2)

    // Darkness (0 lux) drives brightness to 0%
    mockSensors = [
        { id: 'front', modelName: 'Apple Pro Display XDR', position: 'front', lux: 0 },
        { id: 'rear', modelName: 'Apple Pro Display XDR', position: 'rear', lux: 0 }
    ]
    await sensor._pollSensors()
    assert.equal(applied.at(-1).brightness, 0)
    assert.equal(sentStatus.at(-1).payload.currentLux, 0)

    // Pausing stops background polling while displays sleep; resuming polls immediately
    const countBeforePause = readCount
    sensor.pause()
    assert.equal(sensor.interval, null)
    await sensor.resume()
    await new Promise(r => setTimeout(r, 15))
    assert.equal(readCount, countBeforePause + 1)

    await sensor.disconnect()
})

test('localization en.json is valid JSON and includes Apple light sensor keys', () => {
    const en = JSON.parse(fs.readFileSync(path.join(root, 'src/localization/en.json'), 'utf8'))
    for (const key of [
        'SETTINGS_LIGHT_SENSOR_TYPE_APPLE',
        'SETTINGS_LIGHT_SENSOR_APPLE_TITLE',
        'SETTINGS_LIGHT_SENSOR_APPLE_MODE_MAX',
        'SETTINGS_LIGHT_SENSOR_APPLE_MODE_FRONT',
        'SETTINGS_LIGHT_SENSOR_APPLE_MODE_REAR',
        'SETTINGS_LIGHT_SENSOR_APPLE_MODE_AVERAGE'
    ]) {
        assert.ok(typeof en[key] === 'string' && en[key].length > 0, `Missing localization key ${key}`)
    }
})
