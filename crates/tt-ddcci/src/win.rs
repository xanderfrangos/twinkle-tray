//! The Windows calls `ddcci.cc` makes, each wrapped so the rest of the crate
//! is safe code. Every `unsafe` block in the crate is in this file.

use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Devices::Display::{
    CapabilitiesRequestAndCapabilitiesReply, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DestroyPhysicalMonitor,
    DisplayConfigGetDeviceInfo, GetCapabilitiesStringLength, GetDisplayConfigBufferSizes,
    GetMonitorBrightness, GetMonitorContrast, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig, SaveCurrentSettings, SetMonitorBrightness,
    SetMonitorContrast, SetVCPFeature,
};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, GetLastError, HANDLE, LPARAM, RECT,
};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICEW,
    EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW,
};
use windows::Win32::System::Diagnostics::Debug::{
    FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
};
use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
use windows::core::{BOOL, PCWSTR};

/// A physical-monitor handle. It is destroyed when the last reference goes,
/// which replaces `ddcci.cc`'s rule that only `handles` may destroy one.
#[derive(Debug)]
pub struct PhysicalHandle(HANDLE);

// SAFETY: a physical-monitor handle is a kernel object handle that dxva2
// accepts from any thread; the C++ module used it from whichever thread
// called in.
unsafe impl Send for PhysicalHandle {}
// SAFETY: as above; the calls on it do not touch shared Rust state.
unsafe impl Sync for PhysicalHandle {}

impl Drop for PhysicalHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: the handle came from GetPhysicalMonitorsFromHMONITOR and
            // this is its only owner, so it is destroyed exactly once.
            let _ = unsafe { DestroyPhysicalMonitor(self.0) };
        }
    }
}

impl PhysicalHandle {
    /// A null handle, as a monitor gets when its physical handles couldn't be read.
    pub fn is_null(&self) -> bool {
        self.0.0.is_null()
    }
}

/// `MonitorHighLevel` without the commented-out capabilities fields.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HighLevel {
    pub brightness: u32,
    pub brightness_min: u32,
    pub brightness_max: u32,
    pub brightness_ok: bool,
    pub contrast: u32,
    pub contrast_min: u32,
    pub contrast_max: u32,
    pub contrast_ok: bool,
}

/// The six I²C and DDC/CI errors that mean a garbled message or a bus
/// glitch, worth retrying (`isTransientDdcError`).
pub fn is_transient(code: u32) -> bool {
    matches!(
        code,
        0xC026_2582 // ERROR_GRAPHICS_I2C_ERROR_TRANSMITTING_DATA
            | 0xC026_2583 // ERROR_GRAPHICS_I2C_ERROR_RECEIVING_DATA
            | 0xC026_2585 // ERROR_GRAPHICS_DDCCI_MONITOR_RETURNED_INVALID_TIMING_STATUS_BYTE
            | 0xC026_2589 // ERROR_GRAPHICS_DDCCI_INVALID_MESSAGE_COMMAND
            | 0xC026_258A // ERROR_GRAPHICS_DDCCI_INVALID_MESSAGE_LENGTH
            | 0xC026_258B // ERROR_GRAPHICS_DDCCI_INVALID_MESSAGE_CHECKSUM
    )
}

fn last_error() -> u32 {
    // SAFETY: reads the calling thread's last-error value.
    unsafe { GetLastError() }.0
}

/// `tryDdcCiOperation`: up to 3 attempts 50 ms apart while the error is
/// transient. On failure, the last attempt's Win32 error.
pub fn retry(mut operation: impl FnMut() -> bool, log: &dyn Fn(&str)) -> Result<(), u32> {
    let mut code = 0;
    for attempt in 1..=3 {
        if attempt > 1 {
            sleep(Duration::from_millis(50));
        }
        if operation() {
            return Ok(());
        }
        code = last_error();
        if !is_transient(code) {
            return Err(code);
        }
        log(&format!(
            "Transient DDC/CI error. Attempt #{attempt} failed with 0x{code:X}"
        ));
    }
    Err(code)
}

/// `getLastErrorString`: the system's text for a Win32 error, in the
/// system's default language, with its trailing line break.
pub fn error_text(code: u32) -> String {
    if code == 0 {
        return String::new();
    }
    let mut buf = [0u16; 1024];
    // SAFETY: FormatMessageW writes at most buf.len() UTF-16 units into buf
    // and returns how many it wrote.
    let len = unsafe {
        FormatMessageW(
            FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
            None,
            code,
            0x0800, // LANG_SYSTEM_DEFAULT
            windows::core::PWSTR(buf.as_mut_ptr()),
            buf.len() as u32,
            None,
        )
    };
    String::from_utf16_lossy(&buf[..len as usize])
}

/// A NUL-terminated UTF-16 buffer as a string.
fn wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// `getPhysicalMonitorName`: the monitor's GDI name, e.g. `\\.\DISPLAY1`.
pub fn monitor_name(monitor: HMONITOR) -> String {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: info is a MONITORINFOEXW with cbSize set, as the call requires.
    let _ = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
    wide(&info.szDevice)
}

/// One `DISPLAY_DEVICE` of a monitor attached to the desktop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisplayDevice {
    /// The adapter's name, e.g. `\\.\DISPLAY1`.
    pub adapter_name: String,
    /// e.g. `\\.\DISPLAY1\Monitor0`.
    pub device_name: String,
    /// The device interface path, `\\?\DISPLAY#GSM7707#…#{e6f07b5f-…}`.
    pub device_id: String,
    /// `device_id` up to `#{`.
    pub device_key: String,
    /// The monitor's `StateFlags`.
    pub state_flags: u32,
}

/// `device_id` up to "#{", as `substr(0, find("#{"))`.
pub fn device_key(device_id: &str) -> String {
    device_id
        .find("#{")
        .map_or(device_id, |i| &device_id[..i])
        .to_owned()
}

/// `getAllDisplays`'s enumeration: every monitor device on every adapter,
/// in enumeration order, without the attached-to-desktop filter (callers
/// apply the one they need).
pub fn display_devices() -> Vec<DisplayDevice> {
    let mut out = Vec::new();
    let mut adapter_index = 0;
    loop {
        let mut adapter = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: adapter is a DISPLAY_DEVICEW with cb set.
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), adapter_index, &mut adapter, 0) }.as_bool()
        {
            break;
        }
        adapter_index += 1;
        let adapter_name = wide(&adapter.DeviceName);
        let mut display_index = 0;
        loop {
            let mut display = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // SAFETY: the adapter name is NUL-terminated within its array, and
            // display is a DISPLAY_DEVICEW with cb set.
            let found = unsafe {
                EnumDisplayDevicesW(
                    PCWSTR(adapter.DeviceName.as_ptr()),
                    display_index,
                    &mut display,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            };
            if !found.as_bool() {
                break;
            }
            display_index += 1;
            let device_id = wide(&display.DeviceID);
            out.push(DisplayDevice {
                adapter_name: adapter_name.clone(),
                device_name: wide(&display.DeviceName),
                device_key: device_key(&device_id),
                device_id,
                state_flags: display.StateFlags.0,
            });
        }
    }
    out
}

impl DisplayDevice {
    pub fn attached(&self) -> bool {
        self.state_flags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP.0 != 0
    }

    pub fn mirroring(&self) -> bool {
        self.state_flags & DISPLAY_DEVICE_MIRRORING_DRIVER.0 != 0
    }
}

/// `DisplayConfigTarget`: an active display path's GDI source name and its
/// monitor's device path and friendly name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisplayConfigTarget {
    pub gdi_device_name: String,
    pub device_path: String,
    pub device_key: String,
    pub friendly_name: String,
}

/// `getDisplayConfigTargets`. Any failure returns no targets, so the caller
/// falls back to `DISPLAY_DEVICE` order instead of using a shifted list.
pub fn display_config_targets() -> Vec<DisplayConfigTarget> {
    let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();
    let (mut path_count, mut mode_count) = (0u32, 0u32);
    loop {
        // SAFETY: both counts are valid out-pointers.
        let r = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        if r != ERROR_SUCCESS {
            return Vec::new();
        }
        paths.resize(path_count as usize, DISPLAYCONFIG_PATH_INFO::default());
        modes.resize(mode_count as usize, DISPLAYCONFIG_MODE_INFO::default());
        // SAFETY: the arrays hold path_count and mode_count elements.
        let r = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if r == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if r != ERROR_SUCCESS {
            return Vec::new();
        }
        break;
    }
    paths.truncate(path_count as usize);

    let mut targets = Vec::with_capacity(paths.len());
    for path in &paths {
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        source.header.adapterId = path.sourceInfo.adapterId;
        source.header.id = path.sourceInfo.id;
        // SAFETY: the header starts a DISPLAYCONFIG_SOURCE_DEVICE_NAME of the size it states.
        if unsafe { DisplayConfigGetDeviceInfo(&mut source.header) } != ERROR_SUCCESS.0 as i32 {
            return Vec::new();
        }
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
        target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
        target.header.adapterId = path.targetInfo.adapterId;
        target.header.id = path.targetInfo.id;
        // SAFETY: as above, for a DISPLAYCONFIG_TARGET_DEVICE_NAME.
        if unsafe { DisplayConfigGetDeviceInfo(&mut target.header) } != ERROR_SUCCESS.0 as i32 {
            return Vec::new();
        }
        let device_path = wide(&target.monitorDevicePath);
        let t = DisplayConfigTarget {
            gdi_device_name: wide(&source.viewGdiDeviceName),
            device_key: device_key(&device_path),
            device_path,
            friendly_name: wide(&target.monitorFriendlyDeviceName),
        };
        if t.gdi_device_name.is_empty() || t.device_path.is_empty() {
            return Vec::new();
        }
        targets.push(t);
    }
    targets
}

/// A display (`HMONITOR`) and its physical monitors (`struct Monitor`).
pub struct Monitor {
    pub name: String,
    pub handles: Vec<Option<Arc<PhysicalHandle>>>,
    pub descriptions: Vec<String>,
}

/// `getAllHandles`: every display with its physical-monitor handles.
/// Displays without any (virtual, remote, some USB) are skipped.
pub fn all_handles(log: &dyn Fn(&str)) -> Vec<Monitor> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // SAFETY: data is the &mut Vec passed to EnumDisplayMonitors below,
        // alive for the whole call.
        let list = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
        list.push(monitor);
        true.into()
    }
    let mut hmonitors: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only pushes into the Vec passed as data.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&raw mut hmonitors as isize),
        )
    };

    let mut monitors = Vec::new();
    for hmonitor in hmonitors {
        let name = monitor_name(hmonitor);
        let mut count = 0u32;
        // SAFETY: count is a valid out-pointer.
        if let Err(e) = unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) } {
            log(&format!(
                "Skipping {name}: couldn't get its physical monitor count. {}",
                error_text(e.code().0 as u32)
            ));
            continue;
        }
        if count == 0 {
            log(&format!("Skipping {name}: no physical monitors."));
            continue;
        }
        let mut physical = vec![PHYSICAL_MONITOR::default(); count as usize];
        // SAFETY: the slice holds `count` elements, as the call was told.
        if let Err(e) = unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut physical) } {
            log(&format!(
                "Skipping {name}: couldn't get its physical monitors. {}",
                error_text(e.code().0 as u32)
            ));
            continue;
        }
        let handles = physical
            .iter()
            .map(|p| Some(Arc::new(PhysicalHandle(p.hPhysicalMonitor))))
            .collect();
        // Copied out first: PHYSICAL_MONITOR is packed
        let descriptions = physical
            .iter()
            .map(|p| {
                let d = p.szPhysicalMonitorDescription;
                wide(&d)
            })
            .collect();
        monitors.push(Monitor {
            name,
            handles,
            descriptions,
        });
    }
    monitors
}

/// `GetVCPFeatureAndVCPFeatureReply`, once. `(current, maximum)` or `None`.
pub fn get_vcp_once(handle: &PhysicalHandle, code: u8) -> Option<(u32, u32)> {
    let (mut current, mut maximum) = (0u32, 0u32);
    // SAFETY: both values are valid out-pointers; the code-type pointer may be null.
    let ok = unsafe {
        GetVCPFeatureAndVCPFeatureReply(handle.0, code, None, &mut current, Some(&mut maximum))
    };
    (ok != 0).then_some((current, maximum))
}

/// `getVCP` with the transient-error retry.
pub fn get_vcp(handle: &PhysicalHandle, code: u8, log: &dyn Fn(&str)) -> Result<(u32, u32), u32> {
    let mut value = (0, 0);
    retry(
        || match get_vcp_once(handle, code) {
            Some(v) => {
                value = v;
                true
            }
            None => false,
        },
        log,
    )?;
    Ok(value)
}

/// `setVCP` with the transient-error retry.
pub fn set_vcp(
    handle: &PhysicalHandle,
    code: u8,
    value: u32,
    log: &dyn Fn(&str),
) -> Result<(), u32> {
    // SAFETY: the handle is a live physical-monitor handle.
    retry(|| unsafe { SetVCPFeature(handle.0, code, value) } != 0, log)
}

/// `SaveCurrentSettings`.
pub fn save_current_settings(handle: &PhysicalHandle) -> bool {
    // SAFETY: the handle is a live physical-monitor handle.
    unsafe { SaveCurrentSettings(handle.0) != 0 }
}

/// High-level brightness: `(current, maximum, minimum)`.
pub fn get_brightness(handle: &PhysicalHandle, log: &dyn Fn(&str)) -> Result<(u32, u32, u32), u32> {
    let (mut min, mut cur, mut max) = (0, 0, 0);
    // SAFETY: the three values are valid out-pointers.
    retry(
        || unsafe { GetMonitorBrightness(handle.0, &mut min, &mut cur, &mut max) } != 0,
        log,
    )?;
    Ok((cur, max, min))
}

pub fn set_brightness(handle: &PhysicalHandle, value: u32, log: &dyn Fn(&str)) -> Result<(), u32> {
    // SAFETY: the handle is a live physical-monitor handle.
    retry(
        || unsafe { SetMonitorBrightness(handle.0, value) } != 0,
        log,
    )
}

/// High-level contrast: `(current, maximum, minimum)`.
pub fn get_contrast(handle: &PhysicalHandle, log: &dyn Fn(&str)) -> Result<(u32, u32, u32), u32> {
    let (mut min, mut cur, mut max) = (0, 0, 0);
    // SAFETY: the three values are valid out-pointers.
    retry(
        || unsafe { GetMonitorContrast(handle.0, &mut min, &mut cur, &mut max) } != 0,
        log,
    )?;
    Ok((cur, max, min))
}

pub fn set_contrast(handle: &PhysicalHandle, value: u32, log: &dyn Fn(&str)) -> Result<(), u32> {
    // SAFETY: the handle is a live physical-monitor handle.
    retry(|| unsafe { SetMonitorContrast(handle.0, value) } != 0, log)
}

/// `getHighLevelCapabilities`: one try each, no retry, as in the C++.
pub fn high_level(handle: &PhysicalHandle, debug: &dyn Fn(&str)) -> HighLevel {
    let mut hl = HighLevel::default();
    if handle.is_null() {
        debug("No handle for capabilities data!");
        return hl;
    }
    // SAFETY: the three values are valid out-pointers.
    hl.brightness_ok = unsafe {
        GetMonitorBrightness(
            handle.0,
            &mut hl.brightness_min,
            &mut hl.brightness,
            &mut hl.brightness_max,
        )
    } != 0;
    debug(&format!(
        "-- -- GetMonitorBrightness: {}: {} ({}-{})",
        u8::from(hl.brightness_ok),
        hl.brightness,
        hl.brightness_min,
        hl.brightness_max
    ));
    if !hl.brightness_ok {
        debug(&format!("-- -- Error: {}", error_text(last_error())));
    }
    // SAFETY: as above.
    hl.contrast_ok = unsafe {
        GetMonitorContrast(
            handle.0,
            &mut hl.contrast_min,
            &mut hl.contrast,
            &mut hl.contrast_max,
        )
    } != 0;
    debug(&format!(
        "-- -- GetMonitorContrast: {}: {} ({}-{})",
        u8::from(hl.contrast_ok),
        hl.contrast,
        hl.contrast_min,
        hl.contrast_max
    ));
    if !hl.contrast_ok {
        debug(&format!("-- -- Error: {}", error_text(last_error())));
    }
    hl
}

/// `getCapabilitiesString`: the length is tried 3 times and the string 5
/// times, waiting 100 ms before the third and later tries (as the C++'s
/// `attempt > 1` check does). Empty when the monitor doesn't answer.
pub fn capabilities_string(handle: &PhysicalHandle, debug: &dyn Fn(&str)) -> String {
    if handle.is_null() {
        debug("No handle for capabilities string!");
        return String::new();
    }
    let mut length = 0u32;
    let mut ok = false;
    let mut attempt = 0;
    while !ok && attempt < 3 {
        if attempt > 1 {
            sleep(Duration::from_millis(100));
        }
        attempt += 1;
        // SAFETY: length is a valid out-pointer.
        ok = unsafe { GetCapabilitiesStringLength(handle.0, &mut length) } == 1;
        debug(&format!("== cLength attempt #{attempt}: {}", u8::from(ok)));
    }
    if !ok {
        debug("Couldn't get capabilities length!");
        return String::new();
    }
    debug(&format!("== cLength: {length}"));
    if length == 0 {
        return String::new();
    }
    let mut buf = vec![0u8; length as usize];
    ok = false;
    attempt = 0;
    while !ok && attempt < 5 {
        if attempt > 1 {
            sleep(Duration::from_millis(100));
        }
        attempt += 1;
        // SAFETY: buf holds exactly `length` bytes, as the call is told.
        ok = unsafe { CapabilitiesRequestAndCapabilitiesReply(handle.0, &mut buf) } == 1;
        debug(&format!("== cString attempt #{attempt}: {}", u8::from(ok)));
    }
    if !ok {
        debug("Couldn't get capabilities string!");
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}
