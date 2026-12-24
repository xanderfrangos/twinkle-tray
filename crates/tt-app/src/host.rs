//! The host mode: the app itself. For now a stub that sets up logging and
//! the single-instance lock; tt-host gets wired in here.

use crate::logger;
use crate::single_instance::{self, Instance, InstanceNames};
use futures::FutureExt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

/// How long a second launch waits for the running instance's reply.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(5);

/// Chromium's `app.commandLine.hasSwitch(name)`: `--name` or `--name=…`,
/// ignoring case.
pub fn has_switch(args: &[String], name: &str) -> bool {
    args.iter().any(|arg| {
        arg.strip_prefix("--").is_some_and(|rest| {
            let key = rest.split_once('=').map_or(rest, |(key, _)| key);
            key.eq_ignore_ascii_case(name)
        })
    })
}

/// `app.getPath("userData")`: `%APPDATA%\twinkle-tray` (plan 13.1). The
/// arm64, Store and portable variants come with phase 6.
pub fn config_dir() -> PathBuf {
    let appdata = std::env::var_os("APPDATA").map_or_else(|| PathBuf::from("."), PathBuf::from);
    appdata.join("twinkle-tray")
}

/// Run the app. `argv` is the whole command line, program included.
pub fn run_host(argv: Vec<String>) -> ExitCode {
    let args = argv.get(1..).unwrap_or_default();
    let dev = has_switch(args, "dev");
    logger::install(dev || has_switch(args, "console"));
    logger::install_panic_hook();

    let names = match InstanceNames::for_current_user(dev) {
        Ok(names) => names,
        Err(e) => {
            eprintln!("Couldn't name the single-instance lock: {e}");
            return ExitCode::FAILURE;
        }
    };
    let lock = match single_instance::acquire(names) {
        Ok(Instance::Primary(lock)) => lock,
        Ok(Instance::Secondary(names)) => return hand_over(&names, &argv),
        Err(e) => {
            eprintln!("Couldn't take the single-instance lock: {e}");
            return ExitCode::FAILURE;
        }
    };

    log::info!("Starting Twinkle Tray...");
    // `--user-data-dir` is Electron's switch for another config folder
    let custom_config = switch_value(args, "user-data-dir").map(PathBuf::from);
    // The installed Electron app takes a different lock but serves the same
    // command pipe. Running beside it would mean two apps saving one
    // settings file over each other, so only a separate folder may.
    if custom_config.is_none() && crate::win::pipe_exists(crate::pipe::PIPE_NAME) {
        log::error!(
            "Twinkle Tray is already running. Quit it first, or pass --user-data-dir=<folder> to run with separate settings."
        );
        return ExitCode::FAILURE;
    }
    let config = custom_config.unwrap_or_else(config_dir);
    if let Err(e) = std::fs::create_dir_all(&config) {
        log::error!("Couldn't create {}: {e}", config.display());
    }
    let version = app_version();
    let opts = tt_host::Options {
        config_dir: config.clone(),
        user_data_dir: config.clone(),
        app_path: app_dir(),
        is_dev: dev,
        app_version: version.clone(),
        app_build: dev.then(|| "dev".to_owned()),
        monitor_rules: serde_json::from_str(include_str!("../../../src/monitor-rules.json"))
            .unwrap_or_default(),
        localization_dir: localization_dir(),
        is_really_win11: crate::win::windows_build_number() >= 22000,
    };
    let mut env = tt_settings::Env {
        is_dev: dev,
        app_version: version,
        app_build: opts.app_build.clone(),
        is_really_win11: opts.is_really_win11,
        new_uuid: Box::new(crate::win::new_uuid),
    };
    let (settings, load_report) = tt_host::settings::load_settings(&opts.settings_path(), &mut env);

    // Open the session log now that the `logging` preference is known
    logger::init_session(&config, dev, settings.get("logging").truthy());
    if logger::is_logging_enabled()
        && let Some(path) = logger::session_log_path()
    {
        log::info!("Session log file: {}", path.display());
    }

    let exe = match crate::worker_process::app_exe() {
        Ok(exe) => exe,
        Err(e) => {
            log::error!("Couldn't find this executable: {e}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            log::error!("Couldn't start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let local = tokio::task::LocalSet::new();
    let instance_lock = &lock;
    local.block_on(&runtime, async move {
        let platform = std::rc::Rc::new(crate::platform::AppPlatform::new(exe));
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_millis() as f64);
        let app = tt_host::App::new(platform, opts, settings, epoch);
        app.apply_load_report(&load_report);

        // Second launches hand their command line to this instance
        let me = std::rc::Rc::downgrade(&app);
        let second_instance: single_instance::SecondInstanceHandler =
            std::rc::Rc::new(move |argv: Vec<String>| {
                let reply = me
                    .upgrade()
                    .map(|app| app.handle_command_line(&argv))
                    .unwrap_or_default();
                futures::future::ready(reply).boxed_local()
            });
        let _instances = instance_lock
            .listen(second_instance)
            .inspect_err(|e| log::error!("Couldn't listen for second launches: {e}"));

        // The command pipe (always on, current user only)
        let handler = app.client_message_handler();
        let pipe_handler: crate::pipe::PipeHandler = std::rc::Rc::new(move |message| {
            let reply = handler(message, None);
            async move { reply.await.unwrap_or_else(|| "undefined".into()) }.boxed_local()
        });
        let _pipe = crate::pipe::PipeServer::start(crate::pipe::PIPE_NAME, pipe_handler)
            .inspect_err(|e| log::error!("Couldn't start the command pipe: {e}"));

        app.on_ready().await;
        // Phase 5 adds the tray's Quit; until then Ctrl+C, closing the
        // console, signing out or shutting down ends the host. Each runs the
        // quit steps, which put the gamma ramps back and save settings.
        wait_for_quit_signal().await;
        log::info!("Quitting");
        app.before_quit();
        app.on_quit();
        tokio::time::sleep(Duration::from_millis(300)).await;
    });

    drop(lock);
    logger::close();
    ExitCode::SUCCESS
}

/// Waits for Ctrl+C or Ctrl+Break, the console closing, sign-out or
/// shutdown. Windows ends the process soon after the last three, so the quit
/// steps that follow must be quick.
async fn wait_for_quit_signal() {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_logoff, ctrl_shutdown};
    // tokio holds the console handler open for the last three until the
    // process exits, which gives the quit steps their time
    macro_rules! listen {
        ($signal:expr, $name:literal) => {
            async {
                match $signal {
                    Ok(mut signal) => {
                        signal.recv().await;
                    }
                    Err(e) => {
                        log::error!("Couldn't listen for {}: {e}", $name);
                        std::future::pending::<()>().await;
                    }
                }
            }
        };
    }
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = listen!(ctrl_break(), "Ctrl+Break") => {}
        _ = listen!(ctrl_close(), "the console closing") => {}
        _ = listen!(ctrl_logoff(), "sign-out") => {}
        _ = listen!(ctrl_shutdown(), "shutdown") => {}
    }
}

/// `--name=value`, ignoring the name's case.
pub fn switch_value(args: &[String], name: &str) -> Option<String> {
    args.iter().find_map(|arg| {
        let (key, value) = arg.strip_prefix("--")?.split_once('=')?;
        key.eq_ignore_ascii_case(name).then(|| value.to_owned())
    })
}

/// The app version from `package.json`, without the build suffix.
fn app_version() -> String {
    let package: serde_json::Value =
        serde_json::from_str(include_str!("../../../package.json")).unwrap_or_default();
    let full = package["versionBuild"]
        .as_str()
        .or(package["version"].as_str())
        .unwrap_or("0.0.0");
    full.split('+').next().unwrap_or(full).to_owned()
}

fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .unwrap_or_default()
}

/// The language files: beside the executable once packaged (phase 6), else
/// the source tree's.
fn localization_dir() -> PathBuf {
    let packaged = app_dir().join("localization");
    if packaged.is_dir() {
        return packaged;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/localization")
}
/// A second launch: give the command line to the running instance, print
/// its reply, and exit.
fn hand_over(names: &InstanceNames, argv: &[String]) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(single_instance::forward(&names.pipe, argv, FORWARD_TIMEOUT)) {
        Ok(reply) => {
            if !reply.is_empty() {
                println!("{reply}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Twinkle Tray is already running, but didn't answer: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn finds_switches() {
        assert!(has_switch(&args(&["--dev"]), "dev"));
        assert!(has_switch(&args(&["--Console"]), "console"));
        assert!(has_switch(&args(&["--dev=1"]), "dev"));
        assert!(!has_switch(&args(&["--devtools"]), "dev"));
        assert!(!has_switch(&args(&["dev"]), "dev"));
    }
}
