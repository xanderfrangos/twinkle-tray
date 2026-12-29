import React from "react";

export default class Titlebar extends React.Component {

  constructor(props) {
    super(props)
    this.state = {
      active: false,
      maximized: false
    }
  }
  componentDidMount() {
    window.ipc.on("settingsWindowMove", this.handleWindowMove)
  }
  componentWillUnmount() {
    window.ipc.removeListener("settingsWindowMove", this.handleWindowMove)
  }
  handleWindowMove = (_event, position) => {
    const maximized = position[2]
    if (typeof maximized === "boolean") {
      this.setState((state) => state.maximized === maximized ? null : { maximized })
    }
  }
  render() {
    return (
      <div className="window-titlebar">
        <div className="titlebar-drag-region" ></div>
        <div className="window-title"><div className="appIcon" style={{ display: 'none' }}></div><div>{this.props.title || ""}</div></div>
        <div className="window-controls-container">
          <div className="window-icon-bg" onClick={() => { window.ipc.send("windowMinimize") }}>
            <div className="window-icon window-minimize"></div>
          </div>
          <div className="window-icon-bg" onClick={() => { window.ipc.send("windowToggleMaximize") }}>
            <div className={"window-icon window-max-restore " + (this.state.maximized ? "window-unmaximize" : "window-maximize")}></div>
          </div>
          <div className="window-icon-bg window-close-bg" onClick={() => { window.ipc.send("windowClose")}}>
            <div className="window-icon window-close"></div>
          </div>
        </div>
      </div>
    );
  }
};

