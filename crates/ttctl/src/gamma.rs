//! `ttctl gamma`: brightness through a display's gamma ramp
//! (tt-windows-utils::display_brightness). Output has the shape of
//! `DisplayBrightness` in `src/modules/tt-windows-utils`.

use crate::print_json;
use serde_json::json;
use tt_windows_utils::display_brightness;

const HELP: &str = "usage: ttctl gamma <command>

commands:
  get <display>            level 20-100, or -1 (display as \\\\.\\DISPLAY1)
  set <display> <level>    set the level, 0-100 (below 20 means 20); 100 restores
  ramp <display>           the current ramp, 768 values";

pub fn run(args: &[String]) -> Result<(), String> {
    let display = || args.get(1).ok_or_else(|| HELP.to_owned());
    match args.first().map(String::as_str) {
        Some("get") => {
            print_json(&json!(display_brightness::get_brightness(display()?)));
            Ok(())
        }
        Some("set") => {
            let level: f64 = args
                .get(2)
                .and_then(|l| l.parse().ok())
                .ok_or_else(|| HELP.to_owned())?;
            print_json(&json!(display_brightness::set_brightness(
                display()?,
                level
            )));
            Ok(())
        }
        Some("ramp") => {
            let ramp = display_brightness::read_ramp(display()?).ok_or("couldn't read the ramp")?;
            println!("{}", serde_json::to_string(&ramp).unwrap_or_default());
            Ok(())
        }
        _ => Err(HELP.into()),
    }
}
