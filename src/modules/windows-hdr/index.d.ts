// Type definitions for the native HDR addon.

/** One display as reported by the HDR addon. */
export interface HdrDisplay {
    /** Device path of the display, e.g. \\?\DISPLAY#... */
    path: string;
    /** Current SDR brightness in nits. */
    nits: number;
    /** True while HDR is active on the display. */
    hdrActive: boolean;
    /** True when the display supports HDR. */
    hdrEnabled: boolean;
    /** Friendly name when the addon reports one. */
    name?: string;
}

export function getDisplays(): HdrDisplay[];
/** Sets SDR brightness in nits; returns false when the write failed. */
export function setSDRBrightness(path: string, nits: number): boolean;