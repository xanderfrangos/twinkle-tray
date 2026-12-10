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

module.exports = {
  DEFAULT_LGTV_CLI_TIMEOUT_MS,
  LGTV_POWER_ON_TIMEOUT_MS,
  getLGTVBacklightQueryArgs,
  getLGTVCommandTimeout,
  parseLGTVBacklightResponse
}
