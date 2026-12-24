//! The app's state and its owner, [`App`].
//!
//! `electron.js` keeps its state in module-level variables and relies on
//! JavaScript running one thing at a time. [`App`] keeps the same variables
//! in one [`State`], on one thread. Each JavaScript function is a method of
//! `App` with the same name in snake case, in the module for its part of
//! `electron.js`; async functions stay async.
//!
//! Rules that keep this sound:
//! - Borrow [`State`] only briefly (`self.st()`), never across an `await`
//!   and never while calling another method: a method can start a task that
//!   runs at once (see [`crate::rt::spawn`]) and borrows the state itself.
//! - Monitors and settings are [`Js`] values: cloning one copies the
//!   reference, as assigning an object does in JavaScript.

use crate::emitter::Emitter;
use crate::platform::{Platform, Thread};
use crate::rt::{Promise, Timeout};
use serde_json::Value;
use std::cell::{RefCell, RefMut};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use tt_jsval::{Js, JsSet};

/// Where the host keeps its files and what it was started as.
#[derive(Debug, Clone)]
pub struct Options {
    /// `configFilesDir`: settings and known displays (`%APPDATA%\twinkle-tray`,
    /// or `config\` beside a portable build).
    pub config_dir: PathBuf,
    /// `app.getPath("userData")`: `ddc-unstable.json`, and the worker's
    /// `--datapath`.
    pub user_data_dir: PathBuf,
    /// `app.getAppPath()`: the worker's `--apppath`.
    pub app_path: PathBuf,
    /// `--dev`: `-dev` settings, known displays and logs.
    pub is_dev: bool,
    /// `appVersion`, such as `1.18.0-beta2`.
    pub app_version: String,
    /// `appBuild`: the commit, or `dev`.
    pub app_build: Option<String>,
    /// `src/monitor-rules.json`.
    pub monitor_rules: Value,
    /// The folder of language files (`src/localization`).
    pub localization_dir: PathBuf,
    /// Windows 11 or later (`isReallyWin11`).
    pub is_really_win11: bool,
}

impl Options {
    fn dev_suffix(&self) -> &'static str {
        if self.is_dev { "-dev" } else { "" }
    }

    /// `settingsPath`.
    pub fn settings_path(&self) -> PathBuf {
        self.config_dir
            .join(format!("settings{}.json", self.dev_suffix()))
    }

    /// `knownDisplaysPath`.
    pub fn known_displays_path(&self) -> PathBuf {
        self.config_dir
            .join(format!("known-displays{}.json", self.dev_suffix()))
    }

    /// `ddcUnstablePath`.
    pub fn ddc_unstable_path(&self) -> PathBuf {
        self.user_data_dir.join("ddc-unstable.json")
    }
}

/// A write held back while the worker is busy (`queuedMonitorCommands`).
pub struct QueuedCommand {
    pub data: Js,
    pub generation: u64,
    pub resolver: crate::rt::Resolver<SendResult>,
}

/// What `monitorsThread.send` resolves to: `Ok(Some(sent))`, `Ok(None)` for
/// a held write dropped because its monitor is gone (`resolve()`), or the
/// rejection.
pub type SendResult = Result<Option<bool>, String>;

/// `queuedRefreshRequest`.
#[derive(Debug, Clone, Copy)]
pub struct QueuedRefreshRequest {
    pub full_refresh: bool,
    pub bypass_rate_limit: bool,
    pub bypass_windows_idle: bool,
    pub wait_for_feature_enrichment: bool,
    pub generation: u64,
}

/// An entry of `deferredFeatureUpdates` or `deferredLinkedFeatureUpdates`.
#[derive(Debug, Clone)]
pub struct DeferredUpdate {
    pub generation: u64,
    pub monitor_id: String,
    pub level: Js,
    pub use_cap: bool,
    pub vcp_value: Js,
    pub clear_transition: bool,
    pub raw: bool,
}

/// One entry of `brightnessThrottleTargets`.
#[derive(Default)]
pub struct ThrottleState {
    pub last_time: f64,
    pub pending: Option<ThrottledUpdate>,
    pub timeout: Option<Timeout>,
}

#[derive(Debug, Clone)]
pub struct ThrottledUpdate {
    pub id: Js,
    pub level: Js,
    pub use_cap: bool,
    pub vcp: Js,
    pub raw: bool,
    pub send_update: bool,
    /// Whether the write cancels a running transition. Linked features
    /// follow a transition's steps, so theirs don't.
    pub clear_transition: bool,
}

/// The module-level variables of `electron.js`, grouped by the part that
/// owns them. Names follow the JavaScript.
pub struct State {
    // --- Settings and displays ---
    pub settings: Js,
    pub monitors: Js,
    pub write_settings_timeout: Option<Timeout>,
    pub localization: Js,
    pub last_known_displays: Option<Js>,
    pub update_known_displays_timeout: Option<Timeout>,

    // --- The monitor worker (electron.js 157-720) ---
    pub queued_monitor_commands: Vec<QueuedCommand>,
    pub flushing_monitor_commands: bool,
    pub monitors_thread_real: Option<Rc<Thread>>,
    pub monitors_thread_ready: bool,
    pub monitors_thread_starting: bool,
    pub monitor_thread_start_deferred: bool,
    pub monitors_thread_failed: bool,
    pub monitors_thread_failed_reset_timer: Option<Timeout>,
    pub monitor_thread_recovery_promise: Option<Promise<bool>>,
    pub monitor_inventory_recovery_timer: Option<Timeout>,
    pub is_app_quitting: bool,
    pub ddc_safety_retry_promise: Option<Promise<()>>,
    pub monitors_thread_stop_promise: Option<Promise<Result<(), String>>>,
    pub monitors_thread_stop_target: Option<Rc<Thread>>,
    pub wmi_bridge_ok: bool,

    // --- Refreshes (electron.js 2626-3250) ---
    pub is_refreshing: bool,
    pub sliders_locked: bool,
    pub active_refresh: Option<u64>,
    pub last_refresh_monitors: f64,
    pub last_completed_refresh: f64,
    pub monitor_refresh_generation: u64,
    pub active_capabilities_enrichment: u64,
    pub active_capabilities_enrichment_promise: Option<Promise<()>>,
    pub queued_refresh_request: Option<QueuedRefreshRequest>,
    pub queued_refresh_promise: Option<Promise<Js>>,
    pub deferred_feature_updates: Vec<(String, DeferredUpdate)>,
    pub deferred_linked_feature_updates: Vec<(String, DeferredUpdate)>,
    pub monitor_control_writes: HashMap<String, f64>,
    pub paused_monitor_updates: Option<Timeout>,
    pub last_eager_update: f64,
    pub known_brightness_read_promise: Option<Promise<Js>>,

    // --- Brightness (electron.js 1580-1870, 3255-3840) ---
    pub gamma_brightness_timeout: Option<Timeout>,
    pub gamma_brightness_queue: Vec<(String, f64)>,
    pub brightness_throttle_targets: HashMap<String, Rc<RefCell<ThrottleState>>>,
    pub ignore_brightness_event: bool,
    pub ignore_brightness_event_timeout: Option<Timeout>,
    pub current_transition: Option<Timeout>,
    pub has_recently_interacted: Option<Timeout>,
    pub sleep_timeout: Option<Timeout>,
    pub extended_minimum_pinned: JsSet,
    pub last_gamma_opt_ins: Option<Js>,
    pub displays_may_be_idle_blocks: Vec<String>,

    // --- Idle and power state, set by the events (electron.js 5523-5940) ---
    pub is_windows_user_idle: bool,
    pub is_user_idle: bool,
    pub recently_woke_up: bool,

    // --- Start-up (electron.js 4764-4807) ---
    /// `app.isReady()`.
    pub app_ready: bool,
    /// `isStartupGracePeriod`: for 30 s after start-up, re-apply current
    /// values, not saved ones.
    pub is_startup_grace_period: bool,

    // --- Time of day (electron.js 5938-6155) ---
    /// `lastTimeEvent`.
    pub last_time_event: Option<Js>,

    /// Time of day, idle, light sensor, hotkeys, profiles (`automation`).
    pub automation: crate::automation::AutomationState,
    /// Hardware and power events, outside interfaces (`events`).
    pub events: crate::events::EventsState,
    /// The tray, mouse hook, theme, updates and usage ping (`shell`).
    pub shell: crate::shell::ShellState,
}

impl State {
    fn new(settings: Js) -> Self {
        Self {
            settings,
            monitors: Js::obj(),
            write_settings_timeout: None,
            localization: Js::obj(),
            last_known_displays: None,
            update_known_displays_timeout: None,
            queued_monitor_commands: Vec::new(),
            flushing_monitor_commands: false,
            monitors_thread_real: None,
            monitors_thread_ready: false,
            monitors_thread_starting: false,
            monitor_thread_start_deferred: false,
            monitors_thread_failed: false,
            monitors_thread_failed_reset_timer: None,
            monitor_thread_recovery_promise: None,
            monitor_inventory_recovery_timer: None,
            is_app_quitting: false,
            ddc_safety_retry_promise: None,
            monitors_thread_stop_promise: None,
            monitors_thread_stop_target: None,
            wmi_bridge_ok: false,
            is_refreshing: true,
            sliders_locked: true,
            active_refresh: None,
            last_refresh_monitors: 0.0,
            last_completed_refresh: 0.0,
            monitor_refresh_generation: 0,
            active_capabilities_enrichment: 0,
            active_capabilities_enrichment_promise: None,
            queued_refresh_request: None,
            queued_refresh_promise: None,
            deferred_feature_updates: Vec::new(),
            deferred_linked_feature_updates: Vec::new(),
            monitor_control_writes: HashMap::new(),
            paused_monitor_updates: None,
            last_eager_update: 0.0,
            known_brightness_read_promise: None,
            gamma_brightness_timeout: None,
            gamma_brightness_queue: Vec::new(),
            brightness_throttle_targets: HashMap::new(),
            ignore_brightness_event: false,
            ignore_brightness_event_timeout: None,
            current_transition: None,
            has_recently_interacted: None,
            sleep_timeout: None,
            extended_minimum_pinned: JsSet::default(),
            last_gamma_opt_ins: None,
            displays_may_be_idle_blocks: Vec::new(),
            is_windows_user_idle: false,
            is_user_idle: false,
            recently_woke_up: false,
            app_ready: false,
            is_startup_grace_period: false,
            last_time_event: Some(crate::time_of_day::initial_last_time_event()),
            automation: Default::default(),
            events: Default::default(),
            shell: Default::default(),
        }
    }
}

/// The host: its state, its platform, and the worker's message emitter.
pub struct App {
    me: Weak<App>,
    pub platform: Rc<dyn Platform>,
    pub opts: Options,
    st: RefCell<State>,
    /// `monitorsEventEmitter`: every message from the current worker, by type.
    pub monitors_event_emitter: Rc<Emitter>,
    epoch_at_start: f64,
    started: tokio::time::Instant,
}

impl App {
    /// The host with these settings (already loaded and upgraded). Must be
    /// created inside the runtime.
    pub fn new(platform: Rc<dyn Platform>, opts: Options, settings: Js, epoch_ms: f64) -> Rc<App> {
        Rc::new_cyclic(|me| App {
            me: me.clone(),
            platform,
            opts,
            st: RefCell::new(State::new(settings)),
            monitors_event_emitter: Rc::new(Emitter::default()),
            epoch_at_start: epoch_ms,
            started: tokio::time::Instant::now(),
        })
    }

    /// The state. See the module notes on borrowing.
    pub fn st(&self) -> RefMut<'_, State> {
        self.st.borrow_mut()
    }

    /// This app as an `Rc`, for tasks and timers.
    pub fn rc(&self) -> Rc<App> {
        self.me.upgrade().expect("the app outlives its tasks")
    }

    /// `Date.now()` for measuring time: the start time plus the runtime's
    /// steady clock, so a clock change can't stall a throttle or a timeout,
    /// and tests with paused time see time move only when they move it.
    pub fn now(&self) -> f64 {
        self.epoch_at_start + self.started.elapsed().as_millis() as f64
    }

    /// `new Date()` for the time of day: the system clock when the platform
    /// has one, so the schedule follows clock changes and corrections.
    pub fn wall_now(&self) -> f64 {
        self.platform.wall_clock_ms().unwrap_or_else(|| self.now())
    }

    /// `settings` (the live object).
    pub fn settings(&self) -> Js {
        self.st().settings.clone()
    }

    /// `monitors` (the live object).
    pub fn monitors(&self) -> Js {
        self.st().monitors.clone()
    }

    /// `sendToAllWindows(eventName, data)`.
    pub fn send_to_all_windows(&self, channel: &str, data: &Js) {
        self.platform.send_to_all_windows(channel, data);
    }

    /// Run an async method of the app without waiting for it, as a call of
    /// an async function whose promise is ignored.
    pub fn spawn<F, Fut>(&self, f: F)
    where
        F: FnOnce(Rc<App>) -> Fut,
        Fut: std::future::Future<Output = ()> + 'static,
    {
        crate::rt::spawn(f(self.rc()));
    }

    /// `setTimeout(() => f(app), ms)`.
    pub fn set_timeout(&self, ms: f64, f: impl FnOnce(Rc<App>) + 'static) -> Timeout {
        let me = self.me.clone();
        crate::rt::set_timeout(ms, move || {
            if let Some(app) = me.upgrade() {
                f(app);
            }
        })
    }

    /// `setInterval(() => f(app), ms)`.
    pub fn set_interval(&self, ms: f64, f: impl Fn(Rc<App>) + 'static) -> Timeout {
        let me = self.me.clone();
        crate::rt::set_interval(ms, move || {
            if let Some(app) = me.upgrade() {
                f(app);
            }
        })
    }
}
