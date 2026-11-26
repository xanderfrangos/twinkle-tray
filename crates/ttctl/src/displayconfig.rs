//! `ttctl displayconfig`: tt-displayconfig.

const HELP: &str = "usage: ttctl displayconfig <command>

commands:
  query                 every path, mode and target name (queryDisplayConfig)
  extract               one entry per display (extractDisplayConfig)
  refresh-rate <x> <y>  the refresh rate at a desktop point
  watch [seconds]       print the configuration after each display change
                        (default 60 seconds)";

/// Prints any serializable value (a macro, because ttctl doesn't name serde).
macro_rules! print {
    ($value:expr) => {{
        crate::print_json(&serde_json::to_value($value).map_err(|e| e.to_string())?);
        Ok(())
    }};
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("query") => {
            print!(&tt_displayconfig::query_display_config().map_err(|e| e.to_string())?)
        }
        Some("extract") => {
            print!(&tt_displayconfig::extract_display_config().map_err(|e| e.to_string())?)
        }
        Some("refresh-rate") => {
            let coord = |i: usize| -> Result<f64, String> {
                args.get(i)
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(|| HELP.to_owned())
            };
            let (x, y) = (coord(1)?, coord(2)?);
            let context =
                tt_displayconfig::VerticalRefreshRateContext::new().map_err(|e| e.to_string())?;
            print!(&context.find_vertical_refresh_rate_for_display_point(x, y))
        }
        Some("watch") => {
            let seconds: u64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(60);
            let _listener = tt_displayconfig::DisplayChangeListener::start(|change| match change {
                Ok(config) => {
                    let names: Vec<_> = config
                        .iter()
                        .filter(|c| c.in_use)
                        .map(|c| c.display_name.clone())
                        .collect();
                    eprintln!("display change: {} in use: {names:?}", names.len());
                }
                Err(e) => eprintln!("display change error: {e}"),
            })
            .map_err(|e| e.to_string())?;
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            Ok(())
        }
        _ => Err(HELP.to_owned()),
    }
}
