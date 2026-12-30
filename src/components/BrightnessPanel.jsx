import React, { memo, useEffect, useMemo, useRef, useState } from "react";
import Slider from "./Slider";
import DDCCISliders from "./DDCCISliders"
import HDRSliders from "./HDRSliders";
import TranslateReact from "../TranslateReact"
import getMonitorName from "../utils/BrightnessPanel/getMonitorName";
import { usesGammaSlider, isAdjustableDisplay } from "./utilts/monitor.util";

const BrightnessPanel = memo(function BrightnessPanel() {

  const [state, setState] = useState({
    // The preload may receive monitor data before this component registers
    // its event listener, so begin with the latest available snapshot.
    monitors: window.allMonitors || {},
    displayMode: window.displayMode || "normal",
    overlayItems: window.overlayItems || null,
    hideDisplays: window.settings?.hideDisplays || {},
    linkedLevelsActive: false,
    names: {},
    update: false,
    sleeping: false,
    updateProgress: 0,
    slidersLocked: window.slidersLocked
  })
  const [doBackgroundEvent, setDoBackgroundEvent] = useState(false)
  const [levelsChanged, setLevelsChanged] = useState(false)
  const [init, setInit] = useState(false)
  // Monitors whose level the user changed since the last send. Only these are
  // sent, so opening the panel never writes old values back to every monitor.
  const changedMonitors = useRef(new Set())
  // Remaps from the last settings update, to spot a monitor whose limits changed
  const lastRemaps = useRef(null)
  // Monitors the user is adjusting, with the level they set and when that
  // stops counting. New monitor data doesn't move these sliders.
  const sliderInUse = useRef({})
  const [T] = useState(new TranslateReact({}, {}))
  const [, setLocalizationVersion] = useState(0)

  const numMonitors = useMemo(() => {
    let localNumMonitors = 0
    for (let key in state.monitors) {
      if ((isAdjustableDisplay(state.monitors[key]) || state.monitors[key].hdr === "active") && !(state.hideDisplays?.[key] === true)) localNumMonitors++;
    }
    return localNumMonitors
  }, [state.monitors, state.hideDisplays])

  let panelHeight = -1

  // Enable/Disable linked levels
  const toggleLinkedLevels = () => {
    const linkedLevelsActive = (state.linkedLevelsActive ? false : true)
    setState(prev => ({ ...prev, linkedLevelsActive }))
    window.sendSettings({
      linkedLevelsActive
    })
  }

  // A slider stays the user's for this long after their last input
  const SLIDER_IN_USE_MS = 1000

  const markSliderInUse = (key, level) => {
    sliderInUse.current[key] = { level, until: Date.now() + SLIDER_IN_USE_MS }
  }

  const isSliderInUse = (key) => (sliderInUse.current[key]?.until > Date.now())

  const isLinkedDisplay = (monitor) => state.hideDisplays?.[monitor.key] !== true && isAdjustableDisplay(monitor)

  // Handle <Slider> changes
  const handleChange = (level, slider) => {
    const monitors = { ...state.monitors }
    const sliderMonitor = monitors[slider.props.hwid]
    if (numMonitors && state.linkedLevelsActive) {
      // Update all monitors (linked)
      for (let key in monitors) {
        const monitor = monitors[key]
        if (!isLinkedDisplay(monitor)) continue
        monitor.brightness = level
        changedMonitors.current.add(key)
        markSliderInUse(key, level)
      }
      setState(prev => ({ ...prev, monitors }))
      setLevelsChanged(true)
      if (state.updateInterval === 999) syncBrightness()
    } else if (numMonitors > 0) {
      // Update single monitor
      if (sliderMonitor) {
        sliderMonitor.brightness = level
        changedMonitors.current.add(slider.props.hwid)
        markSliderInUse(slider.props.hwid, level)
      }
      setState(prev => ({ ...prev, monitors }))
      setLevelsChanged(true)
      if (state.updateInterval === 999) syncBrightness()
    }
    window.pauseMonitorUpdates()
  }

  // Update monitor info
  const recievedMonitors = (e) => {
    let newMonitors = { ...e.detail }
    // New data can be behind the slider the user is moving (it was sent up
    // to one update interval ago), so keep their level for those monitors.
    for (const key in newMonitors) {
      if (isSliderInUse(key) && newMonitors[key]) {
        newMonitors[key] = { ...newMonitors[key], brightness: sliderInUse.current[key].level }
      }
    }
    // Reset panel height so it's recalculated
    panelHeight = -1
    setState(prev => ({
      ...prev,
      monitors: newMonitors
    }))
    // Delay initial adjustments
    if (!init) setTimeout(() => { setInit(true) }, 333)
  }

  // The remap that applies to a monitor, matched the same way as the main process
  const getRemap = (remaps, monitor) => {
    if (!remaps || !monitor) return undefined
    return remaps[monitor.id] ?? remaps[monitor.name]
  }

  // Re-send a monitor's level when its min/max remap changed, so the new
  // limits are applied to it. Other settings changes don't send anything.
  const updateMinMax = (remaps) => {
    const previous = lastRemaps.current
    lastRemaps.current = remaps
    if (!previous) return
    let changed = false
    const monitors = window.allMonitors || {}
    for (const key in monitors) {
      const monitor = monitors[key]
      if (JSON.stringify(getRemap(previous, monitor)) !== JSON.stringify(getRemap(remaps, monitor))) {
        changedMonitors.current.add(key)
        changed = true
      }
    }
    if (changed) {
      setLevelsChanged(true)
      setDoBackgroundEvent(true)
    }
  }

  // Update settings
  const recievedSettings = (e) => {
    const settings = e.detail
    const linkedLevelsActive = (settings.linkedLevelsActive ?? false)
    const sleepAction = (settings.sleepAction ?? "none")
    const updateInterval = (settings.updateInterval || 500) * 1
    const remaps = (settings.remaps || {})
    const names = (settings.names || {})
    const hideDisplays = (settings.hideDisplays || {})
    setState(prev => ({
      ...prev,
      linkedLevelsActive,
      remaps,
      names,
      hideDisplays,
      updateInterval,
      sleepAction
    }))
    updateMinMax(remaps)
  }

  const recievedUpdate = (e) => {
    const update = e.detail
    setState(prev => ({ ...prev, update }))
  }

  const recievedSleep = (e) => {
    setState(prev => ({ ...prev, sleeping: e.detail }))
  }



  // Send new brightness to monitors, if changed
  const syncBrightness = () => {
    const monitors = state.monitors
    if (init && levelsChanged && (window.showPanel || doBackgroundEvent) && numMonitors) {
      setDoBackgroundEvent(false)
      setLevelsChanged(false)
      const changed = changedMonitors.current
      changedMonitors.current = new Set()
      try {
        for (let idx in monitors) {
          if (changed.has(idx) && isAdjustableDisplay(monitors[idx])) {
            window.updateBrightness(monitors[idx].id, monitors[idx].brightness)
          }
        }
      } catch (e) {
        console.error("Could not update brightness")
      }
    }
  }

  const handleSlidersLockedUpdate = (e) => setState(prev => ({ ...prev, slidersLocked: e.detail }))
  const handleUpdateProgress = (e) => setState(prev => ({ ...prev, updateProgress: e.detail.progress }))
  const handleDisplayModeUpdated = (e) => setState(prev => ({ ...prev, displayMode: e.detail }))
  const handleOverlayItemsUpdated = (e) => setState(prev => ({ ...prev, overlayItems: e.detail }))

  // Each slider move replaces state.monitors. Keep the latest values without
  // restarting the timer, or a continuous drag never reaches its first tick.
  const latestSync = useRef(syncBrightness)
  React.useLayoutEffect(() => {
    latestSync.current = syncBrightness
  })

  useEffect(() => {
    if (!init || !levelsChanged) return
    const timer = setInterval(() => latestSync.current(), state.updateInterval || 500)
    return () => clearInterval(timer)
  }, [state.updateInterval, levelsChanged, init])


  useEffect(() => {
    const handleMonitorsUpdated = (e) => recievedMonitors(e)
    const handleSettingsUpdated = (e) => recievedSettings(e)
    const handleLocalizationUpdated = (e) => {
      T.setLocalizationData(e.detail.desired, e.detail.default)
      setLocalizationVersion(version => version + 1)
    }
    const handleUpdateUpdated = (e) => recievedUpdate(e)
    const handleSleepUpdated = (e) => recievedSleep(e)
    const handleSlidersLockedUpdated = (e) => handleSlidersLockedUpdate(e)
    const handleProgressUpdated = (e) => handleUpdateProgress(e)

    window.addEventListener("monitorsUpdated", handleMonitorsUpdated)
    window.addEventListener("settingsUpdated", handleSettingsUpdated)
    window.addEventListener("localizationUpdated", handleLocalizationUpdated)
    window.addEventListener("updateUpdated", handleUpdateUpdated)
    window.addEventListener("sleepUpdated", handleSleepUpdated)
    window.addEventListener("slidersLocked", handleSlidersLockedUpdated)
    window.addEventListener("displayModeUpdated", handleDisplayModeUpdated)
    window.addEventListener("overlayItemsUpdated", handleOverlayItemsUpdated)

    if (window.isAppX === false) {
      window.addEventListener("updateProgress", handleProgressUpdated)
    }

    // The lock can change between the first draw and adding the listener
    // above. The preload always keeps window.slidersLocked current.
    setState(prev => (prev.slidersLocked === window.slidersLocked ? prev : { ...prev, slidersLocked: window.slidersLocked }))

    // Update brightness every interval, if changed
    window.requestSettings()
    window.requestMonitors()
    window.ipc.send('request-localization')
    window.reactReady = true

    return () => {
      window.removeEventListener("monitorsUpdated", handleMonitorsUpdated)
      window.removeEventListener("settingsUpdated", handleSettingsUpdated)
      window.removeEventListener("localizationUpdated", handleLocalizationUpdated)
      window.removeEventListener("updateUpdated", handleUpdateUpdated)
      window.removeEventListener("sleepUpdated", handleSleepUpdated)
      window.removeEventListener("slidersLocked", handleSlidersLockedUpdated)
      window.removeEventListener("displayModeUpdated", handleDisplayModeUpdated)
      window.removeEventListener("overlayItemsUpdated", handleOverlayItemsUpdated)
      window.removeEventListener("updateProgress", handleProgressUpdated)
    }
  }, [])

  useEffect(() => {
    const height = window.document.getElementById("panel").offsetHeight
    if (panelHeight != height) {
      panelHeight = height
      window.sendHeight(height)
    }
  })

  // Rows for a hotkey overlay that changed something other than brightness
  // (contrast, volume, SDR or a custom VCP code). The main process sends the
  // level for each display it changed, so this works even when the feature's
  // slider isn't enabled in the panel.
  const getOverlayItems = () => {
    return state.overlayItems.map((item) => {
      const monitor = state.monitors[item.monitorKey]
      let icon
      if (item.target === "contrast") {
        icon = (<span className="icon vfix">&#xE793;</span>)
      } else if (item.target === "volume") {
        icon = (<span className="icon vfix">&#xE767;</span>)
      } else if (item.target === "sdr") {
        icon = (<span className="text vfix">SDR</span>)
      } else {
        const featureSettings = window.settings?.monitorFeaturesSettings?.[monitor?.hwid?.[1]]?.[item.target]
        if (featureSettings?.iconType === "windows" && featureSettings?.icon) {
          icon = (<span className="icon vfix" dangerouslySetInnerHTML={{ __html: `&#x${featureSettings.icon};` }}></span>)
        } else if (featureSettings?.iconType === "text" && featureSettings?.iconText) {
          icon = (<span className="icon icon-text vfix">{featureSettings.iconText}</span>)
        } else {
          icon = (<span className="icon vfix">&#xe897;</span>)
        }
      }
      return (
        <div className="monitor-sliders extended" key={item.monitorKey + "_" + item.target}>
          <div className="feature-row feature-overlay">
            <div className="feature-icon">{icon}</div>
            <Slider type={item.target} monitorID={monitor?.id} level={item.level} min={0} max={100} monitorName={monitor?.name} monitortype={monitor?.type} />
          </div>
        </div>
      )
    })
  }

  const getMonitors = () => {
    if (!state.monitors || numMonitors == 0) {
      if (state.slidersLocked) {
        return (<div className="no-displays-message" style={{ textAlign: "center", paddingBottom: "15px" }}>{T.t("GENERIC_DETECTING_DISPLAYS")}</div>)
      }
      return (<div className="no-displays-message">{T.t("GENERIC_NO_COMPATIBLE_DISPLAYS")}</div>)
    } else {
      // Use the same starting level as scrolling on the tray icon. Displays
      // with only an HDR slider still need their individual controls.
      const linkedDisplay = state.linkedLevelsActive && Object.values(state.monitors).find(isLinkedDisplay)
      if (linkedDisplay) {
        const monitor = linkedDisplay
        return (
          <Slider name={T.t("GENERIC_ALL_DISPLAYS")} label={`${T.t("PANEL_LABEL_BRIGHTNESS")}, ${T.t("GENERIC_ALL_DISPLAYS")}`} id={monitor.id} level={monitor.brightness} min={0} max={100} num={monitor.num} monitortype={monitor.type} hwid={monitor.key} key={monitor.key} onChange={handleChange} scrollAmount={window.settings?.scrollFlyoutAmount} />
        )
      } else {
        // Show all valid monitors individually
        const sorted = Object.values(state.monitors).slice(0).sort((a, b) => {
          const aSort = (a.order === undefined ? 999 : a.order * 1)
          const bSort = (b.order === undefined ? 999 : b.order * 1)
          return aSort - bSort
        })
        let useFeatures = false
        // Check if we should use the extended DDC/CI layout or simple layout
        for (const { hwid } of sorted) {
          const monitorFeatures = window.settings?.monitorFeatures?.[hwid[1]]
          for (const vcp in monitorFeatures) {
            if (vcp == "0x10" || vcp == "0x13" || vcp == "0xD6") {
              continue; // Skip if brightness or power state
            }
            const feature = monitorFeatures[vcp]
            if (feature) {
              // Feature is active
              // Now we check if there are any settings active for the feature
              const featureSettings = window.settings.monitorFeaturesSettings?.[hwid[1]]
              if (!(featureSettings?.[vcp]?.linked)) {
                // Isn't linked
                useFeatures = true
              }
            }
          }
        }

        return sorted.map((monitor) => {
          if ((!isAdjustableDisplay(monitor) && monitor.hdr !== "active") || window.settings?.hideDisplays?.[monitor.key] === true) {
            return (<div key={monitor.key}></div>)
          } else {
            if (monitor.type == "wmi" || monitor.type == "studio-display" || monitor.type == "software" || (monitor.type == "ddcci" && monitor.brightnessType) || monitor.hdr === "active" || usesGammaSlider(monitor)) {

              let hasFeatures = true
              let featureCount = 0
              const monitorFeatures = window.settings?.monitorFeatures?.[monitor.hwid[1]]
              const features = ["0x12", "0xD6", "0x62"]
              if (monitor.features) {
                features.forEach(f => {
                  // Check monitor features
                  if (monitor.features[f] && monitor.features[f].length > 1) {
                    // Check that user has enabled feature
                    if (monitorFeatures && monitorFeatures[f]) {
                      // Track feature
                      hasFeatures = true
                      featureCount++
                    }
                  }
                })
              }
              let showHDRSliders = false
              if((monitor.hdr === "active" || window.settings?.hdrDisplays?.[monitor.key]) && !(window.settings?.sdrAsMainSliderDisplays?.[monitor.key])) {
                // Has HDR slider enabled
                hasFeatures = true
                useFeatures = true
                showHDRSliders = true
              }
              const monitorName = getMonitorName(monitor, state.names)
              const brightnessLabel = `${T.t("PANEL_LABEL_BRIGHTNESS")}, ${monitorName}`
              const showPowerButton = () => {
                const customFeatureEnabled = window.settings?.monitorFeaturesSettings?.[monitor?.hwid[1]]?.["0xD6"]
                const power = monitor.features?.["0xD6"]
                if (monitorFeatures?.["0xD6"] && (power || customFeatureEnabled)) {
                  const label = power?.[0] >= 4 ? T.t("PANEL_LABEL_TURN_ON") : T.t("PANEL_LABEL_TURN_OFF")
                  const togglePower = () => {
                    window.ipc.send("sleep-display", monitor.hwid.join("#"))
                    if (power) power[0] = power[0] >= 4 ? 1 : window.settings.ddcPowerOffValue
                  }
                  return (
                    <button type="button" className="feature-power-icon simple" aria-label={`${label}, ${monitorName}`} onClick={togglePower}>
                      <span className="icon vfix" aria-hidden="true">&#xE7E8;</span><span>{label}</span>
                    </button>
                  )
                }
              }

              // Check if it's an HDR display and only supports SDR brightness adjustment.
              const isHDROnlySDR = (monitor.hdr === "active" || monitor.hdr === "supported") && monitor.type === "none" && !usesGammaSlider(monitor);
              
              if (!useFeatures || !hasFeatures) {
                // For HDR displays that only support SDR, the HDR slider is displayed directly instead of the regular brightness slider.
                if (isHDROnlySDR) {
                  return (
                    <div className="monitor-sliders extended" key={monitor.key}>
                      <div className="monitor-item" style={{ height: "auto", paddingBottom: "18px" }}>
                        <div className="name-row">
                          <div className="icon"><span>&#xE7F4;</span></div>
                          <div className="title">{monitorName}</div>
                          { showPowerButton() }
                        </div>
                      </div>
                      <HDRSliders monitor={monitor} label={`SDR ${brightnessLabel}`} scrollAmount={window.settings?.scrollFlyoutAmount} />
                    </div>
                  )
                }
                return (
                  <div className="monitor-sliders" key={monitor.key}>
                    <Slider name={monitorName} label={brightnessLabel} id={monitor.id} level={monitor.brightness} min={0} max={100} num={monitor.num} monitortype={monitor.type} hwid={monitor.key} key={monitor.key} onChange={handleChange} afterName={showPowerButton()} scrollAmount={window.settings?.scrollFlyoutAmount} />
                  </div>
                )
              } else {
                return (
                  <div className="monitor-sliders extended" key={monitor.key}>
                    <div className="monitor-item" style={{ height: "auto", paddingBottom: "18px" }}>
                      <div className="name-row">
                        <div className="icon">{(monitor.type == "wmi" ? <span>&#xE770;</span> : <span>&#xE7F4;</span>)}</div>
                        <div className="title">{monitorName}</div>
                        {showPowerButton()}
                      </div>
                    </div>
                    {/* For HDR displays that only support SDR, hide the regular brightness slider. */}
                    { !isHDROnlySDR && (
                      <div className="feature-row feature-brightness">
                        <div className="feature-icon"><span className="icon vfix">&#xE706;</span></div>
                        <Slider label={brightnessLabel} id={monitor.id} level={monitor.brightness} min={0} max={100} num={monitor.num} monitortype={monitor.type} hwid={monitor.key} key={monitor.key} onChange={handleChange} scrollAmount={window.settings?.scrollFlyoutAmount} />
                      </div>
                    )}
                    <DDCCISliders monitor={monitor} monitorName={monitorName} T={T} monitorFeatures={monitorFeatures} scrollAmount={window.settings?.scrollFlyoutAmount} />
                    {showHDRSliders ? <HDRSliders monitor={monitor} label={`SDR ${brightnessLabel}`} scrollAmount={window.settings?.scrollFlyoutAmount} /> : null}
                  </div>
                )
              }
            }
          }
        })
      }
    }
  }

  return (
    <div className="window-base" data-theme={window.settings.theme || "default"} id="panel" data-sliders-locked={state.slidersLocked}>
      <div className="titlebar">
        <div className="title">{T.t("PANEL_TITLE")}</div>
        <div className="icons">
          {
            numMonitors > 1 &&
            <button type="button"
              title={T.t("PANEL_BUTTON_LINK_LEVELS")}
              aria-label={T.t("PANEL_BUTTON_LINK_LEVELS")}
              aria-pressed={state.linkedLevelsActive}
              data-active={state.linkedLevelsActive}
              onClick={toggleLinkedLevels}
              className="link">
              &#xE71B;
            </button>
          }
          {
            window.settings.sleepAction !== "none" &&
            <button type="button"
              title={T.t("PANEL_BUTTON_TURN_OFF_DISPLAYS")}
              aria-label={T.t("PANEL_BUTTON_TURN_OFF_DISPLAYS")}
              className="off"
              onClick={window.turnOffDisplays}>
              &#xF71D;
            </button>
          }
          <button type="button" title={T.t("GENERIC_SETTINGS")} aria-label={T.t("GENERIC_SETTINGS")} className="settings" onClick={window.openSettings}>&#xE713;</button>
        </div>
      </div>
      {state.sleeping ? (<div></div>) : (state.displayMode === "overlay" && state.overlayItems?.length ? getOverlayItems() : getMonitors())}
      {
        (state.update && state.update.show)
          ?
          <div className="updateBar">
            <div className="left">
              {T.t("PANEL_UPDATE_AVAILABLE")}
              ({state.update.version})
            </div>
            <div className="right">
              <button type="button" onClick={window.installUpdate}>
                {T.t("GENERIC_INSTALL")}
              </button>
              <button type="button" className="icon" title={T.t("GENERIC_DISMISS")} aria-label={T.t("GENERIC_DISMISS")} onClick={window.dismissUpdate}>
                &#xEF2C;
              </button>
            </div>
          </div>
          :
          (state.update && state.update.downloading)
          &&
          <div className="updateBar">
            <div className="left progress">
              <div className="progress-bar">
                <div style={{ width: `${state.updateProgress}%` }}>
                </div>
              </div>
            </div>
            <div className="right">
              {state.updateProgress}%
            </div>
          </div>
      }
      <div id="mica">
        <div className="displays" style={{ visibility: window.micaState.visibility }}>
          <div className="blur">
            <img alt="" src={window.micaState.src} width="2560" height="1440" />
          </div>
        </div>
        <div className="noise"></div>
      </div>
    </div>
  )
})

export default BrightnessPanel
