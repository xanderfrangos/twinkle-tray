//! The keyboard's brightness keys, read as raw HID input. Port of
//! `windows_brightness_keys.cc`.
//!
//! Many laptops and some keyboards send their brightness keys as HID
//! Consumer Control reports (usages 0x6F up and 0x70 down) that Windows
//! itself doesn't act on for external displays. [`register`] asks for those
//! reports as `WM_INPUT`, even while the app isn't focused; the window
//! procedure passes each message's `lParam` to [`get_key`].

/// HID usage page and usages (`windows_brightness_keys.cc:13`).
pub const CONSUMER_USAGE_PAGE: u16 = 0x0C;
pub const CONSUMER_CONTROL_USAGE: u16 = 0x01;
pub const BRIGHTNESS_INCREMENT_USAGE: u16 = 0x006F;
pub const BRIGHTNESS_DECREMENT_USAGE: u16 = 0x0070;

/// The held-key rule of `ReadBrightnessKey` (line 151 to 167), given the
/// brightness usage found in a report from `device`, if any.
///
/// The device that sent the last brightness key is remembered in `held`.
/// Only its reports can release that key; reports from other Consumer
/// Control devices (media keys, a mouse's horizontal scrolling) say nothing
/// about it.
pub fn key_from_report(
    brightness_usage: Option<u16>,
    device: isize,
    held: &mut isize,
) -> &'static str {
    if let Some(usage) = brightness_usage {
        *held = device;
        return if usage == BRIGHTNESS_INCREMENT_USAGE {
            "up"
        } else {
            "down"
        };
    }
    // A report from the same device without the key means it was let go:
    // either the zero-usage release report, or another key on that device
    // replacing it. Anything else is unrelated to the held key.
    if *held != 0 && device == *held {
        *held = 0;
        return "release";
    }
    "other"
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::Mutex;
    use std::sync::PoisonError;
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HIDP_CAPS, HIDP_STATUS_SUCCESS, HidP_GetCaps, HidP_GetUsages, HidP_Input,
        HidP_MaxUsageListLength, PHIDP_PREPARSED_DATA,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::{
        GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, RAWHID, RAWINPUT, RAWINPUTDEVICE,
        RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIDI_PREPARSEDDATA, RIM_TYPEHID,
        RegisterRawInputDevices,
    };

    /// `heldKeyDevice` (line 21). A lock rather than an atomic so a whole
    /// report is decided at once if two threads ever read input.
    static HELD_KEY_DEVICE: Mutex<isize> = Mutex::new(0);

    const FAILED: u32 = u32::MAX;

    fn device(
        flags: windows::Win32::UI::Input::RAWINPUTDEVICE_FLAGS,
        hwnd: isize,
    ) -> RAWINPUTDEVICE {
        RAWINPUTDEVICE {
            usUsagePage: CONSUMER_USAGE_PAGE,
            usUsage: CONSUMER_CONTROL_USAGE,
            dwFlags: flags,
            hwndTarget: HWND(hwnd as *mut _),
        }
    }

    pub fn register(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        // SAFETY: one valid RAWINPUTDEVICE and its size.
        unsafe {
            RegisterRawInputDevices(
                &[device(RIDEV_INPUTSINK, hwnd)],
                size_of::<RAWINPUTDEVICE>() as u32,
            )
        }
        .is_ok()
    }

    pub fn unregister() -> bool {
        // SAFETY: as above; removal takes no window.
        unsafe {
            RegisterRawInputDevices(
                &[device(RIDEV_REMOVE, 0)],
                size_of::<RAWINPUTDEVICE>() as u32,
            )
        }
        .is_ok()
    }

    /// `ReadBrightnessKey` (line 71).
    pub fn read(hrawinput: isize) -> &'static str {
        let input_handle = HRAWINPUT(hrawinput as *mut _);
        let header_size = size_of::<RAWINPUTHEADER>() as u32;
        let mut input_size = 0u32;
        // SAFETY: a size query with no buffer.
        let result =
            unsafe { GetRawInputData(input_handle, RID_INPUT, None, &mut input_size, header_size) };
        if result == FAILED || input_size < header_size {
            return "";
        }
        // u64s so the RAWINPUT at the start is suitably aligned
        let mut buffer = vec![0u64; (input_size as usize).div_ceil(8)];
        // SAFETY: the buffer holds `input_size` bytes.
        let result = unsafe {
            GetRawInputData(
                input_handle,
                RID_INPUT,
                Some(buffer.as_mut_ptr().cast()),
                &mut input_size,
                header_size,
            )
        };
        if result == FAILED {
            return "";
        }
        let input_len = input_size as usize;
        let input = buffer.as_ptr().cast::<RAWINPUT>();
        // SAFETY: GetRawInputData wrote at least a RAWINPUTHEADER.
        let header = unsafe { (*input).header };
        if header.dwType != RIM_TYPEHID.0 || header.hDevice.0.is_null() {
            return "";
        }

        let mut preparsed_size = 0u32;
        // SAFETY: a size query with no buffer.
        let result = unsafe {
            GetRawInputDeviceInfoW(
                Some(header.hDevice),
                RIDI_PREPARSEDDATA,
                None,
                &mut preparsed_size,
            )
        };
        if result == FAILED || preparsed_size == 0 {
            return "";
        }
        let mut preparsed = vec![0u64; (preparsed_size as usize).div_ceil(8)];
        // SAFETY: the buffer holds `preparsed_size` bytes.
        let result = unsafe {
            GetRawInputDeviceInfoW(
                Some(header.hDevice),
                RIDI_PREPARSEDDATA,
                Some(preparsed.as_mut_ptr().cast()),
                &mut preparsed_size,
            )
        };
        if result == FAILED {
            return "";
        }
        let preparsed_data = PHIDP_PREPARSED_DATA(preparsed.as_ptr() as isize);
        let mut capabilities = HIDP_CAPS::default();
        // SAFETY: the preparsed data came from the system for this device.
        let status = unsafe { HidP_GetCaps(preparsed_data, &mut capabilities) };
        if status != HIDP_STATUS_SUCCESS
            || capabilities.UsagePage != CONSUMER_USAGE_PAGE
            || capabilities.Usage != CONSUMER_CONTROL_USAGE
        {
            return "";
        }

        // SAFETY: a HID input has a RAWHID after the header.
        let hid = unsafe { (*input).data.hid };
        let data_offset =
            std::mem::offset_of!(RAWINPUT, data) + std::mem::offset_of!(RAWHID, bRawData);
        let report_size = hid.dwSizeHid as usize;
        let raw_data_size = report_size * hid.dwCount as usize;
        if report_size == 0
            || hid.dwCount == 0
            || data_offset > input_len
            || raw_data_size > input_len - data_offset
        {
            return "";
        }

        // SAFETY: the preparsed data is valid, as above.
        let max_usage_count = unsafe {
            HidP_MaxUsageListLength(HidP_Input, Some(CONSUMER_USAGE_PAGE), preparsed_data)
        };
        if max_usage_count == 0 {
            return "";
        }
        let mut usages = vec![0u16; max_usage_count as usize];
        // SAFETY: the reports lie inside the bytes GetRawInputData wrote, as
        // checked above.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), input_len) };
        let reports = &mut bytes[data_offset..data_offset + raw_data_size];
        let mut found = None;
        'reports: for report in reports.chunks_exact_mut(report_size) {
            let mut usage_count = max_usage_count;
            // SAFETY: `usages` holds `usage_count` entries; the report is
            // one whole report.
            let status = unsafe {
                HidP_GetUsages(
                    HidP_Input,
                    CONSUMER_USAGE_PAGE,
                    Some(0),
                    usages.as_mut_ptr(),
                    &mut usage_count,
                    preparsed_data,
                    report,
                )
            };
            if status != HIDP_STATUS_SUCCESS {
                continue;
            }
            for usage in &usages[..(usage_count as usize).min(usages.len())] {
                if *usage == BRIGHTNESS_INCREMENT_USAGE || *usage == BRIGHTNESS_DECREMENT_USAGE {
                    found = Some(*usage);
                    break 'reports;
                }
            }
        }

        let mut held = HELD_KEY_DEVICE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        key_from_report(found, header.hDevice.0 as isize, &mut held)
    }
}

/// `RegisterBrightnessKeys` (line 42): asks for Consumer Control reports as
/// `WM_INPUT` on `hwnd`, including while another app has focus
/// (`RIDEV_INPUTSINK`). False when `hwnd` is 0 or registration fails.
pub fn register(hwnd: isize) -> bool {
    #[cfg(windows)]
    {
        win::register(hwnd)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

/// `UnregisterBrightnessKeys` (line 59).
pub fn unregister() -> bool {
    #[cfg(windows)]
    {
        win::unregister()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// `GetBrightnessKey` (line 170): what a `WM_INPUT` message's report means
/// for the brightness keys, given the message's `lParam`:
///
/// - `"up"` or `"down"`: a brightness key is down (repeats while held);
/// - `"release"`: a report from the device that sent the last brightness
///   key, without it;
/// - `"other"`: a Consumer Control report that doesn't concern the keys;
/// - `""`: not a Consumer Control report, or it couldn't be read.
///
/// Call it while handling the message; the handle is only valid until then.
pub fn get_key(hrawinput: isize) -> &'static str {
    if hrawinput == 0 {
        return "";
    }
    #[cfg(windows)]
    {
        win::read(hrawinput)
    }
    #[cfg(not(windows))]
    {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_held_until_its_device_reports_without_it() {
        let mut held = 0;
        assert_eq!(
            key_from_report(Some(BRIGHTNESS_INCREMENT_USAGE), 7, &mut held),
            "up"
        );
        assert_eq!(held, 7);
        // Repeats while held
        assert_eq!(
            key_from_report(Some(BRIGHTNESS_INCREMENT_USAGE), 7, &mut held),
            "up"
        );
        // Another device's media key says nothing about the held key
        assert_eq!(key_from_report(None, 9, &mut held), "other");
        assert_eq!(held, 7);
        // The same device without the key releases it, once
        assert_eq!(key_from_report(None, 7, &mut held), "release");
        assert_eq!(held, 0);
        assert_eq!(key_from_report(None, 7, &mut held), "other");
    }

    #[test]
    fn down_and_switching_devices() {
        let mut held = 0;
        assert_eq!(
            key_from_report(Some(BRIGHTNESS_DECREMENT_USAGE), 3, &mut held),
            "down"
        );
        // A second keyboard takes over the held key
        assert_eq!(
            key_from_report(Some(BRIGHTNESS_INCREMENT_USAGE), 4, &mut held),
            "up"
        );
        assert_eq!(key_from_report(None, 3, &mut held), "other");
        assert_eq!(key_from_report(None, 4, &mut held), "release");
    }

    #[test]
    fn a_null_handle_reads_nothing() {
        assert_eq!(get_key(0), "");
    }

    #[cfg(windows)]
    #[test]
    fn registering_needs_a_window() {
        assert!(!register(0));
    }
}
