import React, { useState } from "react"

export default function CoordinateInput({ value, min, max, onCommit }) {
    const [draft, setDraft] = useState(null)

    const commit = (event) => {
        const raw = event.target.value
        const number = Number(raw)
        if (raw !== "" && Number.isFinite(number) && number >= min && number <= max) {
            onCommit(number)
        }
        setDraft(null)
    }

    return React.createElement("input", {
        type: "number", min, max, step: "any",
        value: draft ?? Number(value ?? 0),
        onChange: (event) => setDraft(event.target.value),
        onBlur: commit,
        onKeyDown: (event) => {
            if (event.key === "Enter") event.target.blur()
        },
        style: { width: "100%", boxSizing: "border-box" }
    })
}
