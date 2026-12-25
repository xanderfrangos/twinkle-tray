//! The host mode: the app itself.
//!
//! Plan 4.1: the thread that calls [`run_host`] becomes the UI thread. It
//! creates the helper window and the tray icon ([`tt_shell`]) and runs the
//! message loop; the app's state lives on a second thread, the core thread
//! ([`crate::core_thread`]), which the UI thread's events reach over a
//! channel.

use crate::core_thread::{CoreEvent, CoreSender, QuitShellOnDrop};
use crate::logger;
use crate::single_instance::{self, Instance, InstanceLock, InstanceNames};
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

/// This build's folders (`configFilesDir` and `app.getPath("userData")`,
/// plan 13.1): see [`crate::variant`].
pub fn folders() -> crate::variant::Folders {
    let appdata = std::env::var_os("APPDATA").map_or_else(|| PathBuf::from("."), PathBuf::from);
    crate::variant::folders(crate::variant::Variant::current(), &appdata, &app_dir())
}

/// Run the app. `argv` is the whole command line, program included.
pub fn run_host(argv: Vec<String>) -> ExitCode {
    let args = argv.get(1..).unwrap_or_default();
    // `--show-console` (reopenAppWithConsole): start again in a new console
    // window, and end this copy
    if has_switch(args, "show-console") {
        match crate::worker_process::app_exe() {
            Ok(exe) => {
                if let Err(e) = crate::desktop::reopen_with_console(&exe, args) {
                    eprintln!("Couldn't open a console: {e}");
                }
            }
            Err(e) => eprintln!("Couldn't find this executable: {e}"),
        }
        return ExitCode::SUCCESS;
    }
    let dev = has_switch(args, "dev");
    let console = dev || has_switch(args, "console");
    // A Windows program has no console of its own; show the log in the
    // terminal it was started from
    if console {
        crate::desktop::attach_parent_console();
    }
    logger::install(console);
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
        Ok(Instance::Secondary(names)) => {
            // Print the running instance's reply where the command was typed
            if !console {
                crate::desktop::attach_parent_console();
            }
            return hand_over(&names, &argv);
        }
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
    let (config, user_data) = match custom_config {
        Some(dir) => (dir.clone(), dir),
        None => {
            if crate::variant::Variant::current() == crate::variant::Variant::Portable {
                match crate::variant::carry_over_portable_config(&app_dir()) {
                    Ok(true) => log::info!("Copied the settings from resources\\config"),
                    Ok(false) => {}
                    Err(e) => log::error!("Couldn't copy the settings from resources\\config: {e}"),
                }
            }
            let folders = folders();
            (folders.config, folders.user_data)
        }
    };
    for dir in [&config, &user_data] {
        if let Err(e) = std::fs::create_dir_all(dir) {
            log::error!("Couldn't create {}: {e}", dir.display());
        }
    }
    let version = app_version();
    let opts = tt_host::Options {
        config_dir: config.clone(),
        user_data_dir: user_data,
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
    // This thread is the UI thread from here on
    let (events, events_rx) = tokio::sync::mpsc::unbounded_channel::<CoreEvent>();
    let shell_events = events.clone();
    let tray = tt_shell::TrayOptions {
        tooltip: format!("Twinkle Tray{}", if dev { " (Dev)" } else { "" }),
        icon: crate::platform::tray_icon(
            tt_shell::system::read_personalize()
                .ok()
                .and_then(|p| p.system_uses_light_theme)
                .is_some_and(|light| light != 0),
            &settings.get("icon").to_js_string(),
        ),
        // The core fills it in once it's ready
        menu: Vec::new(),
    };
    // The UI thread: GPUI's app, which owns this thread's message loop
    // (plan 4.4). The flyout's drawing goes into its composition card, so
    // the hook goes in before any window opens
    let (ui_link, ui_commands) = crate::ui_link::link();
    let (ui_events, ui_events_rx) = futures::channel::mpsc::unbounded();
    tt_shell::flyout::install_swap_chain_hook();
    let gpui_app = gpui_platform::application().with_assets(tt_ui::Icons);
    let reposition = ui_events.clone();
    let closed = ui_events.clone();
    let shell = match tt_shell::create_hosted(
        tt_shell::ShellOptions { tray: Some(tray) },
        move |event| {
            if crate::ui::repositions(&event) {
                let _ = reposition.unbounded_send(crate::ui::UiEvent::Reposition);
            }
            let _ = shell_events.send(CoreEvent::Shell(event));
        },
        move || {
            let _ = closed.unbounded_send(crate::ui::UiEvent::ShellClosed);
        },
    ) {
        Ok(shell) => shell,
        Err(e) => {
            log::error!("Couldn't create the helper window: {e}");
            return ExitCode::FAILURE;
        }
    };

    let ui_closed = events.clone();
    let core = CoreSetup {
        exe,
        opts,
        // JavaScript-like values stay on one thread; the core rebuilds them
        settings: settings.to_json().unwrap_or_default(),
        load_report,
        shell: shell.clone(),
        events: events.clone(),
        events_rx,
        ui: ui_link.clone(),
    };
    let ui = crate::ui::UiSetup {
        shell: shell.clone(),
        commands: ui_commands,
        events: ui_events_rx,
        ui_events,
        panel: ui_link.panel.clone(),
        core: events,
    };
    let core_ok = std::thread::scope(|scope| {
        let core = std::thread::Builder::new()
            .name("core".into())
            .spawn_scoped(scope, || run_core(core, &lock));
        let core = match core {
            Ok(core) => core,
            Err(e) => {
                log::error!("Couldn't start the core thread: {e}");
                return false;
            }
        };
        crate::ui::run(gpui_app, ui);
        // The loop also ends when the helper window is closed from outside
        // (`taskkill` without /F, an installer closing the app): the core
        // then quits as it would for the end of the session
        let _ = ui_closed.send(CoreEvent::Shell(tt_shell::ShellEvent::EndSession));
        core.join().is_ok()
    });

    drop(lock);
    logger::close();
    if core_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// What the core thread starts from.
struct CoreSetup {
    exe: PathBuf,
    opts: tt_host::Options,
    settings: serde_json::Value,
    load_report: tt_settings::LoadReport,
    shell: tt_shell::Shell,
    events: CoreSender,
    events_rx: tokio::sync::mpsc::UnboundedReceiver<CoreEvent>,
    ui: crate::ui_link::UiLink,
}

/// The core thread: the app, the command transports, and the loop that
/// hands the UI thread's events to the app until it quits.
fn run_core(setup: CoreSetup, instance_lock: &InstanceLock) {
    let CoreSetup {
        exe,
        opts,
        settings,
        load_report,
        shell,
        events,
        mut events_rx,
        ui,
    } = setup;
    let ui_for_events = ui.clone();
    // However this thread ends, the UI thread's loop ends with it
    let _quit_shell = QuitShellOnDrop(shell.clone());
    crate::win::init_com_multithreaded();
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            log::error!("Couldn't start the runtime: {e}");
            return;
        }
    };
    let local = tokio::task::LocalSet::new();
    local.block_on(&runtime, async move {
        let platform = std::rc::Rc::new(crate::platform::AppPlatform::new(
            exe,
            shell.clone(),
            events,
            ui,
        ));
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_millis() as f64);
        let settings = tt_jsval::Js::from_json(&settings);
        let app = tt_host::App::new(platform.clone(), opts, settings, epoch);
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

        // electron.js registers these with the panel window, unless turned off
        if !app.settings().get("disablePowerNotifications").truthy()
            && !shell.register_power_notifications()
        {
            log::info!("Couldn't register for power notifications.");
        }

        // The tray icon was added with the shell; give it its menu
        app.tray_created();
        // `showIntro()`, before the rest of start-up
        crate::core_thread::show_intro(&app, &ui_for_events);
        app.spawn(|app| async move { app.on_ready().await });
        // Electron processed the settings when the flyout first asked for
        // them (`request-settings`), moments after start-up. Until the
        // flyout exists (phase 5c), ask here: it applies the start-up entry,
        // the tray menu, UDP and the usage ping.
        app.get_settings();

        // Events until the app quits: the tray's Quit, Ctrl+C or the console
        // closing, or Windows ending the session
        let quit = platform.quit_requested();
        let mut signals = std::pin::pin!(wait_for_quit_signal());
        loop {
            tokio::select! {
                event = events_rx.recv() => match event {
                    None | Some(CoreEvent::Shell(tt_shell::ShellEvent::EndSession)) => break,
                    Some(event) => crate::core_thread::dispatch(&app, &shell, &ui_for_events, event),
                },
                () = quit.notified() => break,
                () = &mut signals => break,
            }
        }
        log::info!("Quitting");
        app.before_quit();
        app.on_quit();
        platform.shut_down();
        tokio::time::sleep(Duration::from_millis(300)).await;
    });
}

/// Waits for Ctrl+C or Ctrl+Break, the console closing, sign-out or
/// shutdown. The last three reach a console program only: as a Windows
/// program the app hears of sign-out and shutdown through `WM_ENDSESSION`
/// ([`tt_shell::ShellEvent::EndSession`]). Windows ends the process soon
/// after, so the quit steps that follow must be quick.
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
