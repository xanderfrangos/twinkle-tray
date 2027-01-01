const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const Utils = require('../src/Utils')

const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const names = ['getAdjustmentMinutes', 'getSunCalcTime', 'sortAdjustmentTimes', 'getCurrentAdjustmentEvent',
    'getNextAdjustmentEvent', 'getCurrentAdjustmentEventLERP', 'applyCurrentAdjustmentEvent']
const nodes = ast.program.body.filter(n =>
    (n.type === 'FunctionDeclaration' && names.includes(n.id.name)) ||
    (n.type === 'VariableDeclaration' && ['startupTime', 'lastTimeEvent'].includes(n.declarations[0].id.name)))

function schedule(adjustmentTimes) {
    let now = new Date(2026, 5, 1, 12, 0)
    const writes = []
    const context = {
        Utils, settings: { adjustmentTimes }, tempSettings: {}, currentProfile: null, userIdleDimmed: false,
        Date: class extends Date {
            constructor(...args) { super(...(args.length ? args : [now])) }
        },
        SunCalc: { getTimes: () => ({
            goldenHour: new Date(2026, 5, 1, 19, 44),
            sunrise: new Date(2026, 5, 1, 5, 20),
            night: new Date(NaN)
        }) },
        refreshMonitors: async () => ({}),
        transitionlessBrightness: level => writes.push(level)
    }
    vm.runInNewContext(nodes.map(n => source.slice(n.start, n.end)).join('\n'), context)
    return { context, writes, setTime: (hour, minute) => now.setHours(hour, minute) }
}

test('skipping the startup check still allows later adjustments that day', async () => {
    const { context, writes, setTime } = schedule([
        { time: '10:00', brightness: 30 }, { time: '12:01', brightness: 80 }
    ])
    await context.applyCurrentAdjustmentEvent()
    assert.deepEqual(writes, [])
    setTime(12, 1)
    await context.applyCurrentAdjustmentEvent()
    await context.applyCurrentAdjustmentEvent()
    assert.deepEqual(writes, [80])
    await context.applyCurrentAdjustmentEvent(true)
    assert.deepEqual(writes, [80, 80])
})

test('a delayed refresh cannot replay an older adjustment after a newer one', async () => {
    const { context, writes, setTime } = schedule([
        { time: '12:01', brightness: 25 }, { time: '12:02', brightness: 80 }
    ])
    const old = Promise.withResolvers()
    context.refreshMonitors = () => old.promise
    setTime(12, 1)
    context.applyCurrentAdjustmentEvent()
    setTime(12, 2)
    context.refreshMonitors = async () => ({})
    await context.applyCurrentAdjustmentEvent()
    assert.deepEqual(writes, [80])
    old.resolve({})
    await old.promise
    assert.deepEqual(writes, [80])
})

test('a pause or brightness override during refresh defers the adjustment until it can run', async () => {
    for (const reason of ['pause', 'profile', 'idle']) {
        const { context, writes } = schedule([{ time: '10:00', brightness: 40 }])
        const pending = Promise.withResolvers()
        context.refreshMonitors = () => pending.promise
        context.applyCurrentAdjustmentEvent(true)
        if (reason === 'pause') context.tempSettings.pauseTimeAdjustments = true
        if (reason === 'profile') context.currentProfile = { setBrightness: true }
        if (reason === 'idle') context.userIdleDimmed = true
        pending.resolve({})
        await pending.promise
        assert.deepEqual(writes, [], reason)

        context.tempSettings.pauseTimeAdjustments = false
        context.currentProfile = null
        context.userIdleDimmed = false
        await context.applyCurrentAdjustmentEvent()
        await context.applyCurrentAdjustmentEvent()
        assert.deepEqual(writes, [40], reason)
    }
})

test('a stale animated read cannot replace new readings or undo a pause', async () => {
    const { context, writes } = schedule([{ time: '11:00', brightness: 50 }])
    const readings = []
    const pending = Promise.withResolvers()
    context.settings.adjustmentTimeAnimate = true
    context.readKnownBrightnessJob = () => pending.promise
    context.applyKnownBrightness = values => readings.push(values.screen)
    context.applyAnimatedBrightness = value => writes.push(value)
    context.applyCurrentAdjustmentEvent(true)
    context.tempSettings.pauseTimeAdjustments = true
    pending.resolve({ brightness: { screen: 20 } })
    await pending.promise
    assert.deepEqual(readings, [])
    assert.deepEqual(writes, [])

    context.tempSettings.pauseTimeAdjustments = false
    context.readKnownBrightnessJob = async () => ({ brightness: { screen: 35 } })
    await context.applyCurrentAdjustmentEvent()
    assert.deepEqual(readings, [35])
    assert.deepEqual(writes, [50])
})

test('switching off animation discards a pending interpolated level', async () => {
    const { context, writes } = schedule([
        { time: '11:00', brightness: 20 }, { time: '13:00', brightness: 80 }
    ])
    const pending = Promise.withResolvers()
    context.settings.adjustmentTimeAnimate = true
    context.readKnownBrightnessJob = () => pending.promise
    context.applyKnownBrightness = () => {}
    context.applyCurrentAdjustmentEvent(true)
    context.settings.adjustmentTimeAnimate = false
    pending.resolve({ brightness: { screen: 35 } })
    await pending.promise
    assert.deepEqual(writes, [])
    await context.applyCurrentAdjustmentEvent()
    assert.deepEqual(writes, [20])
})

test('solar adjustments use their resolved time and offset for ordering and execution (#1299)', () => {
    const golden = { time: '10:59', useSunCalc: true, sunCalc: 'goldenHour', brightness: 50 }
    const fixed = { time: '12:59', brightness: 60 }
    const early = { time: '21:00', useSunCalc: true, sunCalc: 'sunrise', offset: '-315', brightness: 70 }
    const later = { ...golden, offset: '30', brightness: 40 }
    const unavailable = { ...golden, sunCalc: 'night' }
    const times = [unavailable, later, golden, fixed, early]
    const { context, setTime } = schedule(times)
    context.sortAdjustmentTimes()
    assert.deepEqual(times, [early, fixed, golden, later, unavailable])
    assert.equal(golden.time, '10:59')
    setTime(19, 44)
    assert.equal(context.getCurrentAdjustmentEvent().brightness, 50)
    assert.equal(context.getNextAdjustmentEvent().brightness, 40)
})

test('solar offsets agree with Settings across the spring clock change', t => {
    const previousZone = process.env.TZ
    t.after(() => {
        if (previousZone === undefined) delete process.env.TZ
        else process.env.TZ = previousZone
    })
    process.env.TZ = 'America/New_York'
    const event = { useSunCalc: true, sunCalc: 'sunrise', offset: '-360' }
    const times = [{ time: '01:00' }, event]
    const { context } = schedule(times)
    context.SunCalc.getTimes = () => ({ sunrise: new Date('2026-03-08T07:20:00-04:00') })
    const preload = fs.readFileSync(require.resolve('../src/settings-preload.js'), 'utf8')
    const fn = require('@babel/parser').parse(preload).program.body.find(n => n.id?.name === 'getSunCalcTimes')
    vm.runInNewContext(preload.slice(fn.start, fn.end), context)

    const expected = new Date('2026-03-08T00:20:00-05:00')
    assert.equal(context.getSunCalcTimes(40.71, -74, event.offset).sunrise,
        expected.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }))
    assert.equal(context.getAdjustmentMinutes(event), 20)
    context.sortAdjustmentTimes()
    assert.equal(times[0], event)
    assert.ok(Number.isNaN(context.getAdjustmentMinutes({ ...event, sunCalc: 'unknown' })))
})

test('a single valid event has no interval to interpolate', () => {
    const { context } = schedule([
        { useSunCalc: true, sunCalc: 'night' }, { time: '08:00', brightness: 60 }
    ])
    assert.equal(context.getCurrentAdjustmentEventLERP(), false)
})

test('animation interpolates across midnight and skips unavailable solar events', () => {
    const { context, setTime } = schedule([
        { useSunCalc: true, sunCalc: 'night' }, { time: '00:30', brightness: 20 },
        { time: '23:30', brightness: 80 }
    ])
    setTime(23, 45)
    assert.equal(context.getCurrentAdjustmentEventLERP(), 65)
})
