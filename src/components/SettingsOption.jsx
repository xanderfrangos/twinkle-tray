import React, { useState, useEffect } from "react"
import SafeRender from "./SafeRender"
export const SettingsOptionLabel = React.createContext(undefined)

export function SettingsOption(props) {
    const [expanded, setExpanded] = useState((props.startExpanded ?? false))
    const titleId = React.useId()
    const childrenId = React.useId()

    const title = (props.title ? <div id={titleId} className="option-title">{props.title}</div> : null)
    const icon = (props.icon ? <div className="option-icon icon" dangerouslySetInnerHTML={{ __html: `&#x${props.icon};` }}></div> : null)
    const description = (props.description ? <div id={props.title ? undefined : titleId} className="option-description">{props.description}</div> : null)
    const elem = (props.content ? <div className="option-elem">{props.content}</div> : null)
    const labeledInput = props.title && React.isValidElement(props.input) && props.input.type === "select"
        && !props.input.props["aria-label"] && !props.input.props["aria-labelledby"]
        ? React.cloneElement(props.input, { "aria-labelledby": titleId })
        : props.input
    const input = (props.input ? <div className="input-area"><SettingsOptionLabel.Provider value={props.title ? titleId : undefined}>{labeledInput}</SettingsOptionLabel.Provider></div> : null)
    const className = `settings-option-elem ${props.className ?? ""}`

    return (
        <SafeRender>
            <div className={className} data-expandable={props.expandable} data-force-expandable={props.forceExpandable ?? false} data-expanded={expanded}>
                <div className="parent-panel">
                    {icon}
                    <div className="content-area">
                        {title}
                        {description}
                        {elem}
                    </div>
                    {input}
                    {props.expandable && (
                        <button type="button" className="expand"
                            aria-label={props.expandLabel}
                            aria-labelledby={props.expandLabel ? undefined : titleId}
                            aria-expanded={expanded} aria-controls={childrenId}
                            onClick={() => setExpanded(value => !value)}>
                            <span className="icon" aria-hidden="true">&#xE70D;</span>
                        </button>
                    )}
                </div>
                <div id={childrenId} className="settings-option-children">
                    <div className="children-inner">
                        {props.children}
                    </div>
                </div>
            </div>
        </SafeRender>
    )
}

export function SettingsChild(props) {
    const titleId = React.useId()
    const title = (props.title ? <div id={titleId} className="child-option-title">{props.title}</div> : null)
    const icon = (props.icon ? <div className="option-icon icon" dangerouslySetInnerHTML={{ __html: `&#x${props.icon};` }}></div> : null)
    const description = (props.description ? <div className="child-option-description">{props.description}</div> : null)
    const elem = (props.content ? <div className="option-elem">{props.content}</div> : null)
    const children = (props.children ? <div className="option-elem">{props.children}</div> : null)
    const labeledInput = props.title && React.isValidElement(props.input) && props.input.type === "select"
        && !props.input.props["aria-label"] && !props.input.props["aria-labelledby"]
        ? React.cloneElement(props.input, { "aria-labelledby": titleId })
        : props.input
    const input = (props.input ? <div className="input-area"><SettingsOptionLabel.Provider value={props.title ? titleId : undefined}>{labeledInput}</SettingsOptionLabel.Provider></div> : null)
    const className = `settings-child-elem ${props.className ?? ""}`
    return Array.isArray(props.children)
        ?
        <div>
            {children}
        </div>

        :
        <div className={className}>
            <div className="child-panel">
                {icon}
                <div className="content-area">
                    {title}
                    {description}
                    {elem}
                    {children}
                </div>
                {input}
            </div>
        </div>

}