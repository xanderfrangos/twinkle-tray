import React, { useState, useEffect } from "react"
import Slider from "./Slider"
const {
    XDR_SDR_MAX_NITS,
    XDR_SDR_BREAKPOINT_PERCENT,
    getXdrMaxNitsForMonitor,
    isXdrEnabledForMonitor,
    sdrLevelToNits
} = require("../xdr-utils")

export default function HDRSliders(props) {
    const { monitor } = props
    const [sdrLevel, setSDRLevel] = useState(monitor?.sdrLevel ?? 0)

    useEffect(() => {
        if (monitor?.sdrLevel !== undefined) {
            setSDRLevel(monitor.sdrLevel)
        }
    }, [monitor?.sdrLevel])

    const xdrEnabled = isXdrEnabledForMonitor(monitor, window.settings)
    const xdrMaxNits = getXdrMaxNitsForMonitor(monitor, window.settings)
    const currentNits = Math.round(sdrLevelToNits(sdrLevel, xdrEnabled, xdrMaxNits))
    const xdrActive = xdrEnabled && currentNits > XDR_SDR_MAX_NITS

    return (
        <div className="feature-row feature-sdr" key={monitor.key + "_sdr"}>
            <div className="feature-icon" title={xdrEnabled ? `${currentNits} nits` : undefined}>
                <span className="text vfix">{xdrActive ? "XDR" : "SDR"}</span>
            </div>
            <Slider
                type="sdr"
                monitorID={monitor.id}
                level={sdrLevel}
                monitorName={monitor.name}
                monitortype={monitor.type}
                xdrEnabled={xdrEnabled}
                xdrActive={xdrActive}
                xdrBreakpoint={XDR_SDR_BREAKPOINT_PERCENT}
                onChange={val => {
                    setSDRLevel(val)
                    if (typeof props.onSDRChange === "function") props.onSDRChange(monitor.key, parseInt(val))
                    setSDRBrightness(monitor.id, parseInt(val))
                }}
                scrollAmount={props.scrollAmount}
            />
        </div>
    )
}

function setSDRBrightness(monitor, value) {
    window.ipc.send("set-sdr-brightness", { monitor, value })
}
