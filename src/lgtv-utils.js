const DEFAULT_LGTV_CLI_TIMEOUT_MS = 10000
const LGTV_POWER_ON_TIMEOUT_MS = 45000

function getLGTVBacklightQueryArgs() {
  return ["-get_system_settings", "picture", JSON.stringify(["backlight"])]
}

function getLGTVCommandTimeout(args = []) {
  if (!Array.isArray(args)) return DEFAULT_LGTV_CLI_TIMEOUT_MS
  const hasPowerOn = args.some((arg) => {
    const normalized = String(arg).toLowerCase()
    return normalized === "-poweron" || normalized === "-screenon"
  })
  return hasPowerOn ? LGTV_POWER_ON_TIMEOUT_MS : DEFAULT_LGTV_CLI_TIMEOUT_MS
}

function parseLGTVBacklightResponse(stdout) {
  let parsed
  try {
    parsed = JSON.parse(stdout)
  } catch (error) {
    return {
      brightness: {},
      hasValues: false,
      parseError: error
    }
  }

  const brightness = {}
  if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
    for (const [device, result] of Object.entries(parsed)) {
      const raw = result?.payload?.settings?.backlight
      if (raw === null || raw === undefined || raw === "" || typeof raw === "boolean") continue
      const value = Number(raw)
      if (Number.isFinite(value) && value >= 0 && value <= 100) {
        brightness[device] = Math.round(value)
      }
    }
  }

  return {
    brightness,
    hasValues: Object.keys(brightness).length > 0,
    parseError: false
  }
}

function updateLGTVBrightnessMap(currentMap = {}, level, device = undefined, connectedCount = 1) {
  const num = Number(level)
  if (!Number.isFinite(num)) return { ...(currentMap || {}) }
  const clamped = Math.max(0, Math.min(100, Math.round(num)))
  const next = { ...(currentMap || {}) }

  if (typeof device === "string" && device.trim()) {
    next[device.trim()] = clamped
  } else {
    for (const key of Object.keys(next)) {
      next[key] = clamped
    }
    const count = Math.max(1, parseInt(connectedCount, 10) || 1)
    for (let i = 1; i <= count; i++) {
      next[`Device${i}`] = clamped
    }
  }
  return next
}

function computeNextLGTVBrightnessMap({
  currentMap = {},
  brightness,
  mode = "offset",
  linkedLevelVal = undefined,
  connectedCount = 1,
  fallbackBase = 100
} = {}) {
  const deltaOrTarget = Number(brightness)
  if (!Number.isFinite(deltaOrTarget)) return { ...(currentMap || {}) }

  const keys = new Set(Object.keys(currentMap || {}))
  const count = Math.max(1, parseInt(connectedCount, 10) || 1)
  for (let i = 1; i <= count; i++) {
    keys.add(`Device${i}`)
  }

  const parsedFallback = Number(fallbackBase)
  const baseFallback = Number.isFinite(parsedFallback)
    ? Math.max(0, Math.min(100, Math.round(parsedFallback)))
    : 100
  const hasLinkedLevel = linkedLevelVal !== undefined && linkedLevelVal !== null && Number.isFinite(Number(linkedLevelVal))

  const next = {}
  for (const key of keys) {
    const currentRaw = currentMap?.[key]
    const current = (currentRaw !== undefined && currentRaw !== null && Number.isFinite(Number(currentRaw)))
      ? Number(currentRaw)
      : baseFallback
    let nextVal = mode === "set" ? deltaOrTarget : current + deltaOrTarget
    if (hasLinkedLevel) {
      nextVal = Number(linkedLevelVal)
    }
    next[key] = Math.max(0, Math.min(100, Math.round(nextVal)))
  }
  return next
}

module.exports = {
  DEFAULT_LGTV_CLI_TIMEOUT_MS,
  LGTV_POWER_ON_TIMEOUT_MS,
  getLGTVBacklightQueryArgs,
  getLGTVCommandTimeout,
  parseLGTVBacklightResponse,
  updateLGTVBrightnessMap,
  computeNextLGTVBrightnessMap
}
