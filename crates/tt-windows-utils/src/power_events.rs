//! Power-setting notifications. Port of `windows_power_events.cc`.
//!
//! [`register_power_setting_notifications`] asks Windows to send a window
//! `WM_POWERBROADCAST` with `PBT_POWERSETTINGCHANGE` whenever one of 14
//! settings changes (the display turning off, the user going idle, the
//! internal display's brightness and so on). The window procedure hands the
//! message's `lParam` to [`get_power_setting`], which says which setting
//! changed and to what.
//!
//! Port: the Node module took the `lParam` as a BigInt pointer that
//! Electron's `hookWindowMessage` copied out of the message. In Rust the
//! window procedure passes the `lParam` itself (plan section 5.5).

/// The settings registered, in the C++ order (`windows_power_events.cc:119`),
/// with the names `GetPowerSettingName` gives them (line 65). The values are
/// the Windows SDK's (`GUID::from_u128` form); a test checks them against
/// the windows crate.
const SETTINGS: [(&str, u128); 14] = [
    (
        "GUID_CONSOLE_DISPLAY_STATE",
        0x6fe69556_704a_47a0_8f24_c28d936fda47,
    ),
    (
        "GUID_MONITOR_POWER_ON",
        0x02731015_4510_4526_99e6_e5a17ebd1aea,
    ),
    (
        "GUID_SESSION_DISPLAY_STATUS",
        0x2b84c20e_ad23_4ddf_93db_05ffbd7efca5,
    ),
    (
        "GUID_SYSTEM_AWAYMODE",
        0x98a7f580_01f7_48aa_9c0f_44352c29e5c0,
    ),
    (
        "GUID_LIDSWITCH_STATE_CHANGE",
        0xba3e0f4d_b817_4094_a2d1_d56379e6a0f3,
    ),
    (
        "GUID_SESSION_USER_PRESENCE",
        0x3c0f4548_c03f_4c4d_b9f2_237ede686376,
    ),
    (
        "GUID_STANDBY_TIMEOUT",
        0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da,
    ),
    (
        "GUID_VIDEO_ADAPTIVE_DISPLAY_BRIGHTNESS",
        0xfbd9aa66_9553_4097_ba44_ed6e9d65eab8,
    ),
    (
        "GUID_VIDEO_ADAPTIVE_PERCENT_INCREASE",
        0xeed904df_b142_4183_b10b_5a1197a37864,
    ),
    (
        "GUID_VIDEO_ADAPTIVE_POWERDOWN",
        0x90959d22_d6a1_49b9_af93_bce885ad335b,
    ),
    (
        "GUID_VIDEO_DIM_TIMEOUT",
        0x17aaa29b_8b43_4b94_aafe_35f64daaf1ee,
    ),
    (
        "GUID_SLEEP_IDLE_THRESHOLD",
        0x81cd32e0_7833_44f3_8737_7081f38d1f70,
    ),
    (
        "GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS",
        0x8ffee2c6_2d01_46be_adb9_398addc5b4ff,
    ),
    (
        "GUID_VIDEO_POWERDOWN_TIMEOUT",
        0x3c0bc021_c8a8_4e07_a973_6b14cbcb2b7e,
    ),
];

/// One power-setting change, shaped as the Node module's `getPowerSetting`
/// result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerSetting {
    /// The setting's GUID as `StringFromGUID2` writes it:
    /// `{6FE69556-704A-47A0-8F24-C28D936FDA47}`.
    pub guid: String,
    /// The SDK name (`GUID_CONSOLE_DISPLAY_STATE`), or "" for a setting not
    /// in the list.
    pub name: &'static str,
    /// The first DWORD of the setting's data; 0 when it has none.
    pub data: u32,
}

/// `GetPowerSettingName` (`windows_power_events.cc:65`): the SDK name of a
/// watched setting, "" for any other GUID.
pub fn power_setting_name(guid: u128) -> &'static str {
    SETTINGS
        .iter()
        .find(|(_, value)| *value == guid)
        .map_or("", |(name, _)| name)
}

/// `GUIDToString` (`windows_power_events.cc:12`): the GUID in braces with
/// upper-case hex digits, as `StringFromGUID2` writes it.
pub fn format_guid(guid: u128) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}",
        guid >> 96,
        (guid >> 80) & 0xFFFF,
        (guid >> 64) & 0xFFFF,
        (guid >> 48) & 0xFFFF,
        guid & 0xFFFF_FFFF_FFFF
    )
}

#[cfg(windows)]
mod win {
    use super::{PowerSetting, SETTINGS, format_guid, power_setting_name};
    use std::sync::{Mutex, PoisonError};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Power::{
        HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
        UnregisterPowerSettingNotification,
    };
    use windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE;
    use windows::core::GUID;

    /// The registrations made, process-wide as in the C++ (line 10).
    static NOTIFICATIONS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

    /// `ClearPowerSettingNotifications` (line 55).
    fn clear(notifications: &mut Vec<isize>) {
        for handle in notifications.drain(..) {
            // SAFETY: each handle came from RegisterPowerSettingNotification
            // and is unregistered once.
            let _ = unsafe { UnregisterPowerSettingNotification(HPOWERNOTIFY(handle)) };
        }
    }

    pub fn register(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        let mut notifications = NOTIFICATIONS.lock().unwrap_or_else(PoisonError::into_inner);
        clear(&mut notifications);
        for (_, value) in SETTINGS {
            let guid = GUID::from_u128(value);
            // SAFETY: the GUID lives for the call; a bad window handle makes
            // the call fail rather than misbehave.
            let result = unsafe {
                RegisterPowerSettingNotification(
                    HANDLE(hwnd as *mut _),
                    &guid,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
            };
            if let Ok(handle) = result
                && !handle.is_invalid()
            {
                notifications.push(handle.0);
            }
        }
        // As in the C++ (line 143): success when at least one registered, so
        // one setting an older build or a VM lacks doesn't undo the rest.
        !notifications.is_empty()
    }

    pub fn unregister() -> bool {
        clear(&mut NOTIFICATIONS.lock().unwrap_or_else(PoisonError::into_inner));
        true
    }

    /// # Safety
    /// See [`super::get_power_setting`].
    pub unsafe fn read(lparam: isize) -> Option<PowerSetting> {
        if lparam == 0 {
            return None;
        }
        let setting = lparam as *const POWERBROADCAST_SETTING;
        // SAFETY: the caller promises `lparam` points at a
        // POWERBROADCAST_SETTING followed by `DataLength` bytes of data.
        let (guid, length) = unsafe { ((*setting).PowerSetting, (*setting).DataLength) };
        let mut data = [0u8; 4];
        let count = (length as usize).min(data.len());
        // SAFETY: as above; only `DataLength` bytes are read, at most four,
        // as the C++ memcpy does (line 104).
        unsafe {
            std::ptr::copy_nonoverlapping(
                std::ptr::addr_of!((*setting).Data).cast::<u8>(),
                data.as_mut_ptr(),
                count,
            );
        }
        let guid = guid.to_u128();
        Some(PowerSetting {
            guid: format_guid(guid),
            name: power_setting_name(guid),
            data: u32::from_ne_bytes(data),
        })
    }
}

/// `RegisterPowerSettingNotifications` (`windows_power_events.cc:111`):
/// registers `hwnd` for all 14 settings, dropping any earlier registration
/// first. True when at least one registered.
pub fn register_power_setting_notifications(hwnd: isize) -> bool {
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

/// `UnregisterPowerSettingNotifications` (line 149). Always true, as in the
/// C++.
pub fn unregister_power_setting_notifications() -> bool {
    #[cfg(windows)]
    {
        win::unregister()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// `GetPowerSetting` (line 84): which setting a `PBT_POWERSETTINGCHANGE`
/// message is about, and its value. `None` when `lparam` is 0.
///
/// # Safety
/// `lparam` must be 0 or the `lParam` of a `WM_POWERBROADCAST` message whose
/// `wParam` is `PBT_POWERSETTINGCHANGE`, read while that message is being
/// handled: a pointer to a `POWERBROADCAST_SETTING` followed by
/// `DataLength` bytes.
#[cfg(windows)]
pub unsafe fn get_power_setting(lparam: isize) -> Option<PowerSetting> {
    // SAFETY: passed on from the caller.
    unsafe { win::read(lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_watched_settings_and_nothing_else() {
        assert_eq!(
            power_setting_name(0x3c0f4548_c03f_4c4d_b9f2_237ede686376),
            "GUID_SESSION_USER_PRESENCE"
        );
        assert_eq!(
            power_setting_name(0x8ffee2c6_2d01_46be_adb9_398addc5b4ff),
            "GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS"
        );
        assert_eq!(power_setting_name(0), "");
        assert_eq!(power_setting_name(0x1234), "");
    }

    #[test]
    fn formats_guids_as_string_from_guid2_does() {
        assert_eq!(
            format_guid(0x6fe69556_704a_47a0_8f24_c28d936fda47),
            "{6FE69556-704A-47A0-8F24-C28D936FDA47}"
        );
        assert_eq!(
            format_guid(0x02731015_4510_4526_99e6_e5a17ebd1aea),
            "{02731015-4510-4526-99E6-E5A17EBD1AEA}"
        );
        assert_eq!(format_guid(0), "{00000000-0000-0000-0000-000000000000}");
    }

    #[cfg(windows)]
    #[test]
    fn the_table_matches_the_windows_sdk() {
        use windows::Win32::System::SystemServices as s;
        let sdk = [
            s::GUID_CONSOLE_DISPLAY_STATE,
            s::GUID_MONITOR_POWER_ON,
            s::GUID_SESSION_DISPLAY_STATUS,
            s::GUID_SYSTEM_AWAYMODE,
            s::GUID_LIDSWITCH_STATE_CHANGE,
            s::GUID_SESSION_USER_PRESENCE,
            s::GUID_STANDBY_TIMEOUT,
            s::GUID_VIDEO_ADAPTIVE_DISPLAY_BRIGHTNESS,
            s::GUID_VIDEO_ADAPTIVE_PERCENT_INCREASE,
            s::GUID_VIDEO_ADAPTIVE_POWERDOWN,
            s::GUID_VIDEO_DIM_TIMEOUT,
            s::GUID_SLEEP_IDLE_THRESHOLD,
            s::GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS,
            s::GUID_VIDEO_POWERDOWN_TIMEOUT,
        ];
        for ((name, value), guid) in SETTINGS.iter().zip(sdk) {
            assert_eq!(*value, guid.to_u128(), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn formatting_matches_string_from_guid2() {
        use windows::Win32::System::Com::StringFromGUID2;
        for (name, value) in SETTINGS {
            let mut buffer = [0u16; 40];
            // SAFETY: the buffer holds the 39 characters and the NUL.
            let length =
                unsafe { StringFromGUID2(&windows::core::GUID::from_u128(value), &mut buffer) };
            assert!(length > 0, "{name}");
            let expected = String::from_utf16_lossy(&buffer[..length as usize - 1]);
            assert_eq!(format_guid(value), expected, "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn reads_only_data_length_bytes() {
        use windows::Win32::System::Power::POWERBROADCAST_SETTING;

        /// A message as Windows lays it out, with the bytes after the data
        /// filled with junk that must not reach the value.
        #[repr(C, align(8))]
        struct Message([u8; 32]);
        fn message(guid: u128, data: &[u8]) -> Message {
            let mut message = Message([0xEE; 32]);
            let header = message.0.as_mut_ptr().cast::<POWERBROADCAST_SETTING>();
            // SAFETY: the buffer is aligned and larger than the header.
            unsafe {
                std::ptr::addr_of_mut!((*header).PowerSetting)
                    .write(windows::core::GUID::from_u128(guid));
                std::ptr::addr_of_mut!((*header).DataLength).write(data.len() as u32);
            }
            let offset = std::mem::offset_of!(POWERBROADCAST_SETTING, Data);
            message.0[offset..offset + data.len()].copy_from_slice(data);
            message
        }

        let presence = message(0x3c0f4548_c03f_4c4d_b9f2_237ede686376, &[2, 0, 0, 0]);
        // SAFETY: points at a setting with 4 bytes of data.
        let read = unsafe { get_power_setting(presence.0.as_ptr() as isize) }.expect("a setting");
        assert_eq!(
            read,
            PowerSetting {
                guid: "{3C0F4548-C03F-4C4D-B9F2-237EDE686376}".into(),
                name: "GUID_SESSION_USER_PRESENCE",
                data: 2,
            }
        );

        let short = message(0x1234, &[1]);
        // SAFETY: points at a setting with 1 byte of data.
        let read = unsafe { get_power_setting(short.0.as_ptr() as isize) }.expect("a setting");
        assert_eq!((read.name, read.data), ("", 1));

        let empty = message(0x1234, &[]);
        // SAFETY: points at a setting with no data.
        let read = unsafe { get_power_setting(empty.0.as_ptr() as isize) }.expect("a setting");
        assert_eq!(read.data, 0);

        // SAFETY: 0 is allowed.
        assert_eq!(unsafe { get_power_setting(0) }, None);
    }

    #[cfg(windows)]
    #[test]
    fn registering_needs_a_window() {
        assert!(!register_power_setting_notifications(0));
        assert!(unregister_power_setting_notifications());
    }
}
