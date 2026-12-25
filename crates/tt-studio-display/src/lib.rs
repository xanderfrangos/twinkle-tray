//! Apple Studio Display brightness over USB HID. Replaces the npm module
//! `studio-display-control` 0.2.1 and the `usb` fallback `Monitors.js:1054`
//! adds for the 2026 Studio Display.
//!
//! The display takes its brightness as HID feature report 1 on USB
//! interface 7: the report ID, the brightness as a little-endian 16-bit
//! value from 400 to 60000 (the module calls it nits), then four zero
//! bytes. 0% is 400 and 100% is 60000, in a straight line.
//!
//! The module and the fallback sent the HID class requests (GET_REPORT and
//! SET_REPORT for that report) as USB control transfers through libusb. On
//! Windows the interface belongs to the HID class driver, and libusb's HID
//! backend turned those requests into `IOCTL_HID_GET_FEATURE` and
//! `IOCTL_HID_SET_FEATURE`. This crate makes the same requests of the driver,
//! with `HidD_GetFeature` and `HidD_SetFeature`, as the open-source `asdbctl`
//! does through hidapi.
//!
//! The protocol maths are pure functions and build everywhere. Finding and
//! talking to displays ([`displays`], [`StudioDisplay`]) is Windows only, and
//! only ever opens devices with Apple's vendor ID and a Studio Display
//! product ID ([`is_studio_display`]); writes check that again on the open
//! handle.
//!
//! Port: differences from the module, all on the side of not writing.
//! - A write outside 400 to 60000 is refused ([`check_nits`]). The module's
//!   range check keeps it inside; the fallback had no check, so above 100%
//!   it wrote more than 60000.
//! - A NaN percentage is refused. The module's range check let it through and
//!   its buffer write turned it into 0.
//! - libusb passed the driver the report's 7 bytes (8 to read). Windows wants
//!   at least the HID collection's longest feature report
//!   (`FeatureReportByteLength`), so this crate passes that length and pads a
//!   write with zeros, as hidapi does. The two are the same when the
//!   brightness report is the collection's longest, as libusb's working
//!   writes suggest it is.
//! - A serial number Windows can't read is `None` instead of an error.

use std::fmt;

/// Apple's USB vendor ID.
pub const VENDOR_ID: u16 = 0x05AC;

/// The product IDs `studio-display-control` 0.2.1 finds, with its model
/// names (`SUPPORTED_PRODUCT_NAMES`, module line 15).
pub const MODULE_PRODUCTS: [(u16, &str); 2] = [
    (0x1114, "Apple Studio Display"),
    (0x1116, "Apple Studio Display XDR"),
];

/// The product IDs `Monitors.js`'s usb fallback finds
/// (`STUDIO_DISPLAY_PRODUCT_IDS`, `Monitors.js:1033`): the 2026 Studio
/// Display, which the module doesn't know.
pub const FALLBACK_PRODUCT_IDS: [u16; 1] = [0x1118];

/// The USB interface that carries the brightness report.
pub const BRIGHTNESS_INTERFACE: u8 = 7;

/// The brightness feature report's ID.
pub const REPORT_ID: u8 = 1;

/// The brightness report's length, report ID included.
pub const REPORT_LEN: usize = 7;

/// The brightness at 0%.
pub const BRIGHTNESS_MIN: f64 = 400.0;

/// The brightness at 100%.
pub const BRIGHTNESS_MAX: f64 = 60000.0;

const BRIGHTNESS_RANGE: f64 = BRIGHTNESS_MAX - BRIGHTNESS_MIN;

/// `bmRequestType` of the module's reads: device to host, class, interface
/// (`makeRequestType`, module line 113).
pub const REQUEST_TYPE_IN: u8 = 0x80 | 0x20 | 0x01;

/// `bmRequestType` of the module's writes: host to device, class, interface.
pub const REQUEST_TYPE_OUT: u8 = 0x20 | 0x01;

/// The HID class request that reads a report.
pub const GET_REPORT: u8 = 1;

/// The HID class request that writes a report.
pub const SET_REPORT: u8 = 9;

/// `wValue` of both requests: the feature report type (3) in the high byte,
/// the report ID in the low (`HID_REPORT_TYPE_FEATURE | SD_REPORT_ID`).
pub const REPORT_VALUE: u16 = 0x0300 | REPORT_ID as u16;

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A percentage outside 0 to 100 (or NaN), with the module's message.
    PercentOutOfRange,
    /// A brightness outside 400 to 60000.
    NitsOutOfRange(u16),
    /// The display's reply is too short to hold a brightness.
    ShortReport,
    /// The display is gone, or the device at its path isn't a Studio Display.
    NotFound,
    /// A Windows call failed.
    Os { call: &'static str, message: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::PercentOutOfRange => f.write_str("expected percent within range [0, 100]"),
            Error::NitsOutOfRange(nits) => {
                write!(f, "brightness {nits} is outside 400 to 60000")
            }
            Error::ShortReport => f.write_str("the brightness report is too short"),
            Error::NotFound => f.write_str("the Studio Display is not attached"),
            Error::Os { call, message } => write!(f, "{call} failed: {message}"),
        }
    }
}

impl std::error::Error for Error {}

/// Whether a USB device is a Studio Display this crate talks to: one the
/// module finds or one the fallback finds.
pub fn is_studio_display(vendor_id: u16, product_id: u16) -> bool {
    vendor_id == VENDOR_ID
        && (is_module_product(product_id) || FALLBACK_PRODUCT_IDS.contains(&product_id))
}

/// `isSupportedProductId` (module line 116): a product the module finds.
pub fn is_module_product(product_id: u16) -> bool {
    MODULE_PRODUCTS.iter().any(|(id, _)| *id == product_id)
}

/// `getDisplayModelName` (module line 119): the module's name for a
/// product, "Apple Studio Display" for one it doesn't know.
pub fn model_name(product_id: u16) -> &'static str {
    MODULE_PRODUCTS
        .iter()
        .find(|(id, _)| *id == product_id)
        .map_or("Apple Studio Display", |(_, name)| name)
}

/// `percentToNits` (module line 128). `percentToStudioDisplayNits`
/// (`Monitors.js:1039`) computes the same, in the same order.
pub fn percent_to_nits(percent: f64) -> f64 {
    BRIGHTNESS_MIN + BRIGHTNESS_RANGE * (percent / 100.0)
}

/// `nitsToPercent` (module line 133), and `studioDisplayNitsToPercent`
/// (`Monitors.js:1043`). Not clamped: a display reporting less than 400
/// reads as below 0%.
pub fn nits_to_percent(nits: f64) -> f64 {
    (nits - BRIGHTNESS_MIN) / BRIGHTNESS_RANGE * 100.0
}

/// What the module's `setBrightness` (line 45) writes for a percentage. It
/// refuses one outside 0 to 100, and its buffer write
/// (`Buffer.writeUInt16LE`) drops the fraction of the nits.
pub fn module_nits(percent: f64) -> Result<u16, Error> {
    if !(0.0..=100.0).contains(&percent) {
        return Err(Error::PercentOutOfRange);
    }
    // In range, so 400 to 60000; `as` truncates as the buffer write did
    Ok(percent_to_nits(percent) as u16)
}

/// Refuses a brightness the display doesn't take. See the crate docs.
pub fn check_nits(nits: u16) -> Result<u16, Error> {
    let value = f64::from(nits);
    if (BRIGHTNESS_MIN..=BRIGHTNESS_MAX).contains(&value) {
        Ok(nits)
    } else {
        Err(Error::NitsOutOfRange(nits))
    }
}

/// `makeRequestData` (module line 122): the report a write sends.
pub fn brightness_report(nits: u16) -> [u8; REPORT_LEN] {
    let [low, high] = nits.to_le_bytes();
    [REPORT_ID, low, high, 0, 0, 0, 0]
}

/// The brightness in a report the display sent: `response.readUInt16LE(1)`
/// (module line 43). `None` when the report is too short to hold it.
pub fn report_nits(report: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes([*report.get(1)?, *report.get(2)?]))
}

/// The brightness a write report carries, when the report is exactly what
/// [`brightness_report`] builds: the report ID, the brightness, then zeros.
pub fn write_report_nits(report: &[u8]) -> Option<u16> {
    (report.len() == REPORT_LEN && report[0] == REPORT_ID && report[3..].iter().all(|&b| b == 0))
        .then(|| u16::from_le_bytes([report[1], report[2]]))
}

/// Four or two hex digits, and nothing else.
fn hex(digits: &str) -> Option<u16> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(digits, 16).ok()
}

/// The USB interface number in a Windows HID device path
/// (`\\?\HID#VID_05AC&PID_1114&MI_07#…`), read as hidapi reads it.
pub fn interface_number(path: &str) -> Option<u8> {
    let lower = path.to_ascii_lowercase();
    let at = lower.find("&mi_")? + 4;
    hex(lower.get(at..at + 2)?).and_then(|n| u8::try_from(n).ok())
}

/// The vendor and product IDs in a Windows HID device path, to skip other
/// devices without opening them.
pub fn path_ids(path: &str) -> Option<(u16, u16)> {
    let lower = path.to_ascii_lowercase();
    let vendor = lower.find("vid_")? + 4;
    let product = lower.find("pid_")? + 4;
    Some((
        hex(lower.get(vendor..vendor + 4)?)?,
        hex(lower.get(product..product + 4)?)?,
    ))
}

/// The strings of a `REG_MULTI_SZ`-style list (NUL after each, an empty
/// one at the end).
#[cfg_attr(not(windows), allow(dead_code))]
fn split_multi_sz(list: &[u16]) -> Vec<String> {
    list.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(windows)]
mod win {
    use super::{
        BRIGHTNESS_INTERFACE, Error, REPORT_ID, REPORT_LEN, brightness_report, check_nits,
        interface_number, is_studio_display, model_name, module_nits, nits_to_percent, path_ids,
        report_nits, split_multi_sz,
    };
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
        CM_Get_Device_Interface_ListW, CONFIGRET, CR_BUFFER_SMALL, CR_SUCCESS,
    };
    use windows::Win32::Devices::HumanInterfaceDevice::{
        GUID_DEVINTERFACE_HID, HIDD_ATTRIBUTES, HIDP_BUTTON_CAPS, HIDP_CAPS, HIDP_STATUS_SUCCESS,
        HIDP_VALUE_CAPS, HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetFeature,
        HidD_GetPreparsedData, HidD_GetSerialNumberString, HidD_SetFeature, HidP_Feature,
        HidP_GetButtonCaps, HidP_GetCaps, HidP_GetValueCaps, PHIDP_PREPARSED_DATA,
    };
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::core::PCWSTR;

    fn os(call: &'static str, e: &windows::core::Error) -> Error {
        Error::Os {
            call,
            message: format!("{} (0x{:08X})", e.message(), e.code().0),
        }
    }

    /// The thread's last error, for the `HidD_` calls that return a bool.
    fn last_error(call: &'static str) -> Error {
        os(call, &windows::core::Error::from_thread())
    }

    fn configret(call: &'static str, result: CONFIGRET) -> Error {
        Error::Os {
            call,
            message: format!("CONFIGRET {}", result.0),
        }
    }

    /// An open device, closed on drop.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateFileW and is closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// The HID driver's description of a collection, freed on drop.
    struct Preparsed(PHIDP_PREPARSED_DATA);

    impl Drop for Preparsed {
        fn drop(&mut self) {
            // SAFETY: the data came from HidD_GetPreparsedData and is freed once.
            let _ = unsafe { HidD_FreePreparsedData(self.0) };
        }
    }

    /// Opens a HID device. Access 0 is enough to read its attributes and
    /// strings, and, as hidapi relies on, to send and receive feature
    /// reports on devices Windows won't open for reading and writing.
    fn open(path: &[u16], access: u32) -> Result<Handle, Error> {
        // SAFETY: the path is NUL-terminated and outlives the call.
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .map(Handle)
        .map_err(|e| os("CreateFileW", &e))
    }

    /// The device's vendor and product IDs.
    fn attributes(device: &Handle) -> Option<(u16, u16)> {
        let mut attributes = HIDD_ATTRIBUTES {
            Size: size_of::<HIDD_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        // SAFETY: an open handle and a structure with its size set.
        unsafe { HidD_GetAttributes(device.0, &mut attributes) }
            .then_some((attributes.VendorID, attributes.ProductID))
    }

    /// Whether the collection has a feature report with the brightness
    /// report's ID. Reads only the driver's parsed report descriptor.
    fn has_brightness_report(data: &Preparsed, caps: &HIDP_CAPS) -> bool {
        let mut count = caps.NumberFeatureValueCaps;
        if count > 0 {
            let mut values = vec![HIDP_VALUE_CAPS::default(); usize::from(count)];
            // SAFETY: the array holds `count` entries; the data is valid.
            let status =
                unsafe { HidP_GetValueCaps(HidP_Feature, values.as_mut_ptr(), &mut count, data.0) };
            if status == HIDP_STATUS_SUCCESS
                && values
                    .iter()
                    .take(usize::from(count))
                    .any(|v| v.ReportID == REPORT_ID)
            {
                return true;
            }
        }
        let mut count = caps.NumberFeatureButtonCaps;
        if count > 0 {
            let mut buttons = vec![HIDP_BUTTON_CAPS::default(); usize::from(count)];
            // SAFETY: as above.
            let status = unsafe {
                HidP_GetButtonCaps(HidP_Feature, buttons.as_mut_ptr(), &mut count, data.0)
            };
            if status == HIDP_STATUS_SUCCESS
                && buttons
                    .iter()
                    .take(usize::from(count))
                    .any(|b| b.ReportID == REPORT_ID)
            {
                return true;
            }
        }
        false
    }

    /// The feature report buffer length Windows wants, when this collection
    /// carries the brightness report. A Studio Display's interface 7 can
    /// split into several collections, each a device of its own; only one
    /// has report 1.
    fn brightness_report_length(device: &Handle) -> Option<usize> {
        let mut data = PHIDP_PREPARSED_DATA::default();
        // SAFETY: an open handle; the data is freed by `Preparsed`.
        if !unsafe { HidD_GetPreparsedData(device.0, &mut data) } {
            return None;
        }
        let data = Preparsed(data);
        let mut caps = HIDP_CAPS::default();
        // SAFETY: valid preparsed data and a structure to fill.
        if unsafe { HidP_GetCaps(data.0, &mut caps) } != HIDP_STATUS_SUCCESS {
            return None;
        }
        let length = usize::from(caps.FeatureReportByteLength);
        (length >= REPORT_LEN && has_brightness_report(&data, &caps)).then_some(length)
    }

    /// The USB serial number string, which `getSerialNumber` read with
    /// `getStringDescriptor(iSerialNumber)`.
    fn serial_number(device: &Handle) -> Option<String> {
        let mut buffer = [0u16; 256];
        // SAFETY: the length is the buffer's size in bytes.
        let read = unsafe {
            HidD_GetSerialNumberString(
                device.0,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer) as u32,
            )
        };
        if !read {
            return None;
        }
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let serial = String::from_utf16_lossy(&buffer[..end]);
        (!serial.is_empty()).then_some(serial)
    }

    /// The device paths of every HID collection present.
    pub fn hid_device_paths() -> Result<Vec<String>, Error> {
        // A device can arrive between the two calls; then the list is
        // longer than the size said, and the size is asked again.
        for _ in 0..3 {
            let mut length = 0u32;
            // SAFETY: the GUID and length outlive the call.
            let result = unsafe {
                CM_Get_Device_Interface_List_SizeW(
                    &mut length,
                    &GUID_DEVINTERFACE_HID,
                    PCWSTR::null(),
                    CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
                )
            };
            if result != CR_SUCCESS {
                return Err(configret("CM_Get_Device_Interface_List_SizeW", result));
            }
            let mut list = vec![0u16; length as usize];
            // SAFETY: the buffer is as long as the length passed with it.
            let result = unsafe {
                CM_Get_Device_Interface_ListW(
                    &GUID_DEVINTERFACE_HID,
                    PCWSTR::null(),
                    &mut list,
                    CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
                )
            };
            if result == CR_BUFFER_SMALL {
                continue;
            }
            if result != CR_SUCCESS {
                return Err(configret("CM_Get_Device_Interface_ListW", result));
            }
            return Ok(split_multi_sz(&list));
        }
        Err(configret("CM_Get_Device_Interface_ListW", CR_BUFFER_SMALL))
    }

    /// An attached Studio Display: the HID collection on its interface 7
    /// that carries the brightness report.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct StudioDisplay {
        path: String,
        wide_path: Vec<u16>,
        product_id: u16,
        serial_number: Option<String>,
        report_length: usize,
    }

    /// The attached Studio Displays, in the order Windows lists them. Only
    /// reads: devices are opened without access rights to read their IDs,
    /// report layout and serial number, and other vendors' devices aren't
    /// opened at all.
    pub fn displays() -> Result<Vec<StudioDisplay>, Error> {
        let mut found = Vec::new();
        for path in hid_device_paths()? {
            match path_ids(&path) {
                Some((vendor, product)) if is_studio_display(vendor, product) => {}
                _ => continue,
            }
            if interface_number(&path) != Some(BRIGHTNESS_INTERFACE) {
                continue;
            }
            let wide_path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
            let Ok(device) = open(&wide_path, 0) else {
                continue;
            };
            let Some((vendor, product_id)) = attributes(&device) else {
                continue;
            };
            if !is_studio_display(vendor, product_id) {
                continue;
            }
            let Some(report_length) = brightness_report_length(&device) else {
                continue;
            };
            found.push(StudioDisplay {
                serial_number: serial_number(&device),
                path,
                wide_path,
                product_id,
                report_length,
            });
        }
        Ok(found)
    }

    impl StudioDisplay {
        /// The HID device path.
        pub fn path(&self) -> &str {
            &self.path
        }

        /// The USB product ID: 0x1114, 0x1116 or 0x1118.
        pub fn product_id(&self) -> u16 {
            self.product_id
        }

        /// `getModelName`: the module's name for the product.
        pub fn model_name(&self) -> &'static str {
            model_name(self.product_id)
        }

        /// The USB serial number, when Windows could read it.
        pub fn serial_number(&self) -> Option<&str> {
            self.serial_number.as_deref()
        }

        /// Opens the display for a request, after checking the device at
        /// the path is still a Studio Display of the same product.
        fn open_checked(&self) -> Result<Handle, Error> {
            let device = open(&self.wide_path, GENERIC_READ.0 | GENERIC_WRITE.0)
                .or_else(|_| open(&self.wide_path, 0))
                .map_err(|_| Error::NotFound)?;
            match attributes(&device) {
                Some((vendor, product))
                    if product == self.product_id && is_studio_display(vendor, product) =>
                {
                    Ok(device)
                }
                _ => Err(Error::NotFound),
            }
        }

        /// The brightness report as the display sends it (GET_REPORT),
        /// report ID first.
        pub fn brightness_report(&self) -> Result<Vec<u8>, Error> {
            let device = self.open_checked()?;
            let mut report = vec![0u8; self.report_length];
            report[0] = REPORT_ID;
            // SAFETY: the buffer is as long as the length passed with it.
            let read = unsafe {
                HidD_GetFeature(device.0, report.as_mut_ptr().cast(), report.len() as u32)
            };
            if !read {
                return Err(last_error("HidD_GetFeature"));
            }
            Ok(report)
        }

        /// The brightness, 400 to 60000.
        pub fn brightness_nits(&self) -> Result<u16, Error> {
            report_nits(&self.brightness_report()?).ok_or(Error::ShortReport)
        }

        /// `getBrightness` (module line 41): the brightness in percent.
        pub fn brightness(&self) -> Result<f64, Error> {
            Ok(nits_to_percent(f64::from(self.brightness_nits()?)))
        }

        /// Sets the brightness, 400 to 60000 (SET_REPORT).
        pub fn set_brightness_nits(&self, nits: u16) -> Result<(), Error> {
            let nits = check_nits(nits)?;
            let device = self.open_checked()?;
            let mut report = vec![0u8; self.report_length];
            report[..REPORT_LEN].copy_from_slice(&brightness_report(nits));
            // SAFETY: the buffer is as long as the length passed with it.
            let written =
                unsafe { HidD_SetFeature(device.0, report.as_ptr().cast(), report.len() as u32) };
            if !written {
                return Err(last_error("HidD_SetFeature"));
            }
            Ok(())
        }

        /// `setBrightness` (module line 45): sets the brightness in percent,
        /// 0 to 100.
        pub fn set_brightness(&self, percent: f64) -> Result<(), Error> {
            self.set_brightness_nits(module_nits(percent)?)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The listing's Windows calls on whatever HID devices this machine
        /// has. Read only, as `displays()` is for a Studio Display: no
        /// access rights, and no report is sent or asked for.
        #[test]
        fn reads_hid_devices_without_access_rights() {
            let paths = hid_device_paths().expect("the HID device list");
            let (mut opened, mut with_report, mut with_serial) = (0, 0, 0);
            for path in &paths {
                let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
                let Ok(device) = open(&wide, 0) else {
                    continue;
                };
                opened += 1;
                let ids = attributes(&device);
                assert!(ids.is_some(), "no attributes for {path}");
                if let (Some(ids), Some(from_path)) = (ids, path_ids(path)) {
                    assert_eq!(ids, from_path, "{path}");
                }
                if let Some(length) = brightness_report_length(&device) {
                    assert!(length >= REPORT_LEN);
                    with_report += 1;
                }
                if serial_number(&device).is_some() {
                    with_serial += 1;
                }
            }
            println!(
                "{} HID collections: {opened} opened, {with_report} with a feature report 1, \
                 {with_serial} with a serial number",
                paths.len()
            );
        }
    }
}

#[cfg(windows)]
pub use win::{StudioDisplay, displays, hid_device_paths};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_and_nits_convert_as_the_module_does() {
        assert_eq!(percent_to_nits(0.0), 400.0);
        assert_eq!(percent_to_nits(50.0), 30200.0);
        assert_eq!(percent_to_nits(100.0), 60000.0);
        assert_eq!(nits_to_percent(400.0), 0.0);
        assert_eq!(nits_to_percent(30200.0), 50.0);
        assert_eq!(nits_to_percent(60000.0), 100.0);
        // Not clamped
        assert!(nits_to_percent(0.0) < 0.0);
        assert!(nits_to_percent(65535.0) > 100.0);
        // The JavaScript values, from node: ((20246 - 400) / 59600) * 100
        assert_eq!(nits_to_percent(20246.0), 33.29865771812081);
        assert_eq!(percent_to_nits(33.3), 20246.8);
    }

    #[test]
    fn module_writes_drop_the_fraction() {
        assert_eq!(module_nits(0.0), Ok(400));
        assert_eq!(module_nits(100.0), Ok(60000));
        assert_eq!(module_nits(33.3), Ok(20246));
        assert_eq!(module_nits(0.001), Ok(400));
        assert_eq!(module_nits(-0.1), Err(Error::PercentOutOfRange));
        assert_eq!(module_nits(100.1), Err(Error::PercentOutOfRange));
        assert_eq!(module_nits(f64::NAN), Err(Error::PercentOutOfRange));
        assert_eq!(
            Error::PercentOutOfRange.to_string(),
            "expected percent within range [0, 100]"
        );
    }

    #[test]
    fn writes_stay_in_the_display_range() {
        assert_eq!(check_nits(400), Ok(400));
        assert_eq!(check_nits(60000), Ok(60000));
        assert_eq!(check_nits(399), Err(Error::NitsOutOfRange(399)));
        assert_eq!(check_nits(60001), Err(Error::NitsOutOfRange(60001)));
        assert_eq!(check_nits(0), Err(Error::NitsOutOfRange(0)));
    }

    #[test]
    fn reports_are_the_module_bytes() {
        // 30200 = 0x75F8
        assert_eq!(brightness_report(30200), [1, 0xF8, 0x75, 0, 0, 0, 0]);
        assert_eq!(brightness_report(400), [1, 0x90, 0x01, 0, 0, 0, 0]);
        assert_eq!(brightness_report(60000), [1, 0x60, 0xEA, 0, 0, 0, 0]);
        assert_eq!(report_nits(&[1, 0xF8, 0x75, 0, 0, 0, 0]), Some(30200));
        // Only bytes 1 and 2 count, as readUInt16LE(1) reads them
        assert_eq!(report_nits(&[9, 0x90, 0x01, 7, 7]), Some(400));
        assert_eq!(report_nits(&[1, 0x90, 0x01]), Some(400));
        assert_eq!(report_nits(&[1, 0x90]), None);
        assert_eq!(report_nits(&[]), None);
        for nits in [400, 30200, 60000] {
            assert_eq!(write_report_nits(&brightness_report(nits)), Some(nits));
        }
        assert_eq!(write_report_nits(&[1, 0x90, 0x01, 0, 0, 0]), None);
        assert_eq!(write_report_nits(&[2, 0x90, 0x01, 0, 0, 0, 0]), None);
        assert_eq!(write_report_nits(&[1, 0x90, 0x01, 0, 0, 0, 1]), None);
        assert_eq!(write_report_nits(&[1, 0x90, 0x01, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn requests_are_the_module_requests() {
        assert_eq!(REQUEST_TYPE_IN, 0xA1);
        assert_eq!(REQUEST_TYPE_OUT, 0x21);
        assert_eq!(REPORT_VALUE, 0x0301);
    }

    #[test]
    fn knows_the_studio_displays() {
        assert!(is_studio_display(0x05AC, 0x1114));
        assert!(is_studio_display(0x05AC, 0x1116));
        assert!(is_studio_display(0x05AC, 0x1118));
        assert!(!is_studio_display(0x05AC, 0x1115));
        assert!(!is_studio_display(0x05AC, 0x9243)); // Pro Display XDR
        assert!(!is_studio_display(0x1234, 0x1114));
        assert!(is_module_product(0x1114) && is_module_product(0x1116));
        assert!(!is_module_product(0x1118));
        assert_eq!(model_name(0x1114), "Apple Studio Display");
        assert_eq!(model_name(0x1116), "Apple Studio Display XDR");
        assert_eq!(model_name(0x1118), "Apple Studio Display");
    }

    #[test]
    fn reads_ids_and_interface_from_paths() {
        let path = r"\\?\HID#VID_05AC&PID_1114&MI_07&Col02#8&2a3c5f1&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(path_ids(path), Some((0x05AC, 0x1114)));
        assert_eq!(interface_number(path), Some(7));
        let lower =
            r"\\?\hid#vid_05ac&pid_1118&mi_0a#7&1&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(path_ids(lower), Some((0x05AC, 0x1118)));
        assert_eq!(interface_number(lower), Some(10));
        // Not a composite device: no interface number
        let single = r"\\?\HID#VID_046D&PID_C52B#7&1&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(path_ids(single), Some((0x046D, 0xC52B)));
        assert_eq!(interface_number(single), None);
        // Bluetooth paths have no VID_ part
        let bluetooth = r"\\?\HID#{00001124-0000-1000-8000-00805f9b34fb}_VID&000205ac_PID&0265#9&1&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(path_ids(bluetooth), None);
        assert_eq!(path_ids(r"\\?\HID#VID_+5AC&PID_1114"), None);
        assert_eq!(interface_number("&MI_7"), None);
    }

    #[test]
    fn splits_interface_lists() {
        let list: Vec<u16> = "a\0bc\0\0".encode_utf16().collect();
        assert_eq!(split_multi_sz(&list), ["a", "bc"]);
        assert!(split_multi_sz(&[0]).is_empty());
        assert!(split_multi_sz(&[]).is_empty());
    }
}
