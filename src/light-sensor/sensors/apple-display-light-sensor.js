const { getBrightnessFromLux } = require('../light-sensor.utilts');
const { selectAmbientLightLux } = require('../../apple-display-utils');

const VALID_SENSOR_MODES = ['max', 'front', 'rear', 'average'];

class AppleDisplayLightSensor {
  constructor() {
    this.name = 'apple';
    this.settings = null;
    this.monitors = null;
    this.sendToAllWindows = null;
    this.updateBrightnessThrottle = null;
    this.readSensorsFn = null;
    this.interval = null;
    this.activePollingSeconds = null;
    this.paused = false;
    this.isPolling = false;
    this.pollGeneration = 0;
    this.sensorsAvailable = [];
    this.currentLux = null;
    this.lastAppliedByMonitor = new Map();
  }

  initialize(settings, monitors, sendToAllWindows, updateBrightnessThrottle) {
    this.settings = settings;
    this.monitors = monitors;
    this.sendToAllWindows = sendToAllWindows;
    this.updateBrightnessThrottle = updateBrightnessThrottle;
  }

  setReader(readSensorsFn) {
    this.readSensorsFn = readSensorsFn;
  }

  getSensorMode() {
    const mode = this.settings?.sensors?.apple?.sensorMode;
    return VALID_SENSOR_MODES.includes(mode) ? mode : 'max';
  }

  async reconnect() {
    this.paused = false;
    await this.disconnect();
    await this.connect();
  }

  pause() {
    if (this.paused) return;
    this.paused = true;
    this.pollGeneration++;
    if (this.interval) {
      clearInterval(this.interval);
      this.interval = null;
    }
    this.isPolling = false;
  }

  async resume() {
    if (!this.paused) return;
    this.paused = false;
    if (this.settings?.enabled) {
      await this.connect();
    }
  }

  async changeSettings(settings) {
    this.settings = settings;
    this.lastAppliedByMonitor.clear();

    const nextPollingSeconds = Math.max(1, Number(this.settings?.sensorPollingInterval) || 5);
    if (!this.interval || this.activePollingSeconds !== nextPollingSeconds) {
      await this.disconnect();
      await this.connect();
      return;
    }

    // Already connected at the same polling interval: avoid tearing down the timer
    // or double-polling USB. Recompute immediately from the latest readings if present.
    if (this.sensorsAvailable.length > 0) {
      const lux = selectAmbientLightLux(this.sensorsAvailable, this.getSensorMode());
      if (typeof lux === 'number' && Number.isFinite(lux) && lux >= 0) {
        this.currentLux = lux;
        this._applyBrightness();
      } else {
        this.currentLux = null;
      }
      this._sendStatus();
    } else {
      await this._pollSensors();
    }
  }

  async connect() {
    if (this.paused) return;
    console.log('Apple Display Ambient Light Sensor: Starting...');
    this.pollGeneration++;
    const pollingSeconds = Math.max(1, Number(this.settings?.sensorPollingInterval) || 5);
    this.activePollingSeconds = pollingSeconds;
    this._pollSensors();
    this.interval = setInterval(() => {
      this._pollSensors();
    }, 1000 * pollingSeconds);
  }

  async disconnect() {
    this.paused = false;
    this.pollGeneration++;
    if (this.interval) {
      clearInterval(this.interval);
      this.interval = null;
    }
    this.activePollingSeconds = null;
    this.isPolling = false;
    this.sensorsAvailable = [];
    this.currentLux = null;
    this.lastAppliedByMonitor.clear();
    this._sendStatus();
    console.log('Apple Display Ambient Light Sensor: Stopped');
  }

  sendStatus() {
    this._sendStatus();
  }

  _sendStatus() {
    if (this.sendToAllWindows) {
      this.sendToAllWindows('light-sensor--apple', {
        sensorsAvailable: this.sensorsAvailable,
        sensorCount: this.sensorsAvailable.length,
        currentLux: this.currentLux,
        sensorMode: this.getSensorMode()
      });
    }
  }

  async _pollSensors() {
    if (this.isPolling) return;
    if (typeof this.readSensorsFn !== 'function') {
      this.sensorsAvailable = [];
      this.currentLux = null;
      this._sendStatus();
      return;
    }

    const generation = this.pollGeneration;
    this.isPolling = true;
    try {
      const sensors = await this.readSensorsFn();
      if (generation !== this.pollGeneration) return;

      this.sensorsAvailable = Array.isArray(sensors) ? sensors : [];
      const mode = this.getSensorMode();
      const lux = selectAmbientLightLux(this.sensorsAvailable, mode);

      if (typeof lux === 'number' && Number.isFinite(lux) && lux >= 0) {
        this.currentLux = lux;
        this._applyBrightness();
      } else {
        this.currentLux = null;
      }

      this._sendStatus();
    } catch (error) {
      if (generation !== this.pollGeneration) return;
      console.error('Apple Display Ambient Light Sensor error:', error);
      this.sensorsAvailable = [];
      this.currentLux = null;
      this._sendStatus();
    } finally {
      if (generation === this.pollGeneration) {
        this.isPolling = false;
      }
    }
  }

  _applyBrightness() {
    if (
      this.currentLux === null ||
      !this.monitors ||
      !this.updateBrightnessThrottle ||
      !this.settings ||
      !this.settings.enabled
    ) {
      return;
    }

    const monitorSettingsMap = this.settings.monitorSettings || {};
    for (const [key, monitor] of Object.entries(this.monitors)) {
      const monitorSetting = monitorSettingsMap[key];
      if (!monitorSetting?.enabled) {
        this.lastAppliedByMonitor.delete(key);
        continue;
      }

      const { minLux = 5, maxLux = 250 } = monitorSetting;
      if (maxLux - minLux <= 0) {
        continue;
      }

      const brightness = getBrightnessFromLux(this.currentLux, minLux, maxLux);
      if (this.lastAppliedByMonitor.get(key) === brightness) {
        continue;
      }

      this.lastAppliedByMonitor.set(key, brightness);
      this.updateBrightnessThrottle(monitor.id, brightness, true, false);
    }
  }
}

module.exports = { AppleDisplayLightSensor, VALID_SENSOR_MODES };
