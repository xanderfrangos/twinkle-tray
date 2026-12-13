import React, { memo, useEffect, useMemo, useRef, useState } from "react";
import Slider from "./Slider";
import PanelProfiles from "./PanelProfiles"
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
    profiles: window.settings?.profiles || [],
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
  const [draft, setDraft] = useState(null)
  const [contrastRevision, setContrastRevision] = useState(0)
  const contrastInUse = useRef({})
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

  let updateInterval = null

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

  // Handle <Slider> changes
  const handleChange = (level, slider) => {
    const monitors = { ...state.monitors }
    const sliderMonitor = monitors[slider.props.hwid]
    if (numMonitors && state.linkedLevelsActive) {
      // Update all monitors (linked)
      for (let key in monitors) {
        const monitor = monitors[key]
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

  // A preset captured before the throttled DDC write completes should use
  // the contrast the user can see, even if an older reading arrives first.
  const withContrast = (monitor, raw) => ({
    ...monitor,
    features: { ...monitor.features, "0x12": [raw, monitor.features["0x12"][1]] }
  })

  const handleContrastChange = (monitor, raw) => {
    contrastInUse.current[monitor.id] = { raw, until: Date.now() + SLIDER_IN_USE_MS }
    setState(prev => {
      const current = prev.monitors[monitor.key]
      if (current?.id !== monitor.id || !Array.isArray(current.features?.["0x12"])) return prev
      return { ...prev, monitors: { ...prev.monitors, [monitor.key]: withContrast(current, raw) } }
    })
  }

  const applyProfile = profile => {
    // Drop unsent brightness changes only when the preset replaces them.
    if (profile.setBrightness) {
      changedMonitors.current.clear()
      sliderInUse.current = {}
      setLevelsChanged(false)
    }
    if (profile.setContrast) {
      contrastInUse.current = {}
      setContrastRevision(revision => revision + 1)
    }
    window.ipc.send("apply-profile", profile.uuid)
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
      const monitor = newMonitors[key]
      const contrast = contrastInUse.current[monitor?.id]
      if (contrast?.until > Date.now() && Array.isArray(monitor?.features?.["0x12"])) {
        newMonitors[key] = withContrast(monitor, contrast.raw)
      }
    }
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
      profiles: settings.profiles || [],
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
    if (e.detail) setDraft(null)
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

  const resetBrightnessInterval = () => {
    if (updateInterval) clearInterval(updateInterval)
    updateInterval = setInterval(() => syncBrightness(), (state.updateInterval || 500))
  }

  const handleSlidersLockedUpdate = (e) => setState(prev => ({ ...prev, slidersLocked: e.detail }))
  const handleUpdateProgress = (e) => setState(prev => ({ ...prev, updateProgress: e.detail.progress }))

  useEffect(() => {
    resetBrightnessInterval()
    return () => {
      clearInterval(updateInterval)
    }
  }, [state.monitors, state.updateInterval, numMonitors, doBackgroundEvent, levelsChanged, init])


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
      window.removeEventListener("updateProgress", handleProgressUpdated)
    }
  }, [])

  // The editor can resize without a render of the parent (e.g. confirmation).
  useEffect(() => {
    const panel = window.document.getElementById("panel")
    const observer = new ResizeObserver(() => window.sendHeight(panel.offsetHeight))
    observer.observe(panel)
    return () => observer.disconnect()
  }, [])

  const getMonitors = () => {
    if (!state.monitors || numMonitors == 0) {
      if (state.slidersLocked) {
        return (<div className="no-displays-message" style={{ textAlign: "center", paddingBottom: "15px" }}>{T.t("GENERIC_DETECTING_DISPLAYS")}</div>)
      }
      return (<div className="no-displays-message">{T.t("GENERIC_NO_COMPATIBLE_DISPLAYS")}</div>)
    } else {
      if (state.linkedLevelsActive) {
        // Combine all monitors
        let lastValidMonitor
        for(const key in state.monitors) {
          const monitor = state.monitors[key]
          if(monitor.type == "wmi" || monitor.type == "studio-display" || monitor.type == "software" || (monitor.type == "ddcci" && monitor.brightnessType) || monitor.hdr === "active" || usesGammaSlider(monitor)) {
           lastValidMonitor = monitor 
          }
        }
        if (lastValidMonitor) {
          const monitor = lastValidMonitor
          return (
            <Slider name={T.t("GENERIC_ALL_DISPLAYS")} id={monitor.id} level={monitor.brightness} min={0} max={100} num={monitor.num} monitortype={monitor.type} hwid={monitor.key} key={monitor.key} onChange={handleChange} scrollAmount={window.settings?.scrollFlyoutAmount} />
          )
        }
        return (<div className="no-displays-message">{T.t("GENERIC_NO_COMPATIBLE_DISPLAYS")}</div>)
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
              const powerOff = () => {
                window.ipc.send("sleep-display", monitor.hwid.join("#"))
                monitor.features["0xD6"][0] = (monitor.features["0xD6"][0] >= 4 ? 1 : settings.ddcPowerOffValue)
              }
              const showPowerButton = () => {
                const customFeatureEnabled = window.settings?.monitorFeaturesSettings?.[monitor?.hwid[1]]?.["0xD6"]
                if (monitorFeatures?.["0xD6"] && (monitor.features?.["0xD6"] || customFeatureEnabled)) {
                  return (<div className="feature-power-icon simple" onClick={powerOff}><span className="icon vfix">&#xE7E8;</span><span>{(monitor.features?.["0xD6"][0] >= 4 ? T.t("PANEL_LABEL_TURN_ON") : T.t("PANEL_LABEL_TURN_OFF"))}</span></div>)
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
                          <div className="title">{getMonitorName(monitor, state.names)}</div>
                          { showPowerButton() }
                        </div>
                      </div>
                      <HDRSliders monitor={monitor} scrollAmount={window.settings?.scrollFlyoutAmount} />
                    </div>
                  )
                }
                return (
                  <div className="monitor-sliders" key={monitor.key}>
                    <Slider name={getMonitorName(monitor, state.names)} id={monitor.id} level={monitor.brightness} min={0} max={100} num={monitor.num} monitortype={monitor.type} hwid={monitor.key} key={monitor.key} onChange={handleChange} afterName={showPowerButton()} scrollAmount={window.settings?.scrollFlyoutAmount} />
                  </div>
                )
              } else {
                return (
                  <div className="monitor-sliders extended" key={monitor.key}>
                    <div className="monitor-item" style={{ height: "auto", paddingBottom: "18px" }}>
                      <div className="name-row">
                        <div className="icon">{(monitor.type == "wmi" ? <span>&#xE770;</span> : <span>&#xE7F4;</span>)}</div>
                        <div className="title">{getMonitorName(monitor, state.names)}</div>
                        {showPowerButton()}
                      </div>
                    </div>
                    {/* For HDR displays that only support SDR, hide the regular brightness slider. */}
                    { !isHDROnlySDR && (
                      <div className="feature-row feature-brightness">
                        <div className="feature-icon"><span className="icon vfix">&#xE706;</span></div>
                        <Slider id={monitor.id} level={monitor.brightness} min={0} max={100} num={monitor.num} monitortype={monitor.type} hwid={monitor.key} key={monitor.key} onChange={handleChange} scrollAmount={window.settings?.scrollFlyoutAmount} />
                      </div>
                    )}
                    <DDCCISliders key={contrastRevision} onContrastChange={handleContrastChange} monitor={monitor} monitorFeatures={monitorFeatures} scrollAmount={window.settings?.scrollFlyoutAmount} />
                    {showHDRSliders ? <HDRSliders monitor={monitor} scrollAmount={window.settings?.scrollFlyoutAmount} /> : null}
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
      <div className="titlebar" hidden={!!draft}>
        <div className="title">{T.t("PANEL_TITLE")}</div>
        <div className="icons">
          {
            numMonitors > 1 &&
            <div
              title={T.t("PANEL_BUTTON_LINK_LEVELS")}
              data-active={state.linkedLevelsActive}
              onClick={toggleLinkedLevels}
              className="link">
              &#xE71B;
            </div>
          }
          {
            window.settings.sleepAction !== "none" &&
            <div
              title={T.t("PANEL_BUTTON_TURN_OFF_DISPLAYS")}
              className="off"
              onClick={window.turnOffDisplays}>
              &#xF71D;
            </div>
          }
          <div title={T.t("GENERIC_SETTINGS")} className="settings" onClick={window.openSettings}>&#xE713;</div>
        </div>
      </div>
      {!state.sleeping && !draft && getMonitors()}
      {!state.sleeping && (numMonitors > 0 || draft) && (
        <PanelProfiles profiles={state.profiles} monitors={state.monitors} monitorNames={state.names}
          draft={draft} setDraft={setDraft} onApply={applyProfile} locked={state.slidersLocked} T={T} />
      )}
      {
        (state.update && state.update.show)
          ?
          <div className="updateBar">
            <div className="left">
              {T.t("PANEL_UPDATE_AVAILABLE")}
              ({state.update.version})
            </div>
            <div className="right">
              <a onClick={window.installUpdate}>
                {T.t("GENERIC_INSTALL")}
              </a>
              <a className="icon" title={T.t("GENERIC_DISMISS")} onClick={window.dismissUpdate}>
                &#xEF2C;
              </a>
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
