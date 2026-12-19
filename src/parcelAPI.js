const Bundler = require('parcel-bundler')
const Path = require('path')
const fs = require("fs")

const entryFiles = Path.join(__dirname, './html/*.html')

const optionsDev = {
    outDir: './cache',
    watch: true,
    minify: false,
    sourceMaps: true,
    hmr: true
}

const optionsProd = {
    outDir: './build',
    publicUrl: './',
    watch: true,
    cache: false,
    sourceMaps: false,
    minify: false,
    scopeHoist: false,
    hmr: false
}

function clearDirectory(relativePath) {
    const dir = Path.join(__dirname, relativePath)
    if (fs.existsSync(dir)){
        fs.rmSync(dir, { recursive: true })
    }
    if (!fs.existsSync(dir)){
        fs.mkdirSync(dir)
    }
}

async function runParcel(mode = "dev", logLevel = null, { port = 3000, host } = {}) {
    const parcelMode = mode?.toLocaleLowerCase?.()
    if(parcelMode == "dev") {
        clearDirectory('../cache')
        const bundler = new Bundler(entryFiles, Object.assign(optionsDev, { watch: true, logLevel: (logLevel ?? 3) }))
        return await bundler.serve(port, false, host)
    }
    if(parcelMode == "live") {
        clearDirectory('../build')
        const bundler = new Bundler(entryFiles, Object.assign(optionsProd, { watch: true, logLevel: (logLevel ?? 1) }))
        return await bundler.bundle()
    }
    if(parcelMode == "build") {
        clearDirectory('../build')
        const bundler = new Bundler(entryFiles, Object.assign(optionsProd, { watch: false, logLevel: (logLevel ?? 3) }))
        return await bundler.bundle()
    }
}

module.exports = runParcel
