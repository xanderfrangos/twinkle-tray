// Builds the Rust monitor worker (crates/tt-monitors, bin tt-monitor-worker)
// into bin/tt-monitor-worker.exe, where electron.js looks for it when the
// useRustMonitorWorker setting is on.
//
//   node src/monitor-worker/build-rust.cjs [x64|arm64] [--required]
//
// Without --required, a missing Rust toolchain or a failed build only prints
// a warning: the app then runs Monitors.js whatever the setting says.
// Release builds pass --required so a beta never ships without it by accident.
const fs = require("node:fs")
const path = require("node:path")
const { spawnSync } = require("node:child_process")

const arch = process.argv.find(a => a === "x64" || a === "arm64") || process.arch
const required = process.argv.includes("--required")
const triple = { x64: "x86_64-pc-windows-msvc", arm64: "aarch64-pc-windows-msvc" }[arch]
if (!triple) throw new Error(`Unsupported architecture: ${arch}`)

const root = path.resolve(__dirname, "../..")
const out = path.join(__dirname, "bin", "tt-monitor-worker.exe")

const fail = message => {
    if (required) {
        console.error(`Rust monitor worker: ${message}`)
        process.exit(1)
    }
    console.warn(`Rust monitor worker: ${message}. Skipped; the app will use Monitors.js.`)
    // A stale worker for another architecture must not be packaged
    fs.rmSync(out, { force: true })
    process.exit(0)
}

const cargo = spawnSync("cargo", ["--version"], { encoding: "utf8" })
if (cargo.status !== 0) fail("cargo was not found")

console.log(`Rust monitor worker: building for ${triple}`)
const build = spawnSync("cargo", ["build", "--release", "--locked", "-p", "tt-monitors", "--bin", "tt-monitor-worker", "--target", triple], { cwd: root, stdio: "inherit" })
if (build.status !== 0) fail(`cargo build failed (exit ${build.status})`)

fs.mkdirSync(path.dirname(out), { recursive: true })
fs.copyFileSync(path.join(root, "target", triple, "release", "tt-monitor-worker.exe"), out)
console.log(`Rust monitor worker: ${path.relative(root, out)}`)
