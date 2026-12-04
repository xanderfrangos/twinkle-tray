import { useCallback, useEffect, useMemo, useState } from "react";
import { SettingsOption, SettingsChild } from "../../SettingsOption";

export function AppleDisplaySettings({ T, lightSensorSettings }) {
  const appleSettings = lightSensorSettings.sensors?.apple || { sensorMode: "max" };
  const sensorMode = appleSettings.sensorMode || "max";

  const [appleStatus, setAppleStatus] = useState({
    sensorsAvailable: [],
    sensorCount: 0,
    currentLux: null,
    sensorMode,
  });

  useEffect(() => {
    const handleAppleStatus = (e, status) => {
      setAppleStatus(status);
    };

    window.ipc.on("light-sensor--apple", handleAppleStatus);
    window.ipc.send("request-apple-light-sensor-status");

    return () => {
      window.ipc.removeListener("light-sensor--apple", handleAppleStatus);
    };
  }, []);

  const handleSensorModeChange = useCallback((e) => {
    const newMode = e.target.value;
    const updatedSensors = {
      ...lightSensorSettings.sensors,
      apple: {
        ...appleSettings,
        sensorMode: newMode,
      },
    };
    window.sendSettings({
      lightSensor: {
        ...lightSensorSettings,
        sensors: updatedSensors,
      },
    });
  }, [lightSensorSettings, appleSettings]);

  const sensorMessage = useMemo(() => {
    if (appleStatus.sensorCount === 0) {
      return (
        <p>
          {T.t("SETTINGS_LIGHT_SENSOR_APPLE_NOT_FOUND")}{" "}
          <span className="icon" style={{ color: "red" }}>
            &#xE783;
          </span>
        </p>
      );
    }
    return (
      <p>
        {T.t("SETTINGS_LIGHT_SENSOR_APPLE_FOUND")}{" "}
        <span className="icon" style={{ color: "green" }}>
          &#xE73E;
        </span>
      </p>
    );
  }, [appleStatus.sensorCount, T]);

  const formatPosition = useCallback((position) => {
    if (position === "front") return T.t("SETTINGS_LIGHT_SENSOR_APPLE_POSITION_FRONT");
    if (position === "rear") return T.t("SETTINGS_LIGHT_SENSOR_APPLE_POSITION_REAR");
    return position || "";
  }, [T]);

  const sensorList = useMemo(() => {
    if (appleStatus.sensorsAvailable && appleStatus.sensorsAvailable.length > 0) {
      return (
        <div>
          <p>
            <strong>{T.t("SETTINGS_LIGHT_SENSOR_APPLE_AVAILABLE")}</strong>
          </p>
          <ul>
            {appleStatus.sensorsAvailable.map((sensor, idx) => (
              <li key={sensor.id || idx}>
                {sensor.modelName || T.t("SETTINGS_LIGHT_SENSOR_TYPE_APPLE")}
                {sensor.position ? ` (${formatPosition(sensor.position)})` : ""}:{" "}
                <strong>{typeof sensor.lux === "number" ? `${sensor.lux.toFixed(1)} ${T.t("GENERIC_LUX")}` : "—"}</strong>
                {sensor.hasColor && typeof sensor.colorTemp === "number" ? ` · ${Math.round(sensor.colorTemp)} K` : ""}
              </li>
            ))}
          </ul>
        </div>
      );
    }
    return null;
  }, [appleStatus.sensorsAvailable, formatPosition, T]);

  return (
    <>
      <SettingsOption title={T.t("SETTINGS_LIGHT_SENSOR_APPLE_TITLE")} description={T.t("SETTINGS_LIGHT_SENSOR_APPLE_DESC")}>
        <SettingsChild
          title={T.t("SETTINGS_LIGHT_SENSOR_APPLE_MODE_TITLE")}
          description={T.t("SETTINGS_LIGHT_SENSOR_APPLE_MODE_DESC")}
          input={
            <select value={sensorMode} onChange={handleSensorModeChange}>
              <option value="max">{T.t("SETTINGS_LIGHT_SENSOR_APPLE_MODE_MAX")}</option>
              <option value="front">{T.t("SETTINGS_LIGHT_SENSOR_APPLE_MODE_FRONT")}</option>
              <option value="rear">{T.t("SETTINGS_LIGHT_SENSOR_APPLE_MODE_REAR")}</option>
              <option value="average">{T.t("SETTINGS_LIGHT_SENSOR_APPLE_MODE_AVERAGE")}</option>
            </select>
          }
        />
        <SettingsChild>
          <div>
            {sensorMessage}
            {appleStatus.currentLux !== null && appleStatus.sensorCount > 0 ? (
              <p>
                <strong>{T.t("SETTINGS_LIGHT_SENSOR_APPLE_CURRENT")}</strong> {appleStatus.currentLux.toFixed(1)} {T.t("GENERIC_LUX")}
              </p>
            ) : null}
          </div>
        </SettingsChild>
        {sensorList && <SettingsChild>{sensorList}</SettingsChild>}
      </SettingsOption>
    </>
  );
}
