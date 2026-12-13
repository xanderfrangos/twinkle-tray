import React from "react"
import Slider from "./Slider"
import { getMonitorName, isAdjustableDisplay } from "./utilts/monitor.util"

const { supportsProfileContrast, getProfileLevel } = require("../profile-utils")
const { unscaleFeature } = require("../feature-utils")

export function createProfile() {
    return {
        id: crypto.randomUUID(),
        uuid: crypto.randomUUID(),
        name: "",
        path: "",
        overlayType: "normal",
        setBrightness: false,
        monitors: {},
        setContrast: false,
        contrast: {},
        showInMenu: false
    }
}

function getProfileDisplays(profile, monitors) {
    const displays = Object.values(monitors ?? {}).filter(monitor => !window.settings?.hideDisplays?.[monitor.key])
    return {
        brightnessDisplays: profile.setBrightness ? displays.filter(isAdjustableDisplay) : [],
        contrastDisplays: profile.setContrast ? displays.filter(supportsProfileContrast) : []
    }
}

export function captureProfileLevels(profile, monitors) {
    const { brightnessDisplays, contrastDisplays } = getProfileDisplays(profile, monitors)
    const changes = {}
    if (brightnessDisplays.length) {
        changes.monitors = { ...profile.monitors }
        for (const monitor of brightnessDisplays) {
            if (Number.isFinite(monitor.brightness)) changes.monitors[monitor.id] = getProfileLevel(monitor.brightness)
        }
    }
    if (contrastDisplays.length) {
        changes.contrast = { ...profile.contrast }
        for (const monitor of contrastDisplays) {
            const feature = monitor.features["0x12"]
            const settings = window.settings?.monitorFeaturesSettings?.[monitor.hwid?.[1]]?.["0x12"]
            changes.contrast[monitor.id] = unscaleFeature(feature[0], feature, settings)
        }
    }
    return changes
}

export default function ProfileLevels({ profile, updateProfile, monitors, monitorNames = {}, T, compact = false }) {
    const { brightnessDisplays, contrastDisplays } = getProfileDisplays(profile, monitors)

    function renderToggle(key, label) {
        return (
            <label className="feature-toggle-row">
                <input type="checkbox" checked={!!profile[key]} data-checked={!!profile[key]} onChange={e => updateProfile({ [key]: e.target.checked })} />
                <span className="feature-toggle-label">{T.t(label)}</span>
            </label>
        )
    }

    function renderLevels(displays, key) {
        return displays.map(monitor => (
            <Slider key={monitor.id + "." + key} min={0} max={100} name={getMonitorName(monitor, monitorNames)} height="short"
                level={getProfileLevel(profile[key]?.[monitor.id])} scrolling={false}
                onChange={level => updateProfile({ [key]: { ...profile[key], [monitor.id]: level } })} />
        ))
    }

    return (
        <>
            {renderToggle("setBrightness", compact ? "PANEL_LABEL_BRIGHTNESS" : "SETTINGS_PROFILES_BRIGHTNESS_TOGGLE")}
            <div className="profile-monitors">{renderLevels(brightnessDisplays, "monitors")}</div>
            {renderToggle("setContrast", compact ? "PANEL_LABEL_CONTRAST" : "SETTINGS_PROFILES_CONTRAST_TOGGLE")}
            <div className="profile-monitors">
                {renderLevels(contrastDisplays, "contrast")}
                {profile.setContrast && !contrastDisplays.length && <p>{T.t("SETTINGS_PROFILES_NO_CONTRAST")}</p>}
            </div>
            {(brightnessDisplays.length > 0 || contrastDisplays.length > 0) &&
                <button type="button" className="button" onClick={() => updateProfile(captureProfileLevels(profile, monitors))}>{T.t("SETTINGS_PROFILES_USE_CURRENT")}</button>}
        </>
    )
}
