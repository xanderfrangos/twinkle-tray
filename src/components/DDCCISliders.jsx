import React, { useEffect, useRef } from "react"
const { scaleVolume, unscaleVolume } = require("../volume-utils")
const { scaleFeature, unscaleFeature } = require("../feature-utils")
import { useObject } from "../hooks/useObject"
import Slider from "./Slider"

export default function DDCCISliders(props) {
    const { monitor, monitorFeatures } = props

    const featureSettings = window.settings?.monitorFeaturesSettings?.[monitor?.hwid?.[1]]
    const volumeSettings = featureSettings?.["0x62"]
    const volumeLevel = unscaleVolume(monitor.features?.["0x62"]?.[0] ?? 0, monitor.features?.["0x62"], volumeSettings)
    const defaultValues = {}

    // Feature values are raw; the sliders show them as a percentage
    for (const vcp in monitor?.features) {
        defaultValues[vcp] = vcp === "0x60"
            ? monitor?.features?.[vcp] ?? 0
            : unscaleFeature(monitor?.features?.[vcp]?.[0] ?? 0, monitor?.features?.[vcp], featureSettings?.[vcp])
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

    const inputsData = {
        1: "VGA-1",
        2: "VGA-2",
        3: "DVI-1",
        4: "DVI-2",
        5: "Composite video 1",
        6: "Composite video 2",
        7: "S-Video-1",
        8: "S-Video-2",
        9: "Tuner-1",
        10: "Tuner-2",
        11: "Tuner-3",
        12: "Component video (YPrPb/YCrCb) 1",
        13: "Component video (YPrPb/YCrCb) 2",
        14: "Component video (YPrPb/YCrCb) 3",
        15: "DisplayPort-1",
        16: "DisplayPort-2",
        17: "HDMI-1",
        18: "HDMI-2"
    }

    const changeInputsState = (code) => {
        const a = [code, [...values["0x60"][1]]]
        setValueInUse("0x60", a)
    }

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
                            <Slider type="contrast" monitorID={monitor.id} level={values[vcp]} monitorName={monitor.name} monitortype={monitor.type} onChange={val => {
                                const raw = scaleFeature(val, feature, featureSettings?.[vcp])
                                setValueInUse(vcp, val)
                                props.onContrastChange?.(monitor, raw)
                                setVCP(monitor.id, parseInt(vcp), raw, true)
                            }} scrollAmount={props.scrollAmount} />
                        </div>
                    )
                } else if (vcp === "0x62") {
                    // Volume
                    extraHTML.push(
                        <div className="feature-row feature-volume" key={monitor.key + "_" + vcp}>
                            <div className="feature-icon"><span className="icon vfix">&#xE767;</span></div>
                            <Slider type="volume" monitorID={monitor.id} level={values[vcp]} monitorName={monitor.name} monitortype={monitor.type} onChange={val => { setValueInUse(vcp, val); window.dispatchEvent(new CustomEvent("set-volume", { detail: { monitor: monitor.id, value: scaleVolume(val, feature, volumeSettings) } })) }} scrollAmount={props.scrollAmount} />
                        </div>
                    )
                } else if (vcp === "0x60") {
                    // Input
                    extraHTML.push(
                        <div className="feature-row feature-inputs" key={monitor.key + "_" + vcp}>
                            <div className="feature-icon"><span className="icon vfix">&#xE839;</span></div>
                            <div style={{ display: "flex", flexWrap: "wrap", gap: "3px" }}>
                                {values["0x60"][1].map(e =>
                                    <button key={e + monitor.id} className={values["0x60"][0] === e ? "button disabled" : "button"} disabled={values["0x60"][0] === e} onClick={() => { setVCP(monitor.id, parseInt(vcp), e); changeInputsState(e) }}>{inputsData[e]}</button>
                                )}
                            </div>
                        </div >
                    )
                } else {
                    // Custom
                    const settings = featureSettings?.[vcp] ?? {}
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
                            <Slider type="custom" monitorID={monitor.id} level={values[vcp]} monitorName={monitor.name} monitortype={monitor.type} onChange={val => { setValueInUse(vcp, val); setVCP(monitor.id, parseInt(vcp), scaleFeature(val, feature, settings), true) }} scrollAmount={props.scrollAmount} />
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
