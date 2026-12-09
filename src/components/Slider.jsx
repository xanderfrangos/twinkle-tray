import React from "react";
import { useEffect, Component } from "react"
import PropTypes from 'prop-types';
import { displayLevel } from "./utilts/monitor.util";

export default class Slider extends Component {

    firingEvent = false
    handleChange = (event) => {
        if(event.target.value !== this.props.level)
        this.setState({ level: this.cap(event.target.value) }, this.fireChange)
    }

    handleWheel = (event) => {
        if (this.props.scrolling === false) return false;
        this.setState({ level: this.cap((this.state.level * 1) + Math.sign(event.deltaY) * -1 * (this.props.scrollAmount ?? 1)) }, this.fireChange)
    }

    fireChange = () => {
        if (this.firingEvent === false && this.props.onChange && typeof this.props.onChange == "function") {
            this.firingEvent = true
            this.props.onChange(this.cap(this.state.level) * 1, this)
            this.firingEvent = false
        }
    }

    getName = () => {
        if (this.props.name) {
            return (
                <div className="name-row">
                    <div className="icon" style={{display: (this.props.icon === false ? "none" : "block")}}>{(this.props.monitortype == "wmi" ? <span>&#xE770;</span> : <span>&#xE7F4;</span>)}</div>
                    <div className="title">{this.props.name}</div>
                    {this.props.afterName}
                </div>
            )
        }
    }

    cap = (level) => {
        const min = (this.props.min || 0) * 1
        const max = (this.props.max || 100) * 1
        let capped = level * 1
        if (level < min) {
            capped = min
        } else if (level > max) {
            capped = max
        }
        return capped
    }

    progressStyle = () => {
        const min = (this.props.min || 0) * 1
        const max = (this.props.max || 100) * 1
        const level = this.cap((this.props.level || 0) * 1)
        return { width: (0 + (((level - min) * (100 / (max - min))))) + "%" }
    }

    constructor(props) {
        super(props);
        this.state = {
            level: this.cap((this.props.level === undefined ? 50 : this.props.level)),
        }
        //this.fireChange()
    }

    componentDidUpdate(oldProps) {
        // Follow new levels from outside, so scrolling starts from the shown level
        if (oldProps.level != this.props.level && this.cap(this.props.level) != this.state.level) {
            this.setState({ level: this.cap(this.props.level) })
        }
        if (oldProps.max != this.props.max || oldProps.min != this.props.min) {
            this.setState({
                level: this.cap(this.props.level)
            }, this.fireChange())
        }
    }

    render() {
        const min = (this.props.min || 0) * 1
        const max = (this.props.max || 100) * 1
        const level = this.cap(this.props.level)
        const xdrEnabled = Boolean(this.props.xdrEnabled)
        const xdrActive = Boolean(this.props.xdrActive)
        const xdrBreakpoint = Number.isFinite(this.props.xdrBreakpoint) ? this.props.xdrBreakpoint : 60
        const notchPercent = Math.min(100, Math.max(0, ((xdrBreakpoint - min) / (max - min)) * 100))
        return (
            <div className="monitor-item" onWheel={this.handleWheel}>
                {this.getName()}
                <div className="input--range" data-height={this.props.height} data-xdr-enabled={xdrEnabled ? "true" : undefined} data-xdr-active={xdrActive ? "true" : undefined}>
                    <div className="rangeGroup">
                        <input type="range" min={min} max={max} value={level} data-percent={displayLevel(level) + "%"} onChange={this.handleChange} className="range" />
                        <div className="progress" style={this.progressStyle()}></div>
                        {xdrEnabled ? <div className="xdr-notch" style={{ left: notchPercent + "%" }} title="480 nits (Standard HDR / XDR Boost boundary)"></div> : null}
                    </div>
                    <input type="number" min={min} max={max} value={displayLevel(level)} onChange={this.handleChange} className="val" />
                </div>
            </div>
        );
    }

};