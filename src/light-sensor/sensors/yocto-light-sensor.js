require('yoctolib-es2017/yocto_api.js');
require('yoctolib-es2017/yocto_lightsensor.js');
const { applyMonitorBrightnessFromLux } = require('../light-sensor.utilts');

class YoctoLightSensor {
  constructor() {
    this.name = 'yocto';
    // Driver calls can finish after disconnect or after a new hub takes over.
    this.generation = 0;
    this.hubConnected = false;
    this.sensorConnected = false;
    this.sensor = null;
    this.currentLux = null;
    this.reconnectTimer = null;
    this.updateInterval = null;
    this.settings = null;
    this.monitors = null;
    this.sendToAllWindows = null;
    this.updateBrightnessThrottle = null;
    this.lastAppliedLevels = null;
  }

  initialize(settings, monitors, sendToAllWindows, updateBrightnessThrottle) {
    this.settings = settings;
    this.monitors = monitors;
    this.sendToAllWindows = sendToAllWindows;
    this.updateBrightnessThrottle = updateBrightnessThrottle;
  }

  async changeSettings(settings) {

    const connectionUrlChanged = this.settings.sensors.yocto.hubUrl !== settings.sensors.yocto.hubUrl;
    this.settings = settings;
    if (connectionUrlChanged) {
      await this.reconnect();
    } else if (this.hubConnected) {
      this._startPolling();
    }
  }

  async reconnect() {
    const generation = await this.disconnect();
    if (generation === this.generation) await this.connect();
  }

  async connect() {
    const generation = ++this.generation;
    try {
      await YAPI.LogUnhandledPromiseRejections();
      if (generation !== this.generation) return;
      await YAPI.DisableExceptions();
      if (generation !== this.generation) return;

      // The hub address can contain credentials, including in driver errors.
      const res = await YAPI.RegisterHub(this.settings.sensors.yocto.hubUrl);
      if (generation !== this.generation) return;
      if (res === YAPI.SUCCESS) {
        this.hubConnected = true;
        console.log("Yocto VirtualHub connected");

        // Setup device callbacks
        YAPI.RegisterDeviceArrivalCallback(() => {
          if (generation !== this.generation) return;
          this.sensorConnected = true;
          this._sendStatus();
        });
        YAPI.RegisterDeviceRemovalCallback(() => {
          if (generation !== this.generation) return;
          this.sensorConnected = false;
          this._sendStatus();
        });

        // Try to find sensor immediately
        this.sensor = YLightSensor.FirstLightSensor();
        if (this.sensor) {
          this.sensorConnected = true;
        }

        this._sendStatus();
        this._startPolling();
      } else {
        throw new Error("Hub connection failed");
      }
    } catch {
      if (generation !== this.generation) return;
      console.error("Yocto connection error");
      this.hubConnected = false;
      this.sensorConnected = false;
      this._sendStatus();
      this._scheduleReconnect();
    }
  }

  async disconnect() {
    const generation = ++this.generation;
    this._stopPolling();
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.hubConnected = false;
    this.sensorConnected = false;
    this.sensor = null;
    this.currentLux = null;
    this.lastAppliedLevels = null;
    this._sendStatus();
    try {
      await YAPI.FreeAPI();
    } catch {
      console.error("Error freeing YAPI");
    }
    return generation;
  }

  _scheduleReconnect() {
    const generation = ++this.generation;
    this._stopPolling();
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
    }

    this.reconnectTimer = setTimeout(() => {
      if (generation !== this.generation) return;
      this.reconnectTimer = null;
      console.log("Attempting Yocto reconnect...");
      return this.reconnect();
    }, 500);
  }

  _startPolling() {
    if (this.updateInterval) { 
      clearInterval(this.updateInterval);
    }
    this.updateInterval = setInterval(() => this._update(), 1000 * (this.settings?.sensorPollingInterval || 5))
  }

  _stopPolling() {
    if (this.updateInterval) {
      clearInterval(this.updateInterval);
    }
    this.updateInterval = null;
  }

  async _update() {
    if (!this.hubConnected) return;

    const generation = this.generation;
    try {
      const res = await YAPI.UpdateDeviceList();
      if (generation !== this.generation) return;
      if (res !== YAPI.SUCCESS) {
        // Connection lost
        this.hubConnected = false;
        this._sendStatus();
        this._scheduleReconnect();
        return;
      }

      await YAPI.HandleEvents();
      if (generation !== this.generation) return;

      const sensor = this.sensor || YLightSensor.FirstLightSensor();
      const online = sensor && await sensor.isOnline();
      if (generation !== this.generation) return;
      if (online) {
        const lux = await sensor.get_currentRawValue();
        if (generation !== this.generation) return;
        this.sensorConnected = true;
        this.currentLux = lux;
        this._applyBrightness();
      } else {
        this.sensorConnected = false;
      }

      this._sendStatus();
    } catch {
      if (generation !== this.generation) return;
      console.error("Yocto polling error");
      this.hubConnected = false;
      this._sendStatus();
      this._scheduleReconnect();
    }
  }

  _sendStatus() {
    if (this.sendToAllWindows) {
      this.sendToAllWindows('light-sensor--yocto', {
        hubConnected: this.hubConnected,
        sensorConnected: this.sensorConnected,
        lux: this.currentLux
      });
    }
  }

  _applyBrightness() {
    if (this.currentLux === null || !this.sensorConnected || !this.monitors || !this.updateBrightnessThrottle || !this.settings.enabled) {
      return;
    }

    this.lastAppliedLevels = applyMonitorBrightnessFromLux(
      this.currentLux,
      this.monitors,
      this.settings.monitorSettings,
      this.updateBrightnessThrottle,
      this.lastAppliedLevels
    );
  }

  _getStatus() {
    return {
      hubConnected: this.hubConnected,
      sensorConnected: this.sensorConnected,
      lux: this.currentLux
    };
  }
}

module.exports = { YoctoLightSensor };
