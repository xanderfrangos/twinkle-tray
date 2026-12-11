const { app, shell, dialog } = require('electron');
const fs = require('fs')

const path = require('path');

let isDev = app.commandLine.hasSwitch("dev");

let package = fs.readFileSync(isDev ? "package.json" : __dirname + '/../package.json')
if(package) package = JSON.parse(package)

const appVersionFull = (package?.versionBuild ?? app.getVersion())
const appVersion = appVersionFull.split('+')[0]
const appVersionTag = appVersion?.split('-')[1]
const appBuild = (isDev ? "dev" : appVersionFull.split('+')[1])
const appBuildShort = (appBuild && appBuild.length > 7 ? appBuild.slice(0, 7) : appBuild)

const isAppX = (app.name == "twinkle-tray-appx" ? true : false)
const isPortable = (app.name == "twinkle-tray-portable" ? true : false)

const Utils = require("./Utils")
const { scaleVolume } = require("./volume-utils")
const { scaleFeature } = require("./feature-utils")
const { isLGTVMonitorName, getLGTVBacklightQueryArgs, getLGTVCommandTimeout, parseLGTVBacklightResponse, updateLGTVBrightnessMap, computeNextLGTVBrightnessMap, formatTrayTooltip, findOverlayMonitorKey, isHotkeyMonitorTargeted } = require("./lgtv-utils")
const { createIdleMonitor } = require("./idle-monitor")
const logger = require("./Logger")

const configFilesDir = (isPortable ? path.join(__dirname, "../../config/") : app.getPath("userData"))
const settingsPath = path.join(configFilesDir, `\\settings${(isDev ? "-dev" : "")}.json`)
const knownDisplaysPath = path.join(configFilesDir, `\\known-displays${(isDev ? "-dev" : "")}.json`)
const ddcUnstablePath = path.join(app.getPath("userData"), "ddc-unstable.json")

// Handle multiple instances before continuing
const singleInstanceLock = app.requestSingleInstanceLock(process.argv)
if (!singleInstanceLock) {
  try { Utils.handleProcessedArgs(Utils.processArgs(process.argv, app), knownDisplaysPath, settingsPath).then(() => app.exit()) } catch (e) { app.exit() }
  return false
} else {
  // Tee console output into the session log file. In non-dev (without --console),
  // console.log stays quiet on stdout but is still collected to the file.
  logger.patchConsole({ tag: "MAIN", mirrorLog: (isDev || app.commandLine.hasSwitch("console")) })
  console.log("Starting Twinkle Tray...")
  app.on('second-instance', handleCommandLine)
}

function reopenAppWithConsole() {
  const args = [__filename, "--console"]
  require('child_process').spawn('conhost.exe', ['cmd.exe', '/c', app.getPath("exe"), ...args], { detached: true, stdio: 'ignore' }).unref()
  app.exit()
  return false
}

// Handle --show-console switch
if(app.commandLine.hasSwitch("show-console")) {
  reopenAppWithConsole()
}

process.on("uncaughtException", (err) => {
  logger.writeLogSync("MAIN", "error", "UNCAUGHT EXCEPTION:", err)
  throw err
})
process.on("unhandledRejection", (reason) => {
  console.error("UNHANDLED REJECTION:", reason)
})

const { Readable } = require("node:stream")
//require("os").setPriority(0, require("os").constants.priority.PRIORITY_BELOW_NORMAL)
const { BrowserWindow, nativeTheme, systemPreferences, Menu, ipcMain, screen, globalShortcut, powerMonitor, powerSaveBlocker } = require('electron')
const uuid = require('crypto').randomUUID

// Expose GC
app.commandLine.appendSwitch('js-flags', '--expose_gc --max-old-space-size=128')
app.commandLine.appendSwitch('disable-http-cache')
require("v8").setFlagsFromString('--expose_gc'); global.gc = require("vm").runInNewContext('gc');

// Remove window animations
app.commandLine.appendSwitch('wm-window-animations-disabled');

let updateKnownDisplaysTimeout

const monitorRules = require('./monitor-rules.json')
const knownDDCBrightnessVCPs = monitorRules?.ddcBrightnessCodes

const { fork, exec, execFile } = require('child_process');
const { VerticalRefreshRateContext, addDisplayChangeListener } = require("win32-displayconfig");
const refreshCtx = new VerticalRefreshRateContext();

const DEFAULT_LGTV_CLI_PATH = path.join(process.env.ProgramFiles || "C:\\Program Files", "LGTV Companion", "LGTVcli.exe")

const {WindowUtils, BrightnessKeys, MediaStatus, PowerEvents, AppStartup, DisplayBrightness} = require("tt-windows-utils")
const setWindowPos = () => { }
const AccentColors = require("windows-accent-colors")
const Acrylic = require("acrylic")

const ActiveWindow = require('@paymoapp/active-window').default;
ActiveWindow.initialize()

const reg = require('native-reg');
const Color = require('color')
const Translate = require('./Translate');
const { EventEmitter } = require("events");

const isReallyWin11 = (require("os").release()?.split(".")[2] * 1) >= 22000
const isReallyWin11_22H2 = (require("os").release()?.split(".")[2] * 1) >= 22621
const isAtLeast1803 = (require("os").release()?.split(".")[2] * 1) >= 17134

let ddcciModeTestResult = "auto"
let lastKnownDisplays

const SunCalc = require('suncalc')

// Light Sensor
const { LightSensor, defaultLightSensorSettings } = require('./light-sensor/light-sensor');
const lightSensor = new LightSensor();

app.allowRendererProcessReuse = true

// Logging
const logPath = path.join(configFilesDir, `\\debug${(isDev ? "-dev" : "")}.log`)
const updatePath = path.join(configFilesDir, `\\update.exe`)

// Remove old log
if (fs.existsSync(logPath)) {
  try {
    fs.unlinkSync(logPath)
  } catch (e) {
    console.log("Couldn't delete log file")
  }
}

const log = async (...args) => {
  for (let arg of args) {
    console.log(arg, "\r\n")
    fs.appendFile(logPath, arg.toString(), () => { })
  }
}

const debug = {
  log,
  error: log
}



const windowMenu = Menu.buildFromTemplate([{
  label: "Dev Tools",
  role: "toggleDevTools",
  accelerator: "Ctrl+I"
}, {
  label: "Dev Tools 2",
  role: "toggleDevTools",
  accelerator: "Ctrl+Shift+I"
}])

function vcpStr(code) {
  return `0x${parseInt(code).toString(16).toUpperCase()}`
}



// Monitors thread
// Handles WMI + DDC/CI activity

const monitorCommandsThatMutateWorkerState = new Set([
  "brightness", "sdr", "gamma", "vcp", "getVCP", "flushvcp", "settings",
  "ddcBrightnessVCPs", "localization", "wmi-bridge-ok"
])
const monitorCommandsRequiredBeforeRefresh = new Set([
  "flushvcp", "settings", "ddcBrightnessVCPs", "localization", "wmi-bridge-ok"
])
let queuedMonitorCommands = []
let flushingMonitorCommands = false

function monitorWorkerHasExclusiveWork() {
  return !!(isRefreshing || activeCapabilitiesEnrichmentPromise || queuedRefreshPromise)
}

async function waitForMonitorWorkerIdle() {
  while (monitorWorkerHasExclusiveWork()) {
    if (activeCapabilitiesEnrichmentPromise) {
      await activeCapabilitiesEnrichmentPromise
    } else if (queuedRefreshPromise) {
      await queuedRefreshPromise
    } else {
      await Utils.wait(50)
    }
  }
}

async function flushQueuedMonitorCommands(beforeRefresh = false) {
  const exclusiveWorkInProgress = !!(isRefreshing || activeCapabilitiesEnrichmentPromise)
  if (flushingMonitorCommands) {
    while (flushingMonitorCommands) await Utils.wait(10)
    return flushQueuedMonitorCommands(beforeRefresh)
  }
  if (exclusiveWorkInProgress || (!beforeRefresh && queuedRefreshPromise) || !queuedMonitorCommands.length) return
  flushingMonitorCommands = true
  const commands = []
  const remainingCommands = []
  for (const command of queuedMonitorCommands) {
    if (!beforeRefresh || monitorCommandsRequiredBeforeRefresh.has(command.data.type)) {
      commands.push(command)
    } else {
      remainingCommands.push(command)
    }
  }
  queuedMonitorCommands = remainingCommands

  try {
    for (const command of commands) {
      if (!monitorCommandsRequiredBeforeRefresh.has(command.data.type)
        && command.generation !== monitorRefreshGeneration
        && !queuedCommandTargetsCurrentMonitor(command.data)) {
        command.resolve()
        continue
      }
      const sent = await monitorsThread.sendNow(command.data)
      command.resolve(sent !== false)
    }
  } catch (error) {
    for (const command of commands) command.reject(error)
  } finally {
    flushingMonitorCommands = false
    if (queuedMonitorCommands.length && !beforeRefresh) flushQueuedMonitorCommands()
  }
}

// The monitor control a held write sets, or false for other commands
function queuedCommandTarget(data) {
  if (data.type === "brightness" || data.type === "sdr" || data.type === "gamma") {
    // Internal display brightness is sent without an id
    return `${data.type}::${data.id ?? ""}`
  }
  if (data.type === "vcp") return `vcp::${data.monitor}::${parseInt(data.code)}`
  return false
}

function queuedCommandTargetsCurrentMonitor(data) {
  if (data.type === "brightness" || data.type === "sdr" || data.type === "gamma") {
    if (!data.id) return true
    return Object.values(monitors || {}).some(monitor =>
      monitor?.id === data.id || monitor?.id?.indexOf(data.id) >= 0
    )
  }
  if (data.type === "vcp" || data.type === "getVCP") {
    return Object.values(monitors || {}).some(monitor =>
      monitor?.hwid?.join("#") === data.monitor
    )
  }
  return false
}

let monitorsThread = {
  sendNow: async function (data) {
    try {
      if (!(monitorsThreadReal?.connected && monitorsThreadReal?.exitCode === null)) {
        startMonitorThread()
        while(!monitorsThreadReady) {
          await Utils.wait(50)
        }
      }
      if(!monitorsThreadReady) throw("Thread not ready!");
      if(!(monitorsThreadReal?.connected && monitorsThreadReal?.exitCode === null)) throw("Thread not available!");
      monitorsThreadReal.send(data)
      return true
    } catch (e) {
      console.log("Couldn't communicate with Monitor thread.", e)
      return false
    }
  },
  send: function (data) {
    if (monitorCommandsThatMutateWorkerState.has(data.type) && monitorWorkerHasExclusiveWork()) {
      return new Promise((resolve, reject) => {
        const command = { data, resolve, reject, generation: monitorRefreshGeneration }
        // Only the newest held value for a monitor control matters. Replace an
        // older one in place, and resolve it so nothing waits on it forever.
        const target = queuedCommandTarget(data)
        const olderIndex = (target ? queuedMonitorCommands.findIndex(queued => queuedCommandTarget(queued.data) === target) : -1)
        if (olderIndex >= 0) {
          queuedMonitorCommands[olderIndex].resolve(true)
          queuedMonitorCommands[olderIndex] = command
        } else {
          queuedMonitorCommands.push(command)
        }
      })
    }
    return this.sendNow(data)
  },
  once: function (message, callback) {
    try {
      if (monitorsThreadReal && !monitorsThreadReal.connected) {
        startMonitorThread()
      }
      monitorsEventEmitter.once(message, callback)
    } catch (e) {
      console.log("Couldn't listen to Monitor thread.", e)
    }
  }
}
let monitorsThreadReal
let monitorsEventEmitter = new EventEmitter()
let monitorsThreadReady = false
let monitorsThreadStarting = false
// Startup skipped the monitor process because Windows said the user was away.
// It starts when the screens wake instead.
let monitorThreadStartDeferred = false
let monitorsThreadFailed = false
let monitorsThreadFailedResetTimer = false
let monitorThreadRecoveryPromise = false
let monitorInventoryRecoveryTimer = false
let isAppQuitting = false
let ddcSafetyRetryPromise = false

let systemSleepBlockerId = null
let batteryDisplaySleepBlockerId = null
let sleepBlockerRefreshInterval = null
let softDisplaySleepActive = false

function startSystemSleepPrevention() {
  try {
    const nextId = powerSaveBlocker.start("prevent-app-suspension")
    if (systemSleepBlockerId !== null && powerSaveBlocker.isStarted(systemSleepBlockerId)) {
      powerSaveBlocker.stop(systemSleepBlockerId)
    }
    systemSleepBlockerId = nextId
  } catch (e) {
    console.error("Couldn't start system sleep blocker:", e)
  }

  const updateBatteryDisplayBlocker = () => {
    try {
      if (powerMonitor.onBatteryPower) {
        if (batteryDisplaySleepBlockerId === null || !powerSaveBlocker.isStarted(batteryDisplaySleepBlockerId)) {
          batteryDisplaySleepBlockerId = powerSaveBlocker.start("prevent-display-sleep")
        }
      } else if (batteryDisplaySleepBlockerId !== null) {
        if (powerSaveBlocker.isStarted(batteryDisplaySleepBlockerId)) {
          powerSaveBlocker.stop(batteryDisplaySleepBlockerId)
        }
        batteryDisplaySleepBlockerId = null
      }
    } catch (e) {
      console.error("Couldn't update battery display sleep blocker:", e)
    }
  }

  updateBatteryDisplayBlocker()
  powerMonitor.on("on-battery", updateBatteryDisplayBlocker)
  powerMonitor.on("on-ac", updateBatteryDisplayBlocker)

  if (sleepBlockerRefreshInterval) clearInterval(sleepBlockerRefreshInterval)
  sleepBlockerRefreshInterval = setInterval(() => {
    try {
      const nextId = powerSaveBlocker.start("prevent-app-suspension")
      if (systemSleepBlockerId !== null && powerSaveBlocker.isStarted(systemSleepBlockerId)) {
        powerSaveBlocker.stop(systemSleepBlockerId)
      }
      systemSleepBlockerId = nextId
    } catch (e) {
      console.error("Couldn't refresh system sleep blocker:", e)
    }
  }, 120000)
}

function stopSystemSleepPrevention() {
  if (sleepBlockerRefreshInterval) {
    clearInterval(sleepBlockerRefreshInterval)
    sleepBlockerRefreshInterval = null
  }
  try {
    if (systemSleepBlockerId !== null && powerSaveBlocker.isStarted(systemSleepBlockerId)) {
      powerSaveBlocker.stop(systemSleepBlockerId)
    }
  } catch {}
  systemSleepBlockerId = null
  try {
    if (batteryDisplaySleepBlockerId !== null && powerSaveBlocker.isStarted(batteryDisplaySleepBlockerId)) {
      powerSaveBlocker.stop(batteryDisplaySleepBlockerId)
    }
  } catch {}
  batteryDisplaySleepBlockerId = null
}

let settingsMonitorsUpdateTimer = null

app.on('before-quit', () => {
  isAppQuitting = true
  idleMonitorController?.stop?.()
  stopSystemSleepPrevention()
  if (settingsMonitorsUpdateTimer) {
    clearTimeout(settingsMonitorsUpdateTimer)
    settingsMonitorsUpdateTimer = null
  }
  if (lgtvBacklightDebounceTimer) {
    clearTimeout(lgtvBacklightDebounceTimer)
    lgtvBacklightDebounceTimer = null
  }
  pendingLGTVBacklight = {}
  if (softDisplaySleepActive || sleepTimeout) {
    wakeSoftDisplaySleep({ skipLGTV: true }).catch(() => {})
  }
  if (monitorInventoryRecoveryTimer) {
    clearTimeout(monitorInventoryRecoveryTimer)
    monitorInventoryRecoveryTimer = false
  }
})

function getDDCSafetyStatus() {
  try {
    const unstableDDC = JSON.parse(fs.readFileSync(ddcUnstablePath, "utf8"))
    return unstableDDC?.downgraded || false
  } catch (e) {
    return false
  }
}

function sendDDCSafetyStatus(target = false) {
  const status = getDDCSafetyStatus()
  if (target && !target.isDestroyed()) {
    target.send("ddc-safety-status", status)
  } else {
    sendToAllWindows("ddc-safety-status", status)
  }
  return status
}

function clearDDCSafetyStatus() {
  try {
    fs.unlinkSync(ddcUnstablePath)
  } catch (e) {
    if (e.code !== "ENOENT") {
      console.log("Couldn't clear DDC/CI safety status", e)
    }
  }
}

async function retryDDCCIValidation(newSettings = { preferredDDCCIMethod: "auto" }) {
  if (ddcSafetyRetryPromise) return ddcSafetyRetryPromise

  ddcSafetyRetryPromise = (async () => {
    clearDDCSafetyStatus()
    writeSettings(newSettings, false, false)
    sendDDCSafetyStatus()
    sendToAllWindows('settings-updated', settings)

    await stopMonitorThread()
    const thread = startMonitorThread({ allowWhileWindowsIdle: true })
    if (!thread) throw new Error("Monitor thread could not be restarted for DDC/CI validation.")
    await waitForMonitorThreadReady(thread)
    await refreshMonitors(true, true, true)
  })().catch(error => {
    console.error("Couldn't retry DDC/CI validation.", error)
  }).finally(() => {
    ddcSafetyRetryPromise = false
  })

  return ddcSafetyRetryPromise
}

function startMonitorThread({ allowWhileWindowsIdle = false } = {}) {
  if((monitorsThreadReal?.connected && monitorsThreadReal?.exitCode === null) || monitorsThreadStarting || (isWindowsUserIdle && !allowWhileWindowsIdle)) return false;
  monitorsThreadReady = false
  monitorsThreadStarting = true
  monitorThreadStartDeferred = false
  console.log("Starting monitor thread")
  const skipTest = (settings.preferredDDCCIMethod == "auto" ? false : true)
  monitorsThreadReal = fork(path.join(__dirname, 'Monitors.js'), ["--isdev=" + isDev, "--apppath=" + app.getAppPath(), "--skiptest=" + skipTest, "--datapath=" + app.getPath("userData")], { silent: true })
  logger.attachChild(monitorsThreadReal, "MON")
  const monitorThread = monitorsThreadReal
  monitorThread.on("message", (data) => {
    if (data?.type) {
      if (data.type === "ready") {
        monitorsThreadReady = true
        monitorsThreadStarting = false
        // Only clear the failure flag once the replacement has stayed up for
        // a while, so a thread that cycles ready -> error doesn't show the
        // failure dialog on every cycle.
        if(monitorsThreadFailedResetTimer) clearTimeout(monitorsThreadFailedResetTimer);
        monitorsThreadFailedResetTimer = setTimeout(() => {
          monitorsThreadFailed = false
          monitorsThreadFailedResetTimer = false
        }, 30000)
        isRefreshing = false
        monitorsThreadReal.send({
          type: "settings",
          settings
        })
        monitorsThreadReal.send({
          type: "ddcBrightnessVCPs",
          ddcBrightnessVCPs: getDDCBrightnessVCPs()
        })
        sendDDCSafetyStatus()
        monitorsThread.send({
          type: "wmi-bridge-ok",
          value: wmiBridgeOK
        })
        getLocalization()
      }
      if (data.type === "ddcciModeTestResult") {
        ddcciModeTestResult = data.value
        settings.lastDetectedDDCCIMethod = (data.value ? "fast" : "accurate")
      }
      monitorsEventEmitter.emit(data.type, data)
    }
  })
  monitorThread.on("error", error => {
    recoverMonitorThread(monitorThread, error).then(recovered => {
      if (recovered && !activeCapabilitiesEnrichmentPromise) {
        scheduleMonitorInventoryRecovery()
      }
    })
  })
  monitorThread.once("exit", (code, signal) => {
    const error = new Error(`Monitor thread exited (code: ${code}, signal: ${signal}).`)
    recoverMonitorThread(monitorThread, error).then(recovered => {
      if (recovered && !activeCapabilitiesEnrichmentPromise) {
        scheduleMonitorInventoryRecovery()
      }
    })
  })
  return monitorsThreadReal
}

function waitForMonitorThreadReady(thread = monitorsThreadReal) {
  if(!thread) return Promise.reject(new Error("Monitor thread was not started."));
  if(thread === monitorsThreadReal && monitorsThreadReady) return Promise.resolve();

  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => {
      cleanup()
      reject(new Error("Timed out waiting for monitor thread to become ready."))
    }, 30000)

    const cleanup = () => {
      clearTimeout(timeout)
      thread.removeListener("message", handleMessage)
      thread.removeListener("exit", handleExit)
      thread.removeListener("error", handleError)
    }
    const handleMessage = data => {
      if(data?.type !== "ready") return;
      cleanup()
      resolve()
    }
    const handleExit = (code, signal) => {
      cleanup()
      reject(new Error(`Monitor thread exited before it was ready (code: ${code}, signal: ${signal}).`))
    }
    const handleError = err => {
      cleanup()
      reject(err)
    }

    thread.on("message", handleMessage)
    thread.once("exit", handleExit)
    thread.once("error", handleError)
  })
}

let monitorsThreadStopPromise = false
let monitorsThreadStopTarget = false
function scheduleMonitorInventoryRecovery(generation = monitorRefreshGeneration) {
  if (monitorInventoryRecoveryTimer) return
  monitorInventoryRecoveryTimer = setTimeout(async () => {
    monitorInventoryRecoveryTimer = false
    if (isAppQuitting || !monitorsThreadReady || activeCapabilitiesEnrichmentPromise || queuedRefreshPromise) return
    if (generation !== monitorRefreshGeneration) return
    await refreshMonitors(true, true, true, hasEnabledLinkedFeatures(), true)
  }, 0)
}

function recoverMonitorThread(thread, error) {
  // An explicit stop (wake recovery, validation retry, timeout recovery) has
  // its own replacement/refresh path and must not race this fallback.
  if (isAppQuitting || !thread || monitorsThreadStopTarget === thread) return Promise.resolve(false)
  if (monitorThreadRecoveryPromise) return monitorThreadRecoveryPromise

  console.error(error)
  if (!monitorsThreadFailed) {
    monitorsThreadFailed = true
    require('electron').dialog.showMessageBox(null, {
      title: 'Monitors thread failed',
      message: 'The monitors thread failed with the following message:',
      detail: error?.message || error?.toString() || 'Unknown error',
    }, () => { })
  }

  if (monitorsThreadFailedResetTimer) {
    clearTimeout(monitorsThreadFailedResetTimer)
    monitorsThreadFailedResetTimer = false
  }

  monitorThreadRecoveryPromise = (async () => {
    if (monitorsThreadReal === thread) await stopMonitorThread()
    // Pace restarts so a repeatedly-failing worker cannot loop tightly.
    await Utils.wait(1000)
    if (isAppQuitting) return false
    const replacement = startMonitorThread({ allowWhileWindowsIdle: true }) || monitorsThreadReal
    if (!replacement) throw new Error("Monitor thread could not be restarted.")
    await waitForMonitorThreadReady(replacement)
    return true
  })().catch(recoveryError => {
    console.error("Couldn't restart monitor thread.", recoveryError)
    return false
  }).finally(() => {
    monitorThreadRecoveryPromise = false
  })

  return monitorThreadRecoveryPromise
}

// A process that has ended has an exit code, or the signal that ended it.
// One ended by a signal has no exit code.
function monitorThreadHasExited(thread) {
  return thread.exitCode !== null || thread.signalCode !== null
}

function stopMonitorThread() {
  console.log("Killing monitor thread")
  monitorsThreadReady = false
  monitorsThreadStarting = false
  activeRefresh = false
  setIsRefreshing(false)

  const thread = monitorsThreadReal
  if(!thread || monitorThreadHasExited(thread)) {
    if(monitorsThreadReal === thread) monitorsThreadReal = undefined
    return Promise.resolve()
  }
  // Only reuse a pending stop if it targets this same thread. A newer
  // thread can be forked while an older one is still exiting, and the
  // newer one still needs its own kill.
  if(monitorsThreadStopPromise && monitorsThreadStopTarget === thread) return monitorsThreadStopPromise;

  const stopPromise = new Promise((resolve, reject) => {
    const cleanup = () => {
      thread.removeListener("exit", handleExit)
      thread.removeListener("close", handleExit)
    }
    const handleExit = () => {
      cleanup()
      if(monitorsThreadReal === thread) monitorsThreadReal = undefined
      resolve()
    }

    thread.once("exit", handleExit)
    thread.once("close", handleExit)

    try {
      if(!thread.kill()) {
        if(monitorThreadHasExited(thread)) {
          handleExit()
        } else {
          cleanup()
          reject(new Error("Monitor thread could not be terminated."))
        }
      }
    } catch(error) {
      cleanup()
      reject(error)
    }
  }).finally(() => {
    if(monitorsThreadStopPromise === stopPromise) {
      monitorsThreadStopPromise = false
      monitorsThreadStopTarget = false
    }
  })
  monitorsThreadStopPromise = stopPromise
  monitorsThreadStopTarget = thread

  return stopPromise
}

async function getVCP(monitor, code) {
  // Offset/cycle hotkeys need a real value; don't let a synchronous
  // capabilities request turn their three-second timeout into -1.
  await waitForMonitorWorkerIdle()
  return new Promise((resolve, reject) => {
    if (!monitor || !code) resolve(-1);
    const vcpParsed = parseInt(`0x${parseInt(code).toString(16).toUpperCase()}`)
    const hwid = (typeof monitor === "object" ? monitor.hwid.join("#") : monitor)
    const timeout = setTimeout(() => {
      resolve(-1) // Timed out
    }, 3000)
    monitorsThread.once(`getVCP::${hwid}::${vcpParsed}`, data => {
      clearTimeout(timeout)
      // Write VCP values to monitor object
      if(data?.value?.[0] != undefined) {
        try {
          const feature = monitors[hwid?.split("#")[2]]?.features?.[vcpStr(vcpParsed)]
          if (Array.isArray(feature)) feature[0] = data.value[0]
        } catch(e) {
          console.log(e)
        }
      }
      resolve(data?.value?.[0])
    })
    monitorsThread.send({
      type: "getVCP",
      code: vcpParsed,
      monitor: hwid
    })
  })
}



// Test if wmi-bridge works properly on user's system
let monitorsThreadTest
let wmiBridgeOK = false
async function doWMIBridgeTest() {
  return new Promise((resolve, reject) => {
    monitorsThreadTest = fork(path.join(__dirname, 'wmi-bridge-test.js'), ["--isdev=" + isDev, "--apppath=" + app.getAppPath()], { silent: true })
    logger.attachChild(monitorsThreadTest, "WMI-TEST")
    monitorsThreadTest.on("message", (data) => {
      if (data?.type === "ready") {
        console.log("WMI-BRIDGE TEST: READY")
      }
      if (data?.type === "ok") {
        console.log("WMI-BRIDGE TEST: OK")
        wmiBridgeOK = true
        monitorsThreadTest.kill()
        resolve(true)
      }
      if(data?.type === "failed") {
        console.log("WMI-BRIDGE TEST: FAILED")
        monitorsThreadTest.kill()
        resolve(false)
      }
    })
    // Close after timeout
    setTimeout(() => {
      try {
        if (monitorsThreadTest.connected) {
          console.log("WMI-BRIDGE TEST: Killing thread")
          monitorsThreadTest.kill()
        }
        resolve(false)
      } catch (e) { console.log(e) }
    }, 2000)
  })
}


// Mouse wheel scrolling
let mouseEventsActive = false
let mouseEvents
let bounds

const nativeBrightnessAccelerators = {
  up: "BrightnessUp",
  down: "BrightnessDown"
}
let nativeBrightnessKeysRegistered = false
let nativeHotkeyRecording = false
let nativeBrightnessKey = false
let nativeBrightnessKeyRepeatDelay = false
let nativeBrightnessKeyRepeat = false
const NATIVE_BRIGHTNESS_KEY_REPEAT_LIMIT = 10000 // Holding the key longer than this needs a fresh press
// Kept clear of doHotkey's 100 ms throttle. At exactly 100 ms, timer jitter
// decides whether a repeat is dropped, so the rate wobbles between 100-200 ms.
const NATIVE_BRIGHTNESS_KEY_REPEAT_INTERVAL = 120

function stopNativeBrightnessKeyRepeat() {
  nativeBrightnessKey = false
  if(nativeBrightnessKeyRepeatDelay) clearTimeout(nativeBrightnessKeyRepeatDelay);
  if(nativeBrightnessKeyRepeat) clearInterval(nativeBrightnessKeyRepeat);
  nativeBrightnessKeyRepeatDelay = false
  nativeBrightnessKeyRepeat = false
}

function triggerNativeBrightnessHotkey(direction) {
  const accelerator = nativeBrightnessAccelerators[direction]
  if(!accelerator) return false;

  if(nativeHotkeyRecording && settingsWindow?.isFocused()) {
    settingsWindow.webContents.send("native-brightness-key", accelerator)
    return false
  }

  const hotkey = settings.hotkeys?.find?.(item => item.accelerator === accelerator)
  if(!hotkey) return false;
  // Windows already applies dedicated brightness keys to the built-in panel.
  // Avoid applying a configured offset to that panel a second time.
  doHotkey(hotkey, { skipInternalBrightnessOffset: true })
  return true
}

function handleNativeBrightnessKey(key) {
  if(key === "release") {
    stopNativeBrightnessKeyRepeat()
    return
  }
  if(key !== "up" && key !== "down") return;
  if(nativeBrightnessKey === key) return;

  stopNativeBrightnessKeyRepeat()
  nativeBrightnessKey = key
  if(!triggerNativeBrightnessHotkey(key)) {
    nativeBrightnessKey = false
    return
  }
  // The release report can go missing (a Bluetooth keyboard sleeping or
  // disconnecting while the key is held), so a repeat stops on its own.
  const repeatUntil = Date.now() + NATIVE_BRIGHTNESS_KEY_REPEAT_LIMIT
  nativeBrightnessKeyRepeatDelay = setTimeout(() => {
    nativeBrightnessKeyRepeat = setInterval(() => {
      if(Date.now() > repeatUntil) return stopNativeBrightnessKeyRepeat();
      if(nativeBrightnessKey) triggerNativeBrightnessHotkey(nativeBrightnessKey)
    }, NATIVE_BRIGHTNESS_KEY_REPEAT_INTERVAL)
  }, 400)
}

// Registering sends every Consumer Control report (media keys, some mice's
// horizontal scrolling) through the main thread, so only listen while a
// BrightnessUp/Down hotkey exists or a hotkey field is recording.
let nativeBrightnessKeysWanted = false
function syncNativeBrightnessKeys(force = false) {
  const wanted = !!mainWindow && (nativeHotkeyRecording || !!settings.hotkeys?.some?.(hotkey => (
    Object.values(nativeBrightnessAccelerators).includes(hotkey?.accelerator)
  )))
  if(!force && wanted === nativeBrightnessKeysWanted) return nativeBrightnessKeysRegistered;
  nativeBrightnessKeysWanted = wanted

  try {
    stopNativeBrightnessKeyRepeat()
    BrightnessKeys.unregister()
    nativeBrightnessKeysRegistered = false
    if(wanted) {
      nativeBrightnessKeysRegistered = BrightnessKeys.register(getMainWindowHandle())
      console.log(`Native brightness keys: ${nativeBrightnessKeysRegistered ? "enabled" : "unavailable"}`)
    }
  } catch(e) {
    console.log("Couldn't apply native brightness keys:", e)
  }
  return nativeBrightnessKeysRegistered
}

// The panel window was (re)created, so register against its new handle
function applyNativeBrightnessKeys() {
  syncNativeBrightnessKeys(true)
  applyHotkeys()
  return nativeBrightnessKeysRegistered
}

function enableMouseEvents() {
  if (mouseEventsActive || settings.disableMouseEvents) return false;
  mouseEventsActive = true;

  try {
    mouseEvents = require("global-mouse-events");
    mouseEvents.on('mousewheel', event => {
      if (!settings.scrollShortcut) return false;
      try {
        if (!bounds) return false;
        if (event.x >= bounds.x && event.x <= bounds.x + bounds.width && event.y >= bounds.y && event.y <= bounds.y + bounds.height) {
          const delta = settings.invertScroll ? -Math.round(event.delta) : Math.round(event.delta);
          const amount = delta * settings.scrollShortcutAmount;

          //refreshMonitors()
          setRecentlyInteracted(true)
          updateAllBrightness(amount)

          // If panel isn't open, use the overlay
          if (panelState !== "visible") {
            hotkeyOverlayStart(undefined, true)
          }

          pauseMonitorUpdates() // Pause monitor updates to prevent judder
          willPauseMouseEvents() // Delay pausing mouse events

        }
      } catch (e) {
        console.error(e)
      }
    });


    // Handle edge cases where "blur" event doesn't properly fire
    mouseEvents.on("mousedown", (e) => {
      if (panelSize.visible || !canReposition) {

        // Check if clicking outside of panel/overlay
        const pBounds = screen.dipToScreenRect(mainWindow, mainWindow.getBounds())
        if (e.x < pBounds.x || e.x > pBounds.x + pBounds.width || e.y < pBounds.y || e.y > pBounds.y + pBounds.height) {
          if (!canReposition) {
            // Overlay is displayed
            hotkeyOverlayHide(true)
          } else {
            // Panel is displayed
            if (!mainWindow.webContents.isDevToolsOpened()) {
              sendToAllWindows("panelBlur")
              showPanel(false)
            }
          }
        }

      }
    })

  } catch (e) {
    console.error(e)
  }

}

function pauseMouseEvents(paused) {

  // Clear timeout if set
  if (willPauseMouseEventsTimeout) clearTimeout(willPauseMouseEventsTimeout);

  if (paused) {
    if (mouseEvents && !mouseEvents.getPaused()) {
      console.log("Pausing mouse events...")
      mouseEvents.pauseMouseEvents()
    }
  } else {
    if (mouseEvents && mouseEvents.getPaused()) {
      console.log("Resuming mouse events...")
      mouseEvents.resumeMouseEvents()
    }
  }
}

let willPauseMouseEventsTimeout
function willPauseMouseEvents(time = 10000) {
  if (willPauseMouseEventsTimeout) clearTimeout(willPauseMouseEventsTimeout);
  willPauseMouseEventsTimeout = setTimeout(() => {
    pauseMouseEvents(true)
    willPauseMouseEventsTimeout = null
  }, time)
}




// Analytics
let analyticsInterval = false
let analyticsFrequency = 1000 * 60 * 29 // 29 minutes
let lastAnalyticsPing = 0

function pingAnalytics() {
  // Skip if too recent
  if (Date.now() < lastAnalyticsPing + (1000 * 60 * 28)) return false;

  const analytics = require('ga4-mp').createClient("Y1YTliQdTL-moveI0z1TLA", "G-BQ22ZK4BPY", settings.uuid)
  console.log("\x1b[34mAnalytics:\x1b[0m sending with UUID " + settings.uuid)

  let events = []
  events.push({
    name: "page_view",
    params: {
      page_location: app.name + "/" + "v" + appVersion + "/" + (appBuild ? appBuild : ""),
      page_title: app.name + "/" + "v" + appVersion,
      page_referrer: app.name,
      os_version: require("os").release(),
      app_type: app.name,
      app_version: appVersion,
      engagement_time_msec: 1
    }
  })
  analytics.send(events)
  lastAnalyticsPing = Date.now()
}

let monitors = {}
let mainWindow;
let tray = null
let lastTheme = false

const panelSize = {
  width: 356,
  height: 500,
  base: 0,
  visible: false,
  taskbar: {}
}

//
//
//    Settings init
//
//

if (!fs.existsSync(configFilesDir)) {
  try {
    fs.mkdirSync(configFilesDir, { recursive: true })
  } catch (e) {
    debug.error(e)
  }
}

// The native gamma module won't go below this level, and Windows rejects
// ramps much darker than it produces.
const GAMMA_BRIGHTNESS_MIN = 20
const EXTENDED_MINIMUM_BREAKPOINT_DEFAULT = 20
const EXTENDED_MINIMUM_BREAKPOINT_MAX = 90
const EXTENDED_MINIMUM_FLOOR_TOLERANCE = 4 // Hardware percent; below the usual 5-10% brightness key step

function createDefaultHotkeys() {
  const createBrightnessAction = value => ({
    type: "set",
    target: "brightness",
    monitors: {},
    allMonitors: true,
    value,
    values: [0],
    includeLGTV: true,
    id: uuid()
  })

  return [
    {
      accelerator: "Super+Alt+nummult",
      actions: [{
        type: "off",
        target: "brightness",
        monitors: {},
        allMonitors: true,
        includeLGTV: true,
        id: uuid()
      }],
      id: uuid()
    },
    {
      accelerator: "Super+Alt+numadd",
      actions: [createBrightnessAction(100)],
      id: uuid()
    },
    {
      accelerator: "Super+Alt+numsub",
      actions: [createBrightnessAction(0)],
      id: uuid()
    }
  ]
}

function hasDefaultBrightnessHotkeys(hotkeys) {
  if (!Array.isArray(hotkeys) || hotkeys.length !== 2) return false

  const expectedValues = {
    "Super+Alt+numadd": 100,
    "Super+Alt+numsub": 0
  }

  return hotkeys.every(hotkey => {
    const action = hotkey.actions?.length === 1 ? hotkey.actions[0] : false
    return expectedValues[hotkey.accelerator] !== undefined
      && action?.type === "set"
      && action.target === "brightness"
      && action.allMonitors === true
      && Number(action.value) === expectedValues[hotkey.accelerator]
  })
}

const defaultSettings = {
  isDev,
  settingsVer: "v" + appVersion,
  settingsBuild: appBuild,
  userClosedIntro: false,
  theme: "default",
  icon: "icon",
  updateInterval: 500,
  openAtLogin: true,
  brightnessAtStartup: true,
  killWhenIdle: false,
  remaps: {},
  hotkeys: createDefaultHotkeys(),
  hotkeyPercent: 10,
  adjustmentTimes: [],
  adjustmentTimeIndividualDisplays: false,
  adjustmentTimeSpeed: "normal",
  adjustmentTimeAnimate: false,
  adjustmentTimeLongitude: 0,
  adjustmentTimeLatitude: 0,
  checkTimeAtStartup: true,
  order: [],
  monitorFeatures: {},
  monitorFeaturesSettings: {},
  hideDisplays: {},
  disableDDCDisplays: {},
  hdrDisplays: {},
  gammaAsMainSliderDisplays: {},
  extendMinimumDisplays: {},
  extendMinimumBreakpoints: {},
  sdrAsMainSliderDisplays: {},
  sdrAsMainSlider: false,
  checkForUpdates: !isDev,
  dismissedUpdate: '',
  language: "system",
  names: {},
  analytics: !isDev,
  scrollShortcut: true,
  scrollShortcutAmount: 2,
  scrollFlyoutAmount: 2,
  invertScroll: false,
  useAcrylic: false,
  useNativeAnimation: false,
  sleepAction: "ps",
  lgtvCliPath: DEFAULT_LGTV_CLI_PATH,
  hotkeysBreakLinkedLevels: true,
  enableSunValley: true,
  isWin11: isReallyWin11,
  windowsStyle: "system",
  hideClosedLid: false,
  getDDCBrightnessUpdates: false,
  detectIdleTimeEnabled: false,
  detectIdleTimeSeconds: 0,
  detectIdleTimeMinutes: 5,
  detectIdleCheckFullscreen: false,
  detectIdleMedia: false,
  idleRestoreSeconds: 0,
  wakeRestoreSeconds: 0,
  hardwareRestoreSeconds: 0,
  restartOnWake: false,
  checkVCPWaitMS: 20,
  overrideTaskbarPosition: false,
  overrideTaskbarGap: false,
  disableAppleStudio: false,
  disableHighLevel: false,
  disableWMIC: false,
  disableWMI: false,
  disableWin32: false,
  disableHDR: false,
  useSoftwareBrightnessFallback: false,
  useWin32Event: true,
  useElectronEvents: true,
  useWmDisplayChangeEvent: true,
  useScMonitorPowerEvent: true,
  useGuidPresenceEvent: true,
  useGuidBrightnessEvent: true,
  recreateTray: false,
  recreateFlyout: false,
  defaultOverlayType: "safe",
  disableMouseEvents: false,
  disableThrottling: false,
  userDDCBrightnessVCPs: {},
  userSkipReapply: [],
  preferredDDCCIMethod: "accurate",
  lastDetectedDDCCIMethod: "none",
  forceLowPowerGPU: false,
  ddcPowerOffValue: 5,
  disableAutoRefresh: false,
  disableAutoApply: false,
  disableOnLockScreen: false,
  udpEnabled: false,
  udpRemote: false,
  udpPortStart: 14715,
  udpPortActive: 14715,
  udpKey: uuid(),
  showConsole: false,
  logging: true,
  profiles: [],
  uuid: uuid(),
  branch: (appVersionTag?.indexOf?.("beta") === 0 ? "beta" : "master"),
  lightSensor: defaultLightSensorSettings,
}

const tempSettings = {
  pauseTimeAdjustments: false,
  pauseIdleDetection: false
}

let settings = Object.assign({}, defaultSettings)

// Used to upgrade to v1.18.0+ format
function normalizeMonitorOrder(order = []) {
  if (!Array.isArray(order)) return []

  // The current format is an ordered list of monitor IDs.
  if (order.every(entry => typeof entry === "string")) return order

  // Legacy settings used `{ id, order }` entries. Sort them before dropping
  // the redundant order property so existing custom orders are preserved.
  const legacyOrder = order
    .filter(entry => entry && typeof entry.id === "string")
    .sort((a, b) => (a.order * 1) - (b.order * 1))

  const seenIds = new Set()
  return legacyOrder.reduce((ids, entry) => {
    if (!seenIds.has(entry.id)) {
      seenIds.add(entry.id)
      ids.push(entry.id)
    }
    return ids
  }, [])
}

function readSettings(doProcessSettings = true) {
  try {
    if (fs.existsSync(settingsPath)) {
      settings = Object.assign(settings, JSON.parse(fs.readFileSync(settingsPath)))
    } else {
      fs.writeFileSync(settingsPath, JSON.stringify({}))
    }
    //debug.log('Settings loaded:', settings)
  } catch (e) {
    debug.error("Couldn't load settings", e)
  }

  // Overrides
  settings.isDev = isDev
  settings.killWhenIdle = false

  if(!isDev && settings.showConsole && !app.commandLine.hasSwitch("console")) {
    reopenAppWithConsole()
  }

  if (settings.updateInterval === 999) settings.updateInterval = 100;

  // Upgrade settings
  const settingsVersion = Utils.getVersionValue(settings.settingsVer)
  const appVersionValue = Utils.getVersionValue(`v${app.getVersion()}`)
  if(settingsVersion < Utils.getVersionValue("v1.15.0")) {
    // v1.15.0
    try {
      // Upgrade adjustment times
      const upgradedTimes = Utils.upgradeAdjustmentTimes(settings.adjustmentTimes)
      settings.adjustmentTimes = upgradedTimes
      console.log("Upgraded Adjustment Times to v1.15.0 format!")
    } catch (e) {
      console.log("Couldn't upgrade Adjustment Times", e)
    }
    try {
      // Upgrade idle settings
      if (settings.detectIdleTime) {
        if (settings.detectIdleTime * 1 > 0) {
          settings.detectIdleTimeEnabled = true
          settings.detectIdleTimeSeconds = (settings.detectIdleTime * 1) % 60
          settings.detectIdleTimeMinutes = Math.floor((settings.detectIdleTime * 1) / 60)
        }
        delete settings.detectIdleTime
      }
      console.log("Upgraded Idle settings to v1.15.0 format!")
    } catch (e) {
      console.log("Couldn't upgrade Idle settings", e)
    }
  } else if(appVersionValue < Utils.getVersionValue("v1.16.0") && settingsVersion >= Utils.getVersionValue("v1.16.0")) {
    // Downgrade from v1.16.0+
    if(settings.hotkeysPre1160) {
      settings.hotkeys = settings.hotkeysPre1160
    } else {
      settings.hotkeys = {}
    }
    console.log("Downgraded settings from v1.16.0+ format!")
  }
  if (settingsVersion < Utils.getVersionValue("v1.16.0")) {
    // v1.16.0
    lastKnownDisplays = {} // Reset lastKnownDisplays due to known bug in earlier versions
    try {
      // Upgrade hotkeys
      if (settings.hotkeys && Object.values(settings.hotkeys)?.length >= 0) {
        settings.hotkeysPre1160 = settings.hotkeys // Save old hotkeys in case of downgrade
        
        const newHotkeys = []
        for (const hotkey of Object.values(settings.hotkeys)) {
          const newHotkey = {
            accelerator: hotkey.accelerator,
            id: uuid(),
            actions: [
              {
                monitors: {},
                target: "brightness",
                values: [0],
                value: 0,
                allMonitors: false
              }
            ]
          }
          if (hotkey.monitor === "turn_off_displays") {
            newHotkey.actions[0].type = "off"
          } else {
            newHotkey.monitors = {}
            if (hotkey.monitor === "all") {
              newHotkey.actions[0].allMonitors = true
            } else {
              newHotkey.actions[0].monitors[hotkey.monitor] = true
            }
            newHotkey.actions[0].type = "offset"
            newHotkey.actions[0].value = settings.hotkeyPercent * hotkey.direction
          }
          newHotkeys.push(newHotkey)
        }
        settings.hotkeys = newHotkeys
      }
      console.log(`Upgraded ${settings.hotkeys.length} hotkeys to v1.16.0 format!`)
    } catch (e) {
      console.log("Couldn't upgrade hotkeys", e)
    }
    try {
      // Upgrade Adjustment Times for SunCalc
      for(const time of settings.adjustmentTimes) {
        time.useSunCalc = false
        time.sunCalc = "sunrise"
        time.offset = 0
      }
      console.log("Upgraded Adjustment Times to v1.16.0 format!")
    } catch(e) {
      console.log("Couldn't upgrade Adjustment Times", e)
    }
    try {
      // Upgrade Monitor Features for v1.16.0
      const newMonitorFeatures = {}
      for(const monitorID in settings.monitorFeatures) {
        newMonitorFeatures[monitorID] = {}
        for(const featureName in settings.monitorFeatures[monitorID]) {
          if(featureName === "contrast") {
            newMonitorFeatures[monitorID]["0x12"] = settings.monitorFeatures[monitorID][featureName]
          } else if(featureName === "volume") {
            newMonitorFeatures[monitorID]["0x62"] = settings.monitorFeatures[monitorID][featureName]
          } else if(featureName === "powerState") {
            newMonitorFeatures[monitorID]["0xD6"] = settings.monitorFeatures[monitorID][featureName]
          }
        }
      }
      settings.monitorFeatures = newMonitorFeatures
      console.log("Upgraded Monitor Features to v1.16.0 format!")
    } catch(e) {
      console.log("Couldn't upgrade Monitor Features", e)
    }
    try {
      // Remove disableOverlay
      if(settings.disableOverlay === true) {
        settings.defaultOverlayType = "disabled"
      }
      if(settings.disableOverlay !== undefined) {
        delete settings.disableOverlay
      }
    } catch(e) {
      console.log("Couldn't remove disableOverlay")
    }
  }

  if (settingsVersion < Utils.getVersionValue("v1.16.1")) {
    // Disable win32display-config events by default as of v1.16.1
    // settings.useWin32Event = false
  }

  if (settingsVersion < Utils.getVersionValue("v1.18.0") && hasDefaultBrightnessHotkeys(settings.hotkeys)) {
    settings.hotkeys = createDefaultHotkeys()
    console.log("Updated default hotkeys to include LG TV control.")
  }

  // v1.18.0: Store monitor order as an ordered list of IDs. Check the shape
  // as well as the version because prerelease versions share the base numeric
  // version with the final release.
  const normalizedOrder = normalizeMonitorOrder(settings.order)
  if (JSON.stringify(settings.order) !== JSON.stringify(normalizedOrder)) {
    settings.order = normalizedOrder
    console.log("Upgraded monitor order to v1.18.0 format!")
  }

  // Fix missing UUIDs for app profiles
  if(settings.profiles?.length) {
    for(const profile of settings.profiles) {
      if(!profile.uuid) {
        profile.uuid = uuid()
      }
    }
  }

  // v1.18.0: wmi-bridge used to be disabled permanently after a single monitor
  // thread timeout, which was often caused by something other than WMI. The bridge
  // is stable enough now that the auto-disable is gone, so clear it for anyone still
  // carrying it. autoDisabledWMI marked that it was set automatically rather than by
  // the user, so only those installs are touched.
  if (settings.autoDisabledWMI) {
    if (settings.disableWMI) {
      settings.disableWMI = false
      console.log("Re-enabled WMI-Bridge, which had been disabled automatically.")
    }
    delete settings.autoDisabledWMI
  }

  // Fix rawSettings bug
  if(settings.rawSettings) delete settings.rawSettings;

  // Remove hdrDisplays from v1.17.0-beta1
  if (settings.settingsVer == "v1.17.0-beta1" || settingsVersion < Utils.getVersionValue("v1.16.8")) {
    if(settings.hdrDisplays) delete settings.hdrDisplays;
  }

  if (doProcessSettings) processSettings({ isReadSettings: true });
}

readSettings(false)

// Open the session log file now that the `logging` preference is known. Earlier
// console output was buffered by patchConsole and is flushed here. Runs after the
// --show-console relaunch check so the exiting stub doesn't rotate the logs.
logger.initMainLogger({ dir: configFilesDir, isDev, enabled: settings.logging })
if (logger.isLoggingEnabled()) console.log("Session log file: " + logger.getSessionLogPath())

if (settings.disableThrottling) {
  // Prevent background throttling
  app.commandLine.appendSwitch('disable-renderer-backgrounding');
  app.commandLine.appendSwitch('disable-backgrounding-occluded-windows');
  app.commandLine.appendSwitch('disable-background-timer-throttling');
}

if (settings.forceLowPowerGPU) {
  app.commandLine.appendSwitch('force_low_power_gpu')
}

let writeSettingsTimeout = false
function writeSettings(newSettings = {}, processAfter = true, sendUpdate = true) {
  if (Object.prototype.hasOwnProperty.call(newSettings, "lgtvCliPath")
    && (typeof newSettings.lgtvCliPath !== "string" || !newSettings.lgtvCliPath.trim())) {
    newSettings = { ...newSettings, lgtvCliPath: DEFAULT_LGTV_CLI_PATH }
  }
  settings = Object.assign(settings, newSettings)

  if (!writeSettingsTimeout) {
    writeSettingsTimeout = setTimeout(() => {
      // Save new settings
      try {
        fs.writeFile(settingsPath, JSON.stringify(settings, null, '\t'), (e) => { if (e) debug.error(e) })
      } catch (e) {
        debug.error("Couldn't save settings.", settingsPath, e)
      }
      writeSettingsTimeout = false
    }, 333)
  }

  if (processAfter) processSettings(newSettings, sendUpdate);
  if (newSettings.names || newSettings.hideDisplays || newSettings.order) {
    setTrayPercent()
  }
}


function processSettings(newSettings = {}, sendUpdate = true) {

  let doRestartPanel = false
  let rebuildTray = false
  let shouldRefreshMonitors = false
  let shouldReadBrightness = false

  try {

    settings.settingsVer = "v" + appVersion
    settings.settingsBuild = appBuild

    if (settings.theme) {
      nativeTheme.themeSource = determineTheme(settings.theme)
      sendToAllWindows('theme-settings', lastTheme)
    }

    handleAccentChange()

    updateStartupOption((settings.openAtLogin || false))
    applyOrder()
    applyRemaps()

    if (settings.killWhenIdle && mainWindow && mainWindow.isAlwaysOnTop() === false) {
      mainWindow.close()
    }

    if (newSettings.adjustmentTimes !== undefined) {
      lastTimeEvent = false
      restartBackgroundUpdate()
      rebuildTray = true
    }

    if (newSettings.hotkeys !== undefined) {
      applyHotkeys()
    }

    if (newSettings.language !== undefined) {
      getLocalization()
      rebuildTray = true
    }

    if (newSettings.monitorFeatures !== undefined) {
      shouldRefreshMonitors = true
      try {
        for(const monitorID in newSettings.monitorFeatures) {
          for(const vcp in newSettings.monitorFeatures[monitorID]) {
            // Add settings for VCP code if it doesn't exist
            if(!newSettings.monitorFeaturesSettings?.[monitorID]?.[vcp] && !settings.monitorFeaturesSettings?.[monitorID]?.[vcp]) {
              if(!settings.monitorFeaturesSettings[monitorID]) {
                settings.monitorFeaturesSettings[monitorID] = {}
              }
              settings.monitorFeaturesSettings[monitorID][vcp] = {
                icon: "e897",
                iconType: "windows",
                iconText: "",
                iconPath: "",
                min: 0,
                max: 100,
                maxVisual: 100,
                linked: false
              }
            }
          }
        }
      } catch(e) {
        console.log("Couldn't read monitorFeatures", e)
      }
    }

    if (newSettings.userDDCBrightnessVCPs !== undefined) {
      shouldRefreshMonitors = true
    }

    if (newSettings.disableDDCDisplays !== undefined) {
      shouldRefreshMonitors = true
    }

    if (app.isReady() && newSettings.preferredDDCCIMethod) {
      monitorsThread.send({
        type: "flushvcp"
      })
      setTimeout(() => {
        refreshMonitors(true)
      }, 500)
    }

    if (settings.udpEnabled === true) {
      if (!udp.server) udp.start(settings.udpPort);
    } else if (settings.udpEnabled === false) {
      if (udp.server) udp.stop();
    }

    if (newSettings.logging !== undefined) {
      logger.setLoggingEnabled(settings.logging)
    }

    if (newSettings.order !== undefined) {
      doRestartPanel = true
    }

    if (newSettings.detectIdleTimeEnabled === true || newSettings.detectIdleTimeEnabled === false) {
      rebuildTray = true
    }

    if (newSettings.windowsStyle !== undefined) {
      if (newSettings.windowsStyle === "win11") {
        settings.isWin11 = true
      } else if (newSettings.windowsStyle === "win10") {
        settings.isWin11 = false
      } else {
        settings.isWin11 = isReallyWin11
      }
      newSettings.useAcrylic = settings.useAcrylic
      sendToAllWindows('theme-settings', lastTheme)
      updateSettingsWindowMaterial()
      doRestartPanel = true
    }

    if (newSettings.useAcrylic !== undefined) {
      lastTheme["UseAcrylic"] = newSettings.useAcrylic
      sendToAllWindows('theme-settings', lastTheme)
      if(newSettings.useAcrylic) {
        currentWallpaperTime = false
        sendMicaWallpaper()
      }
      updateSettingsWindowMaterial()
      doRestartPanel = true
    }

    if (newSettings.icon !== undefined) {
      if (tray) {
        tray.setImage(getTrayIconPath())
      }
    }

    if (newSettings.checkForUpdates !== undefined) {
      if (newSettings.checkForUpdates === false) {
        latestVersion = false
        sendToAllWindows('latest-version', latestVersion);
      } else {
        lastCheck = false
      }
    }

    if (newSettings.isDev === true || newSettings.isDev === false) {
      rebuildTray = true
    }

    if (newSettings.useSoftwareBrightnessFallback !== undefined) {
      shouldRefreshMonitors = true
    }

    // Detection method overrides only apply to the next scan
    if (newSettings.disableWMI !== undefined || newSettings.disableWMIC !== undefined
      || newSettings.disableWin32 !== undefined || newSettings.disableAppleStudio !== undefined) {
      shouldRefreshMonitors = true
    }

    if (newSettings.gammaAsMainSliderDisplays !== undefined
      || newSettings.extendMinimumDisplays !== undefined) {
      restoreUnusedGammaRamps(lastGammaOptIns)
      extendedMinimumPinned.clear() // The next slider move writes hardware again
      shouldRefreshMonitors = true
    } else if (newSettings.extendMinimumBreakpoints !== undefined) {
      // Only the slider mapping changed, so reading brightness is enough to
      // remap the slider. The displays themselves don't need a rescan.
      shouldReadBrightness = true
    }
    lastGammaOptIns = getGammaOptIns()

    if (settings.profiles) {
      rebuildTray = true
      if(settings.profiles?.length > 0) {
        if(!focusTrackingID) startFocusTracking();
      } else if(focusTrackingID) {
        stopFocusTracking()
      }
    }

    if (newSettings.branch) {
      lastCheck = false
      settings.dismissedUpdate = false
      checkForUpdates()
    }
    if (newSettings.lightSensor) {
      lightSensor.changeSettings(newSettings.lightSensor);
    }

    if (settings.analytics) {
      pingAnalytics()
      if (analyticsInterval) {
        clearInterval(analyticsInterval)
      }
      analyticsInterval = setInterval(pingAnalytics, analyticsFrequency)
    } else {
      analytics = false
      if (analyticsInterval) {
        clearInterval(analyticsInterval)
      }
    }

    if (rebuildTray) {
      setTrayMenu()
    }

    if (mainWindow && doRestartPanel) {
      restartPanel()
    }

  } catch (e) {
    console.log("Couldn't process settings!", e)
  }

  if(monitorsThreadReady) {
    monitorsThread.send({
      type: "settings",
      settings: settings
    })
    monitorsThread.send({
      type: "ddcBrightnessVCPs",
      ddcBrightnessVCPs: getDDCBrightnessVCPs()
    })
  }

  if (sendUpdate) sendToAllWindows('settings-updated', settings);
  if (shouldRefreshMonitors) {
    refreshMonitors(true, true)
  } else if (shouldReadBrightness) {
    refreshMonitors(false, true)
  }
}

// Per-display opt-in: the primary slider drives the display's gamma ramp
// instead of the brightness control that was detected for it.
function usesGammaSlider(monitor) {
  if (!settings.gammaAsMainSliderDisplays?.[monitor?.key]) return false
  if (!canUseGammaRamp(monitor)) return false
  return (monitor?.gammaBrightness >= 0)
}

// The gamma slider spans the ramp's usable range. It's mapped here, after the
// display's own normalization, so the user's min/max and calibration still apply.
function sliderLevelToGammaLevel(level) {
  return Math.round(minMax(GAMMA_BRIGHTNESS_MIN + (level * (100 - GAMMA_BRIGHTNESS_MIN) / 100), GAMMA_BRIGHTNESS_MIN, 100))
}

function gammaLevelToSliderLevel(gammaLevel) {
  return minMax((gammaLevel - GAMMA_BRIGHTNESS_MIN) * 100 / (100 - GAMMA_BRIGHTNESS_MIN), 0, 100)
}

// Windows ignores gamma ramps while HDR is on, and writing one fails its
// read-back check (with retries) every time. The display's other controls,
// such as the SDR slider, stay in charge until HDR is turned off.
function canUseGammaRamp(monitor) {
  return (monitor?.hdr !== "active")
}

// Per-display opt-in: the bottom of the slider range keeps hardware brightness
// at its minimum and dims further with the gamma ramp.
function usesExtendedMinimum(monitor) {
  if (!settings.extendMinimumDisplays?.[monitor?.key]) return false
  if (!canUseGammaRamp(monitor)) return false
  if (usesGammaSlider(monitor)) return false // Gamma is already the primary control
  if (!(monitor?.gammaBrightness >= 0)) return false
  return (monitor?.type === "ddcci" || monitor?.type === "wmi" || monitor?.type === "studio-display")
}

// Where the slider hands off from the gamma ramp to hardware brightness
function getExtendedMinimumBreakpoint(monitor) {
  const breakpoint = parseInt(settings.extendMinimumBreakpoints?.[monitor?.key])
  if (!(breakpoint > 0) || breakpoint > EXTENDED_MINIMUM_BREAKPOINT_MAX) return EXTENDED_MINIMUM_BREAKPOINT_DEFAULT
  return breakpoint
}

// Displays whose hardware we pinned at its floor for the extended range
const extendedMinimumPinned = new Set()

// Some panels read back a little above 0 at their floor (quantized WMI levels,
// DDC/CI monitors that clamp to 1, calibration that doesn't map the raw floor
// to 0). Readings this close count as the floor while it's ours: we pinned it,
// or the ramp is dimmed (which only happens with hardware at its floor).
function isAtExtendedMinimumFloor(monitor, hardwareLevel) {
  if (hardwareLevel <= 0) return true
  if (!(hardwareLevel <= EXTENDED_MINIMUM_FLOOR_TOLERANCE)) return false
  return (extendedMinimumPinned.has(monitor.id) || monitor.gammaBrightness < 100)
}

// Slider space value for a display using the extended range
function getExtendedMinimumLevel(monitor, hardwareLevel = 0) {
  const breakpoint = getExtendedMinimumBreakpoint(monitor)
  const atFloor = isAtExtendedMinimumFloor(monitor, hardwareLevel)

  // The ramp is only meaningful while hardware sits at its floor. Anything else
  // means another app (or a display event) changed it, so report the hardware.
  if (monitor.gammaBrightness < 100 && atFloor) {
    return Math.round((monitor.gammaBrightness - GAMMA_BRIGHTNESS_MIN) * breakpoint / (100 - GAMMA_BRIGHTNESS_MIN))
  }
  return Math.round(breakpoint + ((atFloor ? 0 : hardwareLevel) * (100 - breakpoint) / 100))
}

// Hardware left its floor while the ramp was dimmed (brightness keys, Quick
// Settings, another app). The ramp only belongs below the breakpoint, so drop
// it instead of leaving the display dimmer than its slider says.
function releaseExtendedMinimumRamp(monitor, hardwareLevel) {
  if (!usesExtendedMinimum(monitor) || isAtExtendedMinimumFloor(monitor, hardwareLevel)) return false
  extendedMinimumPinned.delete(monitor.id)
  return setTrackedGammaLevel(monitor, 100)
}

// Set the ramp and track the level. Writes are coalesced, so transitions
// can't outrun SetDeviceGammaRamp.
function setTrackedGammaLevel(monitor, level) {
  const gammaLevel = Math.round(minMax(level, GAMMA_BRIGHTNESS_MIN, 100))
  if (monitor.gammaBrightness === gammaLevel) return false

  monitor.gammaBrightness = gammaLevel
  setGammaBrightnessThrottle(monitor.id, gammaLevel)
  return true
}

// Does this display's brightness depend on its gamma ramp?
function usesGammaRamp(monitor) {
  return (usesExtendedMinimum(monitor) || usesGammaSlider(monitor) || monitor?.type === "software")
}

// Windows resets gamma ramps on most display events (monitor connect/disconnect,
// resolution changes), so a display can come back brighter than it was left at.
// Only an exact return to the default ramp reads as a reset -- any other value
// means another application has taken over the ramp, so we leave it alone.
function restoreGammaAfterReset(monitor, previous) {
  if (!(previous?.gammaBrightness >= 0) || previous.gammaBrightness >= 100) return false
  if (!(monitor?.gammaBrightness >= 100) || !usesGammaRamp(monitor)) return false

  console.log(`\x1b[36mGamma ramp was reset for ${monitor.id}. Restoring ${previous.gammaBrightness}.\x1b[0m`)
  monitor.gammaBrightness = previous.gammaBrightness

  // Displays driven entirely by gamma report it as their brightness
  if (monitor.type === "software") {
    monitor.brightness = previous.gammaBrightness
    monitor.brightnessRaw = previous.gammaBrightness
  }

  setGammaBrightnessThrottle(monitor.id, previous.gammaBrightness)
  return true
}

// Write the ramp out again without checking the tracked value first. Used when
// restoring displays after an event that may have cleared it behind our back.
function reapplyGammaRamps() {
  for (const key in monitors) {
    const monitor = monitors[key]
    if (!(monitor?.gammaBrightness >= 0) || monitor.gammaBrightness >= 100) continue
    if (!usesGammaRamp(monitor)) continue

    setGammaBrightnessThrottle(monitor.id, monitor.gammaBrightness)
  }
}

// Gamma opt-ins as of the last processed settings, so the next change can tell
// which displays just lost theirs.
let lastGammaOptIns = false

function getGammaOptIns() {
  return {
    gammaAsMainSliderDisplays: Object.assign({}, settings.gammaAsMainSliderDisplays),
    extendMinimumDisplays: Object.assign({}, settings.extendMinimumDisplays)
  }
}

function hasGammaOptIn(monitor, optIns = settings) {
  return !!(optIns?.gammaAsMainSliderDisplays?.[monitor?.key] || optIns?.extendMinimumDisplays?.[monitor?.key])
}

// Undo our software dimming on displays that just lost their gamma opt-in. A
// dimmed ramp on any other display isn't ours to reset (the fallback,
// calibration, f.lux), so it's left alone.
function restoreUnusedGammaRamps(previousOptIns) {
  for (const key in monitors) {
    const monitor = monitors[key]
    if (!hasGammaOptIn(monitor, previousOptIns) || hasGammaOptIn(monitor)) continue
    if (usesGammaRamp(monitor)) continue // Still dimmed by the software fallback
    if (!canUseGammaRamp(monitor)) continue
    if (!(monitor?.gammaBrightness >= 0) || monitor.gammaBrightness >= 100) continue
    setTrackedGammaLevel(monitor, 100)
  }
}

// Gamma dimming outlives the app, and unlike hardware brightness, there's no
// way to undo it without the app. So the ramps we dimmed are handed back on quit.
function restoreGammaRampsOnQuit() {
  try {
    // Stop the worker first, so a queued ramp write can't land after the restore
    if (gammaBrightnessTimeout) clearTimeout(gammaBrightnessTimeout)
    gammaBrightnessQueue = {}
    if (monitorsThreadReal?.exitCode === null) monitorsThreadReal.kill()

    const restored = new Set()
    for (const monitor of Object.values(monitors)) {
      if (!usesGammaRamp(monitor) || !(monitor?.gammaBrightness < 100)) continue
      const path = monitor.softwarePath || monitor.path
      if (typeof path !== "string" || path.length === 0 || restored.has(path)) continue
      restored.add(path) // Displays can share a ramp
      console.log(`Restoring gamma ramp for ${monitor.id}: ${DisplayBrightness.setBrightness(path, 100) ? "ok" : "failed"}`)
    }
  } catch (e) {
    console.log("Couldn't restore gamma ramps on quit:", e)
  }
}

// Check if given display should be skipped during brightness update
const displaysMayBeIdleBlocks = []

function blockBadDisplays(tag = "") {
  const blockUUID = uuid()
  displaysMayBeIdleBlocks.push(blockUUID)
  const release = () => {
    const found = displaysMayBeIdleBlocks.indexOf(blockUUID)
    if(found >= 0) {
      displaysMayBeIdleBlocks.splice(found, 1)
      console.log(`\x1b[36mReleased block: ${blockUUID} ${tag} [${displaysMayBeIdleBlocks.length} left]\x1b[0m`)
      return true
    }
    console.log(`\x1b[36mFailed to release block: ${blockUUID} ${tag}\x1b[0m`)
    return false
  }
  console.log(`\x1b[36mStarted block: ${blockUUID} ${tag}\x1b[0m`)
  return {
    uuid: blockUUID,
    release: async () => {
      await Utils.wait(800)
      return release()
    }
  }
}

function shouldSkipDisplay(monitorOrHwid1, skipEventCheck = false) {
  if(!displaysMayBeIdleBlocks.length && !skipEventCheck) return false;

  const hwid1 = (typeof monitorOrHwid1 === "string" ? monitorOrHwid1 : monitorOrHwid1?.hwid?.[1])
  let rules = []
  rules = rules.concat(monitorRules.skipReapply)
  try {
    rules = rules.concat(settings.userSkipReapply)
  } catch(e) {
    console.log("Error merging userSkipReapply:", e)
  }
  const inRules = rules.includes(hwid1)
  return inRules
}

// Save all known displays to disk for future use
async function updateKnownDisplays(force = false, immediate = false) {

  // Skip when idle or during soft display sleep
  if (!force && (isUserIdle || softDisplaySleepActive)) return false;

  const doFunc = () => {
    if (!force && (isUserIdle || softDisplaySleepActive)) return false;
    try {
      // Get from file
      let known = getKnownDisplays(true)

      // Save to memory
      lastKnownDisplays = known

      // Write back to file
      fs.writeFileSync(knownDisplaysPath, JSON.stringify(known))
      console.log(`\x1b[36mSaved known displays!\x1b[0m`)
    } catch (e) {
      console.error("Couldn't update known displays file.")
    }
  }

  // Reset timeout
  if (updateKnownDisplaysTimeout) clearTimeout(updateKnownDisplaysTimeout);

  if (immediate) {
    doFunc()
  } else {
    // Wait a moment
    updateKnownDisplaysTimeout = setTimeout(doFunc, 3000)
  }

}

// Get known displays from file, along with current displays
function getKnownDisplays(useCurrentMonitors) {
  let known
  if (!lastKnownDisplays) {
    try {
      // Load known displays DB
      known = fs.readFileSync(knownDisplaysPath)
      known = JSON.parse(known)
      lastKnownDisplays = known
    } catch (e) {
      known = {}
    }
  } else {
    known = lastKnownDisplays
  }

  // Merge with existing displays
  if (useCurrentMonitors) {
    known = Object.assign(known, JSON.parse(JSON.stringify(monitors)))
  }

  return known
}

// Look up all known displays and re-apply last brightness
function setKnownBrightness(useCurrentMonitors = false, useTransition = false, transitionSpeed = 1) {

  console.log(`\x1b[36mSetting brightness for known displays\x1b[0m`, useCurrentMonitors, useTransition, transitionSpeed)

  const known = getKnownDisplays(useCurrentMonitors)
  applyProfile(known, useTransition, transitionSpeed)

  // Brightness alone won't restore a ramp that an event cleared, since the
  // tracked level still matches what we last set.
  reapplyGammaRamps()
}

function applyProfile(profile = {}, useTransition = false, transitionSpeed = 1, skipBadDisplays = false) {

  applyOrder(profile)
  applyRemaps(profile)

  if (useTransition) {
    // If using smooth transition
    let transitionMonitors = []
    for (const hwid in profile) {
      try {
        const monitor = profile[hwid]
        if(shouldSkipDisplay(monitor)) continue;
        transitionMonitors[monitor.id] = monitor.brightness
      } catch (e) { console.log("Couldn't set brightness for known display!") }
    }
    transitionBrightness(50, transitionMonitors, transitionSpeed)
  } else {
    // If not using a transition
    for (const hwid in profile) {
      try {
        const monitor = profile[hwid]
        if(shouldSkipDisplay(monitor)) continue;

        // Apply brightness to valid display types
        if (monitor.type == "wmi" || monitor.type == "studio-display" || monitor.type == "software" || (monitor.type == "ddcci" && monitor.brightnessType) || usesGammaSlider(monitor)) {
          // Replace DDC/CI brightness with SDR
          if(settings.sdrAsMainSliderDisplays?.[monitor.key] && monitor.hdr === "active") {
            monitor.brightness = monitor.sdrLevel
          }
          updateBrightness(monitor.id, monitor.brightness)
        }
      } catch (e) { console.log("Couldn't set brightness for known display!") }
    }
  }
  
  sendToAllWindows('monitors-updated', monitors);
}


function applyHotkeys(monitorList = monitors) {
  try {
    syncNativeBrightnessKeys()
    globalShortcut.unregisterAll()
    const claimedNativeAccelerators = new Set()
    if (settings.hotkeys !== undefined && settings.hotkeys?.length) {
      for (const hotkey of settings.hotkeys) {
        hotkey.active = false
        try {
          // Only apply if found/valid
          if (hotkey.accelerator) {
            if(Object.values(nativeBrightnessAccelerators).includes(hotkey.accelerator)) {
              hotkey.active = nativeBrightnessKeysRegistered && !claimedNativeAccelerators.has(hotkey.accelerator)
              claimedNativeAccelerators.add(hotkey.accelerator)
            } else {
              hotkey.active = globalShortcut.register(hotkey.accelerator, () => {
                doHotkey(hotkey)
              })
            }
          }
        } catch (e) {
          // Couldn't register hotkey
        }
  
      }
    }
  } catch(e) {
    console.log("Couldn't apply hotkeys:", e)
  }
  sendToAllWindows('settings-updated', settings)
}

let hotkeyOverlayTimeout
let hotkeyThrottle = []
let doingHotkey = false
const hotkeyCycleIndexes = []
let lgtvPowerIsOff = false
let prePowerOffLGTVBacklight = null
let lastKnownLGTVBrightness = {}
let pendingLGTVBacklight = {}
let lgtvBacklightDebounceTimer = null
let lgtvBacklightWriteInFlight = false
let lastLGTVEagerRead = 0

function isLGTVMonitor(monitor) {
  return isLGTVMonitorName(monitor?.name)
}

function getConnectedLGTVCount() {
  return Object.values(monitors || {}).filter((monitor) => isLGTVMonitor(monitor)).length
}

function getLGTVDeviceKeyForMonitor(targetMonitor, monitorsMap = monitors) {
  const lgtvList = Object.values(monitorsMap || {}).filter((monitor) => isLGTVMonitor(monitor))
  const idx = lgtvList.indexOf(targetMonitor)
  return `Device${(idx >= 0 ? idx : 0) + 1}`
}

function syncLGTVMonitorBrightness(targetMonitors = monitors) {
  let changed = false
  const lgtvList = Object.values(targetMonitors || {}).filter((monitor) => isLGTVMonitor(monitor))
  lgtvList.forEach((monitor, idx) => {
    const deviceKey = `Device${idx + 1}`
    const raw = lastKnownLGTVBrightness?.[deviceKey]
    if (raw === undefined || raw === null || !Number.isFinite(Number(raw))) return
    const clamped = minMax(Math.round(Number(raw)))
    if (monitor.brightness !== clamped || monitor.brightnessRaw !== clamped || monitor.lgtvSynced !== true) {
      monitor.brightness = clamped
      monitor.brightnessRaw = clamped
      monitor.brightnessMax = 100
      monitor.lgtvSynced = true
      changed = true
    }
  })
  return changed
}

function sendLGTVBrightnessUpdate(options = {}) {
  try {
    const changed = syncLGTVMonitorBrightness(monitors)
    setTrayPercent()
    if (changed && !options.skipPanelBroadcast) {
      sendToAllWindows('monitors-updated', monitors)
      notifySettingsMonitorsUpdated()
    }
    if (settingsWindow && !settingsWindow.isDestroyed() && Object.keys(lastKnownLGTVBrightness).length > 0) {
      settingsWindow.webContents.send('lgtv-brightness', {
        brightness: { ...lastKnownLGTVBrightness },
        error: false
      })
    }
  } catch (e) {
    console.error("Couldn't send LG TV brightness update to Settings:", e)
  }
}

async function flushPendingLGTVBacklight() {
  if (lgtvBacklightWriteInFlight) return
  lgtvBacklightWriteInFlight = true
  try {
    while (Object.keys(pendingLGTVBacklight).length > 0) {
      const batch = pendingLGTVBacklight
      pendingLGTVBacklight = {}
      for (const [device, level] of Object.entries(batch)) {
        try {
          await runLGTVCommand(["-backlight", String(minMax(level)), device], { skipStateBroadcast: true })
        } catch {}
      }
    }
  } finally {
    lgtvBacklightWriteInFlight = false
  }
}

function scheduleLGTVBacklightWrite(targetMap = {}) {
  Object.assign(pendingLGTVBacklight, targetMap)
  if (lgtvBacklightDebounceTimer) clearTimeout(lgtvBacklightDebounceTimer)
  lgtvBacklightDebounceTimer = setTimeout(() => {
    lgtvBacklightDebounceTimer = null
    flushPendingLGTVBacklight()
  }, 120)
}

function runLGTVCommand(args, options = {}) {
  if (Array.isArray(args) && String(args[0] || "").toLowerCase() === "-backlight" && !options.skipStateBroadcast) {
    if (lgtvBacklightDebounceTimer) {
      clearTimeout(lgtvBacklightDebounceTimer)
      lgtvBacklightDebounceTimer = null
    }
    pendingLGTVBacklight = {}
    lastKnownLGTVBrightness = updateLGTVBrightnessMap(
      lastKnownLGTVBrightness,
      args[1],
      args[2],
      getConnectedLGTVCount()
    )
    sendLGTVBrightnessUpdate()
  }
  return new Promise((resolve, reject) => {
    const cliPath = settings.lgtvCliPath || DEFAULT_LGTV_CLI_PATH
    const timeout = options.timeout ?? getLGTVCommandTimeout(args)
    execFile(cliPath, args, { timeout, windowsHide: true }, (error, stdout, stderr) => {
      if (error) {
        console.error(`LGTVcli command failed (${args.join(" ")}) using "${cliPath}":`, error)
        reject(error)
        return
      }
      if (stderr?.trim()) console.error(`LGTVcli reported an error (${args.join(" ")}):`, stderr.trim())
      if (stdout?.trim() && options.logOutput !== false) console.log(`LGTVcli (${args.join(" ")}):`, stdout.trim())
      resolve(stdout)
    })
  })
}

function sendLGTVCommand(...args) {
  return runLGTVCommand(args)
}

async function readLGTVBacklight(options = {}) {
  const stdout = await runLGTVCommand(getLGTVBacklightQueryArgs(), { ...options, logOutput: false })
  const parsed = parseLGTVBacklightResponse(stdout)
  if (parsed.parseError) {
    console.error("Couldn't parse LGTVcli backlight response:", parsed.parseError, stdout)
  } else if (parsed.hasValues) {
    lastKnownLGTVBrightness = { ...lastKnownLGTVBrightness, ...parsed.brightness }
    if (syncLGTVMonitorBrightness(monitors)) {
      sendToAllWindows('monitors-updated', monitors)
      notifySettingsMonitorsUpdated()
    }
    setTrayPercent()
  }
  return parsed
}

async function doHotkey(hotkey, options = {}) {
  const now = Date.now()
  if (!doingHotkey && (hotkeyThrottle[hotkey.id] === undefined || now > hotkeyThrottle[hotkey.id] + 100)) {

    if (!hotkey.actions?.length) return false;

    hotkeyThrottle[hotkey.id] = now
    let showOverlay = false
    doingHotkey = true
    setRecentlyInteracted(true)

    // First let's figure out where we're at in the cycle, if applicable

    let hasCheckedFirstCycleAction = false

    for (const action of hotkey.actions) {
      try {

        // Read current brightness first if that hasn't happened recently
        if (action.type !== "refresh" && lastRefreshMonitors < Date.now() - 10000) {
          await refreshKnownBrightness()
        }

        if (action.type === "off") {
          showOverlay = false
          if (softDisplaySleepActive || sleepTimeout) {
            await wakeSoftDisplaySleep()
          } else if (action.allMonitors ?? true) {
            sleepDisplays(settings.sleepAction, 500)
          } else {
            const targetMonitorIds = new Set()
            for (const monitor of Object.values(monitors || {})) {
              if (isHotkeyMonitorTargeted({ monitor, action })) {
                targetMonitorIds.add(monitor.id)
              }
            }
            if (targetMonitorIds.size > 0) {
              sleepDisplays(settings.sleepAction, 500, { targetMonitorIds })
            }
          }
        } else {
          if (softDisplaySleepActive) {
            await wakeSoftDisplaySleep({ skipBrightnessRestore: (action.type === "set" || action.type === "cycle") && action.target === "brightness" })
          }
        }
        if (action.type === "refresh") {
          showOverlay = false
          await refreshMonitors(true, true)
        } else if (action.type === "set" || action.type === "offset" || action.type === "cycle") {

          if (action.target === "brightness" && (action.type === "offset" || action.type === "cycle") && hasConnectedLGTV()) {
            const needsInitialLGTVRead = Object.values(monitors || {}).some((monitor) => {
              if (!isLGTVMonitor(monitor)) return false
              if (!isHotkeyMonitorTargeted({
                monitor,
                action,
                linkedLevelsActive: settings.linkedLevelsActive,
                hotkeysBreakLinkedLevels: settings.hotkeysBreakLinkedLevels
              })) return false
              const deviceKey = getLGTVDeviceKeyForMonitor(monitor, monitors)
              return !Number.isFinite(Number(lastKnownLGTVBrightness?.[deviceKey])) && !monitor.lgtvSynced
            })
            if (needsInitialLGTVRead) {
              try {
                await readLGTVBacklight({ timeout: 3000 })
              } catch {}
            }
          }

          // Build list of all applicable monitors
          const hotkeyMonitors = []

          // Determine applicable monitors and new values
          for (const monitor of Object.values(monitors)) {
            if (action.target === "brightness" && monitor.type === "none" && !usesGammaSlider(monitor) && !isLGTVMonitor(monitor)) {
              continue
            }

            let applicable = isHotkeyMonitorTargeted({
              monitor,
              action,
              linkedLevelsActive: settings.linkedLevelsActive,
              hotkeysBreakLinkedLevels: settings.hotkeysBreakLinkedLevels
            })

            if(options.skipInternalBrightnessOffset && action.type === "offset" && action.target === "brightness" && monitor.type === "wmi") {
              applicable = false
            }

            if (applicable) {
              // Determine new value
              newValue = 0

              const getMonitorCurrentBrightness = () => {
                if (isLGTVMonitor(monitor)) {
                  const deviceKey = getLGTVDeviceKeyForMonitor(monitor, monitors)
                  const known = lastKnownLGTVBrightness?.[deviceKey]
                  if (known !== undefined && known !== null && Number.isFinite(Number(known))) {
                    return Number(known)
                  }
                  return Number.isFinite(Number(monitor.brightness)) ? Number(monitor.brightness) : 100
                }
                return monitor.brightness
              }

              if (action.type === "offset") {
                let currentValue = 0
                if (action.target === "brightness") {
                  currentValue = getMonitorCurrentBrightness()
                } else if (action.target === "sdr") {
                  currentValue = monitor.sdrLevel ?? 0
                } else if (action.target === "contrast") {
                  currentValue = await getVCP(monitor, parseInt("0x12"))
                } else if (action.target === "volume") {
                  currentValue = await getVCP(monitor, parseInt("0x62"))
                } else if (action.target === "powerState") {
                  currentValue = await getVCP(monitor, parseInt("0xD6"))
                } else {
                  // Get VCP
                  currentValue = await getVCP(monitor, parseInt(action.target))
                }
                newValue = currentValue + parseInt(action.value);
              } else if (action.type === "cycle") {
                // Nothing to cycle through. Returning here would leave doingHotkey
                // set, which blocks every hotkey until restart.
                if (!action.values?.length) continue;
                if (!hotkeyCycleIndexes[hotkey.id]) {
                  hotkeyCycleIndexes[hotkey.id] = 0
                }

                let currentCycleValue = 0
                if (action.target === "brightness") {
                  currentCycleValue = getMonitorCurrentBrightness()
                } else if (action.target === "sdr") {
                  currentCycleValue = monitor.sdrLevel ?? 0
                } else if (action.target === "contrast") {
                  currentCycleValue = await getVCP(monitor, parseInt("0x12"))
                } else if (action.target === "volume") {
                  currentCycleValue = await getVCP(monitor, parseInt("0x62"))
                } else if (action.target === "powerState") {
                  currentCycleValue = await getVCP(monitor, parseInt("0xD6"))
                } else {
                  // Get VCP
                  currentCycleValue = await getVCP(monitor, parseInt(action.target))
                }

                // Update cycle if it's the first "cycle" action
                if (!hasCheckedFirstCycleAction) {
                  hasCheckedFirstCycleAction = true
                  // If current value is same as measured, move onto next value. Else reset.
                  if (true || currentCycleValue == parseInt(action.values[hotkeyCycleIndexes[hotkey.id]])) {

                    if (hotkeyCycleIndexes[hotkey.id] >= action.values.length - 1) {
                      // End of list, reset
                      hotkeyCycleIndexes[hotkey.id] = 0
                    } else {
                      // Next value
                      hotkeyCycleIndexes[hotkey.id]++
                    }
                  } else {
                    // Reset
                    hotkeyCycleIndexes[hotkey.id] = 0
                  }
                }

                newValue = action.values[hotkeyCycleIndexes[hotkey.id]];
              } else if (action.type === "set") {
                newValue = parseInt(action.value);
              }

              hotkeyMonitors.push({
                monitor,
                value: newValue
              })
            }

          }

          // Apply change
          if (hotkeyMonitors?.length) {
            for (const hotkeyMonitor of hotkeyMonitors) {
              const { monitor, value } = hotkeyMonitor
              if (action.target === "brightness") {
                const normalizedAdjust = minMax(Math.round(Number(value)))
                if (isLGTVMonitor(monitor)) {
                  const deviceKey = getLGTVDeviceKeyForMonitor(monitor, monitors)
                  monitors[monitor.key].brightness = normalizedAdjust
                  monitors[monitor.key].brightnessRaw = normalizedAdjust
                  monitors[monitor.key].brightnessMax = 100
                  monitors[monitor.key].lgtvSynced = true
                  lastKnownLGTVBrightness = updateLGTVBrightnessMap(
                    lastKnownLGTVBrightness,
                    normalizedAdjust,
                    deviceKey,
                    getConnectedLGTVCount()
                  )
                  sendToAllWindows('monitors-updated', monitors)
                  sendLGTVBrightnessUpdate({ skipPanelBroadcast: true })
                  updateKnownDisplays()
                  notifySettingsMonitorsUpdated()
                  scheduleLGTVBacklightWrite({ [deviceKey]: normalizedAdjust })
                } else {
                  monitors[monitor.key].brightness = normalizedAdjust
                  sendToAllWindows('monitors-updated', monitors);
                  updateBrightnessThrottle(monitor.id, monitors[monitor.key].brightness, true, false)
                  pauseMonitorUpdates() // Stop incoming updates for a moment to prevent judder
                }

                // Break linked levels
                if (settings.hotkeysBreakLinkedLevels && settings.linkedLevelsActive) {
                  console.log("Breaking linked levels due to hotkey.")
                  writeSettings({ linkedLevelsActive: false })
                }
                showOverlay = true
              } else if(action.target === "sdr") {
                updateBrightnessThrottle(monitor.id, parseInt(value), false, true, "sdr")
              } else {
                let vcpCode = action.target
                if (action.target === "contrast") {
                  vcpCode = "0x12"
                } else if (action.target === "volume") {
                  vcpCode = "0x62"
                } else if (action.target === "powerState") {
                  vcpCode = "0xD2"
                }
                updateBrightnessThrottle(monitor.id, parseInt(value), false, true, parseInt(vcpCode))
                sendToAllWindows('monitors-updated', monitors);
              }
            }
          }
        }


        // Show brightness overlay, if applicable
        // If panel isn't open, use the overlay
        if (showOverlay && panelState !== "visible") {
          hotkeyOverlayStart(undefined, true)
        }

      } catch (e) {
        console.log("HOTKEY ERROR:", e)
      }
    }

    doingHotkey = false
  }
}

let lastOverlayMonitorKey = undefined
let lastOverlayDisplayId = undefined

function getOverlayTargetAndBounds() {
  let targetDisplay = null
  try {
    targetDisplay = screen.getDisplayNearestPoint(screen.getCursorScreenPoint())
  } catch {}
  if (!targetDisplay) {
    targetDisplay = screen.getPrimaryDisplay()
  }

  let physRect = targetDisplay?.bounds || null
  try {
    if (targetDisplay?.bounds && typeof screen.dipToScreenRect === "function") {
      physRect = screen.dipToScreenRect(null, targetDisplay.bounds)
    }
  } catch {}

  const overlayMonitorKey = findOverlayMonitorKey({
    monitors,
    physicalRect: physRect,
    hideDisplays: settings?.hideDisplays,
    usesGammaSliderFn: usesGammaSlider
  })

  let monitorCount = 0
  if (overlayMonitorKey) {
    monitorCount = 1
  } else {
    Object.values(monitors).forEach((monitor) => {
      if ((isLGTVMonitor(monitor) || monitor.type === "ddcci" || monitor.type === "studio-display" || monitor.type === "wmi" || monitor.type === "software" || usesGammaSlider(monitor)) && (settings?.hideDisplays?.[monitor.key] !== true)) {
        monitorCount++
      }
    })
    if (monitorCount && settings.linkedLevelsActive) {
      monitorCount = 1
    }
  }
  if (monitorCount < 1) monitorCount = 1

  const workArea = targetDisplay?.workArea || { x: 0, y: 0, width: 1920, height: 1080 }
  const dispBounds = targetDisplay?.bounds || workArea

  let bounds
  if (settings?.isWin11) {
    const panelHeight = 14 + 36 + (28 * monitorCount)
    const panelWidth = 216

    // Only add gap if the taskbar is actually hidden (not taking up space).
    // This handles per-monitor auto-hide mods (e.g., Windhawk) where the global
    // auto-hide registry setting doesn't reflect the actual state on each monitor.
    const taskbarActuallyHidden = dispBounds.height === workArea.height

    let gap = 0
    if (taskbarActuallyHidden && detectedTaskbarHide) {
      gap = detectedTaskbarHeight
    }
    if (typeof settings.overrideTaskbarGap === "number") {
      gap = settings.overrideTaskbarGap
    }

    bounds = {
      width: panelWidth,
      height: panelHeight,
      x: parseInt(workArea.x + (workArea.width - panelWidth) / 2),
      y: parseInt(workArea.y + workArea.height - panelHeight - gap)
    }
  } else {
    // Win10 style
    const panelOffset = 40
    bounds = {
      width: 26 + (40 * monitorCount),
      height: 138,
      x: workArea.x + panelOffset + 10 + (panelSize.taskbar.position === "LEFT" ? panelSize.taskbar.gap : 0),
      y: workArea.y + panelOffset + 20
    }
  }

  return {
    targetDisplay,
    overlayMonitorKey,
    monitorCount,
    bounds
  }
}

function hotkeyOverlayStart(timeout = 3000, force = true) {
  if (currentOverlayType() === "disabled") return false;
  if (canReposition) {
    hotkeyOverlayShow()
  } else if (mainWindow) {
    const { targetDisplay, overlayMonitorKey, bounds } = getOverlayTargetAndBounds()
    if (overlayMonitorKey !== lastOverlayMonitorKey || targetDisplay?.id !== lastOverlayDisplayId) {
      lastOverlayMonitorKey = overlayMonitorKey
      lastOverlayDisplayId = targetDisplay?.id
      sendToAllWindows("overlay-monitor", overlayMonitorKey)
      mainWindow.setBounds(bounds)
    }
  }
  // Resume mouse events if disabled
  pauseMouseEvents(false)

  if (hotkeyOverlayTimeout) clearTimeout(hotkeyOverlayTimeout);
  hotkeyOverlayTimeout = setTimeout(() => hotkeyOverlayHide(force), timeout)
}

async function hotkeyOverlayShow() {
  if (currentOverlayType() === "disabled") return false;
  if (!mainWindow) return false;
  if (startHideTimeout) clearTimeout(startHideTimeout);
  startHideTimeout = null;

  const { targetDisplay, overlayMonitorKey, bounds } = getOverlayTargetAndBounds()
  lastOverlayMonitorKey = overlayMonitorKey
  lastOverlayDisplayId = targetDisplay?.id

  mainWindow.showInactive()

  setAlwaysOnTop(true)
  sendToAllWindows("overlay-monitor", overlayMonitorKey)
  sendToAllWindows("display-mode", "overlay")
  panelState = "overlay"

  canReposition = false
  if (settings.useAcrylic) {
    tryVibrancy(mainWindow, { theme: "#26262601", effect: "blur" })
  }
  await toggleTray(true, true)

  mainWindow.setBounds(bounds)

  // Dumb stuff to prevent UI flicker
  setTimeout(() => {
    sendToAllWindows("overlay-monitor", overlayMonitorKey)
    sendToAllWindows("display-mode", "overlay")
    setTimeout(() => {
      mainWindow.setOpacity(1)
    }, 33)
  }, 66)
}

function hotkeyOverlayHide(force = true) {
  if (!mainWindow) {
    hotkeyOverlayStart(333)
    return false
  }

  if (!force && mainWindow && mainWindow.isFocused()) {
    hotkeyOverlayStart(333)
    return false;
  }

  clearTimeout(hotkeyOverlayTimeout)
  setAlwaysOnTop(false)
  canReposition = true
  lastOverlayMonitorKey = undefined
  lastOverlayDisplayId = undefined
  if (!mainWindow.webContents.isDevToolsOpened()) {
    sendToAllWindows("panelBlur")
    showPanel(false)
    sendToAllWindows("overlay-monitor", null)
    sendToAllWindows("display-mode", "normal")
  }
  hotkeyOverlayTimeout = false

  // Pause mouse events if scroll shortcut is not enabled
  pauseMouseEvents(true)

  mainWindow.setSize(0, 0)

  if (!settings.useAcrylic || !settings.useNativeAnimation) {
    tryVibrancy(mainWindow, false)
  }
}

function applyOrder(monitorList = monitors) {
  const orderById = new Map(normalizeMonitorOrder(settings.order).map((id, index) => [id, index]))
  for (let key in monitorList) {
    const monitor = monitorList[key]
    if (orderById.has(monitor.id)) {
      monitor.order = orderById.get(monitor.id)
    }
  }
}

function applyRemaps(monitorList = monitors) {
  for (let key in monitorList) {
    const monitor = monitorList[key]
    applyRemap(monitor)
  }
}

function applyRemap(monitor) {
  if (settings.remaps) {
    for (let remapName in settings.remaps) {
      if (remapName == monitor.name || remapName == monitor.id) {
        let remap = settings.remaps[remapName]
        monitor.min = remap.min
        monitor.max = remap.max
        monitor.calibration = remap.calibration
        // Stop if using new scheme
        if (remapName == monitor.id) return monitor;
      }
    }
  }
  return monitor
}

function minMax(value, min = 0, max = 100) {
  let out = value
  if (value < min) out = min;
  if (value > max) out = max;
  return out;
}

function determineTheme(themeName) {
  theme = themeName.toLowerCase()
  if (theme === "dark" || theme === "light") return theme;
  if (lastTheme && lastTheme.SystemUsesLightTheme) {
    return "light"
  } else {
    return "dark"
  }
}

function enableStartup(appName, appPath) {
    const runKey = reg.openKey(reg.HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Run', reg.Access.ALL_ACCESS);
    reg.setValueSZ(runKey, appName, `"${appPath}"`);
}

function disableStartup(appName) {
    const runKey = reg.openKey(reg.HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Run', reg.Access.ALL_ACCESS);
    reg.deleteValue(runKey, appName);
    
    const approvedKey = reg.openKey(reg.HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run', reg.Access.ALL_ACCESS);
    reg.deleteValue(approvedKey, appName);
}


async function updateStartupOption(openAtLogin) {
  if (!isDev && !isAppX) {
    /*
    app.setLoginItemSettings({
      openAtLogin,
      path: `"${app.getPath('exe')}"`,
    })
    */

    if(openAtLogin) {
      enableStartup('electron.app.Twinkle Tray', app.getPath('exe'))
    } else {
      disableStartup('electron.app.Twinkle Tray')
    }
  }

  // Set autolaunch for AppX
  try {
    if (isAppX) {
      if (openAtLogin) {
        AppStartup.enable()
      } else {
        AppStartup.disable()
      }
    }
  } catch (e) {
    debug.error(e)
  }
}



//
//
//    Localization
//
//



const localization = {
  detected: "en",
  default: {},
  desired: {},
  all: [],
  languages: []
}
let T = new Translate(localization.desired, localization.default)
function getLocalization() {
  // Detect language
  let detected = app.getLocale()

  if (detected === "zh-CN") {
    detected = "zh_Hans"
  } else if (detected === "zh-TW" || detected === "zh-HK" || detected === "zh-MO") {
    detected = "zh-Hant"
  } else if (detected?.split("-")[0] === "pt") {
    detected = app.getLocale()
  } else {
    detected = detected?.split("-")[0]
  }

  // Use detected if user has not selected one
  localization.detected = (settings.language == "system" ? detected : settings.language)

  // Get default localization file
  try {
    const defaultFile = fs.readFileSync(path.join(__dirname, `/localization/en.json`))
    localization.default = JSON.parse(defaultFile)
  } catch (e) {
    console.error("Couldn't read default langauge file!")
  }

  // Get user's local localization file, if available
  localization.desired = {}
  const langPath = path.join(__dirname, `/localization/${localization.detected}.json`)
  if (fs.existsSync(langPath)) {
    try {
      const desiredFile = fs.readFileSync(langPath)
      localization.desired = JSON.parse(desiredFile)
    } catch (e) {
      console.error(`Couldn't read language file: ${localization.detected}.json`)
    }
  }

  T = new Translate(localization.desired, localization.default)
  sendToAllWindows("localization-updated", localization)

  if(monitorsThreadReady) {
    monitorsThread.send({
      type: "localization",
      localization: {
        GENERIC_DISPLAY_SINGLE: T.getString("GENERIC_DISPLAY_SINGLE")
      }
    })
  }

}

async function getAllLanguages() {
  return new Promise((resolve, reject) => {
    fs.readdir(path.join(__dirname, `/localization/`), (err, files) => {
      if (!err) {
        let languages = []
        for (let file of files) {
          try {
            const langText = fs.readFileSync(path.join(__dirname, `/localization/`, file))
            const langName = JSON.parse(langText)["LANGUAGE"]

            if (!langName || langName.length === 0) {
              throw ("Invalid language.")
            }

            languages.push({
              id: file.split(".")[0],
              name: langName
            })
          } catch (e) {
            console.error(`Error reading language from ${file}`)
          }
        }
        localization.languages = languages
        sendToAllWindows("localization-updated", localization)
        resolve(languages)
      } else {
        reject()
      }
    })
  })
}

ipcMain.on('request-localization', () => { sendToAllWindows("localization-updated", localization) })

function getSettings() {
  processSettings({})
  sendToAllWindows('settings-updated', settings)
}

// Read overrides the way the settings field does: as hex, with or without "0x",
// so a saved "13" is 0x13 rather than 13. Numbers (from monitor-rules.json) are
// used as-is.
function parseBrightnessVCP(value) {
  const code = (typeof value === "string" ? parseInt(value, 16) : value)
  return (Number.isInteger(code) && code >= 0x01 && code <= 0xFF ? code : false)
}

function getDDCBrightnessVCPs() {
  try {
    // Create a new object to avoid mutating knownDDCBrightnessVCPs
    let ids = Object.assign({}, knownDDCBrightnessVCPs, settings.userDDCBrightnessVCPs)
    for (let mon in ids) {
      ids[mon] = parseBrightnessVCP(ids[mon])
      if (ids[mon] === false) delete ids[mon]; // Not a usable code, so no override
    }
    return ids
  } catch (e) {
    console.log("Couldn't generate DDC Brightness IDs!", e)
    return {}
  }
}

function sendToAllWindows(eventName, data) {
  if (mainWindow) {
    mainWindow.webContents.send(eventName, data)
  }
  if (settingsWindow) {
    settingsWindow.webContents.send(eventName, data)
  }
  if (introWindow) {
    introWindow.webContents.send(eventName, data)
  }
}

ipcMain.on('send-settings', (event, data) => {
  console.log("Recieved new settings", data.newSettings)
  if (data.newSettings?.preferredDDCCIMethod === "accurate" && getDDCSafetyStatus()) {
    retryDDCCIValidation(data.newSettings)
    return
  }
  writeSettings(data.newSettings, true, data.sendUpdate)
})

ipcMain.on('select-lgtvcli-path', async () => {
  try {
    const result = await dialog.showOpenDialog(settingsWindow, {
      title: "Select LGTVcli.exe",
      properties: ["openFile"],
      filters: [{ name: "LGTVcli.exe", extensions: ["exe"] }]
    })
    if (!result.canceled && result.filePaths[0]) {
      writeSettings({ lgtvCliPath: result.filePaths[0] })
    }
  } catch (error) {
    console.error("Couldn't select the LGTVcli executable.", error)
  }
})

ipcMain.on('request-ddc-safety-status', event => {
  sendDDCSafetyStatus(event.sender)
})

ipcMain.on('retry-ddc-validation', () => {
  retryDDCCIValidation()
})

ipcMain.on('request-lgtv-brightness', async (event) => {
  try {
    const { brightness, hasValues } = await readLGTVBacklight()
    if (!event.sender.isDestroyed()) {
      event.sender.send('lgtv-brightness', {
        brightness,
        error: !hasValues
      })
    }
  } catch {
    if (!event.sender.isDestroyed()) {
      event.sender.send('lgtv-brightness', { error: true })
    }
  }
})

ipcMain.on('request-settings', (event) => {
  getSettings()
  getThemeRegistry() // Technically, it doesn't belong here, but it's a good place to piggy-back off of
})

ipcMain.on('reset-settings', () => {
  settings = Object.assign({}, defaultSettings)
  console.log("Resetting settings")
  lastKnownDisplays = {}
  fs.writeFileSync(knownDisplaysPath, JSON.stringify(lastKnownDisplays))
  writeSettings({ userClosedIntro: true })
})

ipcMain.on('open-settings-file', () => {
  console.log("Opening settings file in default editor")
  exec(`notepad.exe "${settingsPath}"`)
})

// Get the user's Windows Personalization settings
async function getThemeRegistry() {
  console.log("Function: getThemeRegistry");

  if (lastTheme) sendToAllWindows('theme-settings', lastTheme)

  const themeSettings = {};
  try {
    const key = reg.openKey(reg.HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize', reg.Access.ALL_ACCESS);

    themeSettings.AppsUseLightTheme = reg.getValue(key, null, 'AppsUseLightTheme');
    themeSettings.EnableTransparency = reg.getValue(key, null, 'EnableTransparency');
    themeSettings.SystemUsesLightTheme = reg.getValue(key, null, 'SystemUsesLightTheme');
    themeSettings.ColorPrevalence = reg.getValue(key, null, 'ColorPrevalence');
  } catch (e) {
    console.log("Couldn't access theme registry", e)
  }

  themeSettings.UseAcrylic = settings.useAcrylic
  if (themeSettings.ColorPrevalence) {
    if (settings.theme == "dark" || settings.theme == "light") {
      themeSettings.ColorPrevalence = false
    }
  }

  // Send it off!
  sendToAllWindows('theme-settings', themeSettings)
  lastTheme = themeSettings
  if (tray) {
    tray.setImage(getTrayIconPath())
  }

  // Taskbar position
  // For use only if auto-hide is on
  try {
    const key = reg.openKey(reg.HKCU, 'Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StuckRects3', reg.Access.ALL_ACCESS);

    const Settings = reg.getValue(key, null, 'Settings');
    taskbarPos = Settings[12] * 1
    detectedTaskbarHeight = Settings[20] * 1
    detectedTaskbarHide = (parseInt(Settings[8]) & 1  ? true : false) // 3 = auto-hide

    if (taskbarPos !== null || settings.useTaskbarRegistry) {
      switch (taskbarPos) {
        case 0: detectedTaskbarPos = "LEFT"; break;
        case 1: detectedTaskbarPos = "TOP"; break;
        case 2: detectedTaskbarPos = "RIGHT"; break;
        case 3: detectedTaskbarPos = "BOTTOM"; break;
      }
    }
  } catch (e) {
    console.log("Couldn't access taskbar registry", e)
  }

  return true
}

function getTrayIconPath() {
  const themeDir = (lastTheme && lastTheme.SystemUsesLightTheme ? 'light' : 'dark')
  let icon = "icon";
  if (settings.icon === "mdl2" || settings.icon === "fluent") {
    icon = settings.icon
  }
  return path.join(__dirname, `assets/tray-icons/${themeDir}/${icon}.ico`)
}

function getAccentColors() {
  let detectedAccent = "0078d7"
  const colors = AccentColors.getAccentColors()
  try {
    if (systemPreferences.getAccentColor().length == 8)
      detectedAccent = systemPreferences.getAccentColor().substr(0, 6)
  } catch (e) { console.log("Couldn't get accent color from registry!") }
  const accent = Color("#" + detectedAccent, "hex")
  const matchLumi = (color, level) => {
    let adjusted = color.hsl()
    adjusted.color[2] = (level * 100)
    return adjusted
  }
  let adjustedAccent = accent
  if (accent.hsl().color[2] > 60) adjustedAccent = matchLumi(accent, 0.6);
  if (accent.hsl().color[2] < 40) adjustedAccent = matchLumi(accent, 0.4);

  // Start w/ old format
  let outColors = {
    accent: adjustedAccent.hex(),
    lighter: matchLumi(accent, 0.85).hex(),
    light: matchLumi(accent, 0.52).hex(),
    medium: matchLumi(accent, 0.48).hex(),
    mediumDark: matchLumi(accent, 0.33).desaturate(0.1).hex(),
    dark: matchLumi(accent, 0.275).desaturate(0.1).hex(),
    transparent: matchLumi(accent, 0.275).desaturate(0.1).rgb().string(),
  }

  // Merge in new format
  outColors = Object.assign(outColors, colors)

  return outColors
}

function tryVibrancy(window, value = null) {
  if (!window) return false;
  try {
    if (!settings.useAcrylic || settings.isWin11 || value === false) {
      window.setBackgroundColor("#00000000")
      Acrylic.disableAcrylic(window.getNativeWindowHandle().readInt32LE(0))
      return false
    }
    const color = Color((typeof value === "string" ? value : value.theme))
    Acrylic.setAcrylic(window.getNativeWindowHandle().readInt32LE(0), 1, color.red(), color.green(), color.blue(), parseInt(color.alpha() * 255))
  }
  catch (e) {
    console.log("Couldn't set vibrancy", e)
  }
}


//
//
//    Monitor updates
//
//

let isRefreshing = true
let shouldShowPanel = false
// Greys out the panel's sliders. Only on while the list of sliders may be
// wrong: startup, full refreshes (which display changes start) and the
// capabilities scans that follow them. Quick reads don't lock the sliders.
let slidersLocked = true
const setIsRefreshing = (newValue, lockSliders = false) => {
  isRefreshing = (newValue ? true : false)
  slidersLocked = (isRefreshing && lockSliders)
  sendToAllWindows("sliders-locked", slidersLocked)
}
// The refresh that turned isRefreshing on, so only it turns it off. A refresh
// whose monitor process was stopped times out later, possibly while a newer
// refresh is running. stopMonitorThread clears this.
let activeRefresh = false


refreshMonitorsJob = async (fullRefresh = false, generation = 0) => {
  return await new Promise((resolve, reject) => {
    try {
      const cleanup = () => {
        clearTimeout(timeout)
        monitorsEventEmitter.removeListener("refreshMonitors", listener)
      }
      const listener = data => {
        if (data?.generation !== generation) return
        cleanup()
        resolve(data)
      }
      const timeout = setTimeout(() => {
        cleanup()
        reject("Monitor thread timed out.")
      }, 60000)
      monitorsEventEmitter.on("refreshMonitors", listener)

      Promise.resolve(monitorsThread.send({
        type: "refreshMonitors",
        fullRefresh,
        generation
      })).then(sent => {
        if (sent !== false) return
        cleanup()
        reject("Monitor thread failed to send.")
      }).catch(() => {
        cleanup()
        reject("Monitor thread failed to send.")
      })
    } catch (e) {
      cleanup()
      reject("Monitor thread failed to send.")
    }
  })
}

// Resolves { brightness, unreadable }: readings keyed by monitor id, and the
// ids of monitors that couldn't be read
readKnownBrightnessJob = async (requestId, options = {}) => {
  return await new Promise((resolve, reject) => {
    let cleanup = () => { }
    try {
      const worker = monitorsThreadReal
      if (!(worker?.connected && worker?.exitCode === null)) {
        throw new Error("Monitor worker is not available for brightness reads.")
      }
      const listener = data => {
        if (data?.requestId !== requestId) return
        cleanup()
        resolve({ brightness: (data?.brightness || {}), unreadable: (data?.unreadable || []) })
      }
      const workerStopped = () => {
        cleanup()
        reject(new Error("Monitor worker stopped during brightness read."))
      }
      const timeout = setTimeout(() => {
        cleanup()
        reject(new Error("Monitor worker timed out reading current brightness."))
      }, 30000)
      cleanup = () => {
        clearTimeout(timeout)
        monitorsEventEmitter.removeListener("knownBrightness", listener)
        worker.removeListener("exit", workerStopped)
        worker.removeListener("error", workerStopped)
      }
      monitorsEventEmitter.on("knownBrightness", listener)
      worker.once("exit", workerStopped)
      worker.once("error", workerStopped)
      worker.send({
        type: "readKnownBrightness",
        requestId,
        readDDC: (options.readDDC ?? true),
        includeFeatures: (options.includeFeatures ?? false)
      })
    } catch (e) {
      cleanup()
      reject(e)
    }
  })
}

enrichMonitorCapabilitiesJob = async (generation) => {
  return await new Promise((resolve, reject) => {
    let cleanup = () => { }
    try {
      const worker = monitorsThreadReal
      if (!(worker?.connected && worker?.exitCode === null)) {
        throw new Error("Monitor worker is not available for capabilities enrichment.")
      }
      cleanup = () => {
        clearTimeout(timeout)
        monitorsEventEmitter.removeListener("monitorsEnriched", listener)
        worker.removeListener("exit", workerStopped)
        worker.removeListener("error", workerStopped)
      }
      const listener = data => {
        if (data?.generation !== generation) return
        cleanup()
        resolve(data)
      }
      const workerStopped = () => {
        cleanup()
        const error = new Error("Monitor worker stopped during capabilities enrichment.")
        error.code = "MONITOR_WORKER_STOPPED"
        error.worker = worker
        reject(error)
      }
      const timeout = setTimeout(() => {
        cleanup()
        reject(new Error("Monitor capabilities enrichment timed out."))
      }, 60000)
      monitorsEventEmitter.on("monitorsEnriched", listener)
      worker.once("exit", workerStopped)
      worker.once("error", workerStopped)

      worker.send({
        type: "enrichMonitorCapabilities",
        generation
      })
    } catch (e) {
      cleanup()
      reject(new Error("Monitor thread failed to start capabilities enrichment."))
    }
  })
}

let lastRefreshMonitors = 0
let lastCompletedRefresh = 0
let monitorRefreshGeneration = 0
let activeCapabilitiesEnrichment = 0
let activeCapabilitiesEnrichmentPromise = false
let queuedRefreshRequest = false
let queuedRefreshPromise = false
const deferredFeatureUpdates = new Map()
const deferredLinkedFeatureUpdates = new Map()

async function waitForActiveMonitorWork() {
  while (isRefreshing || activeCapabilitiesEnrichmentPromise) {
    if (activeCapabilitiesEnrichmentPromise) {
      await activeCapabilitiesEnrichmentPromise
    } else {
      await Utils.wait(50)
    }
  }
}

function queueRefreshAfterEnrichment(fullRefresh, bypassRateLimit, bypassWindowsIdle, waitForFeatureEnrichment) {
  const generation = ++monitorRefreshGeneration
  // Preserve explicit user feature changes across a superseding full refresh.
  // They are replayed only if the matching monitor is still present later.
  for (const update of deferredFeatureUpdates.values()) update.generation = generation
  for (const update of deferredLinkedFeatureUpdates.values()) update.generation = generation

  if (!queuedRefreshRequest) {
    queuedRefreshRequest = {
      fullRefresh,
      bypassRateLimit,
      bypassWindowsIdle,
      waitForFeatureEnrichment,
      generation
    }
    queuedRefreshPromise = (async () => {
      await waitForActiveMonitorWork()
      await flushQueuedMonitorCommands(true)
      const request = queuedRefreshRequest
      return refreshMonitors(
        request.fullRefresh,
        request.bypassRateLimit,
        request.bypassWindowsIdle,
        request.waitForFeatureEnrichment,
        true,
        request.generation
      )
    })().finally(() => {
      queuedRefreshRequest = false
      queuedRefreshPromise = false
      flushQueuedMonitorCommands()
    })
  } else {
    queuedRefreshRequest.fullRefresh = queuedRefreshRequest.fullRefresh || fullRefresh
    queuedRefreshRequest.bypassRateLimit = queuedRefreshRequest.bypassRateLimit || bypassRateLimit
    queuedRefreshRequest.bypassWindowsIdle = queuedRefreshRequest.bypassWindowsIdle || bypassWindowsIdle
    queuedRefreshRequest.waitForFeatureEnrichment = queuedRefreshRequest.waitForFeatureEnrichment || waitForFeatureEnrichment
    queuedRefreshRequest.generation = generation
  }

  return queuedRefreshPromise
}

function hasEnabledLinkedFeatures() {
  try {
    return Object.entries(settings.monitorFeaturesSettings || {}).some(([monitorId, features]) =>
      Object.entries(features || {}).some(([vcp, featureSettings]) =>
        featureSettings?.linked && settings.monitorFeatures?.[monitorId]?.[vcp]
      )
    )
  } catch (e) {
    return false
  }
}

function deferFeatureUpdate(monitor, level, useCap, vcpValue, clearTransition = true, raw = false) {
  if (!monitor?.id) return false
  deferredFeatureUpdates.set(`${monitor.id}:${vcpValue}`, {
    generation: monitorRefreshGeneration,
    monitorId: monitor.id,
    level,
    useCap,
    vcpValue,
    clearTransition,
    raw
  })
  return true
}

function deferLinkedFeatureUpdate(monitor, level, useCap) {
  if (!monitor?.id) return false
  deferredLinkedFeatureUpdates.set(monitor.id, {
    generation: monitorRefreshGeneration,
    monitorId: monitor.id,
    level,
    useCap
  })
  return true
}

function flushDeferredFeatureUpdates() {
  if (Object.values(monitors).some(monitor => monitor?.featuresPending || monitor?.featuresRefreshing)) return

  const featureUpdates = [...deferredFeatureUpdates.values()]
  const linkedUpdates = [...deferredLinkedFeatureUpdates.values()]
  deferredFeatureUpdates.clear()
  deferredLinkedFeatureUpdates.clear()

  for (const update of featureUpdates) {
    if (update.generation !== monitorRefreshGeneration) continue
    const monitor = Object.values(monitors).find(item => item?.id === update.monitorId)
    if (monitor) {
      updateBrightness(update.monitorId, update.level, update.useCap, update.vcpValue, update.clearTransition, update.raw)
    }
  }

  for (const update of linkedUpdates) {
    if (update.generation !== monitorRefreshGeneration) continue
    const monitor = Object.values(monitors).find(item => item?.id === update.monitorId)
    if (monitor) {
      applyLinkedFeatures(monitor, update.level, update.useCap)
    }
  }
}

function clearFeaturesPendingAfterEnrichmentFailure() {
  const oldMonitors = JSON.stringify(monitors)
  for (const monitor of Object.values(monitors)) {
    if (monitor?.featuresPending) monitor.featuresPending = false
    if (monitor?.featuresRefreshing) monitor.featuresRefreshing = false
  }
  flushDeferredFeatureUpdates()
  if (JSON.stringify(monitors) !== oldMonitors) {
    sendToAllWindows('monitors-updated', monitors)
  }
}

// When the app last wrote each monitor control ("monitorId::control"). A
// reading that started before the write can't reflect it, so it must not
// replace the value the app set.
const monitorControlWrites = new Map()
const MAIN_BRIGHTNESS_CONTROLS = ["brightness", "sdr", "gamma"]

// "brightness", "sdr", "gamma", or a VCP code such as "0x12"
function monitorControlName(control) {
  if (MAIN_BRIGHTNESS_CONTROLS.includes(control)) return control
  if (control === "volume-raw") return "0x62"
  return vcpStr(control)
}

function recordMonitorWrite(monitorId, control) {
  if (!monitorId) return
  monitorControlWrites.set(`${monitorId}::${monitorControlName(control)}`, Date.now())
}

// A write held back during exclusive monitor work hasn't reached the monitor
// yet, however long ago it was made.
function hasQueuedMonitorWrite(monitor, control) {
  return queuedMonitorCommands.some(({ data }) => {
    if (data.type === "vcp") {
      return data.monitor === monitor.hwid?.join("#") && vcpStr(data.code) === control
    }
    if (!MAIN_BRIGHTNESS_CONTROLS.includes(data.type)) return false
    // Internal display brightness is sent without an id
    const sameMonitor = (data.id ? data.id === monitor.id : monitor.type === "wmi")
    // The gamma ramp also carries brightness for extended minimum displays
    return sameMonitor && (data.type === control || (data.type === "gamma" && control === "brightness"))
  })
}

function wasWrittenSince(monitor, control, readStartedAt) {
  if (!monitor?.id || !readStartedAt) return false
  const name = monitorControlName(control)
  return (monitorControlWrites.get(`${monitor.id}::${name}`) >= readStartedAt || hasQueuedMonitorWrite(monitor, name))
}

// Was the main slider's value written since the read started?
function wasBrightnessWrittenSince(monitor, readStartedAt) {
  return MAIN_BRIGHTNESS_CONTROLS.some(control => wasWrittenSince(monitor, control, readStartedAt))
}

// Turn a reading's hardware brightness into the slider level the app works
// with. When the app wrote brightness since the read started, keep the app's
// values instead, so an older reading never replaces a newer change.
function settleBrightnessReading(monitor, current, readStartedAt) {
  const keepCurrent = (current?.id === monitor.id && wasBrightnessWrittenSince(current, readStartedAt))

  monitor.brightness = normalizeBrightness(monitor.brightness, true, monitor.min, monitor.max, monitor.calibration)

  // Replace DDC/CI brightness with SDR
  if(settings.sdrAsMainSliderDisplays?.[monitor.key] && monitor.hdr === "active") {
    monitor.brightness = monitor.sdrLevel
  }

  // Replace detected brightness with the gamma ramp level
  if(usesGammaSlider(monitor)) {
    monitor.brightness = normalizeBrightness(gammaLevelToSliderLevel(monitor.gammaBrightness), true, monitor.min, monitor.max, monitor.calibration)
    monitor.brightnessRaw = monitor.gammaBrightness
  }

  // Fold the gamma ramp into the bottom of the slider range. An outdated
  // reading must not release a ramp the app just set.
  if(usesExtendedMinimum(monitor)) {
    if (!keepCurrent) releaseExtendedMinimumRamp(monitor, monitor.brightness)
    monitor.brightness = getExtendedMinimumLevel(monitor, monitor.brightness)
  }

  if (keepCurrent) {
    for (const field of ["brightness", "brightnessRaw", "gammaBrightness", "sdrLevel"]) {
      if (current[field] !== undefined) monitor[field] = current[field]
    }
  }
  return keepCurrent
}

// Keep any DDC/CI feature values the app wrote since the read started.
// Feature values stay raw; the sliders convert them to and from percent.
function settleFeatureReadings(monitor, current, readStartedAt) {
  for(const vcp in monitor.features) {
    if (!Array.isArray(monitor.features[vcp])) continue
    if (current?.id === monitor.id && Array.isArray(current.features?.[vcp])
      && wasWrittenSince(current, vcp, readStartedAt)) {
      monitor.features[vcp][0] = current.features[vcp][0]
    }
  }
}

// Save a brightness-only read (readKnownBrightness) onto the known monitors.
// It goes through the same conversion as a refresh, including min/max and
// calibration, which this read used to skip for plain DDC/CI monitors.
function applyKnownBrightness(knownBrightness, readStartedAt) {
  for (const monitor of Object.values(monitors)) {
    const known = knownBrightness?.[monitor.id]
    if (!known) continue
    const reading = Object.assign({}, monitor, known)
    settleBrightnessReading(reading, monitor, readStartedAt)
    for (const field of ["brightness", "brightnessRaw", "brightnessMax", "gammaBrightness", "sdrLevel", "hdr"]) {
      if (reading[field] !== undefined) monitor[field] = reading[field]
    }
    // Feature values, when the read included them
    if (known.features && monitor.features) {
      settleFeatureReadings(reading, monitor, readStartedAt)
      for (const vcp in reading.features) {
        if (monitor.features[vcp] !== undefined && Array.isArray(reading.features[vcp])) {
          monitor.features[vcp] = reading.features[vcp]
        }
      }
    }
  }
  syncLGTVMonitorBrightness(monitors)
}

function commitRefreshedMonitors(newMonitors, oldMonitors = {}, readStartedAt = 0) {
  applyOrder(newMonitors)
  applyRemaps(newMonitors)
  applyHotkeys(newMonitors)

  // Normalize values
  for (let id in newMonitors) {
    const monitor = newMonitors[id]
    const current = monitors[id]
    restoreGammaAfterReset(monitor, oldMonitors[id])
    settleBrightnessReading(monitor, current, readStartedAt)

    settleFeatureReadings(monitor, current, readStartedAt)
  }

  syncLGTVMonitorBrightness(newMonitors)
  monitors = newMonitors
  lastCompletedRefresh = Date.now()
  lightSensor.setMonitors(monitors)
  flushDeferredFeatureUpdates()

  if (JSON.stringify(newMonitors) !== JSON.stringify(oldMonitors)) {
    setTrayPercent()
    sendToAllWindows('monitors-updated', monitors)
  } else {
    console.log("===--- NO CHANGE ---===")
  }
}

async function recoverFromCapabilitiesTimeout(generation) {
  console.log("Capabilities enrichment timed out. Restarting monitor worker while keeping the Fast results.")
  try {
    if (activeCapabilitiesEnrichment === generation) {
      activeCapabilitiesEnrichment = 0
      activeCapabilitiesEnrichmentPromise = false
    }
    await stopMonitorThread()
    const thread = startMonitorThread({ allowWhileWindowsIdle: true })
    if (!thread) return
    await waitForMonitorThreadReady(thread)
    if (generation === monitorRefreshGeneration && !queuedRefreshPromise) {
      return await refreshMonitors(true, true, true, hasEnabledLinkedFeatures(), true)
    }
  } catch (e) {
    console.log("Couldn't recover monitor worker after capabilities timeout", e)
  }
}

function queueCapabilitiesEnrichment(generation) {
  if (activeCapabilitiesEnrichmentPromise) return activeCapabilitiesEnrichmentPromise
  activeCapabilitiesEnrichment = generation

  // Enrichment reads brightness again, so it's a reading like any refresh
  const readStartedAt = Date.now()
  let enrichmentPromise
  enrichmentPromise = enrichMonitorCapabilitiesJob(generation).then(data => {
    if (data?.generation !== generation || generation !== monitorRefreshGeneration) {
      return
    }

    if (!data.monitors) {
      console.log("Monitor capabilities enrichment completed without feature data.")
      clearFeaturesPendingAfterEnrichmentFailure()
      return
    }

    const oldMonitors = Object.assign({}, monitors)
    try {
      commitRefreshedMonitors(data.monitors, oldMonitors, readStartedAt)
    } catch (e) {
      // The monitor process did its part. Keep this out of the catch below,
      // which restarts the process and scans again, so a save that keeps
      // failing can't loop.
      console.log("Couldn't save the capabilities scan results.", e)
      clearFeaturesPendingAfterEnrichmentFailure()
    }
  }).catch(async error => {
    console.log("Couldn't enrich monitor capabilities", error)
    if (error?.code === "MONITOR_WORKER_STOPPED") {
      // Keep a queued full refresh behind the replacement worker's ready
      // signal, even when that refresh has already superseded this generation.
      const recovered = await recoverMonitorThread(error.worker, error)
      if (generation === monitorRefreshGeneration) {
        clearFeaturesPendingAfterEnrichmentFailure()
        if (recovered && !queuedRefreshPromise) {
          // Wait for this promise's finally block to release the exclusive
          // slot, then rebuild the replacement worker's monitor inventory.
          scheduleMonitorInventoryRecovery(generation)
        }
      }
      return
    }
    await recoverFromCapabilitiesTimeout(generation)
  }).finally(() => {
    // A timeout recovery can start a new enrichment for the same refresh
    // generation. Only the promise that owns this slot may clear it or end
    // the panel's loading state.
    if (activeCapabilitiesEnrichmentPromise === enrichmentPromise) {
      activeCapabilitiesEnrichment = 0
      activeCapabilitiesEnrichmentPromise = false
      setIsRefreshing(false)
    }
    flushQueuedMonitorCommands()
  })
  activeCapabilitiesEnrichmentPromise = enrichmentPromise
  return enrichmentPromise
}

async function refreshMonitors(fullRefresh = false, bypassRateLimit = false, bypassWindowsIdle = false, waitForFeatureEnrichment = false, skipEnrichmentQueue = false, reservedGeneration = false) {

  if (isWindowsUserIdle && !bypassWindowsIdle) {
    console.log("Displays are off, no updates.")
    return monitors
  }

  if (!monitorsThreadReady || pausedMonitorUpdates) {
    console.log("Sorry, no updates right now!")
    return monitors
  }

  if (!skipEnrichmentQueue && (activeCapabilitiesEnrichmentPromise || queuedRefreshPromise)) {
    console.log("Waiting for capabilities enrichment before refreshing monitors.")
    if (!fullRefresh) {
      await (activeCapabilitiesEnrichmentPromise || queuedRefreshPromise)
      return monitors
    }
    return queueRefreshAfterEnrichment(fullRefresh, bypassRateLimit, bypassWindowsIdle, waitForFeatureEnrichment)
  }

  // Don't do 2+ refreshes at once
  if (isRefreshing) {
    console.log(`Already refreshing.`)
    if (fullRefresh) {
      console.log("Queueing the full refresh after the current worker operation.")
      return queueRefreshAfterEnrichment(fullRefresh, bypassRateLimit, bypassWindowsIdle, waitForFeatureEnrichment)
    }
    return monitors;
  }

  lastRefreshMonitors = Date.now()

  console.log(" ")
  console.log("\x1b[34m-------------- Refresh Monitors -------------- \x1b[0m")

  // Don't check too often for no reason
  const now = Date.now()
  if (!fullRefresh && !bypassRateLimit && now < lastEagerUpdate + 5000) {
    console.log(`Requesting update too soon. ${5000 - (now - lastEagerUpdate)}ms left.`)
    console.log("\x1b[34m---------------------------------------------- \x1b[0m")
    return monitors;
  }
  const refreshToken = {}
  activeRefresh = refreshToken
  let handedToEnrichment = false
  // Everything from turning isRefreshing on is in this try, so an error can't
  // leave it on. That would hold back every later refresh and brightness change.
  try {
    setIsRefreshing(true, fullRefresh)

    // Reset all known displays
    if (fullRefresh) {
      console.log("Doing full refresh.")
    }

    // Save old monitors for comparison
    let oldMonitors = Object.assign({}, monitors)
    let newMonitors
    let canEnrichCapabilities = false
    const generation = (reservedGeneration || ++monitorRefreshGeneration)

    let failed = false
    const readStartedAt = Date.now()
    try {
      const result = await refreshMonitorsJob(fullRefresh, generation)
      newMonitors = result?.monitors
      canEnrichCapabilities = !!result?.canEnrichCapabilities
      if (!newMonitors) {
        failed = true;
        throw "No monitors recieved!";
      }
      if (generation !== monitorRefreshGeneration) {
        console.log("Discarding a superseded monitor refresh.")
        failed = true
      } else {
        lastEagerUpdate = Date.now()
      }
    } catch (e) {
      failed = true
      console.log('Couldn\'t refresh monitors', e)
    }

    if (!failed) {
      commitRefreshedMonitors(newMonitors, oldMonitors, readStartedAt)
    }

    if (shouldShowPanel) {
      shouldShowPanel = false
      setTimeout(() => toggleTray(true), 333)
    }

    console.log("\x1b[34m---------------------------------------------- \x1b[0m")
    if (!failed && canEnrichCapabilities) {
      const enrichmentPromise = queueCapabilitiesEnrichment(generation)
      // The capabilities scan turns isRefreshing off when it ends
      handedToEnrichment = true
      if (waitForFeatureEnrichment) await enrichmentPromise
    }
  } catch (e) {
    console.log("Monitor refresh failed.", e)
  } finally {
    if (activeRefresh === refreshToken) {
      activeRefresh = false
      if (!handedToEnrichment) setIsRefreshing(false)
    }
    flushQueuedMonitorCommands()
  }
  return monitors;
}


let pausedMonitorUpdates = false
function pauseMonitorUpdates() {
  if (pausedMonitorUpdates) clearTimeout(pausedMonitorUpdates);
  pausedMonitorUpdates = setTimeout(() => pausedMonitorUpdates = false, settings.updateInterval * 2)
}




//
//
//    Brightness (and VCP) updates
//
//


// Debug gamma ramp control. Sent straight to the monitor worker, since it
// bypasses the tracked brightness that normal updates maintain.
let gammaBrightnessTimeout = false
let gammaBrightnessQueue = {}
function setGammaBrightnessThrottle(id, level) {
  gammaBrightnessQueue[id] = level
  if (gammaBrightnessTimeout) return false
  flushGammaBrightness()
  return true
}

function flushGammaBrightness() {
  const queue = gammaBrightnessQueue
  gammaBrightnessQueue = {}
  for (const id in queue) {
    monitorsThread.send({
      type: "gamma",
      brightness: queue[id],
      id
    })
  }
  gammaBrightnessTimeout = setTimeout(() => {
    gammaBrightnessTimeout = false
    if (Object.keys(gammaBrightnessQueue).length) flushGammaBrightness()
  }, settings.updateInterval || 100)
}

// Throttle state per monitor + VCP target: when it was last written, the
// latest update waiting to be written, and the timer that will write it.
const brightnessThrottleTargets = new Map()
// raw: a feature value already in the display's own units with Min/Max applied
function updateBrightnessThrottle(id, level, useCap = true, sendUpdate = true, vcp = "brightness", raw = false) {
  // A monitor can receive its brightness update and several linked feature
  // updates at once. Keep each VCP target separate so one linked feature does
  // not replace another feature (or the brightness update) in the queue.
  // VCP codes arrive as "0x12" or 18, so normalize them like updateBrightness does.
  // Raw volume from the sliders shares 0x62's target with linked volume updates.
  const vcpKey = (vcp === "brightness" || vcp === "sdr" ? vcp
    : vcp === "volume-raw" ? "0x62"
    : `0x${parseInt(vcp).toString(16)}`)
  const target = `${id}::${vcpKey}`
  let state = brightnessThrottleTargets.get(target)
  if (!state) {
    state = { lastTime: 0, pending: null, timeout: false }
    brightnessThrottleTargets.set(target, state)
  }

  // While a write is pending, always go through it so updates stay in order
  const now = Date.now()
  if (!state.timeout && now >= state.lastTime + settings.updateInterval) {
    state.lastTime = now
    updateBrightness(id, level, useCap, vcp, true, raw)
    if (sendUpdate) sendToAllWindows('monitors-updated', monitors);
    return true
  }

  // A held write is already the newest value, even before it's sent
  recordMonitorWrite(id, vcpKey)

  // Keep only the latest level, but still notify windows if any skipped update asked to
  state.pending = { id, level, useCap, vcp, raw, sendUpdate: (sendUpdate || state.pending?.sendUpdate) }
  if (!state.timeout) {
    // Each target has its own timer, so it's never written sooner than
    // updateInterval after its own last write
    state.timeout = setTimeout(() => flushBrightnessThrottle(state), Math.max(0, state.lastTime + settings.updateInterval - now))
  }
  return false
}

function flushBrightnessThrottle(state) {
  const update = state.pending
  state.pending = null
  state.timeout = false
  if (!update) return
  state.lastTime = Date.now()
  try {
    updateBrightness(update.id, update.level, update.useCap, update.vcp, true, update.raw)
  } catch (e) {
    console.error(e)
  }
  if (update.sendUpdate) sendToAllWindows('monitors-updated', monitors);
}



let ignoreBrightnessEvent = false
let ignoreBrightnessEventTimeout = false

function hasEnabledLinkedFeaturesForMonitor(monitor) {
  const monitorId = monitor?.hwid?.[1]
  if (!monitorId) return false
  return Object.entries(settings.monitorFeaturesSettings?.[monitorId] || {}).some(([vcp, featureSettings]) =>
    featureSettings?.linked && settings.monitorFeatures?.[monitorId]?.[vcp]
  )
}

function applyLinkedFeatures(monitor, newLevel, useCap = true) {
  const featuresSettings = settings.monitorFeaturesSettings?.[monitor.hwid?.[1]]
  if (!featuresSettings) return

  for(const vcp in monitor.features || {}) {
    if(featuresSettings[vcp]?.linked && settings.monitorFeatures?.[monitor.hwid[1]]?.[vcp]) {
      const maxBrightness = (featuresSettings[vcp].maxVisual ?? 100)
      let processedLevel = newLevel
      if(processedLevel > maxBrightness) {
        processedLevel = maxBrightness
      }

      const capped = parseInt(normalizeBrightness(processedLevel, true, 0, maxBrightness))
      if (vcp === "0x62") {
        // Scale volume the same way the volume sliders do, so it respects the maximum override
        updateBrightnessThrottle(monitor.id, scaleVolume(capped, monitor.features[vcp], featuresSettings[vcp]), useCap, false, "volume-raw")
      } else {
        // Scale the same way the feature sliders do, so Min/Max are respected
        updateBrightnessThrottle(monitor.id, scaleFeature(capped, monitor.features[vcp], featuresSettings[vcp]), useCap, false, vcp, true)
      }
    }
  }
}

function updateBrightness(index, newLevel, useCap = true, vcpValue = "brightness", clearTransition = true, raw = false) {
  if(isWindowsUserIdle) return false; // Skip if displays are off
  // NaN reaches the worker as null, which the VCP path writes as 0
  if (!Number.isFinite(parseFloat(newLevel))) {
    console.log(`updateBrightness: Ignoring invalid level for ${index}:`, newLevel)
    return false
  }
  try {
    let level = newLevel
    let vcp = "brightness"
    // Volume sliders have already converted percentages to raw DDC units.
    const rawVolume = vcpValue === "volume-raw"
    switch(vcpValue) {
      case "volume-raw": vcp = "0x62"; break;
      case "brightness": vcp = "brightness"; break;
      case "sdr": vcp = "sdr"; break;
      default: vcp = `0x${parseInt(vcpValue).toString(16)}`;
    }

    let monitor = false
    if (typeof index == "string" && index * 1 != index) {
      monitor = Object.values(monitors).find((display) => {
        return display?.id?.indexOf(index) === 0
      })
    } else {
      if (index >= Object.keys(monitors).length) {
        console.log("updateBrightness: Invalid monitor")
        return false;
      }
      monitor = monitors[index]
    }

    if (!monitor) {
      console.log(`Monitor does not exist: ${index}`)
      return false
    }

    if (settings.hideDisplays?.[monitor.key] === true) {
      return false
    }
    

    if(vcp == "brightness" && monitor.hdr === "active" && settings.sdrAsMainSliderDisplays?.[monitor.key]) {
      vcp = "sdr"
      useCap = false
    }

    if(vcp == "brightness" && usesGammaSlider(monitor)) {
      vcp = "gamma"
    }

    // Feature VCPs need the enriched monitor map. A Fast-only result can be
    // used for brightness, but queue feature work until it is safe to run.
    if ((monitor.featuresPending || monitor.featuresRefreshing) && vcp !== "gamma"
      && ((vcp !== "brightness" && vcp !== "sdr") || monitor.type === "none")) {
      deferFeatureUpdate(monitor, newLevel, useCap, vcpValue, clearTransition, raw)
      return true
    }

    if (clearTransition && currentTransition) {
      clearInterval(currentTransition)
      currentTransition = null
    }

    if(shouldSkipDisplay(monitor)) {
      console.log(`\x1b[31mSkipping monitor ${monitor.id} due to rules list\x1b[0m`)
      return false
    }

    // From here the app's value is the newest one for this control
    recordMonitorWrite(monitor.id, (rawVolume ? "volume-raw" : vcp))

    // Split the slider range: above the breakpoint drives hardware brightness,
    // below it pins hardware at its minimum and dims with the gamma ramp.
    const extendedMinimum = (vcp === "brightness" && usesExtendedMinimum(monitor))
    let hardwareLevel = level
    if (extendedMinimum) {
      const breakpoint = getExtendedMinimumBreakpoint(monitor)
      hardwareLevel = (level >= breakpoint ? (level - breakpoint) * 100 / (100 - breakpoint) : 0)
      setTrackedGammaLevel(monitor, (level >= breakpoint
        ? 100
        : GAMMA_BRIGHTNESS_MIN + (level * (100 - GAMMA_BRIGHTNESS_MIN) / breakpoint)))
    }

    const normalized = normalizeBrightness(hardwareLevel, false, (useCap ? monitor.min : 0), (useCap ? monitor.max : 100), (useCap ? monitor.calibration : []))

    // Moving within the extended range leaves hardware where it already is.
    // A pinned floor may read back above the value written, so it's tracked
    // separately instead of compared.
    const skipHardware = (extendedMinimum && (monitor.brightnessRaw === normalized
      || (hardwareLevel <= 0 && extendedMinimumPinned.has(monitor.id))))
    if (extendedMinimum) {
      if (hardwareLevel <= 0) extendedMinimumPinned.add(monitor.id)
      else extendedMinimumPinned.delete(monitor.id)
    }

    if (vcp === "sdr") {
      monitorsThread.send({
        type: "sdr",
        brightness: level,
        id: monitor.id
      })
      monitor.sdrLevel = level
      if(settings.sdrAsMainSliderDisplays?.[monitor.key]) {
        monitor.brightness = level
        monitor.brightnessRaw = normalized
      }
    } else if (vcp === "gamma") {
      const gammaLevel = sliderLevelToGammaLevel(normalized)
      monitor.brightness = level
      monitor.brightnessRaw = gammaLevel
      monitor.gammaBrightness = gammaLevel
      monitorsThread.send({
        type: "gamma",
        brightness: gammaLevel,
        id: monitor.id
      })

      // The ramp replaced this display's brightness control, but its other
      // DDC/CI features still follow the slider.
      if (monitor.featuresPending && hasEnabledLinkedFeaturesForMonitor(monitor)) {
        deferLinkedFeatureUpdate(monitor, newLevel, useCap)
      } else {
        applyLinkedFeatures(monitor, newLevel, useCap)
      }
    } else if (monitor.type == "ddcci") {
      if (vcp === "brightness") {
        monitor.brightness = level
        monitor.brightnessRaw = normalized
        if (!skipHardware) {
          monitorsThread.send({
            type: "brightness",
            brightness: normalized * ((monitor.brightnessMax || 100) / 100),
            id: monitor.id
          })
        }

        // Replace DDC/CI brightness with SDR
        if(settings.sdrAsMainSliderDisplays?.[monitor.key] && monitor.hdr === "active") {
          monitor.brightness = monitor.sdrLevel
        }

        // Apply linked DDC/CI features now, or replay them after enrichment.
        if (monitor.featuresPending && hasEnabledLinkedFeaturesForMonitor(monitor)) {
          deferLinkedFeatureUpdate(monitor, newLevel, useCap)
        } else {
          applyLinkedFeatures(monitor, newLevel, useCap)
        }
      } else {
        const vcpString = `0x${parseInt(vcp).toString(16).toUpperCase()}`
        try {
          
          // Normalize VCP value, if applicable. Sliders send raw values.
          const featuresSettings = settings.monitorFeaturesSettings?.[monitor.hwid[1]]
          if(!rawVolume && !raw && featuresSettings?.[vcp] && featuresSettings[vcp].min >= 0 && featuresSettings[vcp].max <= 100) {
            level = normalizeBrightness(level, false, featuresSettings[vcp].min, featuresSettings[vcp].max)
          }
          
          if(monitor.features?.[vcpString]) {
            monitor.features[vcpString][0] = parseInt(level)
          }
          
          
          monitorsThread.send({
            type: "vcp",
            monitor: monitor.hwid.join("#"),
            code: parseInt(vcp),
            value: parseInt(level)
          })
          console.log('monitors-updated', monitor.features?.[vcpString])
          
        } catch(e) {
          console.log(`Couldn't set VCP code ${vcpString} for monitor ${monitor.id}`, e)
        }
      }
    } else if (monitor.type === "studio-display") {
      monitor.brightness = level
      monitor.brightnessRaw = normalized
      if (!skipHardware) {
        monitorsThread.send({
          type: "brightness",
          brightness: normalized * ((monitor.brightnessMax || 100) / 100),
          id: monitor.id
        })
      }
    } else if (monitor.type === "software") {
      monitor.brightness = level
      monitor.brightnessRaw = normalized
      monitorsThread.send({
        type: "brightness",
        brightness: normalized,
        id: monitor.id
      })
    } else if (monitor.type == "wmi") {
      ignoreBrightnessEvent = true // Don't listen for Windows brightness events
      monitor.brightness = level
      monitor.brightnessRaw = normalized
      if (!skipHardware) {
        monitorsThread.send({
          type: "brightness",
          brightness: normalized
        })
      }
      if(ignoreBrightnessEventTimeout) clearTimeout(ignoreBrightnessEventTimeout);
      ignoreBrightnessEventTimeout = setTimeout(() => {
        ignoreBrightnessEvent = false
        ignoreBrightnessEventTimeout = false
      }, 500)
    }

    setTrayPercent()
    updateKnownDisplays()
    if (typeof notifySettingsMonitorsUpdated === "function") notifySettingsMonitorsUpdated()
  } catch (e) {
    debug.error("Could not update brightness", e)
  }
}

function notifySettingsMonitorsUpdated() {
  if (!settingsWindow || settingsWindow.isDestroyed()) return
  if (settingsMonitorsUpdateTimer) clearTimeout(settingsMonitorsUpdateTimer)
  settingsMonitorsUpdateTimer = setTimeout(() => {
    settingsMonitorsUpdateTimer = null
    try {
      if (settingsWindow && !settingsWindow.isDestroyed()) {
        settingsWindow.webContents.send('monitors-updated', monitors)
      }
    } catch {}
  }, 50)
}


function updateAllBrightness(brightness, mode = "offset") {

  let linkedLevelVal
  let fallbackBase = 100
  let capturedFallback = false

  // Update internal brightness values
  for (let key in monitors) {
    const monitor = monitors[key]
    if (monitor.type !== "none" || usesGammaSlider(monitor)) {

      // Replace DDC/CI brightness with SDR
      if(settings.sdrAsMainSliderDisplays?.[monitor.key] && monitor.hdr === "active") {
        monitor.brightness = monitor.sdrLevel
      }

      if (!capturedFallback && Number.isFinite(Number(monitor.brightness))) {
        fallbackBase = Number(monitor.brightness)
        capturedFallback = true
      }

      let normalizedAdjust = minMax(mode == "set" ? brightness : brightness + monitor.brightness)

      // Use linked levels, if applicable
      if (settings.linkedLevelsActive) {
        // Set shared brightness value if not set
        if (linkedLevelVal) {
          normalizedAdjust = linkedLevelVal
        } else {
          linkedLevelVal = normalizedAdjust
        }
      }

      monitors[key].brightness = normalizedAdjust
      if(settings.sdrAsMainSliderDisplays?.[monitor.key]) monitors[key].sdrLevel = normalizedAdjust;
    }
  }

  let nextLGTV = null
  if (hasConnectedLGTV()) {
    nextLGTV = computeNextLGTVBrightnessMap({
      currentMap: lastKnownLGTVBrightness,
      brightness,
      mode,
      linkedLevelVal: settings.linkedLevelsActive ? linkedLevelVal : undefined,
      connectedCount: getConnectedLGTVCount(),
      fallbackBase
    })
    lastKnownLGTVBrightness = nextLGTV
    syncLGTVMonitorBrightness(monitors)
  }

  // Update UI
  sendToAllWindows('monitors-updated', monitors);

  // Send brightness updates
  for (let key in monitors) {
    if (isLGTVMonitor(monitors[key])) continue
    updateBrightnessThrottle(monitors[key].id, monitors[key].brightness, true, false)
  }

  if (nextLGTV) {
    sendLGTVBrightnessUpdate({ skipPanelBroadcast: true })
    updateKnownDisplays()
    notifySettingsMonitorsUpdated()
    scheduleLGTVBacklightWrite(nextLGTV)
  }
}


function normalizeBrightness(brightness, normalize = false, min = 0, max = 100, calibrationPoints = []) {
  // normalize = true when recieving from Monitors.js
  // normalize = false when sending to Monitors.js

  const points = calibrationPoints.slice()
  if(min > 0) points.push({ input: 0, output: min })
  if(max < 100) points.push({ input: 100, output: max })

  return Utils.getCalibratedValue(brightness, points, normalize)
  
  let level = brightness
  if (level > 100) level = 100;
  if (level < 0) level = 0;
  if (min > 0 || max < 100) {
    let out = level
    if (!normalize) {
      // Normalize
      out = (min + ((level / 100) * (max - min)))
    } else {
      // Unnormalize
      out = ((level - min) * (100 / (max - min)))
    }
    if (out > 100) out = 100;
    if (out < 0) out = 0;

    return Math.round(out)
  } else {
    return level
  }
}

let currentTransition = null
function transitionBrightness(level, eventMonitors = [], stepSpeed = 1) {
  if (currentTransition !== null) clearInterval(currentTransition);

  // Slow down transition
  let transitionIntervalMult = 1
  switch (settings.adjustmentTimeSpeed) {
    case "slow": transitionIntervalMult = 4; break;
    case "slowest": transitionIntervalMult = 10; break;
    default: transitionIntervalMult = 1; break;
  }

  // Speed up transition
  let stepSpeedMult = 1
  switch (settings.adjustmentTimeSpeed) {
    case "fast": stepSpeedMult = 3; break;
    case "fastest": stepSpeedMult = 6; break;
    default: stepSpeedMult = 1; break;
  }

  const step = (stepSpeed * stepSpeedMult)

  currentTransition = setInterval(() => {
    if (recentlyWokeUp || isWindowsUserIdle) clearInterval(currentTransition);
    let numDone = 0
    for (let key in monitors) {
      const monitor = monitors[key]

      let normalized = level * 1
      if (settings.adjustmentTimeIndividualDisplays) {
        // If using individual monitor settings
        normalized = (eventMonitors[monitor.id] >= 0 ? eventMonitors[monitor.id] : level)
      }

      if (settings.remaps) {
        for (let remapName in settings.remaps) {
          if (remapName == monitor.name) {
            normalized = normalized
          }
        }
      }
      if (!Number.isFinite(monitor.brightness) || !Number.isFinite(parseFloat(normalized))) {
        // Nothing to step from or to, so don't hold the transition open
        numDone++
      } else if (monitor.brightness < normalized + (step + 1) && monitor.brightness > normalized - (step + 1)) {
        updateBrightness(monitor.id, normalized, undefined, undefined, false)
        numDone++
      } else {
        updateBrightness(monitor.id, (monitor.brightness < normalized ? monitor.brightness + step : monitor.brightness - step), undefined, undefined, false)
      }
      sendToAllWindows('monitors-updated', monitors)
      if (numDone === Object.keys(monitors).length) {
        clearInterval(currentTransition);
        currentTransition = null
      }
    }
  }, settings.updateInterval * transitionIntervalMult)
}

function transitionlessBrightness(level, eventMonitors = []) {
  for (let key in monitors) {
    const monitor = monitors[key]
    let normalized = level
    if (settings.adjustmentTimeIndividualDisplays) {
      // If using individual monitor settings
      normalized = (eventMonitors[monitor.id] >= 0 ? eventMonitors[monitor.id] : level)
    }
    updateBrightness(monitor.id, normalized)
    sendToAllWindows('monitors-updated', monitors)
  }
}

function applyAnimatedBrightness(level, eventMonitors = [], readableMonitorIds = false) {
  let didUpdate = false
  for (let key in monitors) {
    const monitor = monitors[key]
    if (readableMonitorIds && !readableMonitorIds.has(monitor.id)) continue
    let normalized = level
    if (settings.adjustmentTimeIndividualDisplays) {
      normalized = (eventMonitors[monitor.id] >= 0 ? eventMonitors[monitor.id] : level)
    }

    // A dedicated brightness read provides an accurate starting point. Apply
    // the target directly instead of interpolating from a potentially stale
    // cached value, and avoid a redundant DDC/CI write when it already matches.
    if (Math.round(monitor.brightness) !== Math.round(normalized)) {
      updateBrightness(monitor.id, normalized)
      didUpdate = true
    }
  }
  if (didUpdate) sendToAllWindows('monitors-updated', monitors)
}

// Flag recent user activity to skip certain events
let hasRecentlyInteracted = false
function setRecentlyInteracted(hasInteracted) {
  if(hasRecentlyInteracted) clearTimeout(hasRecentlyInteracted);
  if(!hasInteracted) {
    hasRecentlyInteracted = false
  } else {
    hasRecentlyInteracted = setTimeout(() => {
      hasRecentlyInteracted = false
    }, 5000)
  }

}

let sleepTimeout
let softDisplaySleepArmed = false
let softSleepArmTimeout = null
let softSleepWakeInterval = null
let softSleepWindows = []
let softSleepClosingWindows = false
let softSleepSavedBrightness = {}
let softSleepTurnedOffLGTV = false
let softSleepTurnedOffLGTVDevices = []
let softSleepUsedDDC = false
let softSleepUsedDDCIds = null

const SOFT_SLEEP_BLACKOUT_URL = "data:text/html;charset=utf-8," + encodeURIComponent(
  "<!doctype html><html><head><meta charset=\"utf-8\"><style>html,body{margin:0;padding:0;width:100%;height:100%;background:#000;cursor:none;overflow:hidden;user-select:none;}</style></head><body><script>setTimeout(()=>{const wake=()=>{window.close()};addEventListener('mousedown',wake);addEventListener('wheel',wake,{passive:true});addEventListener('touchstart',wake,{passive:true});},600);</script></body></html>"
)

function hasConnectedLGTV() {
  return Object.values(monitors || {}).some((monitor) => isLGTVMonitor(monitor))
}

async function enterSoftDisplaySleep(mode = "ps", options = {}) {
  if (softDisplaySleepActive) return

  const targetIds = options.targetMonitorIds instanceof Set ? options.targetMonitorIds : null

  softDisplaySleepActive = true
  softDisplaySleepArmed = false
  softSleepSavedBrightness = {}
  softSleepTurnedOffLGTV = false
  softSleepTurnedOffLGTVDevices = []
  softSleepUsedDDC = (mode === "ddcci" || mode === "ps_ddcci")
  softSleepUsedDDCIds = targetIds ? new Set() : null

  if (updateKnownDisplaysTimeout) {
    clearTimeout(updateKnownDisplaysTimeout)
    updateKnownDisplaysTimeout = null
  }

  // Save current brightness levels and dim adjustable displays to 0 without persisting to known-displays.json
  for (const monitor of Object.values(monitors || {})) {
    try {
      if (targetIds && !targetIds.has(monitor.id)) continue
      if (shouldSkipDisplay(monitor)) continue
      if (monitor.type === "wmi" || monitor.type === "studio-display" || monitor.type === "software" || (monitor.type === "ddcci" && monitor.brightnessType) || usesGammaSlider(monitor)) {
        if (Number.isFinite(monitor.brightness)) {
          softSleepSavedBrightness[monitor.id] = monitor.brightness
        }
        updateBrightness(monitor.id, 0, false, "brightness")
      }
    } catch (e) {
      console.log("Couldn't dim display for soft sleep:", e)
    }
  }

  if (softSleepUsedDDC) {
    for (let monitorID in monitors) {
      const monitor = monitors[monitorID]
      if (targetIds && !targetIds.has(monitor.id)) continue
      if (softSleepUsedDDCIds) softSleepUsedDDCIds.add(monitor.id)
      await turnOffDisplayDDC(monitor.hwid.join("#"))
    }
  }

  // Blank connected LG TV via LGTVcli (-screenoff) instead of relying on SC_MONITORPOWER,
  // which would force Modern Standby laptops into S0 sleep.
  if (!options.skipLGTV && hasConnectedLGTV()) {
    const lgtvList = Object.values(monitors || {}).filter((m) => isLGTVMonitor(m))
    const targetedDevices = []
    lgtvList.forEach((m, idx) => {
      if (!targetIds || targetIds.has(m.id)) {
        targetedDevices.push(`Device${idx + 1}`)
      }
    })
    if (targetedDevices.length > 0) {
      softSleepTurnedOffLGTV = true
      softSleepTurnedOffLGTVDevices = targetedDevices
      if (!targetIds || targetedDevices.length === lgtvList.length) {
        sendLGTVCommand("-screenoff").catch((e) => {
          console.error("Couldn't blank LG TV for soft display sleep:", e)
        })
      } else {
        for (const dev of targetedDevices) {
          runLGTVCommand(["-screenoff", dev]).catch((e) => {
            console.error(`Couldn't blank LG TV (${dev}) for soft display sleep:`, e)
          })
        }
      }
    }
  }

  const allScreens = screen.getAllDisplays()
  let targetScreens = allScreens
  let allActiveDesktopScreensTargeted = true

  if (targetIds) {
    targetScreens = []
    for (const display of allScreens) {
      let physRect = display?.bounds || null
      try {
        if (display?.bounds && typeof screen.dipToScreenRect === "function") {
          physRect = screen.dipToScreenRect(null, display.bounds)
        }
      } catch {}
      const matchedKey = findOverlayMonitorKey({
        monitors,
        physicalRect: physRect,
        hideDisplays: {},
        usesGammaSliderFn: usesGammaSlider
      })
      const matchedMonitor = matchedKey ? (monitors[matchedKey] || Object.values(monitors || {}).find((m) => m?.key === matchedKey)) : null
      if (matchedMonitor && targetIds.has(matchedMonitor.id)) {
        // LG TV is already hardware-blanked via -screenoff; only cover non-LGTV targeted screens when doing partial sleep,
        // or cover all targeted screens when every active screen is sleeping.
        targetScreens.push({ display, isLGTV: isLGTVMonitor(matchedMonitor) })
      } else {
        allActiveDesktopScreensTargeted = false
      }
    }
    targetScreens = targetScreens
      .filter((entry) => allActiveDesktopScreensTargeted || !entry.isLGTV)
      .map((entry) => entry.display)
  }

  if (mode === "ps" || mode === "ps_ddcci") {
    softSleepWindows = []
    targetScreens.forEach((display, idx) => {
      try {
        const bounds = display.bounds
        const win = new BrowserWindow({
          x: bounds.x,
          y: bounds.y,
          width: bounds.width,
          height: bounds.height,
          frame: false,
          fullscreen: false,
          alwaysOnTop: true,
          skipTaskbar: true,
          movable: false,
          resizable: false,
          minimizable: false,
          maximizable: false,
          focusable: true,
          backgroundColor: "#000000",
          autoHideMenuBar: true,
          webPreferences: {
            contextIsolation: true,
            nodeIntegration: false
          }
        })
        win.setBounds(bounds)
        win.setFullScreen(true)
        win.setAlwaysOnTop(true, "screen-saver")
        win.loadURL(SOFT_SLEEP_BLACKOUT_URL)

        win.webContents.on("before-input-event", (_event, input) => {
          if (softDisplaySleepArmed && input.type === "keyDown") {
            wakeSoftDisplaySleep()
          }
        })

        win.on("closed", () => {
          if (!softSleepClosingWindows && softDisplaySleepActive) {
            wakeSoftDisplaySleep()
          }
        })

        if (idx === 0) {
          win.once("ready-to-show", () => {
            if (!win.isDestroyed() && softDisplaySleepActive) win.focus()
          })
          win.focus()
        }

        softSleepWindows.push(win)
      } catch (e) {
        console.error("Couldn't create blackout window for soft display sleep:", e)
      }
    })
  }

  if (softSleepArmTimeout) clearTimeout(softSleepArmTimeout)
  softSleepArmTimeout = setTimeout(() => {
    if (!softDisplaySleepActive) return
    softDisplaySleepArmed = true
    if (!allActiveDesktopScreensTargeted) return
    const initialCursor = screen.getCursorScreenPoint()
    let prevIdleTime = powerMonitor.getSystemIdleTime()

    if (softSleepWakeInterval) clearInterval(softSleepWakeInterval)
    softSleepWakeInterval = setInterval(() => {
      if (!softDisplaySleepActive) {
        clearInterval(softSleepWakeInterval)
        softSleepWakeInterval = null
        return
      }
      try {
        const cur = screen.getCursorScreenPoint()
        if (Math.hypot(cur.x - initialCursor.x, cur.y - initialCursor.y) >= 4) {
          wakeSoftDisplaySleep()
          return
        }
        const idle = powerMonitor.getSystemIdleTime()
        if (prevIdleTime >= 1 && idle < prevIdleTime) {
          wakeSoftDisplaySleep()
          return
        }
        prevIdleTime = idle
      } catch (e) {
        console.log("Error polling wake state for soft display sleep:", e)
      }
    }, 120)
  }, 600)
}

async function wakeSoftDisplaySleep(options = {}) {
  if (sleepTimeout) {
    clearTimeout(sleepTimeout)
    sleepTimeout = false
  }
  if (!softDisplaySleepActive) return

  softDisplaySleepActive = false
  softDisplaySleepArmed = false

  if (softSleepArmTimeout) {
    clearTimeout(softSleepArmTimeout)
    softSleepArmTimeout = null
  }
  if (softSleepWakeInterval) {
    clearInterval(softSleepWakeInterval)
    softSleepWakeInterval = null
  }

  softSleepClosingWindows = true
  for (const win of softSleepWindows) {
    try {
      if (win && !win.isDestroyed()) {
        win.destroy()
      }
    } catch {}
  }
  softSleepWindows = []
  softSleepClosingWindows = false

  const shouldWakeLGTV = !options.skipLGTV && (softSleepTurnedOffLGTV || lgtvPowerIsOff)
  const devicesToWake = softSleepTurnedOffLGTVDevices.slice()
  softSleepTurnedOffLGTV = false
  softSleepTurnedOffLGTVDevices = []
  lgtvPowerIsOff = false
  if (shouldWakeLGTV) {
    const totalLGTV = getConnectedLGTVCount()
    if (devicesToWake.length > 0 && totalLGTV > 0 && devicesToWake.length < totalLGTV) {
      for (const dev of devicesToWake) {
        runLGTVCommand(["-screenon", dev]).catch((e) => {
          console.error(`Couldn't unblank LG TV (${dev}) after soft display sleep:`, e)
        })
      }
    } else {
      sendLGTVCommand("-screenon").catch((e) => {
        console.error("Couldn't unblank LG TV after soft display sleep:", e)
      })
    }
  }

  if (softSleepUsedDDC) {
    const ddcIds = softSleepUsedDDCIds
    softSleepUsedDDC = false
    softSleepUsedDDCIds = null
    for (const monitor of Object.values(monitors || {})) {
      try {
        if (ddcIds && !ddcIds.has(monitor?.id)) continue
        if (monitor?.type === "ddcci" && monitor?.hwid) {
          monitorsThread.send({
            type: "vcp",
            monitor: monitor.hwid.join("#"),
            code: 0xD6,
            value: 1
          })
        }
      } catch {}
    }
  }

  if (!options.skipBrightnessRestore) {
    const savedIds = Object.keys(softSleepSavedBrightness)
    if (savedIds.length > 0) {
      for (const monitorId of savedIds) {
        try {
          updateBrightness(monitorId, softSleepSavedBrightness[monitorId])
        } catch {}
      }
      sendToAllWindows('monitors-updated', monitors)
    } else {
      setKnownBrightness(false)
    }
  }
  softSleepSavedBrightness = {}
}

function sleepDisplays(mode = "ps", delayMS = 333, options = {}) {
  try {
    if(sleepTimeout) clearTimeout(sleepTimeout);
    sleepTimeout = setTimeout(async () => {
      sleepTimeout = false
      await enterSoftDisplaySleep(mode, options)
    }, delayMS)

  } catch (e) {
    console.log(e)
  }
}

async function turnOffDisplayDDC(hwid, toggle = false) {
  try {
    await waitForMonitorWorkerIdle()
    const offVal = parseInt(settings.ddcPowerOffValue)
    if (toggle) {
      const currentValue = await getVCP(hwid, 0xD6)
      if (currentValue > 1) {
        monitorsThread.send({
          type: "vcp",
          monitor: hwid,
          code: 0xD6,
          value: 1
        })
        return true
      }
    }
    if (offVal === 4 || offVal === 6) {
      monitorsThread.send({
        type: "vcp",
        monitor: hwid,
        code: 0xD6,
        value: 4
      })
    }
    if (offVal === 5 || offVal === 6) {
      monitorsThread.send({
        type: "vcp",
        monitor: hwid,
        code: 0xD6,
        value: 5
      })
    }
  } catch (e) {
    console.log("turnOffDisplayDDC failed", e)
  }
}




function readInstanceName(insName) {
  return insName.replace(/&amp;/g, '&').split("\\")
}


//
//
//    IPC Events
//
//

ipcMain.on('request-colors', () => {
  sendToAllWindows('update-colors', getAccentColors())
  getThemeRegistry()
})

ipcMain.on('update-brightness', function (event, data) {
  setRecentlyInteracted(true)
  const index = data?.index
  const targetMonitor = (typeof index === "string" && index * 1 != index)
    ? Object.values(monitors).find((display) => display?.id?.indexOf(index) === 0)
    : monitors?.[index]

  if (targetMonitor && isLGTVMonitor(targetMonitor) && !(targetMonitor.hdr === "active" && settings.sdrAsMainSliderDisplays?.[targetMonitor.key])) {
    if (settings.hideDisplays?.[targetMonitor.key] !== true && !shouldSkipDisplay(targetMonitor)) {
      const parsedLevel = Number(data?.level)
      if (Number.isFinite(parsedLevel)) {
        const clamped = minMax(Math.round(parsedLevel))
        const deviceKey = getLGTVDeviceKeyForMonitor(targetMonitor, monitors)
        targetMonitor.brightness = clamped
        targetMonitor.brightnessRaw = clamped
        targetMonitor.brightnessMax = 100
        targetMonitor.lgtvSynced = true
        lastKnownLGTVBrightness = updateLGTVBrightnessMap(
          lastKnownLGTVBrightness,
          clamped,
          deviceKey,
          getConnectedLGTVCount()
        )
        sendLGTVBrightnessUpdate({ skipPanelBroadcast: true })
        updateKnownDisplays()
        notifySettingsMonitorsUpdated()
        scheduleLGTVBacklightWrite({ [deviceKey]: clamped })
      }
    }
  } else {
    updateBrightness(data.index, data.level)
  }

  // If overlay is visible, keep it open
  if (hotkeyOverlayTimeout) {
    hotkeyOverlayStart()
  }
})

ipcMain.on('request-monitors', function (event, arg) {
  sendToAllWindows("monitors-updated", monitors)
  //refreshMonitors(false, true)
})

ipcMain.on('full-refresh', function (event, forceUpdate = false) {
  refreshMonitors(true).then(() => {
    if (forceUpdate) {
      sendToAllWindows('monitors-updated', monitors)
    }
  })
})

ipcMain.on('flush-vcp-cache', function (event) {
  monitorsThread.send({
    type: "flushvcp"
  })
})

ipcMain.on('get-sliders-locked', () => {
  sendToAllWindows('sliders-locked', slidersLocked)
})

ipcMain.on('open-settings', createSettings)

function getSenderLogTag(sender) {
  try {
    if (sender === mainWindow?.webContents) return "PANEL";
    if (sender === settingsWindow?.webContents) return "SETTINGS";
    if (sender === introWindow?.webContents) return "INTRO";
  } catch (e) { }
  return "WIN"
}

ipcMain.on('log', (e, msg) => logger.logAs(getSenderLogTag(e.sender), msg))

ipcMain.on('pause-updates', pauseMonitorUpdates)

ipcMain.on('open-url', (event, url) => {
  if (url === "ms-store") {
    require("electron").shell.openExternal("ms-windows-store://pdp/?productid=9PLJWWSV01LK")
  } else if (url === "privacy-policy") {
    require("electron").shell.openExternal("https://twinkletray.com/privacy-policy.html")
  } else if (url === "troubleshooting-features") {
    require("electron").shell.openExternal("https://github.com/xanderfrangos/twinkle-tray/wiki/Display-Detection-&-Support-Issues#disabling-monitor-detection-methods-available-in-v1140")
  } else if (url === "lgtv-companion") {
    require("electron").shell.openExternal("https://github.com/JPersson77/LGTVCompanion")
  } else if (url === "windows-display-settings") {
    require("electron").shell.openExternal("ms-settings:display")
  }
})

ipcMain.on('get-update', (event, version) => {
  latestVersion.error = false
  getLatestUpdate(version)
})

ipcMain.on('panel-height', (event, height) => {
  if (panelState === "overlay") return;
  panelSize.height = height + (settings?.isWin11 ? 24 : 0)
  panelSize.width = 356 + (settings?.isWin11 ? 24 : 0)
  if (panelSize.visible && !isAnimatingPanel) {
    repositionPanel()
  }
})

ipcMain.on('panel-hidden', () => {
  sendToAllWindows("display-mode", "normal")
  panelState = "hidden"
  if (settings.killWhenIdle) mainWindow.close()
})

ipcMain.on('blur-panel', () => {
  if (mainWindow) mainWindow.blur();
})

ipcMain.on('show-acrylic', () => {
  if (settings.useAcrylic && !settings.useNativeAnimation) {
    if (lastTheme && lastTheme.ColorPrevalence) {
      tryVibrancy(mainWindow, { theme: getAccentColors().dark + (settings.useAcrylic ? "D0" : "70"), effect: (settings.useAcrylic ? "acrylic" : "blur") })
    } else {
      tryVibrancy(mainWindow, { theme: (lastTheme && nativeTheme.themeSource === "light" ? (settings.useAcrylic ? "#DBDBDBDD" : "#DBDBDB70") : (settings.useAcrylic ? "#292929DD" : "#29292970")), effect: (settings.useAcrylic ? "acrylic" : "blur") })
    }
  } else {
    tryVibrancy(mainWindow, false)
    mainWindow.setBackgroundColor("#00000000")
  }
  sendToAllWindows("set-acrylic-show")
})

ipcMain.on('apply-last-known-monitors', () => { setKnownBrightness() })

ipcMain.on('sleep-displays', () => sleepDisplays(settings.sleepAction, 1000))
ipcMain.on('sleep-display', (e, hwid) => turnOffDisplayDDC(hwid, true))
ipcMain.on('set-volume', (e, values) => {
  if (!Number.isInteger(values.value) || values.value < 0 || values.value > 0xFFFF) return
  setRecentlyInteracted(true)
  updateBrightnessThrottle(values.monitor, values.value, false, true, "volume-raw")
})

ipcMain.on('set-vcp', (e, values) => {
  const raw = (values.raw === true)
  if (raw && (!Number.isInteger(values.value) || values.value < 0 || values.value > 0xFFFF)) return
  setRecentlyInteracted(true)
  updateBrightnessThrottle(values.monitor, values.value, false, true, values.code, raw)
})
ipcMain.on('set-sdr-brightness', (e, values) => {
  setRecentlyInteracted(true)
  updateBrightnessThrottle(values.monitor, values.value, false, true, "sdr")
})
ipcMain.on('set-gamma-brightness', (e, values) => {
  setRecentlyInteracted(true)
  setGammaBrightnessThrottle(values.monitor, values.value)
})

ipcMain.on('get-window-history', () => sendToAllWindows('window-history', windowHistory))

ipcMain.on('save-report', async () => {
  try {
    monitorsThread.send({
      type: "getReport"
    })

    monitorsThread.once("getReport", data => {
      require('electron').dialog.showSaveDialog({
        title: "Save report",
        buttonLabel: 'Save file',
        defaultPath: app.getPath("desktop") + `\\tt-report-${Date.now()}.txt`,
        filters: [{
          name: ".txt",
          extensions: ["txt"]
        }]
    }).then(result => {
      if(result?.filePath) {
        fs.writeFileSync(result.filePath, JSON.stringify(data, null, '\t'))
      }
    })
    })
  } catch (e) {
    reject("getReport failed to send.")
  }
})


//
//
//    Initialize Panel
//
//

let panelState = "hidden"
let panelReady = false

function createPanel(toggleOnLoad = false, startLocked = false, showOnLoad = true) {

  console.log("Creating panel...")

  mainWindow = new BrowserWindow({
    width: panelSize.width,
    height: panelSize.height,
    x: 0,
    y: 0,
    minHeight: 0,
    minWidth: 0,
    backgroundColor: "#00000000",
    frame: false,
    transparent: true,
    show: false,
    alwaysOnTop: false,
    skipTaskbar: true,
    resizable: false,
    type: "toolbar",
    title: "Twinkle Tray Flyout",
    maximizable: false,
    minimizable: false,
    webPreferences: {
      preload: path.join(__dirname, 'panel-preload.js'),
      devTools: settings.isDev,
      nodeIntegration: true,
      contextIsolation: false,
      plugins: false,
      backgroundThrottling: (settings.disableThrottling ? false : true),
      spellcheck: false,
      webgl: false,
      enableWebSQL: false,
      v8CacheOptions: "none",
      zoomFactor: 1.0,
      additionalArguments: ["jsVars" + Buffer.from(JSON.stringify({
        appName: app.name,
        appVersion: appVersion,
        appVersionTag: appVersionTag,
        appBuild: appBuildShort,
        slidersLocked: startLocked
      })).toString('base64')],
      allowRunningInsecureContent: true,
      webSecurity: false
    }
  });

  mainWindow.loadURL(
    isDev
      ? "http://localhost:3000/index.html"
      : `file://${path.join(__dirname, "../build/index.html")}`
  );

  mainWindow.on("closed", () => {
    console.log("~~~~~ MAIN WINDOW CLOSED ~~~~~~")
    PowerEvents.unregisterPowerSettingNotifications()
    BrightnessKeys.unregister()
    nativeBrightnessKeysRegistered = false
    stopNativeBrightnessKeyRepeat()
    mainWindow = null
  });
  mainWindow.on("minimize", () => { console.log("~~~~~ MAIN WINDOW MINIMIZED ~~~~~~") });
  mainWindow.on("restore", () => { console.log("~~~~~ MAIN WINDOW RESTORED ~~~~~~") });

  mainWindow.once('ready-to-show', () => {
    if (mainWindow) {
      mainWindow.setMenu(windowMenu)

      panelReady = true
      console.log("Panel ready!")
      createTray()

      if(showOnLoad) showPanel(false);

      setTimeout(() => {
        if(!mainWindow) return false;
        if (!settings.useAcrylic || settings.isWin11) {
          tryVibrancy(mainWindow, false)
          mainWindow.setBackgroundColor("#00000000")
        }
      }, 100)

      if (toggleOnLoad) setTimeout(() => { toggleTray(false) }, 33);
    }
  })

  mainWindow.on("blur", () => {
    // Only run when not in an overlay
    if (canReposition) {
      if (!mainWindow.webContents.isDevToolsOpened()) {
        sendToAllWindows("panelBlur")
        showPanel(false)
      }
    }
  })

  mainWindow.on('move', (e) => {
    try {
      e.preventDefault()
      sendToAllWindows('panel-position', mainWindow.getPosition())
    } catch (e) { }
  })

  mainWindow.on('resize', (e) => {
    try {
      e.preventDefault()
      sendToAllWindows('panel-position', mainWindow.getPosition())
    } catch (e) { }
  })

  mainWindow.webContents.once('dom-ready', () => {
    try {
      sendToAllWindows('monitors-updated', monitors)
      // Do full refreshes shortly after startup in case Windows isn't ready.

      setTimeout(sendMicaWallpaper, 1000)
      sendToAllWindows('panel-position', mainWindow.getPosition())
    } catch (e) { }
  })

  mainWindow.hookWindowMessage(126, (wParam, lParam) => {
    if(settings.useWmDisplayChangeEvent && !settings.disablePowerNotifications) handleMetricsChange("wm_displaychange")
  })

  // WM_INPUT: HID Consumer Control brightness increment/decrement reports.
  mainWindow.hookWindowMessage(0x00FF, (wParam, lParam) => {
    try {
      handleNativeBrightnessKey(BrightnessKeys.getKey(lParam.readBigUInt64LE(0)))
    } catch(e) {
      console.log("Couldn't process native brightness key:", e)
    }
  })

  // WM_POWERBROADCAST
  mainWindow.hookWindowMessage(0x218, (wParam, lParam) => {
    if(settings.disablePowerNotifications) return false;
    if(wParam.readUInt32LE() !== 32787) return false;
    // PBT_POWERSETTINGCHANGE

    const setting = PowerEvents.getPowerSetting(lParam.readBigUInt64LE(0))
    if(setting.name !== "" || setting.guid) {
      console.log(`Event: ${setting.name || setting.guid} (${setting.data})`)
    }

    if(setting.name === "GUID_SESSION_USER_PRESENCE") {
      if(!settings.useGuidPresenceEvent) return false;
      if(setting.data === 2) {
        // Idle
        if(!isWindowsUserIdle) {
          console.log("Displays have gone to sleep.")

          // If we were about to do a hardware event, stop.
          if (handleChangeTimeout1) clearTimeout(handleChangeTimeout1);
          if (handleChangeTimeout2) clearTimeout(handleChangeTimeout2);
          //if(!isUserIdle) startIdleCheckShort();
        }
        isWindowsUserIdle = true
      } else if(setting.data === 0) {
        // Active
        if(isWindowsUserIdle) {
          isWindowsUserIdle = false
          console.log("Displays have woken up.")
          if(monitorThreadStartDeferred) startMonitorThread();
          recentlyWokeUp = true
          handleMetricsChange("GUID_SESSION_USER_PRESENCE")
          if(!resumeRecoveryInProgress) clearRecentlyWokeUpLater()
        }
      }
    } else if(setting.name === "GUID_VIDEO_POWERDOWN_TIMEOUT") {
      // "Turn off my screen after"
    } else if(setting.name === "GUID_STANDBY_TIMEOUT") {
      // "Make my device sleep after"
    } else if(setting.name === "GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS") {
      // Internal display brightness change
      if(!settings.useGuidBrightnessEvent) return false;
      if(!ignoreBrightnessEvent) {
        for(const hwid2 in monitors) {
          const monitor = monitors[hwid2]
          // The slider drives the ramp on these, so the backlight isn't its value
          if(monitor.type === "wmi" && !usesGammaSlider(monitor)) {
            const normalized = normalizeBrightness(setting.data, true, monitor.min, monitor.max, monitor.calibration)
            monitor.brightness = normalized
            monitor.brightnessRaw = setting.data

            // Map hardware back into the extended slider range
            if(usesExtendedMinimum(monitor)) {
              releaseExtendedMinimumRamp(monitor, normalized)
              monitor.brightness = getExtendedMinimumLevel(monitor, normalized)
            }
          }
        }
        setTrayPercent()
        sendToAllWindows('monitors-updated', monitors)
      }
    }
  })

  // WM_SYSCOMMAND
  mainWindow.hookWindowMessage(0x0112, (wParam, lParam) => {
    if(!settings.useScMonitorPowerEvent || settings.disablePowerNotifications) return false;
    if(wParam.readUInt32LE() === 61808) {
      // SC_MONITORPOWER
      if(lParam.readUInt32LE() === 2) {
        // 2 = Display is being shut off
        console.log("Event: SC_MONITORPOWER")
        //if(!isUserIdle) startIdleCheckShort();
      }
    }
  })

  if(!settings.disablePowerNotifications) PowerEvents.registerPowerSettingNotifications(getMainWindowHandle())
  applyNativeBrightnessKeys()

}

function currentOverlayType() {
  let overlayType = currentProfile?.overlayType
  if(!overlayType || overlayType == "normal") {
    overlayType = settings.defaultOverlayType
  }
  console.log(`overlayType: ${overlayType}`)
  return overlayType
}

function setAlwaysOnTop(onTop = true) {
  if (!mainWindow) return false;
  if (onTop) {
    if(currentOverlayType() === "aggressive") {
      mainWindow.setAlwaysOnTop(true, 'screen-saver')
      if(settingsWindow?.isMinimized() === false) {
        settingsWindow?.minimize() // Workaround for weird bug when settings window is open
      }
    } else {
      mainWindow.setAlwaysOnTop(true, 'modal-panel')
    }
  } else {
    mainWindow.setAlwaysOnTop(false)
  }
  return true
}

function destroyPanel() {
  if (mainWindow) {
    mainWindow.destroy()
    mainWindow = null
  }
}

let restartingPanel = false
function restartPanel(show = false) {
  console.log("Function: restartPanel");
  if(restartingPanel) {
    console.log("Function: restartPanel: already restarting")
    return false
  }
  restartingPanel = true
  if (mainWindow) {
    mainWindow.setBounds({ x: 0, y: 0, width: 0, height: 0 })
    mainWindow.setOpacity(1)
    //mainWindow.restore()
    mainWindow.showInactive()
  }
  destroyPanel()
  createPanel(show, false, false)
  restartingPanel = false
}

function getPrimaryDisplay() {
  let displays = screen.getAllDisplays()
  // Use coordinate (0,0) to choose the primary display.
  let primaryDisplay = displays.find((display) => {
    return display.bounds.x == 0 && display.bounds.y == 0
  })

  // Fall back on previous logic if none is found.
  if (!primaryDisplay) primaryDisplay = displays.find((display) => {
    return display.bounds.x == 0 || display.bounds.y == 0
  })

  if (tray) {
    try {
      let trayBounds = tray.getBounds()
      let foundDisplay = displays.find(d => {
        return (trayBounds.x >= d.bounds.x && trayBounds.x <= d.bounds.x + d.bounds.width && trayBounds.y >= d.bounds.y && trayBounds.y <= d.bounds.y + d.bounds.height)
      })
      if (foundDisplay) primaryDisplay = foundDisplay;
    } catch (e) { }
  }
  return primaryDisplay
}



let detectedTaskbarPos = false
let detectedTaskbarHeight = false
let detectedTaskbarHide = false
let canReposition = true
function repositionPanel() {
  try {

    if (!canReposition) {
      mainWindow.setBounds({
        width: panelSize.width,
        height: panelSize.height
      })
      return false
    }
    let primaryDisplay = getPrimaryDisplay()

    const taskbarPosition = () => {
      let primaryDisplay = getPrimaryDisplay()

      const bounds = primaryDisplay.bounds
      const workArea = primaryDisplay.workArea
      let gap = 0
      let position = "BOTTOM"
      if (bounds.x < workArea.x) {
        position = "LEFT"
        gap = bounds.width - workArea.width
      } else if (bounds.y < workArea.y) {
        position = "TOP"
        gap = bounds.height - workArea.height
      } else if (bounds.width > workArea.width) {
        position = "RIGHT"
        gap = bounds.width - workArea.width
      } else {
        position = "BOTTOM"
        gap = bounds.height - workArea.height
      }

      // Use taskbar position from registry if auto-hide is on
      if (detectedTaskbarHide) {
        position = detectedTaskbarPos
        if (position === "TOP" || position === "BOTTOM") {
          gap = detectedTaskbarHeight
        }
      }

      if (typeof settings.overrideTaskbarPosition === "string") {
        const pos = settings.overrideTaskbarPosition.toUpperCase()
        if (pos === "BOTTOM" || pos === "TOP" || pos === "LEFT" || pos === "RIGHT") {
          position = pos
        }
      }

      if (typeof settings.overrideTaskbarGap === "number") {
        gap = settings.overrideTaskbarGap
        console.log(gap)
      }

      return { position, gap }
    }

    const taskbar = taskbarPosition()
    panelSize.taskbar = taskbar
    sendToAllWindows('taskbar', taskbar)

    if (mainWindow && !isAnimatingPanel) {
      // Check if taskbar is actually taking up space on the primary display.
      // This handles per-monitor auto-hide mods (e.g., Windhawk) where the global
      // auto-hide registry setting doesn't reflect the actual state on each monitor.
      const taskbarActuallyHidden = (taskbar.position === "BOTTOM" || taskbar.position === "TOP")
        ? primaryDisplay.bounds.height === primaryDisplay.workArea.height
        : primaryDisplay.bounds.width === primaryDisplay.workArea.width

      if (taskbar.position == "LEFT") {
        mainWindow.setBounds({
          width: panelSize.width,
          height: panelSize.height,
          x: primaryDisplay.bounds.x + taskbar.gap,
          y: primaryDisplay.bounds.y + primaryDisplay.workArea.height - panelSize.height
        })
      } else if (taskbar.position == "TOP") {
        mainWindow.setBounds({
          width: panelSize.width,
          height: panelSize.height,
          x: primaryDisplay.bounds.x + primaryDisplay.workArea.width - panelSize.width,
          y: primaryDisplay.bounds.y + taskbar.gap
        })
      } else if (taskbarActuallyHidden && taskbar.position == "BOTTOM") {
        // Edge case for auto-hide taskbar (taskbar is truly hidden, not taking up space)
        mainWindow.setBounds({
          width: panelSize.width,
          height: panelSize.height,
          x: primaryDisplay.bounds.x + primaryDisplay.workArea.width - panelSize.width,
          y: primaryDisplay.bounds.y + primaryDisplay.workArea.height - panelSize.height - taskbar.gap
        })
      } else {
        mainWindow.setBounds({
          width: panelSize.width,
          height: panelSize.height,
          x: primaryDisplay.bounds.x + primaryDisplay.workArea.width - panelSize.width,
          y: primaryDisplay.bounds.y + primaryDisplay.bounds.height - panelSize.height - taskbar.gap
        })
      }
      panelSize.base = mainWindow.getBounds().y
    }

    sendToAllWindows('panel-position', mainWindow.getPosition())
  } catch (e) {
    console.log("Couldn't reposition panel", e)
  }
}



let forcedFocusID = 0n
let currentProfile
const ignoreAppList = [
  "twinkletray.exe",
  "explorer.exe",
  "electron.exe"
]
const windowHistory = []
let preProfileBrightness = {}
let focusTrackingID = 0
function startFocusTracking() {
  if(focusTrackingID) return false; // Already tracking

  focusTrackingID = ActiveWindow.subscribe(async window => {
    if (!window) return false;
    if (settings.profiles?.length == 0) return false;

    const hwnd = WindowUtils.getForegroundWindow()
    const profile = windowMatchesProfile(window)

    if (ignoreAppList.includes(path.basename(window.path)) === false) {
      // Remove from history if exists
      const isInHistory = windowHistory.find((w, idx) => {
        if (w.path === window.path) {
          windowHistory.splice(idx, 1)
          return true
        }
        return false
      })

      // Add current window
      windowHistory.unshift({
        app: window.application,
        path: window.path
      })

      // Limit history
      while (windowHistory.length > 8) windowHistory.pop();
      sendToAllWindows('window-history', windowHistory)
    }

    if (forcedFocusID > 0n && forcedFocusID !== hwnd && hwnd !== getMainWindowHandle()) {
      // This is the overlay
      // We're going to force focus back to the previous window
      trySetForegroundWindow(hwnd)
    } else if (profile?.setBrightness) {
      // Set brightness, if available

      // First, save current brightness for later
      await updateKnownDisplays(true, true)
      preProfileBrightness = Object.assign({}, lastKnownDisplays)

      // Then apply user profile brightness
      applyProfileBrightness(profile)
    } else if (currentProfile?.setBrightness) {
      // Last profile had brightness settings
      // So we should restore the last known brightness
      applyProfile(preProfileBrightness, false)
    }
    currentProfile = profile
  })

  console.log(`Starting focus tracking... (#${focusTrackingID})`)
}

function stopFocusTracking() {
  if (focusTrackingID) {
    console.log("Stopping focus tracking...")
    ActiveWindow.unsubscribe(focusTrackingID)
    focusTrackingID = 0
  }
}

function windowMatchesProfile(window) {
  if (!window) return false;
  let foundProfile
  if (settings.profiles?.length && window.path?.length) {
    for (const profile of settings.profiles) {
      if(profile.path?.length) {
        for (const path of profile.path.split(',')) {
          if (window.path.toLowerCase().indexOf(path.trim().toLowerCase()) > -1) {
            foundProfile = profile
          }
        }
      }
    }
  }
  if(foundProfile) console.log(`Matched window to profile ${foundProfile.name}`);
  return foundProfile
}

function applyProfileBrightness(profile) {
  try {
    Object.values(monitors)?.forEach(monitor => {
      // Displays whose slider was never moved have no stored level. Use the 50 the settings slider shows.
      const level = profile.monitors?.[monitor.id]
      updateBrightness(monitor.id, (Number.isFinite(level) ? level : 50), true, "brightness")
    })
    sendToAllWindows('monitors-updated', monitors)
  } catch (e) {
    console.log("Error applying profile brightness", e)
  }
}

function getMainWindowHandle() {
  try {
    return mainWindow.getNativeWindowHandle().readBigUInt64LE()
  } catch (e) {
    return 0n
  }
}







/*


    Brightness panel animations


*/



let panelAnimationInterval = false
let shouldAnimatePanel = false
let isAnimatingPanel = false
let panelHeight = 0
let panelMaxHeight = 80
let panelTransitionTime = 0.35
let currentPanelTime = 0
let startPanelTime = process.hrtime.bigint()
let lastPanelTime = process.hrtime.bigint()
let primaryRefreshRate = 59.97
let primaryDPI = 1
let mainWindowHandle
let easeOutQuad = t => 1 + (--t) * t * t * t * t

// Set brightness panel state (visible or not)
function showPanel(show = true, height = 300) {

  if (show) {
    // Show panel
    if (startHideTimeout) clearTimeout(startHideTimeout); // Reset "hide" timeout
    startHideTimeout = null
    mainWindow.restore()
    mainWindowHandle = mainWindow.getNativeWindowHandle().readBigUInt64LE(0)
    repositionPanel()
    panelHeight = height
    panelSize.visible = true

    panelSize.bounds = screen.dipToScreenRect(mainWindow, mainWindow.getBounds())
    panelSize.bounds = mainWindow.getBounds()
    primaryDPI = screen.getPrimaryDisplay().scaleFactor
    panelHeight = panelHeight * primaryDPI

    if (settings.useNativeAnimation && settings.useAcrylic && lastTheme.EnableTransparency) {
      // Acrylic + Native Animation
      if (lastTheme && lastTheme.ColorPrevalence) {
        tryVibrancy(mainWindow, { theme: getAccentColors().dark + (settings.useAcrylic ? "D0" : "70"), effect: (settings.useAcrylic ? "acrylic" : "blur") })
      } else {
        tryVibrancy(mainWindow, { theme: (lastTheme && lastTheme.SystemUsesLightTheme ? (settings.useAcrylic ? "#DBDBDBDD" : "#DBDBDB70") : (settings.useAcrylic ? "#292929DD" : "#29292970")), effect: (settings.useAcrylic ? "acrylic" : "blur") })
      }
      startPanelAnimation()
    } else {
      // No blur, or CSS Animation
      tryVibrancy(mainWindow, false)
      mainWindow.setBackgroundColor("#00000000")
      if (panelSize.taskbar.position === "TOP") {
        // Top
        setWindowPos(mainWindowHandle, -2, panelSize.bounds.x * primaryDPI, ((panelSize.base) * primaryDPI), panelSize.bounds.width * primaryDPI, panelHeight, 0x0400)
      } else {
        // Bottom, left, right
        mainWindow.show()
        mainWindow.setBounds(panelSize.bounds)
      }
    }

    setAlwaysOnTop(true)
    mainWindow.focus()

    // Resume mouse events if disabled
    pauseMouseEvents(false)
    mainWindow.setOpacity(1)
    mainWindow.show()
    sendToAllWindows('panel-position', mainWindow.getPosition())
    sendToAllWindows("playPanelAnimation")

  } else {
    // Hide panel
    setAlwaysOnTop(false)
    panelSize.visible = false
    clearInterval(panelAnimationInterval)
    panelAnimationInterval = false
    shouldAnimatePanel = false
    isAnimatingPanel = false
    sendToAllWindows("display-mode", "normal")
    panelState = "hidden"
    sendToAllWindows("closePanelAnimation")
    if (!settings.useAcrylic || !settings.useNativeAnimation) {
      tryVibrancy(mainWindow, false)
    }
    // Pause mouse events
    pauseMouseEvents(true)
    if(mainWindow.isVisible) startHidePanel();
  }
}

function trySetForegroundWindow(hwnd) {
  if (!hwnd) return false;
  try {
    console.log("trySetForegroundWindow: " + hwnd)
    WindowUtils.setForegroundWindow(hwnd)
  } catch (e) {
    console.log("Couldn't focus window", e)
  }
}

let startHideTimeout
function startHidePanel() {
  if (!startHideTimeout) {
    startHideTimeout = setTimeout(() => {
      if (mainWindow) {
        mainWindow.minimize();
      }
      startHideTimeout = null
    }, 100)

    if (mainWindow) mainWindow.setOpacity(0);
  }
}

// Begins panel opening animation
async function startPanelAnimation() {
  if (!shouldAnimatePanel) {

    // Set to animating
    shouldAnimatePanel = true
    isAnimatingPanel = true

    // Reset timing variables
    startPanelTime = process.hrtime.bigint()
    currentPanelTime = -1

    // Get refresh rate of primary display
    // This allows the animation to play no more than the refresh rate
    primaryRefreshRate = await refreshCtx.findVerticalRefreshRateForDisplayPoint(0, 0)

    // Start animation interval after a short delay
    // This avoids jank from React updating the DOM
    if (!panelAnimationInterval)
      setTimeout(() => {
        if (!panelAnimationInterval)
          panelAnimationInterval = setTimeout(doAnimationStep, 1000 / 600)
      }, 100)
  }
}

// Borrowed some of this animation logic from @djsweet
function hrtimeDeltaForFrequency(freq) {
  return BigInt(Math.ceil(1000000000 / freq));
}
let busy = false
function doAnimationStep() {

  // If animation has been requested to stop, kill it
  if (!isAnimatingPanel) {
    clearInterval(panelAnimationInterval)
    panelAnimationInterval = false
    shouldAnimatePanel = false
    return false
  }

  if (currentPanelTime === -1) {
    startPanelTime = process.hrtime.bigint()
    currentPanelTime = 0
  }
  // Limit updates to specific interval

  const now = process.hrtime.bigint()
  if (!busy && now > lastPanelTime + hrtimeDeltaForFrequency(primaryRefreshRate * (settings.useAcrylic ? 1 : 2) || 59.97)) {

    lastPanelTime = now
    currentPanelTime = Number(Number(now - startPanelTime) / 1000000000)

    // Check if at end of animation
    if (currentPanelTime >= panelTransitionTime) {
      // Stop animation
      isAnimatingPanel = false
      shouldAnimatePanel = false
      // Stop at 100%
      currentPanelTime = panelTransitionTime
      clearInterval(panelAnimationInterval)
      panelAnimationInterval = false
    }

    // LERP height and opacity
    let calculatedHeight = panelHeight - (panelMaxHeight * primaryDPI) + Math.round(easeOutQuad(currentPanelTime / panelTransitionTime) * (panelMaxHeight * primaryDPI))
    let calculatedOpacity = (Math.round(Math.min(1, currentPanelTime / (panelTransitionTime / 6)) * 100) / 100)

    // Apply panel size

    busy = true
    if (panelSize.taskbar.position === "TOP") {
      // Top
      setWindowPos(mainWindowHandle, -2, panelSize.bounds.x * primaryDPI, ((panelSize.base) * primaryDPI), panelSize.bounds.width * primaryDPI, calculatedHeight, 0x0400)
    } else {
      // Bottom, left, right
      setWindowPos(mainWindowHandle, -2, panelSize.bounds.x * primaryDPI, ((panelSize.base) * primaryDPI) + (panelHeight - calculatedHeight), panelSize.bounds.width * primaryDPI, calculatedHeight + (6 * primaryDPI * (settings.useAcrylic ? 0 : 1)), 0x0400)
    }

    // Stop opacity updates if at 1 already
    if (mainWindow.getOpacity() < 1)
      mainWindow.setOpacity(calculatedOpacity)
    busy = false
  }

  if (isAnimatingPanel) {
    panelAnimationInterval = setTimeout(doAnimationStep, 1000 / (primaryRefreshRate * (settings.useAcrylic ? 1 : 2) || 59.97))
  } else {
    repositionPanel()
  }
}








// Local Parcel server
if(isDev) {
  console.log("Starting Parcel bundler server...")
  require("./parcelAPI")("dev", 1)
}

app.on("ready", async () => {
  startSystemSleepPrevention()
  await getAllLanguages()
  await getThemeRegistry()
  //readSettings()
  getLocalization()
  showIntro()
  createPanel(false, true)

  await doWMIBridgeTest()
  // Windows may already say the user is away, so the monitors may be off. The
  // power event handler starts the process when the screens wake, and the
  // startup steps below run once it's ready.
  if (!startMonitorThread() && isWindowsUserIdle) {
    console.log("Displays are off. Starting the monitor thread when they wake.")
    monitorThreadStartDeferred = true
  }
  monitorsThread.once("ready", async () => {

    monitorsThread.send({
      type: "localization",
      localization: {
        GENERIC_DISPLAY_SINGLE: T.getString("GENERIC_DISPLAY_SINGLE")
      }
    })

    isRefreshing = false
    await refreshMonitors(true, true, false, hasEnabledLinkedFeatures())
    if (hasConnectedLGTV()) {
      readLGTVBacklight().then(() => sendLGTVBrightnessUpdate()).catch(() => {})
    }

    if (settings.brightnessAtStartup) setKnownBrightness();
    if (settings.checkTimeAtStartup) {
      lastTimeEvent = false;
      setTimeout(() => handleBackgroundUpdate(true), 3500)
    }
    restartBackgroundUpdate()
  
    // Set startup grace period to prevent delayed handlers from overwriting current brightness
    isStartupGracePeriod = true
    setTimeout(() => {
      isStartupGracePeriod = false
      console.log("Startup grace period ended")
    }, 30000) // 30 seconds grace period
  
    setTimeout(addEventListeners, 5000)
  })

})

app.on("window-all-closed", () => {
  //app.quit();
});

app.on("activate", () => {
  if (mainWindow === null) {
    //createPanel(true);
  }
});

app.on('quit', () => {
  restoreGammaRampsOnQuit()
  try {
    PowerEvents.unregisterPowerSettingNotifications()
    BrightnessKeys.unregister()
    nativeBrightnessKeysRegistered = false
    stopNativeBrightnessKeyRepeat()
    tray?.destroy()
  } catch (e) {

  }
  logger.closeLogger()
})



//
//
//    Tray
//
//

function createTray() {
  if (tray != null) return false;

  const { Tray } = require('electron')
  tray = new Tray(getTrayIconPath())
  tray.setToolTip('Twinkle Tray' + (isDev ? " (Dev)" : ""))
  setTrayMenu()
  tray.on("click", async () => toggleTray(true))

  let lastMouseMove = Date.now()
  tray.on('mouse-move', async () => {
    const now = Date.now()
    if (lastMouseMove + 500 > now) return false;
    lastMouseMove = now
    bounds = tray.getBounds()
    bounds = screen.dipToScreenRect(null, bounds)
    tryEagerUpdate(false)
    sendToAllWindows('panel-unsleep')

    if (settings.scrollShortcut) {
      // Start tracking cursor to determine when it leaves the tray
      if (mouseEvents && mouseEvents.getPaused()) {
        pauseMouseEvents(false)
      }
      willPauseMouseEvents()
    }
  })

}

let recreatingTray = false
async function recreateTray() {
  if(recreatingTray) return;
  recreatingTray = true
  tray?.destroy?.()
  tray = null
  createTray()
  recreatingTray = false
}

function setTrayMenu() {
  if (tray === null) return false;

  const contextMenu = Menu.buildFromTemplate([
    getTimeAdjustmentsMenuItem(),
    getDetectIdleMenuItem(),
    getProfilesMenuItem(),
    getPausableSeparatorMenuItem(),
    { label: T.t("GENERIC_REFRESH_DISPLAYS"), type: 'normal', click: () => refreshMonitors(true, true) },
    { label: T.t("GENERIC_SETTINGS"), type: 'normal', click: createSettings },
    { type: 'separator' },
    getDebugTrayMenuItems(),
    { label: T.t("GENERIC_QUIT"), type: 'normal', click: quitApp }
  ])
  tray.setContextMenu(contextMenu)
}

function getPausableSeparatorMenuItem() {
  if (settings.detectIdleTimeEnabled || settings.adjustmentTimes.length > 0) {
    return { type: 'separator' }
  }
  return { label: "", visible: false }
}

function getTimeAdjustmentsMenuItem() {
  if (settings.adjustmentTimes?.length) {
    return { label: T.t("GENERIC_PAUSE_TOD"), type: 'checkbox', click: (e) => tempSettings.pauseTimeAdjustments = e.checked }
  }
  return { label: "", visible: false }
}

function getDetectIdleMenuItem() {
  if (settings.detectIdleTimeEnabled) {
    return { label: T.t("GENERIC_PAUSE_IDLE"), type: 'checkbox', click: (e) => tempSettings.pauseIdleDetection = e.checked }
  }
  return { label: "", visible: false }
}

function getProfilesMenuItem() {
  try {
    if(settings.profiles?.length) {
      const profiles = []
      for(const profile of settings.profiles) {
        if(profile.showInMenu && profile.setBrightness) {
          profiles.push({ label: profile.name, type: 'normal', click: (e) => applyProfileBrightness(profile) })
        }
      }
      if(profiles.length) {
        const submenu = Menu.buildFromTemplate(profiles)
        return { label: T.t("SETTINGS_PROFILES_TITLE"), submenu: submenu }
      }
    }
  } catch(e) { }
  return { label: "", visible: false }
}

function getDebugTrayMenuItems() {
  return {
    label: "DEBUG", visible: (settings.isDev ? true : false), submenu: [
      { label: "RESTART PANEL", type: 'normal', click: () => restartPanel() },
      { label: "RECREATE TRAY", type: 'normal', click: () => recreateTray() },
      { label: "MINIMIZE PANEL", type: 'normal', click: () => mainWindow?.minimize() },
      { label: "HIDE PANEL", type: 'normal', click: () => showPanel(false) },
      { label: "OPACITY 0", type: 'normal', click: () => mainWindow?.setOpacity(0) },
      { label: "OPACITY 1", type: 'normal', click: () => mainWindow?.setOpacity(1) },
      { label: "DO CURRENT TOD", type: 'normal', click: () => applyCurrentAdjustmentEvent(true) },
      { label: "REMOVE ACRYLIC", type: 'normal', click: () => tryVibrancy(mainWindow, false) },
      { label: "PAUSE MOUSE", type: 'normal', click: () => pauseMouseEvents(true) },
      { label: "LAST ACTIVE WIN", type: 'normal', click: () => trySetForegroundWindow(forcedFocusID) }
    ]
  }
}

function setTrayPercent() {
  try {
    if (tray) {
      tray.setToolTip(formatTrayTooltip({
        monitors,
        names: settings?.names,
        hideDisplays: settings?.hideDisplays,
        lgtvBrightness: lastKnownLGTVBrightness,
        usesGammaSliderFn: usesGammaSlider,
        isDev
      }))
    }
  } catch (e) {
    console.log(e)
  }
}

let lastEagerUpdate = 0
function tryEagerUpdate(forceRefresh = true) {
  const now = Date.now()
  if (now > lastEagerUpdate + 5000) {
    lastEagerUpdate = now
    if (forceRefresh) {
      refreshMonitors(true, true)
    } else {
      refreshKnownBrightness()
    }
  }
}

// A light read for flyout opens and hotkeys: the current brightness of the
// displays already known, plus the DDC/CI features shown in the flyout. It
// skips the DDC/CI rescan and doesn't hold back changes while it runs. If a
// monitor can't be read, it falls back once to a normal quick refresh, which
// rescans displays.
let knownBrightnessReadPromise = false
function refreshKnownBrightness() {
  // Only refreshes and the capabilities scans after them lock the sliders. If
  // none is running, the lock was left on by mistake.
  if (slidersLocked && !monitorWorkerHasExclusiveWork()) {
    if (!lastCompletedRefresh) {
      // The displays aren't known yet. A full refresh keeps "Detecting
      // displays..." on screen until it ends, where a quick one would show
      // "No compatible displays" while it runs.
      console.log("Sliders were locked before any refresh finished. Running a full refresh.")
      return refreshMonitors(true, true, true)
    }
    console.log("Sliders were locked with no refresh running. Unlocking.")
    setIsRefreshing(false)
  }
  if (knownBrightnessReadPromise) return knownBrightnessReadPromise
  // A running refresh or capabilities scan delivers fresh values itself
  if (isWindowsUserIdle || !monitorsThreadReady || pausedMonitorUpdates || monitorWorkerHasExclusiveWork()) {
    return Promise.resolve(monitors)
  }

  lastRefreshMonitors = Date.now()
  const readStartedAt = Date.now()
  const requestId = `${Date.now()}-${Math.random()}`
  knownBrightnessReadPromise = readKnownBrightnessJob(requestId, {
    readDDC: !!settings.getDDCBrightnessUpdates,
    includeFeatures: "shown"
  }).then(async ({ brightness, unreadable }) => {
    const before = JSON.stringify(monitors)
    applyKnownBrightness(brightness, readStartedAt)
    if (JSON.stringify(monitors) !== before) {
      setTrayPercent()
      sendToAllWindows('monitors-updated', monitors)
    }
    if (unreadable.length) {
      console.log(`Couldn't read brightness for ${unreadable.join(", ")}. Falling back to a quick refresh.`)
      await refreshMonitors(false, true)
    }
  }).catch(async error => {
    console.log("Couldn't read known brightness. Falling back to a quick refresh.", error)
    await refreshMonitors(false, true)
  }).then(() => {
    knownBrightnessReadPromise = false
    return monitors
  })
  return knownBrightnessReadPromise
}

function quitApp() {
  app.quit()
}

const toggleTray = async (doRefresh = true, isOverlay = false) => {

  if (mainWindow == null) {
    createPanel(true)
    return false
  }

  if (isRefreshing) {
    //shouldShowPanel = true
    //return false
  }

  if (doRefresh && !isOverlay) {
    tryEagerUpdate(false)
    if (hasConnectedLGTV() && !lgtvBacklightDebounceTimer && !lgtvBacklightWriteInFlight && Date.now() - lastLGTVEagerRead > 5000) {
      lastLGTVEagerRead = Date.now()
      readLGTVBacklight().catch(() => {})
    }
    getThemeRegistry()
    getSettings()

    // Send accent
    sendToAllWindows('update-colors', getAccentColors())
    if (latestVersion) sendToAllWindows('latest-version', latestVersion);
  }

  if (mainWindow) {
    mainWindow.setBackgroundColor("#00000000")
    if (!isOverlay) {

      // Check if overlay is currently open and deal with that
      if (!canReposition) {
        showPanel(false)
        hotkeyOverlayHide()
        setTimeout(() => {
          sendToAllWindows("overlay-monitor", null)
          sendToAllWindows("display-mode", "normal")
          //toggleTray(doRefresh, isOverlay)
        }, 300)
        return false
      }
      sendMicaWallpaper()
      sendToAllWindows("overlay-monitor", null)
      sendToAllWindows("display-mode", "normal")
      showPanel(true, panelSize.height)
      panelState = "visible"
      mainWindow.focus()
    } else {
      sendToAllWindows("display-mode", "overlay")
      panelState = "overlay"
    }
    sendToAllWindows('request-height')
    mainWindow.webContents.send("tray-clicked")
    mainWindow.setSkipTaskbar(false)
    mainWindow.setSkipTaskbar(true)
  }
}





//
//
//    Intro Window
//
//

let introWindow
function showIntro() {

  // Check if user has already seen the intro
  if (settings.userClosedIntro) {
    return false;
  }

  if (introWindow != null) {
    // Don't make window if already open
    introWindow.focus()
    return false;
  }

  introWindow = new BrowserWindow({
    width: 500,
    height: 650,
    show: false,
    maximizable: false,
    resizable: false,
    minimizable: false,
    frame: false,
    transparent: true,
    icon: './src/assets/logo.ico',
    title: "Twinkle Tray",
    webPreferences: {
      preload: path.join(__dirname, 'intro-preload.js'),
      devTools: settings.isDev,
      nodeIntegration: true,
      zoomFactor: 1.0,
      contextIsolation: false
    }
  });

  introWindow.loadURL(
    isDev
      ? "http://localhost:3000/intro.html"
      : `file://${path.join(__dirname, "../build/intro.html")}`
  );

  introWindow.on("closed", () => (introWindow = null));

  introWindow.once('ready-to-show', () => {
    introWindow.setMenu(windowMenu)
    introWindow.show()
    if (lastTheme) sendToAllWindows('theme-settings', lastTheme)
  })

}

ipcMain.on('close-intro', (event, newSettings) => {
  if (introWindow) {
    introWindow.close()
    writeSettings({ userClosedIntro: true })
  }
})






//
//
//    Settings Window
//
//

let settingsWindow

ipcMain.on("set-native-hotkey-recording", (event, recording) => {
  if(settingsWindow?.webContents.id !== event.sender.id) return;
  nativeHotkeyRecording = Boolean(recording)
  syncNativeBrightnessKeys()
})

function createSettings() {

  if (settingsWindow != null) {
    // Don't make window if already open
    settingsWindow.focus()
    return false;
  }

  const { width, height } = screen.getPrimaryDisplay().workAreaSize

  settingsWindow = new BrowserWindow({
    width: (width >= 1200 ? 1024 : 600),
    height: (height >= 768 ? 720 : 500),
    minHeight: 450,
    minWidth: 600,
    show: false,
    maximizable: true,
    resizable: true,
    minimizable: true,
    backgroundColor: "#00000000",
    frame: false,
    backgroundMaterial: (isReallyWin11_22H2 && settings.isWin11 && settings.useAcrylic ? "mica" : "none"),
    icon: './src/assets/logo.ico',
    title: "Twinkle Tray Settings",
    webPreferences: {
      preload: path.join(__dirname, 'settings-preload.js'),
      devTools: settings.isDev,
      nodeIntegration: true,
      contextIsolation: false,
      allowRunningInsecureContent: true,
      webSecurity: false,
      zoomFactor: 1.0,
      additionalArguments: ["jsVars" + Buffer.from(JSON.stringify({
        appName: app.name,
        appVersion: appVersion,
        appVersionTag: appVersionTag,
        appBuild: appBuildShort,
        settings,
        lastTheme,
        settingsPath,
        useNativeMica: isReallyWin11_22H2
      })).toString('base64')]
    }
  });

  const openExternalHttpUrl = (url) => {
    try {
      const protocol = new URL(url).protocol
      if (protocol === "https:" || protocol === "http:") {
        shell.openExternal(url)
      }
    } catch (e) {
      console.log("Couldn't open external URL", e)
    }
  }

  settingsWindow.webContents.setWindowOpenHandler((edata) => {
    openExternalHttpUrl(edata.url)
    return { action: "deny" };
  });

  // Prevent links from navigating a Node-enabled window.
  settingsWindow.webContents.on('will-navigate', (e, url) => {
    if(url.startsWith("file://") || url.startsWith("http://localhost:3000")) return false;
    e.preventDefault()
    openExternalHttpUrl(url)
  })

  settingsWindow.loadURL(
    isDev
      ? "http://localhost:3000/settings.html"
      : `file://${path.join(__dirname, "../build/settings.html")}`
  );

  settingsWindow.on("closed", () => {
    nativeHotkeyRecording = false
    syncNativeBrightnessKeys()
    settingsWindow = null
  });

  settingsWindow.on("move", sendSettingsBounds)
  settingsWindow.on("resize", sendSettingsBounds)
  settingsWindow.on("maximize", sendSettingsBounds)
  settingsWindow.on("unmaximize", sendSettingsBounds)
  settingsWindow.on("restore", sendSettingsBounds)

  settingsWindow.once('ready-to-show', () => {
    settingsWindow.setMenu(windowMenu)
    // Show after a very short delay to avoid visual bugs
    setTimeout(() => {
      sendMicaWallpaper()
      settingsWindow.show()
    }, 100)
  })

  // Sort Time of Day Adjustments
  // We're doing it here as it's least obtrusive to the UI. Refreshing when re-opening the window.
  if (settings.adjustmentTimes?.length) {
    settings.adjustmentTimes.sort((a, b) => {
      const aVal = Utils.parseTime(a.time)
      const bVal = Utils.parseTime(b.time)
      return aVal - bVal
    })
  }

}

function sendSettingsBounds() {
  const newBounds = settingsWindow.getBounds()
  settingsWindow.webContents.send("settingsWindowMove", [newBounds.x, newBounds.y])
}

// Native Mica (Windows 11 22H2+) replaces the fake wallpaper-based effect
function updateSettingsWindowMaterial() {
  if (!settingsWindow || !isReallyWin11_22H2) return false;
  settingsWindow.setBackgroundMaterial(settings.isWin11 && settings.useAcrylic ? "mica" : "none")
}

ipcMain.on("sendSettingsWindowPos", sendSettingsBounds)
ipcMain.on("windowMinimize", e => {
  BrowserWindow.fromWebContents(e.sender).minimize()
})

ipcMain.on("windowToggleMaximize", e => {
  const window = BrowserWindow.fromWebContents(e.sender);
  if(window.isMaximized()) {
    window.unmaximize()
  } else {
    window.maximize()
  }
})

ipcMain.on("windowClose", e => {
  BrowserWindow.fromWebContents(e.sender).close()
})

//
//
//    App Updates
//
//



let latestVersion = false
let lastCheck = false
checkForUpdates = async (force = false) => {
  if (!force) {
    if (!settings.checkForUpdates) return false;
    if (lastCheck && lastCheck == new Date().getDate()) return false;
  }
  if (isPortable || isAppX) return false;
  lastCheck = new Date().getDate()
  try {
    if (isAppX === false) {
      console.log("Checking for updates...")
      fetch("https://api.github.com/repos/xanderfrangos/twinkle-tray/releases").then((response) => {
        response.json().then((releases) => {
          let foundVersion = false
          for (let release of releases) {
            if (!(settings.branch === "master" && release.prerelease === true)) {

              // Skip versions older than current
              const versionParsed =  Utils.getVersionValue(release.tag_name)
              const appVersionValue = Utils.getVersionValue(`v${app.getVersion()}`)
              if(versionParsed < appVersionValue) continue;

              foundVersion = true
              latestVersion = {
                releaseURL: (release.html_url),
                version: release.tag_name,
                downloadURL: release.assets[0]["browser_download_url"],
                filesize: release.assets[0]["size"],
                changelog: release.body,
                show: false,
                error: false
              }
              console.log("Found version: " + latestVersion.version)
              break
            }
          }

          if (foundVersion && "v" + appVersion != latestVersion.version && (settings.dismissedUpdate != latestVersion.version || force)) {
            if (!force) latestVersion.show = true
            console.log("Sending new version to windows.")
            sendToAllWindows('latest-version', latestVersion)
          }

        })
      });
    }
  } catch (e) {
    console.log(e)
  }
}


getLatestUpdate = async (version) => {
  try {
    console.log("Downloading update from: " + version.downloadURL)
    const fs = require('fs');

    latestVersion.downloading = true
    sendToAllWindows('latest-version', latestVersion)

    // Remove old update
    if (fs.existsSync(updatePath)) {
      try {
        fs.unlinkSync(updatePath)
      } catch (e) {
        console.log("Couldn't delete old update file")
      }
    }

    const update = await fetch(version.downloadURL)
    if (!update.ok || !update.body) {
      throw new Error(`Update download failed with HTTP ${update.status}`)
    }

    console.log("Downloading...!")
    const readableNodeStream = Readable.fromWeb(update.body)
    const dest = fs.createWriteStream(updatePath)
    let size = 0
    let lastSizeUpdate = 0

    readableNodeStream.on('data', (chunk) => {
      size += chunk.length
      if (size >= lastSizeUpdate + (version.filesize * 0.01) || lastSizeUpdate === 0 || size === version.filesize) {
        lastSizeUpdate = size
        sendToAllWindows('updateProgress', Math.floor((size / version.filesize) * 100))
        console.log(`Downloaded ${size / 1000}KB. [${Math.floor((size / version.filesize) * 100)}%]`)
      }
    })

    await new Promise((resolve, reject) => {
      readableNodeStream.once('error', reject)
      dest.once('error', reject)
      dest.once('finish', resolve)
      readableNodeStream.pipe(dest)
    })

    if (size !== version.filesize) {
      throw new Error(`Update download was incomplete. Expected ${version.filesize} bytes, got ${size}`)
    }

    console.log("Saved! Running...")
    setTimeout(() => {
      runUpdate(version.filesize)
    }, 1250)

  } catch (e) {
    console.log("Couldn't download update!", e)
    latestVersion.show = true
    latestVersion.downloading = false
    sendToAllWindows('latest-version', latestVersion)
  }
}

function runUpdate(expectedSize = false) {
  try {

    if (!fs.existsSync(updatePath)) {
      throw ("Update file doesn't exist!")
    }
    console.log("Expected size: " + expectedSize)
    const fileSize = fs.statSync(updatePath).size
    if (expectedSize && fileSize != expectedSize) {
      try {
        // Wrong file size, will try to delete
        fs.unlinkSync(updatePath)
      } catch (e) {
        throw ("Couldn't delete update file. " + e)
      }
      console.log("Atempted to delete update file")
      throw (`Update is wrong file size! Expected: ${expectedSize}. Got: ${fileSize}`)
    }

    /*
    // For testing
    latestVersion.show = true
    latestVersion.error = true
    sendToAllWindows('latest-version', latestVersion)
    return false;
    */

    const { spawn } = require('child_process');
    let process = spawn(updatePath, {
      detached: true,
      stdio: 'ignore'
    });

    // IDK, try again?
    process.once("error", () => {
      setTimeout(() => {
        process = spawn(updatePath, {
          detached: true,
          stdio: 'ignore'
        });
      }, 1000)
    })

    process.unref()
    app.quit()
  } catch (e) {
    console.log(e)
    latestVersion.show = true
    latestVersion.error = true
    sendToAllWindows('latest-version', latestVersion)
  }

}

ipcMain.on('check-for-updates', () => {
  latestVersion.error = false
  sendToAllWindows('latest-version', latestVersion)
  checkForUpdates(true)
})

ipcMain.on('ignore-update', (event, dismissedUpdate) => {
  writeSettings({ dismissedUpdate })
  latestVersion.show = false
  sendToAllWindows('latest-version', latestVersion)
})

ipcMain.on('clear-update', (event, dismissedUpdate) => {
  latestVersion.show = false
  sendToAllWindows('latest-version', latestVersion)
})



//
//
//    System event listeners
//
//

let backgroundInterval = null
function addEventListeners() {
  systemPreferences.on('accent-color-changed', () => { if(!settings.disableThemeChanges) handleAccentChange(); })
  systemPreferences.on('color-changed', () => { if(!settings.disableThemeChanges) handleAccentChange(); })
  nativeTheme.on('updated', () => { if(!settings.disableThemeChanges) handleAccentChange(); })

  addDisplayChangeListener(() => { if(settings.useWin32Event) handleMonitorChange("win32") })
  screen.addListener("display-added", () => { if(settings.useElectronEvents) handleMonitorChange("display-added") })
  screen.addListener("display-removed", () => { if(settings.useElectronEvents) handleMonitorChange("display-removed") })
  screen.addListener("display-metrics-changed", () => { if(settings.useElectronEvents) handleMetricsChange("display-metrics-changed") })

  enableMouseEvents()

  // Disable mouse events at startup
  pauseMouseEvents(true)

  lightSensor.start(settings.lightSensor, monitors, sendToAllWindows, updateBrightnessThrottle, writeSettings);
}

let handleAccentChangeTimeout = false
function handleAccentChange() {
  if (handleAccentChangeTimeout) clearTimeout(handleAccentChangeTimeout);
  handleAccentChangeTimeout = setTimeout(async () => {
    console.log("Event: handleAccentChange");
    sendToAllWindows('update-colors', getAccentColors())
    await getThemeRegistry()
    setTimeout(sendMicaWallpaper, 100)
    try {
      tray.setImage(getTrayIconPath())
    } catch (e) {
      debug.log("Couldn't update tray icon!", e)
    }
    handleAccentChangeTimeout = false
  }, 2000)
}

let skipFirstMonChange = false
let isStartupGracePeriod = false
let handleChangeTimeout0
let handleChangeTimeout1
let handleChangeTimeout2
function handleMonitorChange(t, e, d) {
  console.log(`Event: handleMonitorChange (${t})`);

  // Skip event that happens at startup
  if (!skipFirstMonChange) {
    skipFirstMonChange = true
    return false
  }

  if(resumeRecoveryInProgress) {
    console.log(`Resume recovery is already handling ${t}.`)
    return false
  }

  console.log("Hardware change detected.")

  const block = blockBadDisplays("handleMonitorChange")

  // Defer actions for a moment just in case of repeat events
  if (handleChangeTimeout2) {
    clearTimeout(handleChangeTimeout2)
  }
  handleChangeTimeout2 = setTimeout(async () => {
    if(settings.recreateTray) recreateTray();

    // Reset all known displays
    await refreshMonitors(true, false, false, hasEnabledLinkedFeatures())

    // During startup grace period, use current monitor brightness instead of saved profile
    // This prevents overwriting brightness that was manually set before shutdown
    if (!settings.disableAutoApply) {
      if (isStartupGracePeriod) {
        setKnownBrightness(true); // useCurrentMonitors = true to preserve current brightness
      } else {
        setKnownBrightness();
      }
    }
    handleBackgroundUpdate(true) // Apply Time Of Day Adjustments

    // If displays not shown, refresh mainWindow
    if(settings.reloadFlyout && !panelSize.visible) {
      restartPanel(false)
    }

    handleChangeTimeout2 = false
  }, parseInt(settings.hardwareRestoreSeconds || 5) * 1000)

  setTimeout(() => {
    block.release()
  }, parseInt(settings.hardwareRestoreSeconds || 5) * 1000)

}

// Monitor system power/lock state to avoid accidentally tripping the WMI
// auto-disabler and to coalesce the events Windows emits during resume.
let recentlyWokeUp = false
let recentlyWokeUpTimeout = false
let resumeRecoveryInProgress = false
let resumeRecoveryHandled = false
function clearRecentlyWokeUpLater() {
  if(recentlyWokeUpTimeout) clearTimeout(recentlyWokeUpTimeout);
  recentlyWokeUpTimeout = setTimeout(() => {
    recentlyWokeUp = false
    resumeRecoveryHandled = false
    recentlyWokeUpTimeout = false
  }, 15000)
}

// Handle resume from sleep/hibernation
powerMonitor.on("resume", async () => {
  console.log("Resuming......")
  recentlyWokeUp = true
  resumeRecoveryInProgress = true
  resumeRecoveryHandled = false
  if(recentlyWokeUpTimeout) {
    clearTimeout(recentlyWokeUpTimeout)
    recentlyWokeUpTimeout = false
  }
  if(handleChangeTimeout1) {
    clearTimeout(handleChangeTimeout1)
    handleChangeTimeout1 = false
  }
  if(handleChangeTimeout2) {
    clearTimeout(handleChangeTimeout2)
    handleChangeTimeout2 = false
  }
  const block = blockBadDisplays("powerMonitor:resume")
  setRecentlyInteracted(false)
  
  if(settings.restartOnWake) {
    // The quit handler cleans up the tray icon if it exists.
    app.relaunch()
    app.exit()
    return
  }

  try {
    await stopMonitorThread()
    // If a concurrent recovery path (e.g. the thread's own error handler)
    // already started a replacement, adopt it instead of treating the start
    // as a failure.
    const thread = startMonitorThread({ allowWhileWindowsIdle: true }) || monitorsThreadReal
    if(!thread) throw new Error("Monitor thread could not be restarted after resume.");
    await waitForMonitorThreadReady(thread)

    // Give Windows a few seconds to... you know... wake up.
    await Utils.wait(parseInt(settings.wakeRestoreSeconds || 8) * 1000)
    block.release()

    // A replacement worker always needs an initial inventory before it can
    // service brightness/VCP requests, even when automatic refresh behavior
    // has been disabled by the user. Hardware events are dropped while
    // recovery is in progress, so don't let panel interactions (which keep
    // extending pausedMonitorUpdates) stall it indefinitely.
    const refreshWaitDeadline = Date.now() + 30000
    while((isRefreshing || pausedMonitorUpdates) && Date.now() < refreshWaitDeadline) await Utils.wait(50)
    const refreshRequested = Date.now()
    await refreshMonitors(true, true, true, hasEnabledLinkedFeatures())

    if (!settings.disableAutoRefresh) {
      if (!settings.disableAutoApply && !hasRecentlyInteracted) setKnownBrightness();
      if(settings.recreateTray) recreateTray();
      if(settings.recreateFlyout && !panelSize.visible) restartPanel();

      // Check if time adjustments should apply
      applyCurrentAdjustmentEvent(true, false)
    }

    // refreshMonitors returns silently when it can't run (thread died,
    // another refresh in flight, updates paused). Only mark recovery as
    // handled when the inventory actually completed, so unlock-screen can
    // still trigger a refresh otherwise.
    resumeRecoveryHandled = lastCompletedRefresh >= refreshRequested
  } catch(error) {
    block.release()
    console.error("Couldn't restore monitor thread after resume.", error)
  } finally {
    // Native sensor handles and external sensor connections may not survive
    // sleep. Reconnect even when monitor thread recovery failed — the
    // sensors don't depend on it.
    await lightSensor.resume()
    resumeRecoveryInProgress = false
    clearRecentlyWokeUpLater()
  }
})

function handleMetricsChange(type) {
  console.log(`Event: handleMetricsChange (${type})`);

  if(resumeRecoveryInProgress) {
    console.log(`Resume recovery is already handling ${type}.`)
    return false
  }

  const block = blockBadDisplays("handleMetricsChange")

  // Defer actions for a moment just in case of repeat events
  if (handleChangeTimeout1) {
    clearTimeout(handleChangeTimeout1)
  }
  handleChangeTimeout1 = setTimeout(async () => {

    // if handleMonitorChange is going to run, we don't need to do anything
    if(handleChangeTimeout2) return false;

    // Do a quick check to ensure handles are all good
    await refreshMonitors(true, false, false, hasEnabledLinkedFeatures())

    // During startup grace period, use current monitor brightness instead of saved profile
    // This prevents overwriting brightness that was manually set before shutdown
    if (!settings.disableAutoApply && !hasRecentlyInteracted) {
      if (isStartupGracePeriod) {
        setKnownBrightness(true); // useCurrentMonitors = true to preserve current brightness
      } else {
        setKnownBrightness();
      }
    }
    handleBackgroundUpdate(true) // Apply Time Of Day Adjustments

    handleChangeTimeout1 = false
  }, parseInt(settings.idleRestoreSeconds || 7) * 1000)

  setTimeout(() => {
    block.release()
  }, parseInt(settings.idleRestoreSeconds || 3) * 1000)
}


powerMonitor.on("suspend", () => {
  console.log("Event: suspend")
  recentlyWokeUp = true
  resumeRecoveryHandled = false
  if(recentlyWokeUpTimeout) {
    clearTimeout(recentlyWokeUpTimeout)
    recentlyWokeUpTimeout = false
  }
})
powerMonitor.on("lock-screen", () => {
  console.log("Event: lock-screen");
  if (settings.disableOnLockScreen) {
    recentlyWokeUp = true
    resumeRecoveryHandled = false
  }
})
powerMonitor.on("unlock-screen", () => {
  console.log("Event: unlock-screen");
  if (recentlyWokeUp) {
    if(resumeRecoveryInProgress) {
      console.log("Resume recovery is already handling unlock-screen.")
      return
    }
    if (!resumeRecoveryHandled && !settings.disableAutoRefresh) handleMetricsChange("unlock-screen");
    clearRecentlyWokeUpLater()
  }
})


let restartBackgroundUpdateThrottle = false
function restartBackgroundUpdate() {
  if (!restartBackgroundUpdateThrottle) {
    restartBackgroundUpdateThrottle = setTimeout(() => {
      restartBackgroundUpdateThrottle = false
      clearInterval(backgroundInterval)
      backgroundInterval = setInterval(() => handleBackgroundUpdate(), (isDev ? 8000 : 60000 * 1))
      handleBackgroundUpdate()
    }, 3000)
  } else {
    clearTimeout(restartBackgroundUpdateThrottle)
    restartBackgroundUpdateThrottle = false
    restartBackgroundUpdate()
  }
}


// Idle detection
let isUserIdle = false // Idle detection as defined by Twinkle Tray
let userIdleInterval = false // Check if idle
let userCheckingForActiveInterval = false // Check if came back
let userIdleDimmed = false
let idleMonitorBlock
let isWindowsUserIdle = false // Idle detection as defined by Windows

let preIdleMonitors = {}
let preIdleLGTVBacklight = null

async function dimLGTVForIdle(isSessionActive = () => true) {
  if (!hasConnectedLGTV()) return false

  const { brightness, hasValues } = await readLGTVBacklight()
  if (!isSessionActive()) return false
  if (!hasValues) {
    console.error("LGTVcli returned no configured TV backlight values.")
    return false
  }

  let succeeded = true
  for (const [device, savedLevel] of Object.entries(brightness)) {
    if (!isSessionActive()) break
    const levelToSave = minMax(savedLevel)
    if (!preIdleLGTVBacklight) preIdleLGTVBacklight = {}
    preIdleLGTVBacklight[device] = levelToSave

    try {
      await runLGTVCommand(["-backlight", "0", device])
    } catch {
      succeeded = false
    }

    if (!isSessionActive()) {
      runLGTVCommand(["-backlight", String(levelToSave), device]).catch(() => {})
      if (preIdleLGTVBacklight) {
        delete preIdleLGTVBacklight[device]
        if (Object.keys(preIdleLGTVBacklight).length === 0) preIdleLGTVBacklight = null
      }
      break
    }
  }
  if (!succeeded) console.error("Couldn't dim every configured LG TV for idle.")
  return succeeded
}

async function restoreLGTVAfterIdle() {
  if (!preIdleLGTVBacklight || Object.keys(preIdleLGTVBacklight).length === 0) return true

  const savedDevices = { ...preIdleLGTVBacklight }
  const failedDevices = {}
  let succeeded = true

  for (const [device, savedLevel] of Object.entries(savedDevices)) {
    try {
      await runLGTVCommand(["-backlight", String(minMax(savedLevel)), device])
    } catch {
      succeeded = false
      failedDevices[device] = savedLevel
    }
  }

  preIdleLGTVBacklight = Object.keys(failedDevices).length > 0 ? failedDevices : null
  if (!succeeded) {
    console.error("Couldn't restore every LG TV's brightness after idle.")
  }
  return succeeded
}

function isFocusedWindowFullscreen() {
  try {
    if(!settings.detectIdleCheckFullscreen) return false;
    const focusedHwnd = WindowUtils.getForegroundWindow()
    const isFullscreen = WindowUtils.getWindowFullscreen(focusedHwnd)
    return isFullscreen
  } catch(e) {
    console.log(e)
    return false
  }
}

function isMediaPlaying() {
  try {
    if(!settings.detectIdleMedia) return false;
    const mediaPlaying = MediaStatus.getPlaybackStatus()
    return (mediaPlaying === "playing" ? true : false)
  } catch(e) {
    console.log(e)
    return false
  }
}

const idleMonitorController = createIdleMonitor({
  getSystemIdleTime: () => powerMonitor.getSystemIdleTime(),
  getSettings: () => settings,
  isPaused: () => !app.isReady() || tempSettings.pauseIdleDetection,
  isSoftDisplaySleepActive: () => softDisplaySleepActive,
  isFullscreen: isFocusedWindowFullscreen,
  isMediaPlaying,
  beforeShortStart: async () => {
    await updateKnownDisplays(true, true)
    preIdleMonitors = Object.assign({}, lastKnownDisplays)
  },
  dimDisplays: () => {
    idleMonitorBlock?.release?.()
    idleMonitorBlock = blockBadDisplays("idle:start")
    const transitionMonitors = {}
    Object.values(monitors)?.forEach((monitor) => {
      if(!shouldSkipDisplay(monitor, true)) {
        if(settings.idleTransitionSpeed) {
          transitionMonitors[monitor.id] = 0
        } else {
          updateBrightness(monitor.id, 0, true, "brightness")
        }
      }
    })
    if(Object.keys(transitionMonitors).length) {
      transitionBrightness(0, transitionMonitors, settings.idleTransitionSpeed)
    }
  },
  dimLGTV: (isSessionActive) => dimLGTVForIdle(isSessionActive),
  onWakeStart: async () => {
    // Different behavior depending on if idle dimming is on
    if (settings.detectIdleTimeEnabled) {
      // Always restore when dimmed
      const block = blockBadDisplays("idle:restore")
      setKnownBrightness(false)
      try {
        await restoreLGTVAfterIdle()
      } catch (e) {
        console.error("Couldn't restore LG TV brightness after idle.", e)
      }
      block.release()
    } else {
      // Not dimmed, try checking ToD first. sKB as backup.
      const foundEvent = applyCurrentAdjustmentEvent(true, true)
      if (!foundEvent && !settings.disableAutoApply) setKnownBrightness(false);
    }

    idleMonitorBlock?.release?.()
  },
  onWakeEnd: () => {
    const block = blockBadDisplays("idle:end")

    // Similar logic to above
    if (settings.detectIdleTimeEnabled) {
      // Always restore when dimmed, then check ToD
      setKnownBrightness(false)
      applyCurrentAdjustmentEvent(true, false)
    } else {
      // Not dimmed, try checking ToD first. sKB as backup.
      const foundEvent = applyCurrentAdjustmentEvent(true, true)
      if (!foundEvent && !settings.disableAutoApply) setKnownBrightness(false)
    }

    block.release()
  },
  onStateChange: (state) => {
    isUserIdle = state.isUserIdle
    userIdleDimmed = state.userIdleDimmed
  },
  onLog: (message) => console.log(message),
  onError: (message, error) => console.error(message, error)
})
idleMonitorController.start()


// Get the currently applicable Time of Day Adjustment
function getCurrentAdjustmentEvent() {

  const date = new Date()
  const nowValue = (date.getHours() * 60) + (date.getMinutes() * 1)

  // Find most recent event
  let foundEvent = false
  try {
    for (let event of settings.adjustmentTimes) {
      const eventTime = (event.useSunCalc ? getSunCalcTime(event.sunCalc, event.offset) : event.time)
      const eventValue = Utils.parseTime(eventTime)

      // Check if event is not later than current time, last event time, or last found time
      if (eventValue <= nowValue) {
        // Check if found event is greater than last found event
        if (foundEvent === false || foundEvent.value <= eventValue) {
          foundEvent = Object.assign({}, event)
          foundEvent.monitors = Object.assign({}, event.monitors)
          foundEvent.value = eventValue
        }
      }
    }
  } catch (e) {
    console.log("Error getting adjustment times!", e)
  }

  return foundEvent
}

function getNextAdjustmentEvent() {
  const currentEvent = getCurrentAdjustmentEvent()
  if (!currentEvent) return false

  let earliestEvent = false
  let closestEvent = false

  try {
    for (let event of settings.adjustmentTimes) {
      const eventTime = (event.useSunCalc ? getSunCalcTime(event.sunCalc, event.offset) : event.time)
      const eventValue = Utils.parseTime(eventTime)

      // Check if event is later than current time, and less than the last found event
      if (eventValue > currentEvent.value && (!closestEvent || eventValue < closestEvent.value)) {
        closestEvent = Object.assign({}, event)
        closestEvent.monitors = Object.assign({}, event.monitors)
        closestEvent.value = eventValue
      }

      // Check if event is the earliest
      if (!earliestEvent || eventValue < earliestEvent.value) {
        earliestEvent = Object.assign({}, event)
        earliestEvent.monitors = Object.assign({}, event.monitors)
        earliestEvent.value = eventValue
      }
    }
  } catch (e) {
    console.log("Error getting adjustment times!", e)
  }

  // Return closest event or earliest event
  return (closestEvent ? closestEvent : earliestEvent)
}


function getCurrentAdjustmentEventLERP() {
  try {
    const current = getCurrentAdjustmentEvent()
    const next = getNextAdjustmentEvent()

    if (!current || !next) return false;

    const date = new Date()
    const nowValue = (date.getHours() * 60) + (date.getMinutes() * 1)

    if (current.value > next.value) {
      next.value += 1440 // Add 24hr if next event is tomorrow
    }

    // Calculate 0-1 percentage of progress
    const lerpValues = {
      next: next.value - current.value,
      current: current.value - current.value,
      now: nowValue - current.value
    }
    lerpValues.progress = lerpValues.next - lerpValues.now
    lerpValues.end = lerpValues.next
    lerpValues.percent = 1 - (lerpValues.progress / lerpValues.end)

    // Generate result depending on if displays are linked
    if (settings.adjustmentTimeIndividualDisplays) {
      const keys = Object.keys(next.monitors)
      const monitors = Object.assign(current.monitors)
      keys.forEach(key => {
        if (monitors[key] > -1) {
          monitors[key] = Math.round(Utils.lerp(current.monitors[key], next.monitors[key], lerpValues.percent))
        }
      })
      return monitors
    } else {
      return Math.round(Utils.lerp(current.brightness, next.brightness, lerpValues.percent))
    }
  } catch (e) {
    console.log("Error generating Adjustment Time LERP", e)
    return false
  }
}

function getSunCalcTime(timeName = "solarNoon", offsetMinutes = 0) {
  const localTimes = SunCalc.getTimes(new Date(), settings.adjustmentTimeLatitude, settings.adjustmentTimeLongitude)
  const time = new Date(localTimes[timeName])
  time.setMinutes(time.getMinutes() + (parseInt(offsetMinutes) || 0))
  return `${time.getHours()}:${time.getMinutes()}`
}

function getSunCalcTimes() {
  const localTimes = SunCalc.getTimes(new Date(), settings.adjustmentTimeLatitude, settings.adjustmentTimeLongitude)
  for(const timeName in localTimes) {
    const time = new Date(localTimes[timeName])
    localTimes[timeName] = `${time.getHours()}:${time.getMinutes()}`
  }
  return localTimes
}

// If applicable, apply the current Time of Day Adjustment
function applyCurrentAdjustmentEvent(force = false, instant = true) {
  try {
    if (tempSettings.pauseTimeAdjustments || currentProfile?.setBrightness) return false;
    if (settings.adjustmentTimes.length === 0 || userIdleDimmed) return false;

    const date = new Date()

    // Reset when the selected schedule can have changed. Animated schedules
    // still run once per background tick, but do not need to clear this cache.
    if (force || (lastTimeEvent && lastTimeEvent.day != date.getDate())) {
      console.log("New day (or forced)... resetting lastTimeEvent")
      lastTimeEvent = false
    }

    // Find most recent event
    const foundEvent = getCurrentAdjustmentEvent()
    if (foundEvent) {
      const isNewScheduleEvent = lastTimeEvent == false || lastTimeEvent.value < foundEvent.value
      if (isNewScheduleEvent || settings.adjustmentTimeAnimate) {

        if (settings.adjustmentTimeAnimate) {
          // If LERPing, override foundEvent with interpolated value
          lerp = getCurrentAdjustmentEventLERP()
          if (typeof lerp === "number") {
            foundEvent.brightness = lerp
          } else if (typeof lerp === "object") {
            foundEvent.monitors = lerp
          }
        }

        console.log("Adjusting brightness automatically", foundEvent)
        lastTimeEvent = Object.assign({}, foundEvent)
        lastTimeEvent.day = new Date().getDate()

        const applyAdjustment = (readableMonitorIds = false) => {
          if (settings.adjustmentTimeAnimate) {
            applyAnimatedBrightness(foundEvent.brightness, (foundEvent.monitors ? foundEvent.monitors : {}), readableMonitorIds)
          } else if (instant || settings.adjustmentTimeSpeed === "instant") {
            transitionlessBrightness(foundEvent.brightness, (foundEvent.monitors ? foundEvent.monitors : {}))
          } else {
            transitionBrightness(foundEvent.brightness, (foundEvent.monitors ? foundEvent.monitors : {}))
          }
        }

        if (settings.adjustmentTimeAnimate) {
          const requestId = `${Date.now()}-${Math.random()}`
          const readStartedAt = Date.now()
          readKnownBrightnessJob(requestId)
            .then(({ brightness: knownBrightness }) => {
              applyKnownBrightness(knownBrightness, readStartedAt)
              applyAdjustment(new Set(Object.keys(knownBrightness)))
            })
            .catch(error => console.log("Couldn't read known brightness for animated adjustment.", error))
        } else {
          refreshMonitors().then(applyAdjustment)
        }
        return foundEvent
      }
    }
  } catch (e) {
    console.log("Error applying current Time of Day Adjustment", e)
  }

}


let lastTimeEvent = {
  hour: new Date().getHours(),
  minute: new Date().getMinutes(),
  day: new Date().getDate()
}
function handleBackgroundUpdate(force = false) {
  console.log("Event: handleBackgroundUpdate");

  try {
    // Wallpaper updates
    sendMicaWallpaper()

    // Time of Day Adjustments
    if (settings.adjustmentTimes.length > 0 && !userIdleDimmed) {
      applyCurrentAdjustmentEvent(force, false)
    }
  } catch (e) {
    console.error(e)
  }

  if (!force) checkForUpdates(); // Ignore when forced update, since it should just be about fixing brightness.

  // GC
  setTimeout(() => {
    try { global.gc() } catch (e) { }
  }, 1000)
}

let lastCoordCheck = { value: { lat: 0, long: 0}, ts: 0 }
async function getUserCoordinates() {
  if(Date.now() - 10000 < lastCoordCheck.ts) return lastCoordCheck.value;
  try {
    if (isAppX === false) {
      console.log("Getting geolocation...")
      const response = await fetch("https://geo.twinkletray.com/")
      if(response.status === 200) {
        const coordinates = {
          lat: response.headers.get("X-Geo-Lat"),
          long: response.headers.get("X-Geo-Long")
        }
        if(typeof coordinates.lat === "string" && typeof coordinates.long === "string") {
          console.log("Coordinates: ", coordinates)
          lastCoordCheck.value = coordinates
          lastCoordCheck.ts = Date.now()
          return coordinates
        }
        throw("Couldn't get coordinates. Returned: " . JSON.stringify(coordinates))
      }
    }
  } catch (e) {
    console.log(e)
  }
}

async function getAndApplyUserCoordinates() {
  try {
    const coordinates = await getUserCoordinates()
    writeSettings({adjustmentTimeLongitude: coordinates.long, adjustmentTimeLatitude: coordinates.lat}, true, true)
  } catch(e) {
    console.log(e)
  }
}

ipcMain.on('get-coordinates', getAndApplyUserCoordinates)

/*

Handle input from second process command line. One monitor argument and one brightness argument is required. Multiple arguments will override each other.
Full example: TwinkleTray.exe --MonitorNum=1 --Offset=-30

Supported args:

--MonitorNum
Select monitor by number. Starts at 1.
Example: --MonitorNum=2

--MonitorID
Select monitor by internal ID. Partial or whole matches accepted.
Example: --MonitorID="UID2353"

--All
Flag to update all monitors.
Example: --All

--Set
Set brightness percentage.
Example: --Set=95

--Offset
Adjust brightness percentage.
Example: --Offset=-20

--VCP
Send a specific DDC/CI VCP code and value instead of brightness. The first part is the VCP code (decimal or hexadecimal), and the second is the value.
Example: --VCP="0xD6:5"

--Overlay
Flag to show brightness levels in the overlay
Example: --Overlay

--Panel
Flag to show brightness levels in the panel
Example: --Panel

*/
function handleCommandLine(event, argv, directory, additionalData) {

  let display
  let type
  let brightness
  let usetime
  let ddcciVCP
  let commandLine = []

  try {
    // Extract flags
    additionalData.forEach((flag) => {
      if (flag.indexOf('--') == 0) {
        commandLine.push(flag.toLowerCase())
      }
    })

    if (commandLine.length > 0) {

      commandLine.forEach(arg => {

        // List all displays
        if (arg.indexOf("--list=") === 0) {

        }

        // Get display by index
        if (arg.indexOf("--monitornum=") === 0) {
          display = Object.values(monitors)[(arg.substring(13) * 1) - 1]
        }

        // Get display by ID (partial or whole)
        if (arg.indexOf("--monitorid=") === 0) {
          const monID = Object.keys(monitors).find(id => {
            return id.toLowerCase().indexOf(arg.substring(12)) >= 0
          })
          display = monitors[monID]
        }

        // Run on all displays
        if (arg.indexOf("--all") === 0 && arg.length === 5) {
          display = "all"
        }

        // Use absolute brightness
        if (arg.indexOf("--set=") === 0) {
          brightness = (arg.substring(6) * 1)
          type = "set"
        }

        // Use relative brightness
        if (arg.indexOf("--offset=") === 0) {
          brightness = (arg.substring(9) * 1)
          type = "offset"
        }

        // Use time adjustments
        if (arg.indexOf("--usetime") === 0) {
          usetime = true
        }

        // DDC/CI command
        if (arg.indexOf("--vcp=") === 0 && arg.indexOf(":")) {
          try {
            const values = arg.substring(6).replace('"').replace('"').split(":")
            ddcciVCP = {
              code: parseInt(values[0]),
              value: parseInt(values[1])
            }
          } catch (e) {
            console.log("Couldn't parse VCP code!")
          }

        }

        // Show overlay
        if (arg.indexOf("--overlay") === 0 && panelState !== "visible") {
          hotkeyOverlayStart()
        }

        // Show panel
        if (arg.indexOf("--panel") === 0 && panelState !== "visible") {
          toggleTray(true)
        }

      })

      // If value input, update brightness
      if (display && type && brightness !== undefined) {

        if (display === "all") {
          console.log(`Setting brightness via command line: All @ ${brightness}%`);
          updateAllBrightness(brightness, type)
        } else {
          const newBrightness = minMax(type === "set" ? brightness : display.brightness + brightness)
          console.log(`Setting brightness via command line: Display #${display.num} (${display.name}) @ ${newBrightness}%`);
          updateBrightnessThrottle(display.id, newBrightness, true)
        }

      }

      if (display && ddcciVCP) {
        if (display === "all") {
          Object.values(monitors).forEach(monitor => {
            monitorsThread.send({
              type: "vcp",
              code: ddcciVCP.code,
              value: ddcciVCP.value,
              monitor: monitor.hwid.join("#")
            })
          })
        } else {
          monitorsThread.send({
            type: "vcp",
            code: ddcciVCP.code,
            value: ddcciVCP.value,
            monitor: display.hwid.join("#")
          })
        }
      }

      if (usetime) {
        applyCurrentAdjustmentEvent(true, false)
      }

    }

  } catch (e) {
    console.log(e)
  }

}




// Mica features
let currentWallpaper = "data:image/gif;base64,R0lGODlhAQABAAD/ACwAAAAAAQABAAACADs%3D";
let currentWallpaperTime = false;
let currentWallpaperFileSize = 0;
let currentScreenSize = { width: 1280, height: 720, scale: 1 }
let micaBusy = false
let lastMicaTime = Date.now()
const homeDir = require("os").homedir()
const micaWallpaperPath = path.join(configFilesDir, `\\mica${(isDev ? "-dev" : "")}.jpg`)
const windowWallpaperPath = path.join(homeDir, "AppData", "Roaming", "Microsoft", "Windows", "Themes", "TranscodedWallpaper");

function checkMicaWallpaper() {
  if (micaBusy) {
    sendToAllWindows("mica-wallpaper", { path: currentWallpaper, size: currentScreenSize })
    return false
  }
  try {
    const file = fs.statSync(windowWallpaperPath)
    const newTime = file.mtime.getTime()
    const newSize = file.size

    currentScreenSize = screen.getPrimaryDisplay().workAreaSize
    currentScreenSize.scale = screen.getPrimaryDisplay().scaleFactor
    if (file?.mtime && (newTime !== currentWallpaperTime || newSize !== currentWallpaperFileSize)) {
      micaBusy = true
      currentWallpaperTime = newTime
      currentWallpaperFileSize = newSize;

      // Send off wallpaper to be Mica'd in "panel" renderer
      sendToAllWindows("mica-wallpaper-create", { path: "file://" + windowWallpaperPath + "?" + newTime, size: currentScreenSize })
    }
    sendToAllWindows("mica-wallpaper", { path: currentWallpaper, size: currentScreenSize })

  } catch(e) {
    micaBusy = false
    sendToAllWindows("mica-wallpaper", { path: currentWallpaper, size: currentScreenSize })
  }
}

ipcMain.on('mica-wallpaper-data', (event, data) => {
  try {
    console.log("Created Mica wallpaper:", micaWallpaperPath)
    fs.writeFileSync(micaWallpaperPath, Buffer.from(data.split(',')[1], 'base64'))
    lastMicaTime = Date.now()
    currentWallpaper = "file://" + micaWallpaperPath + "?" + lastMicaTime
    sendToAllWindows("mica-wallpaper", { path: currentWallpaper, size: currentScreenSize })
  } catch(e) { 
    console.log(e)
  }
  micaBusy = false
})

ipcMain.on('mica-wallpaper-same', (event, data) => {
  sendToAllWindows("mica-wallpaper", { path: currentWallpaper, size: currentScreenSize })
})

async function sendMicaWallpaper() {
  if (!mainWindow) return false;
  checkMicaWallpaper()
}

ipcMain.on('get-mica-wallpaper', sendMicaWallpaper)





//
//
//  Server common
//
//


const handleClientMessage = async (message, remote) => {
  const type = (remote ? `UDP` : `PIPE`)

  try {
    if(remote) {
      console.log(`[${type}] Got: ${message} from ${remote.address}:${remote.port}`)
    } else {
      console.log(`[${type}] Got: ${message}`)
    }
    
    const data = JSON.parse(message)
    if (typeof data !== "object" || !data?.type) {
      throw(`[${type}] Invalid command`)
    }

    console.log(data.key, settings.udpKey)
    if (remote && data.key !== settings.udpKey) {
      throw("[UDP] Missing or invalid key")
    }

    const findMonitor = monitor => {
      try {
        const searchID = monitor.toLowerCase()
        const monID = Object.keys(monitors).find(id => {
          return id.toLowerCase().indexOf(searchID) >= 0
        })
        return monitors[monID]
      } catch (e) { return false }
    }

    const determineVCP = vcp => {
      switch (vcp) {
        case "brightness": return 0x10;
        case "contrast": return 0x12;
        case "power": return 0xD6;
        case "volume": return 0x62;
        default: return parseInt(vcp);
      }
    }


    // Run recieved command

    if (data.type === "list") {
      // data.type === "list"
      // List all current monitors
      return JSON.stringify(monitors)
    } else if (data.type === "get") {
      // data.type === "get"
      // Get property of specific monitor

      if (!(data.monitor && data.property)) throw("Missing parameter!");

      const monitor = findMonitor(data.monitor)
      if (!monitor) throw("Couldn't find monitor!")

      const getMonitorProperty = (monitor, property) => {
        try {
          const { features } = monitor
          switch (property) {
            case "brightness": return monitor.brightness;
            case "maxbrightness": return monitor.brightnessMax;
            case "rawbrightness": return monitor.brightnessRaw;
            case "brightnesstype": return monitor.brightnessType;
            case "id": return monitor.id;
            case "key": return monitor.key;
            case "name": return monitor.name;
            case "hwid": return monitor.hwid.join("#");
            case "name": return monitor.name;
            case "type": return monitor.type;
            case "connector": return monitor.connector;
            case "serial": return monitor.serial;
            case "order": return monitor.order;
            case "contrast": return (features.contrast ? features.contrast[0] : -1);
            case "maxcontrast": return (features.contrast ? features.contrast[1] : -1);
            case "powerstate": return (features.powerState ? features.powerState[0] : -1);
            case "maxpowerstate": return (features.powerState ? features.powerState[1] : -1);
            case "volume": return (features.volume ? features.volume[0] : -1);
            case "maxvolume": return (features.volume ? features.volume[1] : -1);
            default: throw("Invalid property!");
          }
        } catch (e) {
          throw(`[${type}]  Error getting monitor property`, e)
        }
      }

      if (data.property === "vcp") {
        return await getVCP(monitor, data.code)
      } else {
        return getMonitorProperty(monitor, data.property)
      }

    } else if (data.type === "set" || data.type === "setvcp") {
      // data.type === "set"
      // Set property of specific monitor

      if (!(data.monitor && data.vcp)) throw("Missing parameters!");

      const value = parseInt(data.value)

      if (data.monitor === "all") {
        updateAllBrightness(value, (data.mode ?? "set"))
        return true
      }

      const monitor = findMonitor(data.monitor)
      if (!monitor) throw("Couldn't find monitor!");

      if (data.vcp === "brightness") {
        const newBrightness = minMax(data.mode !== "offset" ? value : monitor.brightness + value)
        updateBrightnessThrottle(monitor.id, newBrightness, true)
      } else {
        monitorsThread.send({
          type: "vcp",
          code: determineVCP(data.vcp),
          value: value,
          monitor: monitor.hwid.join("#")
        })
      }

    } else if (data.type === "checktime") {
      // data.type === "checktime"
      // Use time adjustments
      applyCurrentAdjustmentEvent(true, false)
    } else if (data.type === "refresh") {
      // data.type === "refresh"
      // Force refresh monitors
      refreshMonitors(true, true)
    }

  } catch (e) {
    console.log(`[${type}] Error:`, e)
  }
}




//
//
//  UDP Server
//
//

const udp = {
  server: false,
  start: function (port = 14715) {
    if (udp.server) return false;

    console.log("[UDP] Starting local UDP Server...")
    const dgram = require('dgram')
    const address = (!settings.udpRemote ? 'localhost' : undefined)
    const basePort = Number(port)
    const ports = [basePort, basePort + 13137, basePort + 1603]
      .filter(candidate => Number.isInteger(candidate) && candidate > 0 && candidate <= 65535)

    if (ports.length === 0) {
      console.log("[UDP] No valid ports were available.")
      return false
    }

    const startOnPort = (portIndex) => {
      const server = dgram.createSocket('udp4')
      let isListening = false
      udp.server = server

      const handleError = error => {
        console.log(`[UDP] UDP server error:\n${error.stack}`)
        try {
          server.close()
        } catch (e) { }

        // If `udp.server` no longer points at this socket, stop() (or a
        // newer startOnPort attempt) has already run — don't resurrect the
        // server the user just disabled by retrying on the next port.
        const wasActive = udp.server === server
        if (wasActive) {
          udp.server = false
        }

        if (wasActive && !isListening && portIndex + 1 < ports.length) {
          startOnPort(portIndex + 1)
        }
      }

      server.on('error', handleError);

      server.on('message', async (message, remote) => {
        const sendResponse = response => server.send(`${response}`, remote.port, remote.address)
        try {
          const response = await handleClientMessage(message, remote)
          sendResponse(response)
        } catch(e) {
          console.log(e)
        }
      });

      server.on('listening', () => {
        isListening = true
        const connection = server.address();
        writeSettings({ udpPortActive: connection.port })
        console.log(`[UDP] UDP server listening at ${connection.address}:${connection.port}`);
      });

      try {
        server.bind({ address, port: ports[portIndex] })
      } catch (e) {
        handleError(e)
      }
    }

    startOnPort(0)

  },
  stop: function () {
    try {
      if (udp.server) {
        console.log("[UDP] Stopping local UDP Server.")
        const server = udp.server
        udp.server = false
        server.close()
      }
    } catch (e) {
      console.log("[UDP] Couldn't close UDP server.")
    }
  }
}

//
//
//  Named Pipe Server
//
//

const pipe = {
  server: false,
  start: function () {
    if (pipe.server) return false;

    console.log("[PIPE] Starting named pipe...")

    const server = require('net').createServer(function(stream) {
      stream.on('data', async function(message) {

        console.log('server data:', message.toString());
        const sendResponse = response => stream.write(`${response}`)
        try {
          const response = await handleClientMessage(message)
          sendResponse(response)
        } catch(e) {
          console.log(e)
        }

      });
    });

    pipe.server = server

    server.on('error', error => {
      console.log(`[PIPE] Server error:\n${error.stack}`)
      server.close()
    });

    server.on('listening', () => {
      const connection = server.address();
      console.log(`[PIPE] Server listening at ${connection.toString()}`);
    });

    // Bind to default port, or another if it fails
    try {
      server.listen('\\\\.\\pipe\\twinkle-tray\\cmds');
    } catch (e) {
      console.log(e)
    }

  },
  stop: function () {
    try {
      if (pipe.server) pipe.server.close();
    } catch (e) {
      console.log("[PIPE] Couldn't close server.")
    }
  }
}

pipe.start()
