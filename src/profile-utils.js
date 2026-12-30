function normalizePath(value) {
    return value.toLowerCase().replaceAll('/', '\\')
}

function matchesAppPath(appPath, triggers) {
    if (!appPath || typeof triggers !== 'string') return false

    // Windows "Copy as path" adds quotes. Commas inside them belong to the path.
    const entries = triggers.match(/"[^"]*"|[^",]+/g) || []
    const path = normalizePath(appPath)
    return entries.some(entry => {
        const part = entry.replaceAll('"', '').trim()
        return part.length > 0 && path.includes(normalizePath(part))
    })
}

function appendAppPath(triggers, appPath) {
    const current = (triggers || '').trim()
    if (!appPath || matchesAppPath(appPath, current)) return current
    const entry = appPath.includes(',') ? '"' + appPath + '"' : appPath
    if (!current) return entry
    return current + (current.endsWith(',') ? ' ' : ', ') + entry
}

module.exports = { matchesAppPath, appendAppPath }
