// Type definitions for the native WMI bridge addon. Reads and writes the
// internal display's brightness through WMI instead of WMIC.exe.

/** Monitor entry as reported by the WMI bridge (WmiMonitorID class). */
interface WmiMonitorEntry {
    InstanceName: string;
    SerialNumberID?: string;
    UserFriendlyName?: string;
}

/** Internal display brightness; { failed: true } when unavailable. */
interface WmiBrightnessReading {
    failed?: boolean;
    InstanceName?: string;
    Brightness?: number;
}

declare class WMIBridge {
    /** Sets the internal display's brightness; resolves false on failure. */
    setBrightness(level?: number): Promise<boolean>;
    /** Reads the internal display's brightness; { failed: true } on failure. */
    getBrightness(): Promise<WmiBrightnessReading>;
    /** Lists the monitors known through WMI; { failed: true } on failure. */
    getMonitors(): Promise<Record<string, WmiMonitorEntry> & { failed?: boolean }>;
}
declare const wmibridge: WMIBridge;
export = wmibridge;