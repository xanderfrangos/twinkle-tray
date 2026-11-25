// Stands in for src/panel-preload.js when the built panel runs in WebView2.
// Messages to the host: chrome.webview.postMessage(JSON.stringify({ ch, data })).
// Messages from the host: { ch, data } as JSON, delivered to ipc.on listeners.
// The host replaces the localization placeholder below with src/localization/en.json.
(() => {
    if (!window.chrome || !window.chrome.webview) return;
    const post = (ch, data) => {
        try { window.chrome.webview.postMessage(JSON.stringify({ ch, data })) } catch (e) { }
    };
    window.ttPost = post;
    window.addEventListener("error", e => post("page-error", String(e.message) + " @" + e.filename + ":" + e.lineno));
    window.addEventListener("unhandledrejection", e => post("page-error", String(e.reason)));

    // Only the panel page gets the full preload stand-in.
    if (location.hostname !== "tt-panel.example") return;

    const listeners = {};
    const ipc = {
        send: (ch, data) => { post(ch, data); reply(ch, data) },
        on: (ch, fn) => { (listeners[ch] = listeners[ch] || []).push(fn) },
        removeAllListeners: (ch) => { delete listeners[ch] }
    };
    const emit = (ch, data) => (listeners[ch] || []).forEach(fn => { try { fn({}, data) } catch (e) { post("page-error", "listener " + ch + ": " + e) } });
    window.chrome.webview.addEventListener("message", e => {
        const m = e.data; if (m && m.ch) emit(m.ch, m.data);
    });

    const localization = __LOCALIZATION__;
    const settings = {
        isDev: true, isWin11: true, enableSunValley: true, theme: "default",
        updateInterval: 999, linkedLevelsActive: false, sleepAction: "ps",
        names: {}, remaps: {}, hideDisplays: {}, monitorFeatures: {}, useNativeAnimation: false
    };
    const monitors = {
        "TEST001": { key: "TEST001", id: "\\\\?\\DISPLAY#TEST001#1", name: "Test Display One", num: 0, order: 0, type: "wmi", brightness: 50, brightnessType: 0x10, hwid: ["\\\\?\\DISPLAY", "TEST001", "1"], features: {}, min: 0, max: 100, hdr: "unsupported" },
        "TEST002": { key: "TEST002", id: "\\\\?\\DISPLAY#TEST002#2", name: "Test Display Two", num: 1, order: 1, type: "ddcci", brightness: 70, brightnessType: 0x10, hwid: ["\\\\?\\DISPLAY", "TEST002", "2"], features: { "0x10": [70, 100] }, min: 0, max: 100, hdr: "unsupported" }
    };
    const theme = { SystemUsesLightTheme: 0, EnableTransparency: 1, UseAcrylic: 1, ColorPrevalence: 0 };

    // The listeners panel-preload.js registers, turning channels into window events
    ipc.on("monitors-updated", (e, m) => { window.allMonitors = m; window.lastUpdate = Date.now(); window.dispatchEvent(new CustomEvent('monitorsUpdated', { detail: m })) });
    ipc.on("settings-updated", (e, s) => { window.settings = s; window.dispatchEvent(new CustomEvent('settingsUpdated', { detail: s })) });
    ipc.on("localization-updated", (e, l) => window.dispatchEvent(new CustomEvent('localizationUpdated', { detail: l })));
    ipc.on("sliders-locked", (e, v) => { window.slidersLocked = v; window.dispatchEvent(new CustomEvent('slidersLocked', { detail: v })) });
    ipc.on("taskbar", (e, t) => { document.getElementById("root").dataset["position"] = t.position });
    ipc.on("display-mode", (e, m) => { document.getElementById("root").dataset["mode"] = m });
    ipc.on("theme-settings", (e, theme) => {
        const b = document.body.dataset;
        b.systemTheme = theme.SystemUsesLightTheme == 0 ? "dark" : "light";
        b.theme = b.systemTheme;
        b.transparent = "true"; b.acrylic = "false"; b.coloredTaskbar = "false"; b.useNativeAnimation = "false";
        b.isWin11 = "true";
        document.getElementById("root").dataset.fluentIcons = document.fonts.check("12px Segoe Fluent Icons");
        document.getElementById("root").dataset.segoeUIVariable = document.fonts.check("12px Segoe UI Variable Text");
    });

    // What the Electron main process would answer
    function reply(ch, data) {
        setTimeout(() => {
            if (ch === "get-sliders-locked") {
                emit("sliders-locked", false);
            } else if (ch === "request-settings") {
                emit("settings-updated", settings);
                emit("theme-settings", theme);
                emit("taskbar", { position: "BOTTOM" });
                emit("display-mode", "normal");
            } else if (ch === "request-localization") {
                emit("localization-updated", { desired: localization, default: localization });
            } else if (ch === "request-monitors") {
                emit("monitors-updated", JSON.parse(JSON.stringify(monitors)));
            }
        }, 0);
    }

    // The rest mirrors panel-preload.js without Node
    window.winPosition = { x: 0, y: 0, width: 0, height: 0 };
    function setPanelVisibility(visible) {
        window.showPanel = visible;
        document.body.dataset["visible"] = visible;
        window.dispatchEvent(new CustomEvent('sleepUpdated', { detail: !visible }));
        document.getElementById("root").dataset["visible"] = visible;
        window.sleep = !visible;
    }
    window.ipc = ipc;
    window.updateBrightness = (index, level) => { if (!window.showPanel) return false; ipc.send('update-brightness', { index, level }) };
    window.requestMonitors = () => ipc.send('request-monitors');
    window.openSettings = () => { ipc.send('blur-panel'); setTimeout(() => ipc.send("open-settings"), 111) };
    window.sendSettings = (newSettings) => ipc.send('send-settings', { newSettings, sendUpdate: true });
    window.requestSettings = () => ipc.send('request-settings');
    window.pauseMonitorUpdates = () => ipc.send('pause-updates');
    window.installUpdate = () => { };
    window.dismissUpdate = () => { };
    window.sendHeight = (h) => ipc.send('panel-height', h);
    window.panelAnimationDone = () => { };
    window.setPanelVisibility = setPanelVisibility;
    window.turnOffDisplays = () => ipc.send('sleep-displays');
    window.allMonitors = [];
    window.lastUpdate = Date.now();
    window.showPanel = true;
    window.isAcrylic = false;
    window.reactReady = false;
    window.theme = "dark";
    window.settings = {};
    window.jsVars = {};
    window.slidersLocked = false;
    window.isAppX = true;
    window.micaState = { visibility: "hidden", src: "data:image/gif;base64,R0lGODlhAQABAAD/ACwAAAAAAQABAAACADs%3D" };

    window.addEventListener('DOMContentLoaded', () => {
        document.body.dataset["visible"] = true;
        document.getElementById("root").dataset["visible"] = true;
        document.getElementById("root").dataset["sleep"] = false;
        ipc.send('request-settings');
        // Report input the panel sees, so the host can check what arrived
        const t = (e) => e.target && (e.target.className || e.target.tagName);
        document.addEventListener("pointerdown", e => post("ev", { type: "pointerdown", pointerType: e.pointerType, target: t(e) }), true);
        document.addEventListener("click", e => post("ev", { type: "click", target: t(e) }), true);
        document.addEventListener("wheel", e => post("ev", { type: "wheel", deltaY: e.deltaY }), true);
        document.addEventListener("input", e => post("ev", { type: "input", target: t(e), value: e.target.value }), true);
        document.addEventListener("keydown", e => post("ev", { type: "keydown", key: e.key }), true);
        document.addEventListener("compositionstart", e => post("ev", { type: "compositionstart" }), true);
        window.addEventListener("focus", () => post("ev", { type: "window-focus" }));
        window.addEventListener("blur", () => post("ev", { type: "window-blur" }));
        window.addEventListener("resize", () => post("ev", { type: "resize", w: innerWidth, dpr: devicePixelRatio }));
    });
})();
