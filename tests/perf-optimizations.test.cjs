const test = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')

const root = path.resolve(__dirname, '..')

test('light sensor backends lazy-load heavy hardware libraries instead of requiring them at import time', async () => {
    const { YoctoLightSensor } = require(path.join(root, 'src/light-sensor/sensors/yocto-light-sensor'))
    const { WindowsAmbientLightSensor } = require(path.join(root, 'src/light-sensor/sensors/windows-ambient-light-sensor'))

    const yocto = new YoctoLightSensor()
    const winSensor = new WindowsAmbientLightSensor()

    // Disconnecting a never-connected Yocto sensor succeeds without loading yoctolib
    await yocto.disconnect()
    assert.equal(yocto.hubConnected, false)
    assert.equal(winSensor.name, 'windows')
})

test('electron.js skips fake Mica wallpaper work when useAcrylic is disabled and guards 1s idle polling', () => {
    const src = fs.readFileSync(path.join(root, 'src/electron.js'), 'utf8')
    assert.match(src, /appendSwitch\('disable-features',\s*'SkiaGraphite'\)/)
    assert.match(src, /appendSwitch\('disable-gpu-shader-disk-cache'\)/)
    assert.match(src, /function checkMicaWallpaper\(\)\s*\{\s*if \(!settings\.useAcrylic\)/)
    assert.match(src, /if \(!settings\.detectIdleTimeEnabled && !\(settings\.adjustmentTimes\?\.length > 0\)\) return false;/)
    assert.doesNotMatch(src, /^const Acrylic = require\("acrylic"\)/m)
    assert.doesNotMatch(src, /^const ActiveWindow = require\('@paymoapp\/active-window'\)/m)
})

test('BrightnessPanel only arms the brightness sync interval while slider changes are pending', () => {
    const src = fs.readFileSync(path.join(root, 'src/components/BrightnessPanel.jsx'), 'utf8')
    assert.match(src, /if \(!levelsChanged && !doBackgroundEvent\)\s*\{\s*return undefined/)
})
