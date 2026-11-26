//! `ttctl hdr`: tt-hdr.

const HELP: &str = "usage: ttctl hdr <command>

commands:
  displays             HDR state and SDR white level of each active display
  set-sdr <path> <nits>
                       set the SDR white level of the display with this path
                       (as `displays` prints it). Prints true or false";

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("displays") => {
            crate::print_json(
                &serde_json::to_value(tt_hdr::get_displays()).map_err(|e| e.to_string())?,
            );
            Ok(())
        }
        Some("set-sdr") => {
            let path = args.get(1).ok_or_else(|| HELP.to_owned())?;
            let nits: f64 = args
                .get(2)
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| HELP.to_owned())?;
            crate::print_json(&serde_json::Value::Bool(tt_hdr::set_sdr_brightness(
                path, nits,
            )));
            Ok(())
        }
        _ => Err(HELP.to_owned()),
    }
}
