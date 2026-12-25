//! The executable's Windows resources: the app icon and the version details.
//!
//! The icon is resource 1, which Explorer shows for the file and GPUI loads
//! for its windows. The version block matches the Electron build's, so Task
//! Manager, the taskbar's tray settings and "Apps" name the app the same way.
//! GPUI already embeds the manifest (per-monitor DPI, common controls 6).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let package = root.join("package.json");
    let icon = root.join("src").join("assets").join("logo.ico");
    println!("cargo:rerun-if-changed={}", package.display());
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let package: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&package).expect("read package.json"))
            .expect("parse package.json");
    let version = package["version"].as_str().unwrap_or("0.0.0");
    let numbers = numeric_version(version);
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("app.rc");
    fs::write(&out, resource_script(version, numbers, &icon, build_year())).expect("write app.rc");
    embed_resource::compile_for(&out, ["twinkle-tray"], embed_resource::NONE)
        .manifest_optional()
        .expect("compile app.rc");
}

/// `1.18.0-beta2` → `[1, 18, 0, 0]`: the leading digits of the first three
/// parts, as Windows' binary version fields need.
fn numeric_version(version: &str) -> [u16; 4] {
    let mut numbers = [0u16; 4];
    for (slot, part) in numbers.iter_mut().zip(version.split('.').take(3)) {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        *slot = digits.parse().unwrap_or(0);
    }
    numbers
}

/// The year for the copyright line: `SOURCE_DATE_EPOCH`'s, for a
/// reproducible build, else today's.
fn build_year() -> i64 {
    let seconds = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64)
        });
    // Howard Hinnant's days-to-civil, for the year only
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let year = year_of_era + era * 400;
    if month_index >= 10 { year + 1 } else { year }
}

fn rc_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\"\"")
}

fn resource_script(version: &str, numbers: [u16; 4], icon: &Path, year: i64) -> String {
    let [major, minor, patch, build] = numbers;
    let binary = format!("{major},{minor},{patch},{build}");
    let product_version = format!("{major}.{minor}.{patch}.{build}");
    // VS_FF_PRERELEASE for versions like 1.18.0-beta2
    let flags = if version.contains('-') { "0x2" } else { "0x0" };
    let strings = [
        ("CompanyName", "Xander Frangos".to_owned()),
        ("FileDescription", "Twinkle Tray".to_owned()),
        ("FileVersion", version.to_owned()),
        ("InternalName", "Twinkle Tray".to_owned()),
        (
            "LegalCopyright",
            format!("Copyright © {year} Xander Frangos"),
        ),
        ("LegalTrademarks", "Xander Frangos".to_owned()),
        ("OriginalFilename", "Twinkle Tray.exe".to_owned()),
        ("ProductName", "Twinkle Tray".to_owned()),
        ("ProductVersion", product_version),
    ];
    let values: String = strings
        .iter()
        .map(|(name, value)| format!("      VALUE \"{name}\", \"{}\"\n", rc_string(value)))
        .collect();
    // The numbers are winver.h's, written out so rc needs no include path:
    // VOS_NT_WINDOWS32 and VFT_APP
    format!(
        "#pragma code_page(65001)\n\
         1 ICON \"{icon}\"\n\
         1 VERSIONINFO\n\
         FILEVERSION {binary}\n\
         PRODUCTVERSION {binary}\n\
         FILEFLAGSMASK 0x3F\n\
         FILEFLAGS {flags}\n\
         FILEOS 0x40004\n\
         FILETYPE 0x1\n\
         FILESUBTYPE 0x0\n\
         BEGIN\n\
         \x20 BLOCK \"StringFileInfo\"\n\
         \x20 BEGIN\n\
         \x20   BLOCK \"040904B0\"\n\
         \x20   BEGIN\n\
         {values}\
         \x20   END\n\
         \x20 END\n\
         \x20 BLOCK \"VarFileInfo\"\n\
         \x20 BEGIN\n\
         \x20   VALUE \"Translation\", 0x409, 1200\n\
         \x20 END\n\
         END\n",
        icon = rc_string(&icon.display().to_string()),
    )
}
