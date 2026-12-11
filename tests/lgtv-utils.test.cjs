const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const root = path.resolve(__dirname, '..')
const {
  DEFAULT_LGTV_CLI_TIMEOUT_MS,
  LGTV_POWER_ON_TIMEOUT_MS,
  getLGTVBacklightQueryArgs,
  getLGTVCommandTimeout,
  parseLGTVBacklightResponse,
  updateLGTVBrightnessMap,
  computeNextLGTVBrightnessMap,
  formatTrayTooltip,
  findOverlayMonitorKey,
  isHotkeyMonitorTargeted
} = require(path.join(root, 'src/lgtv-utils'))

test('getLGTVBacklightQueryArgs produces a valid JSON array argument', () => {
  const args = getLGTVBacklightQueryArgs()
  assert.equal(args[0], '-get_system_settings')
  assert.equal(args[1], 'picture')
  assert.deepEqual(JSON.parse(args[2]), ['backlight'])
})

test('getLGTVCommandTimeout selects longer timeout for power-on commands', () => {
  assert.equal(getLGTVCommandTimeout(['-screenon']), LGTV_POWER_ON_TIMEOUT_MS)
  assert.equal(getLGTVCommandTimeout(['-poweron', 'Device1']), LGTV_POWER_ON_TIMEOUT_MS)
  assert.equal(getLGTVCommandTimeout(['-PowerOn']), LGTV_POWER_ON_TIMEOUT_MS)
  assert.equal(getLGTVCommandTimeout(['-backlight', '50']), DEFAULT_LGTV_CLI_TIMEOUT_MS)
  assert.equal(getLGTVCommandTimeout(['-screenoff']), DEFAULT_LGTV_CLI_TIMEOUT_MS)
  assert.equal(getLGTVCommandTimeout(getLGTVBacklightQueryArgs()), DEFAULT_LGTV_CLI_TIMEOUT_MS)
  assert.equal(getLGTVCommandTimeout(), DEFAULT_LGTV_CLI_TIMEOUT_MS)
})

test('parseLGTVBacklightResponse parses valid device backlight values and ignores invalid entries', () => {
  const stdout = JSON.stringify({
    Device1: { payload: { returnValue: true, settings: { backlight: '84.6' } } },
    Device2: { payload: { returnValue: true, settings: { backlight: 0 } } },
    Device3: { error: 'Could not connect' },
    Device4: { payload: { settings: { backlight: '150' } } },
    Device5: { payload: { settings: { backlight: '' } } },
    Device6: { payload: { settings: { backlight: null } } },
    Device7: { payload: { settings: { backlight: 'abc' } } }
  })
  const result = parseLGTVBacklightResponse(stdout)
  assert.equal(result.parseError, false)
  assert.equal(result.hasValues, true)
  assert.deepEqual(result.brightness, { Device1: 85, Device2: 0 })
})

test('parseLGTVBacklightResponse handles empty objects and malformed JSON without throwing', () => {
  const empty = parseLGTVBacklightResponse('{}')
  assert.equal(empty.parseError, false)
  assert.equal(empty.hasValues, false)
  assert.deepEqual(empty.brightness, {})

  const malformed = parseLGTVBacklightResponse('not json')
  assert.ok(malformed.parseError instanceof Error)
  assert.equal(malformed.hasValues, false)
  assert.deepEqual(malformed.brightness, {})
})

test('updateLGTVBrightnessMap handles broadcast, single-device, rounding, clamping, and NaN', () => {
  assert.deepEqual(updateLGTVBrightnessMap({}, 0, undefined, 1), { Device1: 0 })
  assert.deepEqual(updateLGTVBrightnessMap({}, 65.6, undefined, 2), { Device1: 66, Device2: 66 })
  assert.deepEqual(updateLGTVBrightnessMap({ Device1: 80, Device2: 40 }, 120), { Device1: 100, Device2: 100 })
  assert.deepEqual(updateLGTVBrightnessMap({ Device1: 80, Device2: 40 }, -10, 'Device2'), { Device1: 80, Device2: 0 })
  assert.deepEqual(updateLGTVBrightnessMap({ Device1: 80 }, 'not-a-number'), { Device1: 80 })
})

test('computeNextLGTVBrightnessMap handles rapid offset steps, clamping, set mode, linked levels, and fallback', () => {
  let map = { Device1: 100 }
  for (const expected of [80, 60, 40, 20, 0, 0, 20]) {
    const delta = expected === 0 && map.Device1 === 0 ? -20 : (expected < map.Device1 ? -20 : 20)
    map = computeNextLGTVBrightnessMap({ currentMap: map, brightness: delta, mode: 'offset' })
    assert.deepEqual(map, { Device1: expected })
  }

  assert.deepEqual(
    computeNextLGTVBrightnessMap({ currentMap: { Device1: 90 }, brightness: 20, mode: 'offset' }),
    { Device1: 100 }
  )
  assert.deepEqual(
    computeNextLGTVBrightnessMap({ currentMap: { Device1: 90 }, brightness: 35, mode: 'set' }),
    { Device1: 35 }
  )
  assert.deepEqual(
    computeNextLGTVBrightnessMap({ currentMap: { Device1: 90 }, brightness: -20, mode: 'offset', linkedLevelVal: 55 }),
    { Device1: 55 }
  )
  assert.deepEqual(
    computeNextLGTVBrightnessMap({ currentMap: {}, brightness: -20, mode: 'offset', connectedCount: 2, fallbackBase: 80 }),
    { Device1: 60, Device2: 60 }
  )
})

test('formatTrayTooltip formats per-display lines with custom names, order, hidden filter, fallback, and truncation', () => {
  const monitors = {
    laptop: { id: 'ID_LAPTOP', key: 'laptop', name: 'Display 1', type: 'wmi', brightness: 80, order: 1 },
    tv: { id: 'ID_TV', key: 'tv', name: 'LG TV SSCR2', type: 'none', brightness: 50, order: 0 },
    hiddenMon: { id: 'ID_HID', key: 'hiddenMon', name: 'Hidden', type: 'ddcci', brightness: 30, order: 2 }
  }

  assert.equal(
    formatTrayTooltip({
      monitors,
      names: { ID_TV: 'Nappali TV' },
      hideDisplays: { hiddenMon: true },
      lgtvBrightness: { Device1: 60 }
    }),
    'Nappali TV (60%)\nDisplay 1 (80%)'
  )

  // Before LG TV brightness is read, un-synced LG TV is omitted while WMI display is shown
  assert.equal(
    formatTrayTooltip({ monitors, hideDisplays: { hiddenMon: true }, lgtvBrightness: {} }),
    'Display 1 (80%)'
  )

  // Empty fallback
  assert.equal(formatTrayTooltip({ monitors: {}, isDev: false }), 'Twinkle Tray')
  assert.equal(formatTrayTooltip({ monitors: {}, isDev: true }), 'Twinkle Tray (Dev)')

  // Long names stay within 127 characters while preserving percentages
  const longMonitors = {
    a: { id: 'A', key: 'a', name: 'A'.repeat(90), type: 'wmi', brightness: 75, order: 0 },
    b: { id: 'B', key: 'b', name: 'LG TV ' + 'B'.repeat(90), type: 'none', order: 1 }
  }
  const truncated = formatTrayTooltip({ monitors: longMonitors, lgtvBrightness: { Device1: 45 } })
  assert.ok(truncated.length <= 127, `expected <= 127 chars, got ${truncated.length}`)
  assert.ok(truncated.includes('(75%)'))
  assert.ok(truncated.includes('(45%)'))
})

test('findOverlayMonitorKey matches active physical screen for closed-lid, extended desktop, and hidden displays', () => {
  // Closed-lid laptop (no bounds) + 4K LG TV at (0, 0)
  const closedLidMonitors = {
    laptopKey: { id: 'ID_LAPTOP', key: 'laptopKey', name: 'Display 1', type: 'wmi', brightness: 80 },
    tvKey: {
      id: 'ID_TV',
      key: 'tvKey',
      name: 'LG TV SSCR2',
      type: 'none',
      brightness: 60,
      bounds: { width: 3840, height: 2160, position: { x: 0, y: 0 } }
    }
  }
  assert.equal(
    findOverlayMonitorKey({
      monitors: closedLidMonitors,
      physicalRect: { x: 0, y: 0, width: 3840, height: 2160 }
    }),
    'tvKey'
  )

  // Dual-screen extended desktop: laptop on the left (-2560, 0), LG TV on the right (0, 0)
  const dualMonitors = {
    laptopKey: {
      id: 'ID_LAPTOP',
      key: 'laptopKey',
      name: 'Display 1',
      type: 'wmi',
      brightness: 80,
      bounds: { width: 2560, height: 1600, position: { x: -2560, y: 0 } }
    },
    tvKey: {
      id: 'ID_TV',
      key: 'tvKey',
      name: 'LG TV SSCR2',
      type: 'none',
      brightness: 60,
      bounds: { width: 3840, height: 2160, position: { x: 0, y: 0 } }
    }
  }
  assert.equal(
    findOverlayMonitorKey({
      monitors: dualMonitors,
      physicalRect: { x: -2560, y: 0, width: 2560, height: 1600 }
    }),
    'laptopKey'
  )
  assert.equal(
    findOverlayMonitorKey({
      monitors: dualMonitors,
      physicalRect: { x: 0, y: 0, width: 3840, height: 2160 }
    }),
    'tvKey'
  )

  // Hidden display is ignored
  assert.equal(
    findOverlayMonitorKey({
      monitors: dualMonitors,
      physicalRect: { x: 0, y: 0, width: 3840, height: 2160 },
      hideDisplays: { tvKey: true }
    }),
    null
  )

  // Uncontrollable non-LGTV type="none" display is ignored unless gamma slider is enabled
  const dummyMonitors = {
    dummyKey: {
      id: 'ID_DUMMY',
      key: 'dummyKey',
      name: 'Generic Capture Card',
      type: 'none',
      bounds: { width: 1920, height: 1080, position: { x: 0, y: 0 } }
    }
  }
  assert.equal(
    findOverlayMonitorKey({
      monitors: dummyMonitors,
      physicalRect: { x: 0, y: 0, width: 1920, height: 1080 }
    }),
    null
  )
  assert.equal(
    findOverlayMonitorKey({
      monitors: dummyMonitors,
      physicalRect: { x: 0, y: 0, width: 1920, height: 1080 },
      usesGammaSliderFn: () => true
    }),
    'dummyKey'
  )
})

test('isHotkeyMonitorTargeted handles All Displays, individual selection, linked levels, and legacy off actions', () => {
  const laptop = { id: 'ID_LAPTOP', key: 'laptop', name: 'Display 1', type: 'wmi' }
  const tv = { id: 'ID_TV', key: 'tv', name: 'LG TV SSCR2', type: 'none' }

  // All Displays = true targets both laptop and LG TV across offset, set, cycle, off
  for (const type of ['offset', 'set', 'cycle', 'off']) {
    assert.equal(isHotkeyMonitorTargeted({ monitor: laptop, action: { type, allMonitors: true } }), true)
    assert.equal(isHotkeyMonitorTargeted({ monitor: tv, action: { type, allMonitors: true } }), true)
  }

  // Individual display selection targets only checked display(s)
  const onlyTVOffset = { type: 'offset', allMonitors: false, monitors: { ID_TV: true, ID_LAPTOP: false } }
  assert.equal(isHotkeyMonitorTargeted({ monitor: tv, action: onlyTVOffset }), true)
  assert.equal(isHotkeyMonitorTargeted({ monitor: laptop, action: onlyTVOffset }), false)

  const onlyLaptopOff = { type: 'off', allMonitors: false, monitors: { ID_LAPTOP: true } }
  assert.equal(isHotkeyMonitorTargeted({ monitor: laptop, action: onlyLaptopOff }), true)
  assert.equal(isHotkeyMonitorTargeted({ monitor: tv, action: onlyLaptopOff }), false)

  // Linked levels overrides individual selection for brightness actions unless hotkeysBreakLinkedLevels is true,
  // but never overrides per-display "off" selection
  assert.equal(
    isHotkeyMonitorTargeted({
      monitor: laptop,
      action: onlyTVOffset,
      linkedLevelsActive: true,
      hotkeysBreakLinkedLevels: false
    }),
    true
  )
  assert.equal(
    isHotkeyMonitorTargeted({
      monitor: laptop,
      action: onlyTVOffset,
      linkedLevelsActive: true,
      hotkeysBreakLinkedLevels: true
    }),
    false
  )
  assert.equal(
    isHotkeyMonitorTargeted({
      monitor: tv,
      action: onlyLaptopOff,
      linkedLevelsActive: true,
      hotkeysBreakLinkedLevels: false
    }),
    false
  )

  // Legacy "off" action with undefined allMonitors defaults to All Displays = true
  assert.equal(isHotkeyMonitorTargeted({ monitor: tv, action: { type: 'off' } }), true)
})
