const test = require('node:test')
const assert = require('node:assert/strict')
const { getInputSources } = require('../src/components/utilts/monitor.util')

test('input buttons follow the current source when switching back', () => {
    const codes = [15, 18]
    for (const current of [15, 18, 15]) {
        const inputs = getInputSources([current, codes])
        assert.deepEqual(inputs.map(input => input.label), ['DisplayPort-1', 'HDMI-2'])
        assert.deepEqual(inputs.filter(input => input.active).map(input => input.code), [current])
    }
})

test('vendor-specific input codes keep their values and appear once', () => {
    assert.deepEqual(getInputSources([21, [15, 21, 47, 15, 21]]), [
        { code: 15, label: 'DisplayPort-1', active: false },
        { code: 21, label: '0x15', active: true },
        { code: 47, label: '0x2F', active: false }
    ])
})

test('incomplete or invalid input lists produce no buttons', () => {
    for (const feature of [undefined, false, [], [15], [15, 100], [15, [null, -1, 1.5, 65536]]]) {
        assert.deepEqual(getInputSources(feature), [])
    }
})
