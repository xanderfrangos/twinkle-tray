import React, { useState } from "react"
import ProfileLevels, { captureProfileLevels, createProfile } from "./ProfileLevels"

export default function PanelProfiles({ profiles, draft, setDraft, monitors, monitorNames, locked, onApply, T }) {
  const [confirmDelete, setConfirmDelete] = useState(false)
  const presets = profiles.filter(profile => profile.setBrightness || profile.setContrast)

  function addProfile() {
    const levels = captureProfileLevels({ setBrightness: true, setContrast: true }, monitors)
    setDraft({ name: "", setBrightness: !!levels.monitors, setContrast: !!levels.contrast, ...levels })
  }

  if (!draft) {
    return (
      <div className="panel-profiles profile-list" role="group" aria-label={T.t("SETTINGS_PROFILES_TITLE")}>
        {presets.map(profile => {
          const name = profile.name || T.t("SETTINGS_PROFILES_NAME")
          return (
            <div className="profile-pair" key={profile.uuid}>
              <button type="button" className="profile-apply" disabled={locked} onClick={() => onApply(profile)}
                title={T.t("PANEL_PROFILE_APPLY", name)} aria-label={T.t("PANEL_PROFILE_APPLY", name)}>{name}</button>
              <button type="button" className="profile-edit icon" onClick={() => setDraft(profile)}
                title={T.t("PANEL_PROFILE_EDIT", name)} aria-label={T.t("PANEL_PROFILE_EDIT", name)}>&#xE70F;</button>
            </div>
          )
        })}
        <button type="button" className="profile-new" onClick={addProfile} disabled={locked}
          title={T.t("SETTINGS_PROFILES_ADD")} aria-label={T.t("SETTINGS_PROFILES_ADD")}>
          +{!presets.length && " " + T.t("SETTINGS_PROFILES_ADD")}
        </button>
      </div>
    )
  }

  const original = draft.uuid && profiles.find(profile => profile.uuid === draft.uuid)
  const valid = draft.name.trim().length > 0 && (draft.setBrightness || draft.setContrast) && (!draft.uuid || !!original)
  const updateDraft = changes => setDraft(previous => ({ ...previous, ...changes }))
  const cancel = () => {
    if (confirmDelete) setConfirmDelete(false)
    else setDraft(null)
  }

  function save(apply) {
    if (!valid || (apply && locked)) return
    // Keep app triggers, overlay and tray settings owned by the full editor.
    const { monitors, contrast, setBrightness, setContrast } = draft
    const saved = { ...(original || createProfile()), name: draft.name.trim(), monitors, contrast, setBrightness, setContrast }
    const next = original ? profiles.map(profile => profile === original ? saved : profile) : [...profiles, saved]
    window.sendSettings({ profiles: next })
    setDraft(null)
    if (apply) onApply(saved)
  }

  function remove() {
    window.sendSettings({ profiles: profiles.filter(profile => profile !== original) })
    setConfirmDelete(false)
    setDraft(null)
  }

  return (
    <div className="panel-profiles profile-editor" onKeyDown={event => {
      if (event.key === "Escape") {
        event.stopPropagation()
        cancel()
      }
    }}>
      {confirmDelete ? (
        <>
          <p>{T.t("PANEL_PROFILE_DELETE", original?.name || T.t("SETTINGS_PROFILES_NAME"))}</p>
          <div className="profile-actions">
            <button type="button" className="button" onClick={cancel}>{T.t("GENERIC_CANCEL")}</button>
            <button type="button" className="button" onClick={remove}>{T.t("GENERIC_DELETE")}</button>
          </div>
        </>
      ) : (
        <>
          <div className="profile-header">
            <button type="button" className="profile-back icon" title={T.t("GENERIC_CANCEL")} aria-label={T.t("GENERIC_CANCEL")} onClick={cancel}>&#xE72B;</button>
            <input autoFocus type="text" className="profile-name" value={draft.name} placeholder={T.t("SETTINGS_PROFILES_NAME")}
              aria-label={T.t("SETTINGS_PROFILES_NAME")} onChange={event => updateDraft({ name: event.target.value })} />
            {original && <button type="button" className="profile-delete icon" title={T.t("GENERIC_DELETE")} aria-label={T.t("GENERIC_DELETE")}
              onClick={() => setConfirmDelete(true)}>&#xE74D;</button>}
          </div>
          <div className="profile-levels">
            <ProfileLevels compact profile={draft} updateProfile={updateDraft} monitors={monitors} monitorNames={monitorNames} T={T} />
          </div>
          <div className="profile-actions">
            <button type="button" className="button profile-save" disabled={!valid} onClick={() => save(false)}>{T.t("GENERIC_SAVE")}</button>
            <button type="button" className="button button-primary profile-save-apply" disabled={!valid || locked}
              onClick={() => save(true)}>{T.t("PANEL_PROFILE_SAVE_APPLY")}</button>
          </div>
        </>
      )}
    </div>
  )
}
