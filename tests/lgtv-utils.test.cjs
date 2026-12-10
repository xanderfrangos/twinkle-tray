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
  computeNextLGTVBrightnessMap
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
