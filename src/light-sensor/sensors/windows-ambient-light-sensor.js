const { applyMonitorBrightnessFromLux, getBrightnessFromLux } = require('../light-sensor.utilts');

let windowsAmbientSensorApi = null;
function getWindowsAmbientSensorApi() {
  if (!windowsAmbientSensorApi) {
    windowsAmbientSensorApi = require("windows-ambient-sensor");
  }
  return windowsAmbientSensorApi;
}

class WindowsAmbientLightSensor {
  constructor() {
    this.name = 'windows';
    this.settings = null;
    this.monitors = null;
    this.sendToAllWindows = null;
    this.updateBrightnessThrottle = null;
    this.interval = null;
    this.sensorsAvailable = [];
    this.currentLux = null;
    this.lastAppliedBrightness = null;
  }

  initialize(settings, monitors, sendToAllWindows, updateBrightnessThrottle) {
    this.settings = settings;
    this.monitors = monitors;
    this.sendToAllWindows = sendToAllWindows;
    this.updateBrightnessThrottle = updateBrightnessThrottle;
  }

  async reconnect() {
    await this.disconnect();
    await this.connect();
  }

  async changeSettings(settings) {
    this.settings = settings;
    await this.disconnect();
    await this.connect();
  }

  async connect() {
    console.log("Windows Ambient Light Sensor: Starting...");
    this._pollSensors();
    this.interval = setInterval(() => {
      this._pollSensors();
    }, 1000 * (this.settings?.sensorPollingInterval || 5));
  }

  async disconnect() {
    if (this.interval) {
      clearInterval(this.interval);
      this.interval = null;
    }
    this.sensorsAvailable = [];
    this.currentLux = null;
    this.lastAppliedBrightness = null;
    this._sendStatus();
    console.log("Windows Ambient Light Sensor: Stopped");
  }

  _sendStatus() {
    if (this.sendToAllWindows) {
      this.sendToAllWindows('light-sensor--windows', {
        sensorsAvailable: this.sensorsAvailable,
        sensorCount: this.sensorsAvailable.length,
        currentLux: this.currentLux
      });
    }
  }

  _pollSensors() {
    try {
      const { getAmbientLightSensors, getLuxValue } = getWindowsAmbientSensorApi();
      const sensors = getAmbientLightSensors();
      this.sensorsAvailable = sensors;

      if (sensors.length === 0) {
        this.currentLux = null;
        this._sendStatus();
        return;
      }

      const lux = getLuxValue();
      if (typeof lux === 'number' && Number.isFinite(lux) && lux >= 0) {
        this.currentLux = lux;
        console.log('Windows sensor - Current Lux:', lux);
        this._applyBrightness();
      } else {
        this.currentLux = null;
      }

      this._sendStatus();
    } catch (error) {
      console.error("Windows Ambient Light Sensor error:", error);
      this.sensorsAvailable = [];
      this.currentLux = null;
      this._sendStatus();
    }
  }

  _applyBrightness() {
    if (this.currentLux === null || !this.monitors || !this.updateBrightnessThrottle || !this.settings || !this.settings.enabled) {
      return;
    }

    const brightness = getBrightnessFromLux(this.currentLux);
    if (brightness === this.lastAppliedBrightness) {
      return;
    }
    this.lastAppliedBrightness = brightness;

    applyMonitorBrightnessFromLux(
      this.currentLux,
      this.monitors,
      this.settings.monitorSettings,
      this.updateBrightnessThrottle
    );
  }
}

module.exports = { WindowsAmbientLightSensor };
