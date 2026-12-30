const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const Utils = require('../src/Utils')

const source = fs.readFileSync(require.resolve('../src/electron.js'), 'utf8')
const ast = require('@babel/parser').parse(source, { allowReturnOutsideFunction: true })
const names = ['getAdjustmentMinutes', 'getSunCalcTime', 'sortAdjustmentTimes', 'getAdjustmentInterval',
    'getCurrentAdjustmentEventLERP', 'applyCurrentAdjustmentEvent']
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
    const { current, next } = context.getAdjustmentInterval()
    assert.equal(current.brightness, 50)
    assert.equal(next.brightness, 40)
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
    const { context, setTime } = schedule([
        { useSunCalc: true, sunCalc: 'night' }, { time: '08:00', brightness: 60 }
    ])
    context.settings.adjustmentTimeAnimate = true
    assert.equal(context.getCurrentAdjustmentEventLERP(), false)
    setTime(7, 0)
    assert.equal(context.getAdjustmentInterval().current, false)
})

test('animated schedules keep interpolating after midnight until the first valid event', async () => {
    const { context, setTime, writes } = schedule([
        { useSunCalc: true, sunCalc: 'night' }, { time: '00:30', brightness: 20 },
        { time: '23:30', brightness: 80 }
    ])
    setTime(0, 0)
    assert.equal(context.getAdjustmentInterval().current, false) // Static schedules still wait.
    context.settings.adjustmentTimeAnimate = true
    context.readKnownBrightnessJob = async () => ({ brightness: {} })
    context.applyKnownBrightness = () => {}
    context.applyAnimatedBrightness = level => writes.push(level)
    for (const [hour, minute] of [[23, 45], [24, 0], [0, 15], [0, 30]]) {
        setTime(hour, minute)
        await context.applyCurrentAdjustmentEvent()
    }
    assert.deepEqual(writes, [65, 50, 35, 20])
})

test('overnight animation uses individual levels and the resolved solar time', () => {
    const times = [
        { time: '23:30', monitors: { A: 80, B: 0 } },
        { useSunCalc: true, sunCalc: 'sunrise', offset: -290, monitors: { A: 20, B: 100 } }
    ]
    const { context, setTime } = schedule(times)
    context.settings.adjustmentTimeAnimate = true
    context.settings.adjustmentTimeIndividualDisplays = true
    setTime(0, 15)
    assert.deepEqual({ ...context.getCurrentAdjustmentEventLERP() }, { A: 35, B: 75 })
    assert.deepEqual(times[0].monitors, { A: 80, B: 0 })
})
