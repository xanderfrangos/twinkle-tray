// SunCalc.getTimes from the suncalc module, and the app's getSunCalcTime
// formatting from electron.js run in several time zones.
const path = require('node:path')
const { execFileSync } = require('node:child_process')
const { root, load, write } = require('./load.cjs')

const SunCalc = require(path.join(root, 'node_modules/suncalc'))

const places = [
    [0, 0], // the app's default when no location is set
    [0.5, 32.6], // equator
    [51.5, -0.13], // London
    [40.7, -74.0], // New York
    [47.6, -122.3], // Seattle
    [35.7, 139.7], // Tokyo
    [-33.9, 151.2], // Sydney
    [-34.6, -58.4], // Buenos Aires
    [64.1, -21.9], // Reykjavik: some twilight times missing in summer
    [69.6, 18.9], // Tromsø: polar day and night
    [78.2, 15.6], // Svalbard
    [-77.8, 166.7], // McMurdo
    [-54.8, -68.3], // Ushuaia
    [12.0, 180], // date line, both signs
    [-12.0, -180],
    [90, 0], // the poles themselves
    [-90, 0],
]

// Midday UTC on days spread over the seasons and several years, plus some
// odd instants (midnight, just before midnight, far past and future).
const dates = []
for (const year of [1999, 2016, 2024, 2025, 2026, 2038]) {
    for (const [month, day] of [[0, 1], [2, 20], [5, 21], [8, 23], [11, 21], [10, 25]]) {
        dates.push(Date.UTC(year, month, day, 12, 0, 0))
    }
}
dates.push(Date.UTC(2026, 10, 25, 0, 0, 0), Date.UTC(2026, 10, 25, 23, 59, 59, 999), Date.UTC(1970, 0, 1), Date.UTC(2100, 6, 4, 6, 30))

const timesCases = []
for (const [lat, lng] of places) {
    for (const date of dates) {
        const result = SunCalc.getTimes(new Date(date), lat, lng)
        const times = Object.fromEntries(Object.entries(result).map(([name, d]) => [name, d.valueOf()]))
        timesCases.push({ date, lat, lng, times })
    }
}
// A non-zero observer height, which the app never passes but the port supports
for (const height of [0, 100, 2000]) {
    const date = Date.UTC(2025, 5, 21, 12)
    const result = SunCalc.getTimes(new Date(date), 47.6, -122.3, height)
    timesCases.push({ date, lat: 47.6, lng: -122.3, height, times: Object.fromEntries(Object.entries(result).map(([n, d]) => [n, d.valueOf()])) })
}

// getSunCalcTime runs on `new Date()`, so the sandbox gets a Date whose "now"
// is fixed. Each time zone needs its own process, because TZ is read once.
function formatCasesForThisZone() {
    const nows = [Date.UTC(2026, 0, 15, 12), Date.UTC(2026, 6, 15, 12), Date.UTC(2026, 10, 25, 9, 41)]
    const names = ['sunrise', 'sunset', 'solarNoon', 'dawn', 'dusk', 'goldenHour', 'night', 'nadir', 'nightEnd']
    const offsets = [0, 30, -45, 90, -600, 1440]
    const out = []
    let skipped = 0
    for (const now of nows) {
        for (const [lat, lng] of [[0, 0], [51.5, -0.13], [40.7, -74.0], [-33.9, 151.2], [69.6, 18.9]]) {
            class FixedDate extends Date {
                constructor(...args) { if (args.length === 0) super(now); else super(...args) }
            }
            const context = load('src/electron.js', ['getSunCalcTime'], {
                SunCalc, Date: FixedDate, parseInt,
                settings: { adjustmentTimeLatitude: lat, adjustmentTimeLongitude: lng },
            })
            const times = SunCalc.getTimes(new Date(now), lat, lng)
            for (const name of names) {
                for (const offsetMinutes of offsets) {
                    const time = times[name].valueOf()
                    const result = context.getSunCalcTime(name, offsetMinutes)
                    const utcOffsetMinutes = Number.isNaN(time) ? 0 : -new Date(time).getTimezoneOffset()
                    // Skip a result that lands across a daylight-saving change:
                    // one offset can't describe it.
                    if (!Number.isNaN(time) && -new Date(time + offsetMinutes * 60000).getTimezoneOffset() !== utcOffsetMinutes) {
                        skipped++
                        continue
                    }
                    out.push({ zone: process.env.TZ, now, lat, lng, name, offsetMinutes, time, utcOffsetMinutes, result })
                }
            }
        }
    }
    return { out, skipped }
}

if (process.env.TT_SUNCALC_ZONE_CHILD) {
    process.stdout.write(JSON.stringify(formatCasesForThisZone()))
} else {
    write('suncalc', 'node_modules/suncalc/suncalc.js SunCalc.getTimes', timesCases)

    const formatCases = []
    const zones = ['UTC', 'Europe/London', 'America/New_York', 'Asia/Kolkata', 'Australia/Sydney', 'Pacific/Chatham', 'America/St_Johns']
    for (const zone of zones) {
        const output = execFileSync(process.execPath, [__filename], { env: { ...process.env, TZ: zone, TT_SUNCALC_ZONE_CHILD: '1' } })
        const { out, skipped } = JSON.parse(output)
        if (skipped) console.log(`  getSunCalcTime ${zone}: skipped ${skipped} cases across a daylight-saving change`)
        formatCases.push(...out)
    }
    write('sun-time-format', 'src/electron.js getSunCalcTime', formatCases)
}
