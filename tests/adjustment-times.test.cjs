process.env.TZ = 'UTC'
const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')
const path = require('node:path')
const root = path.resolve(__dirname, '..')

const source = fs.readFileSync(path.join(root, 'src/electron.js'), 'utf8')
const ast = require(path.join(root, 'node_modules/@babel/parser')).parse(source, { sourceType: 'script', allowReturnOutsideFunction: true })
const names = ['sortAdjustmentTimes', 'getSunCalcTime']
const functions = ast.program.body.filter(n => n.type === 'FunctionDeclaration' && names.includes(n.id.name))

function sort(adjustmentTimes) {
    // At 0, 0 in UTC, solar noon is always within about 15 minutes of 12:00
    const context = {
        settings: { adjustmentTimes, adjustmentTimeLatitude: 0, adjustmentTimeLongitude: 0 },
        SunCalc: require(path.join(root, 'node_modules/suncalc')), Utils: require(path.join(root, 'src/Utils'))
    }
    vm.createContext(context)
    vm.runInContext(functions.map(n => source.slice(n.start, n.end)).join('\n'), context)
    context.sortAdjustmentTimes()
    return context.settings.adjustmentTimes.map(time => time.name)
}

test('Sun Position events are sorted by their resolved time, not the time left from before (#1299)', () => {
    assert.deepEqual(sort([
        { name: 'evening', time: '16:00' },
        { name: 'noon', time: '07:00', useSunCalc: true, sunCalc: 'solarNoon', offset: 0 },
        { name: 'morning', time: '08:00' },
        { name: 'noon + 5h', time: '06:00', useSunCalc: true, sunCalc: 'solarNoon', offset: 300 }
    ]), ['morning', 'noon', 'evening', 'noon + 5h'])
})

test('fixed times are still sorted by their time', () => {
    assert.deepEqual(sort([
        { name: 'c', time: '23:59' },
        { name: 'a', time: '0:05' },
        { name: 'b', time: '12:30', useSunCalc: false, sunCalc: 'sunrise', offset: 0 }
    ]), ['a', 'b', 'c'])
})
