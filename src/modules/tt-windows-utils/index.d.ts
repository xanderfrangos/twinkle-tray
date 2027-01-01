// Type definitions for the native Windows utility addons.
export const BrightnessKeys: {
    register(hwnd: bigint | number): boolean;
    unregister(): void;
    getKey(keyData: bigint): string | false;
};
export const WindowUtils: Record<string, (...args: any[]) => any>;
export const PowerEvents: {
    registerPowerSettingNotifications(hwnd: bigint | number): boolean;
    unregisterPowerSettingNotifications(): void;
    getPowerSetting(keyData: bigint): string | false;
};
export const MediaStatus: Record<string, (...args: any[]) => any>;
export const AppStartup: {
    enable(): void;
    disable(): void;
};
export const DisplayBrightness: {
    /** Current gamma-ramp brightness (0-100) of the display at path. */
    getBrightness(path: string): number;
    /** Sets gamma-ramp brightness (0-100); returns false on failure. */
    setBrightness(path: string, brightness: number): boolean;
};
export const WindowMaterial: Record<string, (...args: any[]) => any>;