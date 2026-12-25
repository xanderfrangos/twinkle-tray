//! Lists the attached Apple Studio Displays and reads their brightness.
//! Read only: it never writes to a display.
//!
//! ```text
//! cargo run -p tt-studio-display --example list
//! ```

#[cfg(windows)]
fn main() {
    use tt_studio_display::{VENDOR_ID, displays, hid_device_paths, path_ids};

    match hid_device_paths() {
        Ok(paths) => {
            let apple = paths
                .iter()
                .filter(|p| path_ids(p).is_some_and(|(vendor, _)| vendor == VENDOR_ID))
                .count();
            println!(
                "{} HID collections present, {apple} of them Apple's",
                paths.len()
            );
        }
        Err(e) => {
            eprintln!("Couldn't list HID devices: {e}");
            std::process::exit(1);
        }
    }

    let displays = match displays() {
        Ok(displays) => displays,
        Err(e) => {
            eprintln!("Couldn't look for Studio Displays: {e}");
            std::process::exit(1);
        }
    };
    if displays.is_empty() {
        println!("No Apple Studio Display found.");
        return;
    }
    for display in displays {
        println!(
            "{} (product 0x{:04X}), serial {}",
            display.model_name(),
            display.product_id(),
            display.serial_number().unwrap_or("unreadable")
        );
        println!("  {}", display.path());
        match display.brightness_nits() {
            Ok(nits) => println!(
                "  brightness {nits} ({:.1}%)",
                tt_studio_display::nits_to_percent(f64::from(nits))
            ),
            Err(e) => println!("  brightness unreadable: {e}"),
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Studio Displays are only supported on Windows.");
}
