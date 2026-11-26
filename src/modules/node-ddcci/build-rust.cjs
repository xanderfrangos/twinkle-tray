// Builds the Rust DDC/CI addon (bindings/ddcci-node) into rust/ddcci_rs.node,
// where index.js loads it when the useRustDDCCI setting is on.
//
//   node src/modules/node-ddcci/build-rust.cjs [x64|arm64] [--required]
//
// Without --required, a missing Rust toolchain only prints a warning: the app
// then uses the C++ addon whatever the setting says. Release builds pass
// --required so a beta never ships without it by accident.
const fs = require("node:fs")
const path = require("node:path")
const { spawnSync } = require("node:child_process")

const arch = process.argv.find(a => a === "x64" || a === "arm64") || process.arch
const required = process.argv.includes("--required")
const triple = { x64: "x86_64-pc-windows-msvc", arm64: "aarch64-pc-windows-msvc" }[arch]
if (!triple) throw new Error(`Unsupported architecture: ${arch}`)

const root = path.resolve(__dirname, "../../..")
const out = path.join(__dirname, "rust", "ddcci_rs.node")

const fail = message => {
    if (required) {
        console.error(`Rust DDC/CI addon: ${message}`)
        process.exit(1)
    }
    console.warn(`Rust DDC/CI addon: ${message}. Skipped; the app will use the C++ addon.`)
    // A stale addon for another architecture must not be packaged
    fs.rmSync(out, { force: true })
    process.exit(0)
}

const cargo = spawnSync("cargo", ["--version"], { encoding: "utf8" })
if (cargo.status !== 0) fail("cargo was not found")

console.log(`Rust DDC/CI addon: building for ${triple}`)
const build = spawnSync("cargo", ["build", "--release", "--locked", "-p", "ddcci-node", "--target", triple], { cwd: root, stdio: "inherit" })
if (build.status !== 0) fail(`cargo build failed (exit ${build.status})`)

fs.mkdirSync(path.dirname(out), { recursive: true })
fs.copyFileSync(path.join(root, "target", triple, "release", "ddcci_node.dll"), out)
console.log(`Rust DDC/CI addon: ${path.relative(root, out)}`)
