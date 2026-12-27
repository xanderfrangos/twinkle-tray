//! `ttctl displayconfig`: tt-displayconfig.

const HELP: &str = "usage: ttctl displayconfig <command>

commands:
  query                 every path, mode and target name (queryDisplayConfig)
  extract               one entry per display (extractDisplayConfig)";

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
        _ => Err(HELP.to_owned()),
    }
}
