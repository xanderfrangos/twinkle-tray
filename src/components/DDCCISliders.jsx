import React, { useEffect, useRef } from "react"
const { scaleVolume, unscaleVolume } = require("../volume-utils")
const { scaleFeature, unscaleFeature } = require("../feature-utils")
import { useObject } from "../hooks/useObject"
import { getInputSources } from "./utilts/monitor.util"
import Slider from "./Slider"

export default function DDCCISliders(props) {
    const { monitor, monitorFeatures, monitorName, T } = props

    const featureSettings = window.settings?.monitorFeaturesSettings?.[monitor?.hwid?.[1]]
    const volumeSettings = featureSettings?.["0x62"]
    const volumeLevel = unscaleVolume(monitor.features?.["0x62"]?.[0] ?? 0, monitor.features?.["0x62"], volumeSettings)
    const defaultValues = {}

    // Feature values are raw; the sliders show them as a percentage
    for (const vcp in monitor?.features) {
        // Input buttons always follow the latest reading, even just after a click.
        if (vcp === "0x60") continue
        defaultValues[vcp] = unscaleFeature(monitor.features[vcp]?.[0] ?? 0, monitor.features[vcp], featureSettings?.[vcp])
    }
    defaultValues["0x62"] = volumeLevel
    const [values, setValues] = useObject(defaultValues)

    // Features the user is adjusting, and when that stops counting. New
    // monitor data doesn't move these sliders.
    const inUseUntil = useRef({})
    const setValueInUse = (vcp, value) => {
        inUseUntil.current[vcp] = Date.now() + 1000
        setValues({ [vcp]: value })
    }

    // Follow new values for every feature the user isn't adjusting
    const defaultValuesKey = JSON.stringify(defaultValues)
    useEffect(() => {
        const now = Date.now()
        const updates = {}
        for (const vcp in defaultValues) {
            if (inUseUntil.current[vcp] > now) continue
            if (JSON.stringify(values[vcp]) !== JSON.stringify(defaultValues[vcp])) updates[vcp] = defaultValues[vcp]
        }
        if (Object.keys(updates).length) setValues(updates)
    }, [monitor.id, defaultValuesKey])

    let extraHTML = []

    if (monitor?.features) {
        let i = 0
        for (const vcp in monitor.features) {
            i++

            if (vcp == "0x10" || vcp == "0x13" || vcp == "0xD6") {
                continue; // Skip if brightness or power state
            }

            const feature = monitor.features[vcp]
            if (feature && monitorFeatures?.[vcp] && !(featureSettings?.[vcp]?.linked)) {
                // Feature has a value, is enabled, and not linked
                if (vcp === "0x12") {
                    // Contrast
                    extraHTML.push(
                        <div className="feature-row feature-contrast" key={monitor.key + "_" + vcp}>
                            <div className="feature-icon"><span className="icon vfix">&#xE793;</span></div>
                            <Slider type="contrast" label={`${T.t("PANEL_LABEL_CONTRAST")}, ${monitorName}`} monitorID={monitor.id} level={values[vcp]} monitorName={monitor.name} monitortype={monitor.type} onChange={val => { setValueInUse(vcp, val); setVCP(monitor.id, parseInt(vcp), scaleFeature(val, feature, featureSettings?.[vcp]), true) }} scrollAmount={props.scrollAmount} />
                        </div>
                    )
                } else if (vcp === "0x62") {
                    // Volume
                    extraHTML.push(
                        <div className="feature-row feature-volume" key={monitor.key + "_" + vcp}>
                            <div className="feature-icon"><span className="icon vfix">&#xE767;</span></div>
                            <Slider type="volume" label={`${T.t("PANEL_LABEL_VOLUME")}, ${monitorName}`} monitorID={monitor.id} level={values[vcp]} monitorName={monitor.name} monitortype={monitor.type} onChange={val => { setValueInUse(vcp, val); window.dispatchEvent(new CustomEvent("set-volume", { detail: { monitor: monitor.id, value: scaleVolume(val, feature, volumeSettings) } })) }} scrollAmount={props.scrollAmount} />
                        </div>
                    )
                } else if (vcp === "0x60") {
                    const inputs = getInputSources(feature)
                    if (!inputs.length) continue
                    extraHTML.push(
                        <div className="feature-row feature-inputs" key={monitor.key + "_" + vcp}>
                            <div className="feature-icon"><span className="icon vfix">&#xE839;</span></div>
                            <div className="input-buttons">
                                {inputs.map(({ code, label, active }) =>
                                    <button key={code} className={active ? "button disabled" : "button"} disabled={active} onClick={() => setVCP(monitor.id, 0x60, code, true)}>{label}</button>
                                )}
                            </div>
                        </div >
                    )
                } else {
                    // Custom
                    const settings = featureSettings?.[vcp] ?? {}
                    const label = settings.iconType === "text" && settings.iconText ? settings.iconText : vcp
                    let icon
                    if (settings?.iconType === "windows" && settings?.icon) {
                        icon = (<span className="icon vfix" dangerouslySetInnerHTML={{ __html: `&#x${settings.icon};` }}></span>)
                    } else if (settings?.iconType === "text" && settings?.iconText) {
                        icon = (<span className="icon icon-text vfix">{settings.iconText}</span>)
                    } else {
                        // Default
                        icon = (<span className="icon vfix">&#xe897;</span>)
                    }
                    extraHTML.push(
                        <div className="feature-row feature-volume" key={monitor.key + "_" + vcp}>
                            <div className="feature-icon">{icon}</div>
                            <Slider type="custom" label={`${label}, ${monitorName}`} monitorID={monitor.id} level={values[vcp]} monitorName={monitor.name} monitortype={monitor.type} onChange={val => { setValueInUse(vcp, val); setVCP(monitor.id, parseInt(vcp), scaleFeature(val, feature, settings), true) }} scrollAmount={props.scrollAmount} />
                        </div>
                    )
                }
            }

        }
    }

    return (
        <>
            {extraHTML}
        </>
    )
}

// raw: the value is already in the display's own units and Min/Max applied
function setVCP(monitor, code, value, raw = false) {
    window.dispatchEvent(new CustomEvent("setVCP", {
        detail: {
            monitor,
            code,
            value,
            raw
        }
    }))
}
