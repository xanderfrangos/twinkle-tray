// Gamma-ramp brightness curve: compiles the pure functions of
// src/modules/tt-windows-utils/windows_display_brightness.cc as they are
// (copied out of the file, not re-ported) into a small program and records
// what they return. Needs MSVC; without it the existing fixture is kept, so
// CI machines without a compiler don't fail the freshness check.
const fs = require('node:fs')
const os = require('node:os')
const path = require('node:path')
const { execFileSync } = require('node:child_process')
const { root, write } = require('./load.cjs')

const vswhere = path.join(process.env['ProgramFiles(x86)'] || 'C:\\Program Files (x86)', 'Microsoft Visual Studio', 'Installer', 'vswhere.exe')
let vcvars = null
try {
    const install = execFileSync(vswhere, ['-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath'], { encoding: 'utf8' }).trim()
    const candidate = path.join(install, 'VC', 'Auxiliary', 'Build', 'vcvars64.bat')
    if (install && fs.existsSync(candidate)) vcvars = candidate
} catch { }
if (!vcvars) {
    console.log('fixtures/gamma-curve.json: skipped (no MSVC found), keeping the existing file')
    return
}

const source = fs.readFileSync(path.join(root, 'src/modules/tt-windows-utils/windows_display_brightness.cc'), 'utf8')
const start = source.indexOf('namespace {')
const end = source.indexOf('Napi::Number getBrightness')
if (start < 0 || end < 0) throw new Error('windows_display_brightness.cc changed shape; update fixtures/gen/gamma-curve.cjs')
const functions = source.slice(start, end)

const harness = `
#include <windows.h>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <limits>
#include <map>
#include <mutex>
#include <string>
#include <thread>
#include <vector>
${functions}
} // namespace

static void printRamp(const std::vector<WORD>& r) {
    printf("[");
    for (size_t i = 0; i < r.size(); i++) printf(i ? ",%u" : "%u", r[i]);
    printf("]");
}

// Bases that stand in for what Windows may hold before dimming: the default,
// a calibrated curve with different channels, and a warm Night light ramp.
static std::vector<std::vector<WORD>> bases() {
    std::vector<std::vector<WORD>> out;
    out.push_back(defaultRamp());
    std::vector<WORD> calibrated(768), warm(768);
    for (int c = 0; c < 3; c++) for (int i = 0; i < 256; i++) {
        const double x = i / 255.0;
        calibrated[c * 256 + i] = (WORD)std::lround(std::pow(x, 1.0 + 0.1 * c) * 65535.0);
        warm[c * 256 + i] = (WORD)std::lround(x * (c == 2 ? 0.55 : (c == 1 ? 0.85 : 1.0)) * 65535.0);
    }
    out.push_back(calibrated);
    out.push_back(warm);
    return out;
}

int main() {
    const int levels[] = { 0, 19, 20, 21, 33, 44, 45, 50, 60, 75, 95, 100 };
    printf("{\\"curves\\":[");
    for (int level = 0; level <= 100; level++) {
        const BrightnessCurve c = curveForBrightness(level);
        printf("%s{\\"level\\":%d,\\"requestedScale\\":%.17g,\\"peakScale\\":%.17g,\\"exponent\\":%.17g}", level ? "," : "", level, c.requestedScale, c.peakScale, c.exponent);
    }
    printf("],\\"ramps\\":[");
    const auto bs = bases();
    bool first = true;
    for (size_t b = 0; b < bs.size(); b++) {
        for (int level : levels) {
            const std::vector<WORD> ramp = buildBrightnessRamp(bs[b], level);
            int found = -1;
            const bool matched = levelFromRamp(bs[b], ramp, found);
            const GammaState state = stateFromRamp(ramp);
            printf("%s{\\"base\\":%zu,\\"level\\":%d,\\"midTone\\":%zu,\\"ramp\\":", first ? "" : ",", b, level, midToneIndex(bs[b]));
            printRamp(ramp);
            printf(",\\"brightnessFromRamp\\":%d,\\"levelFromRamp\\":%d,\\"stateLevel\\":%d,\\"stateBase\\":", brightnessFromRamp(bs[b], ramp), matched ? found : -1, state.brightness);
            printRamp(state.baseRamp);
            printf(",\\"restoredBase\\":");
            printRamp(restoreBaseRamp(ramp, level));
            printf(",\\"matchesBase\\":%s}", rampsMatch(bs[b], ramp) ? "true" : "false");
            first = false;
        }
    }
    printf("],\\"bases\\":[");
    for (size_t b = 0; b < bs.size(); b++) { if (b) printf(","); printRamp(bs[b]); }
    printf("]}");
    return 0;
}
`

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tt-gamma-'))
try {
    fs.writeFileSync(path.join(dir, 'harness.cpp'), harness)
    // vcvars64.bat looks for vswhere.exe on PATH
    const env = { ...process.env, PATH: `${path.dirname(vswhere)};${process.env.PATH}` }
    try {
        execFileSync('cmd.exe', ['/d', '/s', '/c', `"call "${vcvars}" >nul && cl /nologo /std:c++17 /EHsc /O2 /fp:precise harness.cpp"`],
            { cwd: dir, env, stdio: ['ignore', 'pipe', 'pipe'], windowsVerbatimArguments: true })
    } catch (e) {
        throw new Error(`compiling the gamma harness failed:\n${e.stdout}${e.stderr}`)
    }
    const out = JSON.parse(execFileSync(path.join(dir, 'harness.exe'), { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }))
    // Ramps as space-separated text: 768 numbers each, one per line, would be megabytes
    const text = ramp => ramp.join(' ')
    const cases = [
        ...out.curves.map(c => ({ kind: 'curve', ...c })),
        ...out.ramps.map(r => ({ kind: 'ramp', ...r, ramp: text(r.ramp), stateBase: text(r.stateBase), restoredBase: text(r.restoredBase) })),
        ...out.bases.map((ramp, index) => ({ kind: 'base', index, ramp: text(ramp) })),
    ]
    write('gamma-curve', 'src/modules/tt-windows-utils/windows_display_brightness.cc, compiled with MSVC', cases)
} finally {
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
}
