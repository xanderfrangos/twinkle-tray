//! The monitor worker: starting, stopping and recovering it, the held-write
//! queue, and single VCP reads. Port of `src/electron.js` lines 157–720.
//!
//! Port: the Electron build could switch between `Monitors.js` and the Rust
//! worker, and between two DDC/CI modules (`getMonitorWorkerKind`,
//! `restartMonitorThreadForModuleChange`, `failedBeforeReady`). The Rust host
//! has one worker, so those are gone, and a failed worker always shows the
//! failure message as `Monitors.js` did. The `ddcciModeTestResult` handler is
//! dead code (plan section 11) and isn't ported.

use crate::app::{App, QueuedCommand, SendResult};
use crate::emitter::Cleanup;
use crate::platform::Thread;
use crate::rt::{self, Promise, wait};
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use log::info;
use serde_json::Value;
use std::rc::Rc;
use tt_jsval::{Js, obj, vcp_str};

/// `monitorCommandsThatMutateWorkerState`: held back while the worker is busy.
const COMMANDS_THAT_MUTATE_WORKER_STATE: &[&str] = &[
    "brightness",
    "sdr",
    "gamma",
    "vcp",
    "getVCP",
    "flushvcp",
    "settings",
    "ddcBrightnessVCPs",
    "localization",
    "wmi-bridge-ok",
];

/// `monitorCommandsRequiredBeforeRefresh`: sent ahead of a queued refresh.
const COMMANDS_REQUIRED_BEFORE_REFRESH: &[&str] = &[
    "flushvcp",
    "settings",
    "ddcBrightnessVCPs",
    "localization",
    "wmi-bridge-ok",
];

fn message_type(data: &Js) -> String {
    data.get("type").to_js_string()
}

fn same_thread(a: &Option<Rc<Thread>>, b: &Rc<Thread>) -> bool {
    a.as_ref().is_some_and(|a| Rc::ptr_eq(a, b))
}

impl App {
    /// `monitorWorkerHasExclusiveWork`.
    pub fn monitor_worker_has_exclusive_work(&self) -> bool {
        let s = self.st();
        s.is_refreshing
            || s.active_capabilities_enrichment_promise.is_some()
            || s.queued_refresh_promise.is_some()
    }

    /// `waitForMonitorWorkerIdle`.
    pub async fn wait_for_monitor_worker_idle(&self) {
        while self.monitor_worker_has_exclusive_work() {
            let (enrichment, queued) = {
                let s = self.st();
                (
                    s.active_capabilities_enrichment_promise.clone(),
                    s.queued_refresh_promise.clone(),
                )
            };
            if let Some(enrichment) = enrichment {
                enrichment.wait().await;
            } else if let Some(queued) = queued {
                queued.wait().await;
            } else {
                wait(50.0).await;
            }
        }
    }

    /// `flushQueuedMonitorCommands(beforeRefresh)`. Callers that don't await
    /// it pass it to [`rt::spawn`], which runs it at once as JavaScript does.
    pub fn flush_queued_monitor_commands(
        &self,
        before_refresh: bool,
    ) -> LocalBoxFuture<'static, ()> {
        let app = self.rc();
        async move {
            let exclusive_work_in_progress = {
                let s = app.st();
                s.is_refreshing || s.active_capabilities_enrichment_promise.is_some()
            };
            if app.st().flushing_monitor_commands {
                while app.st().flushing_monitor_commands {
                    wait(10.0).await;
                }
                return app.flush_queued_monitor_commands(before_refresh).await;
            }
            let commands = {
                let mut s = app.st();
                if exclusive_work_in_progress
                    || (!before_refresh && s.queued_refresh_promise.is_some())
                    || s.queued_monitor_commands.is_empty()
                {
                    return;
                }
                s.flushing_monitor_commands = true;
                let (commands, remaining): (Vec<QueuedCommand>, Vec<QueuedCommand>) =
                    std::mem::take(&mut s.queued_monitor_commands)
                        .into_iter()
                        .partition(|c| {
                            !before_refresh
                                || COMMANDS_REQUIRED_BEFORE_REFRESH
                                    .contains(&message_type(&c.data).as_str())
                        });
                s.queued_monitor_commands = remaining;
                commands
            };

            // sendNow catches everything, so the JavaScript's reject path
            // can't be reached
            for command in commands {
                let required = COMMANDS_REQUIRED_BEFORE_REFRESH
                    .contains(&message_type(&command.data).as_str());
                let current_generation = app.st().monitor_refresh_generation;
                if !required
                    && command.generation != current_generation
                    && !app.queued_command_targets_current_monitor(&command.data)
                {
                    command.resolver.resolve(Ok(None));
                    continue;
                }
                let sent = app.send_now(&command.data).await;
                command.resolver.resolve(Ok(Some(sent)));
            }

            let more = {
                let mut s = app.st();
                s.flushing_monitor_commands = false;
                !s.queued_monitor_commands.is_empty()
            };
            if more && !before_refresh {
                rt::spawn(app.flush_queued_monitor_commands(false));
            }
        }
        .boxed_local()
    }

    /// `queuedCommandTarget`: the monitor control a held write sets.
    pub fn queued_command_target(data: &Js) -> Option<String> {
        let kind = message_type(data);
        match kind.as_str() {
            "brightness" | "sdr" | "gamma" => {
                // Internal display brightness is sent without an id
                let id = data.get("id");
                let id = if id.is_nullish() {
                    String::new()
                } else {
                    id.to_js_string()
                };
                Some(format!("{kind}::{id}"))
            }
            "vcp" => Some(format!(
                "vcp::{}::{}",
                data.get("monitor").to_js_string(),
                tt_settings::js::number_to_string(data.get("code").parse_int())
            )),
            _ => None,
        }
    }

    /// `queuedCommandTargetsCurrentMonitor`.
    pub fn queued_command_targets_current_monitor(&self, data: &Js) -> bool {
        let monitors = self.monitors().values();
        match message_type(data).as_str() {
            "brightness" | "sdr" | "gamma" => {
                let id = data.get("id");
                if !id.truthy() {
                    return true;
                }
                let id = id.to_js_string();
                monitors.iter().any(|m| {
                    m.get("id")
                        .as_str()
                        .is_some_and(|mid| mid == id || mid.contains(id.as_str()))
                })
            }
            "vcp" | "getVCP" => {
                let target = data.get("monitor");
                monitors.iter().any(|m| {
                    join_hwid(&m.get("hwid")).is_some_and(|h| Js::from(h).strict_eq(&target))
                })
            }
            _ => false,
        }
    }

    /// No worker is running, none is starting and no recovery will start one,
    /// so waiting for "ready" would wait forever.
    fn worker_cannot_become_ready(&self) -> bool {
        let s = self.st();
        let running = s.monitors_thread_real.as_ref().is_some_and(|t| t.alive());
        s.is_app_quitting
            || (!running
                && !s.monitors_thread_starting
                && !s.monitors_thread_ready
                && s.monitor_thread_recovery_promise.is_none())
    }

    /// `monitorsThread.sendNow`.
    pub async fn send_now(&self, data: &Js) -> bool {
        let thread = self.st().monitors_thread_real.clone();
        if !thread.as_ref().is_some_and(|t| t.alive()) {
            // Fix (plan section 11): never start a worker while quitting; it
            // could undo the gamma ramps the quit just restored
            if self.st().is_app_quitting {
                return false;
            }
            self.start_monitor_thread(false);
            // Fix (plan section 11): the JavaScript waited forever here when
            // the start was refused because Windows reports the user away,
            // or when the worker it waited for died before it was ready.
            while !self.st().monitors_thread_ready {
                if self.worker_cannot_become_ready() {
                    info!(
                        "Couldn't communicate with Monitor thread. The thread can't start right now."
                    );
                    return false;
                }
                wait(50.0).await;
            }
        }
        let (ready, thread) = {
            let s = self.st();
            (s.monitors_thread_ready, s.monitors_thread_real.clone())
        };
        if !ready {
            info!("Couldn't communicate with Monitor thread. Thread not ready!");
            return false;
        }
        match thread {
            Some(thread) if thread.alive() => {
                thread.send(data);
                true
            }
            _ => {
                info!("Couldn't communicate with Monitor thread. Thread not available!");
                false
            }
        }
    }

    /// `monitorsThread.send(data)`: held while the worker is busy, if it
    /// changes the worker's state; sent now otherwise.
    pub fn monitors_thread_send(&self, data: Js) -> Promise<SendResult> {
        let kind = message_type(&data);
        if COMMANDS_THAT_MUTATE_WORKER_STATE.contains(&kind.as_str())
            && self.monitor_worker_has_exclusive_work()
        {
            let (promise, resolver) = Promise::new();
            let target = Self::queued_command_target(&data);
            let replaced = {
                let mut s = self.st();
                let command = QueuedCommand {
                    data,
                    generation: s.monitor_refresh_generation,
                    resolver,
                };
                // Only the newest held value for a monitor control matters.
                // Replace an older one in place, and resolve it so nothing
                // waits on it forever.
                let older = target.as_ref().and_then(|target| {
                    s.queued_monitor_commands
                        .iter()
                        .position(|q| Self::queued_command_target(&q.data).as_ref() == Some(target))
                });
                match older {
                    Some(index) => Some(std::mem::replace(
                        &mut s.queued_monitor_commands[index],
                        command,
                    )),
                    None => {
                        s.queued_monitor_commands.push(command);
                        None
                    }
                }
            };
            if let Some(older) = replaced {
                older.resolver.resolve(Ok(Some(true)));
            }
            return promise;
        }
        let app = self.rc();
        Promise::spawn(async move { Ok(Some(app.send_now(&data).await)) })
    }

    /// `monitorsThread.once(message, callback)`.
    pub fn monitors_thread_once(&self, message: &str, callback: impl Fn(&Js) + 'static) -> u64 {
        let thread = self.st().monitors_thread_real.clone();
        if thread.is_some_and(|t| !t.process.connected()) {
            self.start_monitor_thread(false);
        }
        self.monitors_event_emitter.once(message, callback)
    }

    /// `getDDCSafetyStatus`: whether the worker downgraded DDC/CI after a crash.
    pub fn get_ddc_safety_status(&self) -> Js {
        std::fs::read_to_string(self.opts.ddc_unstable_path())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .map(|v| Js::from_json(&v).get("downgraded"))
            .filter(Js::truthy)
            .unwrap_or(Js::Bool(false))
    }

    /// `sendDDCSafetyStatus()` to every window.
    pub fn send_ddc_safety_status(&self) -> Js {
        let status = self.get_ddc_safety_status();
        self.send_to_all_windows("ddc-safety-status", &status);
        status
    }

    /// `clearDDCSafetyStatus`.
    pub fn clear_ddc_safety_status(&self) {
        if let Err(e) = std::fs::remove_file(self.opts.ddc_unstable_path())
            && e.kind() != std::io::ErrorKind::NotFound
        {
            info!("Couldn't clear DDC/CI safety status {e}");
        }
    }

    /// `retryDDCCIValidation(newSettings)`.
    pub fn retry_ddcci_validation(&self, new_settings: Js) -> Promise<()> {
        if let Some(p) = self.st().ddc_safety_retry_promise.clone() {
            return p;
        }
        let app = self.rc();
        let promise = Promise::spawn(async move {
            let result: Result<(), String> = async {
                app.clear_ddc_safety_status();
                app.write_settings(&new_settings, false, false);
                app.send_ddc_safety_status();
                app.send_to_all_windows("settings-updated", &app.settings());

                app.stop_monitor_thread().wait().await?;
                let thread = app
                    .start_monitor_thread(true)
                    .ok_or("Monitor thread could not be restarted for DDC/CI validation.")?;
                app.wait_for_monitor_thread_ready(Some(thread)).await?;
                app.refresh_monitors(true, true, true, false, false, None)
                    .await;
                Ok(())
            }
            .await;
            if let Err(e) = result {
                log::error!("Couldn't retry DDC/CI validation. {e}");
            }
            rt::tick().await;
            app.st().ddc_safety_retry_promise = None;
        });
        self.st().ddc_safety_retry_promise = Some(promise.clone());
        promise
    }

    /// `startMonitorThread({ allowWhileWindowsIdle })`. `None` when a worker
    /// is already running or starting, or Windows reports the user away.
    pub fn start_monitor_thread(&self, allow_while_windows_idle: bool) -> Option<Rc<Thread>> {
        {
            let mut s = self.st();
            if s.monitors_thread_real.as_ref().is_some_and(|t| t.alive())
                || s.monitors_thread_starting
                || (s.is_windows_user_idle && !allow_while_windows_idle)
                || s.is_app_quitting
            {
                return None;
            }
            s.monitors_thread_ready = false;
            s.monitors_thread_starting = true;
            s.monitor_thread_start_deferred = false;
        }
        info!("Starting monitor thread");
        let skip_test = !self
            .settings()
            .get("preferredDDCCIMethod")
            .loose_eq(&Js::from("auto"));
        let args = vec![
            format!("--isdev={}", self.opts.is_dev),
            format!("--apppath={}", self.opts.app_path.display()),
            format!("--skiptest={skip_test}"),
            format!("--datapath={}", self.opts.user_data_dir.display()),
        ];
        let platform = self.platform.clone();
        let thread = Thread::start(|sink| platform.spawn_worker(&args, sink));
        self.st().monitors_thread_real = Some(thread.clone());

        let me = Rc::downgrade(&self.rc());
        thread.events.on("message", move |data| {
            let Some(app) = me.upgrade() else { return };
            if !data.get("type").truthy() {
                return;
            }
            let kind = message_type(data);
            if kind == "ready" {
                app.on_monitor_thread_ready();
            }
            app.monitors_event_emitter.emit(&kind, data);
        });

        let me = Rc::downgrade(&self.rc());
        let weak_thread = Rc::downgrade(&thread);
        thread.events.on("error", move |error| {
            let (Some(app), Some(thread)) = (me.upgrade(), weak_thread.upgrade()) else {
                return;
            };
            app.recover_then_rebuild_inventory(thread, error.to_js_string());
        });

        let me = Rc::downgrade(&self.rc());
        let weak_thread = Rc::downgrade(&thread);
        thread.events.once("exit", move |info| {
            let (Some(app), Some(thread)) = (me.upgrade(), weak_thread.upgrade()) else {
                return;
            };
            let error = format!(
                "Monitor thread exited (code: {}, signal: {}).",
                info.get("code").to_js_string(),
                info.get("signal").to_js_string()
            );
            // Fix (plan section 11): a worker that dies before it's ready is
            // no longer starting. The JavaScript left the flag set, which
            // refused every later start until a resume.
            {
                let mut s = app.st();
                if same_thread(&s.monitors_thread_real, &thread) && !s.monitors_thread_ready {
                    s.monitors_thread_starting = false;
                }
            }
            app.recover_then_rebuild_inventory(thread, error);
        });
        Some(thread)
    }

    /// The `"ready"` branch of the worker's message handler.
    fn on_monitor_thread_ready(&self) {
        {
            let mut s = self.st();
            s.monitors_thread_ready = true;
            s.monitors_thread_starting = false;
            if let Some(timer) = s.monitors_thread_failed_reset_timer.take() {
                timer.clear();
            }
        }
        // Only clear the failure flag once the replacement has stayed up for
        // a while, so a thread that cycles ready -> error doesn't show the
        // failure dialog on every cycle.
        let timer = self.set_timeout(30000.0, |app| {
            let mut s = app.st();
            s.monitors_thread_failed = false;
            s.monitors_thread_failed_reset_timer = None;
        });
        let (real, settings) = {
            let mut s = self.st();
            s.monitors_thread_failed_reset_timer = Some(timer);
            s.is_refreshing = false;
            (s.monitors_thread_real.clone(), s.settings.clone())
        };
        if let Some(real) = &real {
            real.send(&obj([("type", "settings".into()), ("settings", settings)]));
            real.send(&obj([
                ("type", "ddcBrightnessVCPs".into()),
                ("ddcBrightnessVCPs", self.get_ddc_brightness_vcps()),
            ]));
        }
        self.send_ddc_safety_status();
        let wmi_bridge_ok = self.st().wmi_bridge_ok;
        self.monitors_thread_send(obj([
            ("type", "wmi-bridge-ok".into()),
            ("value", wmi_bridge_ok.into()),
        ]));
        self.get_localization();
    }

    /// The worker's `error` and `exit` handlers: recover, then rebuild the
    /// monitor list unless a capabilities scan will.
    fn recover_then_rebuild_inventory(&self, thread: Rc<Thread>, error: String) {
        let recovery = self.recover_monitor_thread(Some(thread), &error, true);
        self.spawn(|app| async move {
            let recovered = recovery.wait().await;
            if recovered && app.st().active_capabilities_enrichment_promise.is_none() {
                let generation = app.st().monitor_refresh_generation;
                app.schedule_monitor_inventory_recovery(generation);
            }
        });
    }

    /// `waitForMonitorThreadReady(thread)`.
    pub async fn wait_for_monitor_thread_ready(
        &self,
        thread: Option<Rc<Thread>>,
    ) -> Result<(), String> {
        let Some(thread) = thread else {
            return Err("Monitor thread was not started.".into());
        };
        {
            let s = self.st();
            if same_thread(&s.monitors_thread_real, &thread) && s.monitors_thread_ready {
                return Ok(());
            }
        }
        let (promise, resolver) = Promise::<Result<(), String>>::new();
        let cleanup = Cleanup::default();
        let (r, c) = (resolver.clone(), cleanup.clone());
        cleanup.timer(crate::rt::set_timeout(30000.0, move || {
            c.run();
            r.resolve(Err(
                "Timed out waiting for monitor thread to become ready.".into()
            ));
        }));
        let (r, c) = (resolver.clone(), cleanup.clone());
        let id = thread.events.on("message", move |data| {
            // `data?.type !== "ready"`
            if !data.get("type").strict_eq(&Js::from("ready")) {
                return;
            }
            c.run();
            r.resolve(Ok(()));
        });
        cleanup.listener(&thread.events, id);
        let (r, c) = (resolver.clone(), cleanup.clone());
        let id = thread.events.once("exit", move |info| {
            c.run();
            r.resolve(Err(format!(
                "Monitor thread exited before it was ready (code: {}, signal: {}).",
                info.get("code").to_js_string(),
                info.get("signal").to_js_string()
            )));
        });
        cleanup.listener(&thread.events, id);
        let (r, c) = (resolver, cleanup.clone());
        let id = thread.events.once("error", move |error| {
            c.run();
            r.resolve(Err(error.to_js_string()));
        });
        cleanup.listener(&thread.events, id);
        promise.wait().await
    }

    /// `scheduleMonitorInventoryRecovery(generation)`.
    pub fn schedule_monitor_inventory_recovery(&self, generation: u64) {
        if self.st().monitor_inventory_recovery_timer.is_some() {
            return;
        }
        let timer = self.set_timeout(0.0, move |app| {
            app.st().monitor_inventory_recovery_timer = None;
            {
                let s = app.st();
                if s.is_app_quitting
                    || !s.monitors_thread_ready
                    || s.active_capabilities_enrichment_promise.is_some()
                    || s.queued_refresh_promise.is_some()
                {
                    return;
                }
                if generation != s.monitor_refresh_generation {
                    return;
                }
            }
            app.spawn(|app| async move {
                let linked = app.has_enabled_linked_features();
                app.refresh_monitors(true, true, true, linked, true, None)
                    .await;
            });
        });
        self.st().monitor_inventory_recovery_timer = Some(timer);
    }

    /// `recoverMonitorThread(thread, error, { showDialog })`.
    pub fn recover_monitor_thread(
        &self,
        thread: Option<Rc<Thread>>,
        error: &str,
        show_dialog: bool,
    ) -> Promise<bool> {
        // An explicit stop (wake recovery, validation retry, timeout recovery)
        // has its own replacement/refresh path and must not race this fallback.
        let Some(thread) = thread else {
            return Promise::resolved(false);
        };
        {
            let s = self.st();
            if s.is_app_quitting || same_thread(&s.monitors_thread_stop_target, &thread) {
                return Promise::resolved(false);
            }
            if let Some(p) = &s.monitor_thread_recovery_promise {
                return p.clone();
            }
        }

        log::error!("{error}");
        let show = {
            let mut s = self.st();
            let show = show_dialog && !s.monitors_thread_failed;
            if show {
                s.monitors_thread_failed = true;
            }
            if let Some(timer) = s.monitors_thread_failed_reset_timer.take() {
                timer.clear();
            }
            show
        };
        if show {
            let detail = if error.is_empty() {
                "Unknown error"
            } else {
                error
            };
            self.platform.show_message_box(
                "Monitors thread failed",
                "The monitors thread failed with the following message:",
                detail,
            );
        }

        let app = self.rc();
        let promise = Promise::spawn(async move {
            let result: Result<bool, String> = async {
                let current = app.st().monitors_thread_real.clone();
                if same_thread(&current, &thread) {
                    app.stop_monitor_thread().wait().await?;
                }
                // Pace restarts so a repeatedly-failing worker cannot loop tightly.
                wait(1000.0).await;
                if app.st().is_app_quitting {
                    return Ok(false);
                }
                let replacement = app
                    .start_monitor_thread(true)
                    .or_else(|| app.st().monitors_thread_real.clone())
                    .ok_or("Monitor thread could not be restarted.")?;
                app.wait_for_monitor_thread_ready(Some(replacement)).await?;
                Ok(true)
            }
            .await;
            let recovered = result.unwrap_or_else(|e| {
                log::error!("Couldn't restart monitor thread. {e}");
                false
            });
            app.st().monitor_thread_recovery_promise = None;
            recovered
        });
        self.st().monitor_thread_recovery_promise = Some(promise.clone());
        promise
    }

    /// `stopMonitorThread()`.
    pub fn stop_monitor_thread(&self) -> Promise<Result<(), String>> {
        info!("Killing monitor thread");
        {
            let mut s = self.st();
            s.monitors_thread_ready = false;
            s.monitors_thread_starting = false;
            s.active_refresh = None;
        }
        self.set_is_refreshing(false, false);

        let Some(thread) = self.st().monitors_thread_real.clone() else {
            return Promise::resolved(Ok(()));
        };
        if thread.has_exited() {
            let mut s = self.st();
            if same_thread(&s.monitors_thread_real, &thread) {
                s.monitors_thread_real = None;
            }
            return Promise::resolved(Ok(()));
        }
        // Only reuse a pending stop if it targets this same thread. A newer
        // thread can be started while an older one is still exiting, and the
        // newer one still needs its own kill.
        {
            let s = self.st();
            if let Some(p) = &s.monitors_thread_stop_promise
                && same_thread(&s.monitors_thread_stop_target, &thread)
            {
                return p.clone();
            }
        }

        let (exited, resolver) = Promise::<Result<(), String>>::new();
        let cleanup = Cleanup::default();
        let me = Rc::downgrade(&self.rc());
        let weak_thread = Rc::downgrade(&thread);
        let handle_exit = {
            let (r, c) = (resolver.clone(), cleanup.clone());
            Rc::new(move || {
                c.run();
                if let (Some(app), Some(thread)) = (me.upgrade(), weak_thread.upgrade()) {
                    let mut s = app.st();
                    if same_thread(&s.monitors_thread_real, &thread) {
                        s.monitors_thread_real = None;
                    }
                }
                r.resolve(Ok(()));
            })
        };
        let h = handle_exit.clone();
        let id = thread.events.once("exit", move |_| h());
        cleanup.listener(&thread.events, id);
        let h = handle_exit.clone();
        let id = thread.events.once("close", move |_| h());
        cleanup.listener(&thread.events, id);

        if !thread.process.kill() {
            if thread.has_exited() {
                handle_exit();
            } else {
                cleanup.run();
                resolver.resolve(Err("Monitor thread could not be terminated.".into()));
            }
        }

        let app = self.rc();
        let stop = Promise::spawn_with_id(move |id| async move {
            let result = exited.wait().await;
            rt::tick().await;
            let mut s = app.st();
            if s.monitors_thread_stop_promise
                .as_ref()
                .is_some_and(|p| p.id() == id)
            {
                s.monitors_thread_stop_promise = None;
                s.monitors_thread_stop_target = None;
            }
            result
        });
        {
            let mut s = self.st();
            s.monitors_thread_stop_promise = Some(stop.clone());
            s.monitors_thread_stop_target = Some(thread);
        }
        stop
    }

    /// `getVCP(monitor, code)`: one VCP read, -1 after 3 s without a reply.
    pub async fn get_vcp(&self, monitor: &Js, code: &Js) -> Js {
        // Offset/cycle hotkeys need a real value; don't let a synchronous
        // capabilities request turn their three-second timeout into -1.
        self.wait_for_monitor_worker_idle().await;
        // Port: the JavaScript resolved -1 here but carried on and could send
        // a request for an undefined monitor. Stop instead.
        if !monitor.truthy() || !code.truthy() {
            return Js::Num(-1.0);
        }
        let vcp_parsed = Js::from(vcp_str(code)).parse_int();
        let hwid = match monitor {
            Js::Obj(_) => join_hwid(&monitor.get("hwid")).unwrap_or_default(),
            other => other.to_js_string(),
        };
        let vcp_name = tt_settings::js::number_to_string(vcp_parsed);
        let (promise, resolver) = Promise::<Js>::new();
        let r = resolver.clone();
        let timeout = crate::rt::set_timeout(3000.0, move || {
            r.resolve(Js::Num(-1.0)); // Timed out
        });
        let me = Rc::downgrade(&self.rc());
        let key = hwid.split('#').nth(2).map(str::to_owned);
        let feature_name = vcp_str(&Js::Num(vcp_parsed));
        self.monitors_thread_once(&format!("getVCP::{hwid}::{vcp_name}"), move |data| {
            timeout.clear();
            let value = data.get("value").at(0);
            // Write VCP values to monitor object
            if !value.is_nullish()
                && let (Some(app), Some(key)) = (me.upgrade(), &key)
            {
                let feature = app.monitors().get(key).get("features").get(&feature_name);
                if feature.is_array() {
                    feature.put("0", value.clone());
                }
            }
            resolver.resolve(value);
        });
        self.monitors_thread_send(obj([
            ("type", "getVCP".into()),
            ("code", Js::Num(vcp_parsed)),
            ("monitor", hwid.into()),
        ]));
        promise.wait().await
    }

    /// `doWMIBridgeTest`: whether WMI brightness works here, from a probe
    /// process that is killed after 2 s.
    pub async fn do_wmi_bridge_test(&self) -> bool {
        let (promise, resolver) = Promise::<bool>::new();
        let platform = self.platform.clone();
        let thread = Thread::start(|sink| platform.spawn_wmi_probe(sink));
        let me = Rc::downgrade(&self.rc());
        let weak_thread = Rc::downgrade(&thread);
        let r = resolver.clone();
        thread.events.on("message", move |data| {
            let kind = message_type(data);
            let kill = || {
                if let Some(t) = weak_thread.upgrade() {
                    t.process.kill();
                }
            };
            match kind.as_str() {
                "ready" => info!("WMI-BRIDGE TEST: READY"),
                "ok" => {
                    info!("WMI-BRIDGE TEST: OK");
                    if let Some(app) = me.upgrade() {
                        app.st().wmi_bridge_ok = true;
                    }
                    kill();
                    r.resolve(true);
                }
                "failed" => {
                    info!("WMI-BRIDGE TEST: FAILED");
                    kill();
                    r.resolve(false);
                }
                _ => {}
            }
        });
        // Close after timeout
        let t = thread.clone();
        crate::rt::set_timeout(2000.0, move || {
            if t.process.connected() {
                info!("WMI-BRIDGE TEST: Killing thread");
                t.process.kill();
            }
            resolver.resolve(false);
        });
        promise.wait().await
    }

    /// `getDDCBrightnessVCPs`: brightness VCP overrides by `hwid[1]`, from
    /// `monitor-rules.json` and the user's settings.
    pub fn get_ddc_brightness_vcps(&self) -> Js {
        let ids = Js::obj();
        ids.assign(&Js::from_json(
            self.opts
                .monitor_rules
                .get("ddcBrightnessCodes")
                .unwrap_or(&Value::Null),
        ));
        ids.assign(&self.settings().get("userDDCBrightnessVCPs"));
        for key in ids.keys() {
            let value = ids.get(&key).to_json().unwrap_or(Value::Null);
            match tt_core::util::parse_brightness_vcp(&value) {
                Some(code) => ids.put(&key, Js::Num(f64::from(code))),
                // Not a usable code, so no override
                None => ids.delete(&key),
            }
        }
        ids
    }

    /// `getLocalization`: load the language files, tell the windows, and give
    /// the worker the generic display name.
    pub fn get_localization(&self) {
        let file = tt_core::locale::language_file(
            &self.platform.locale(),
            self.settings().get("language").to_json().as_ref(),
        );
        let read = |name: &str| -> Option<Js> {
            let text =
                std::fs::read_to_string(self.opts.localization_dir.join(format!("{name}.json")))
                    .ok()?;
            serde_json::from_str::<Value>(&text)
                .ok()
                .map(|v| Js::from_json(&v))
        };
        let localization = self.st().localization.clone();
        localization.put("detected", file.clone());
        match read("en") {
            Some(default) => localization.put("default", default),
            None => log::error!("Couldn't read default langauge file!"),
        }
        let desired = read(&file).unwrap_or_else(|| {
            if self
                .opts
                .localization_dir
                .join(format!("{file}.json"))
                .exists()
            {
                log::error!("Couldn't read language file: {file}.json");
            }
            Js::obj()
        });
        localization.put("desired", desired);
        self.send_to_all_windows("localization-updated", &localization);

        if self.st().monitors_thread_ready {
            let name = self.translate("GENERIC_DISPLAY_SINGLE");
            self.monitors_thread_send(obj([
                ("type", "localization".into()),
                (
                    "localization",
                    obj([("GENERIC_DISPLAY_SINGLE", name.into())]),
                ),
            ]));
        }
    }

    /// `T.getString(key)`.
    pub fn translate(&self, key: &str) -> String {
        let localization = self.st().localization.clone();
        for source in ["desired", "default"] {
            let value = localization.get(source).get(key);
            // `!== undefined && !== ""` (strict: a 0 or false is a value)
            if !value.is_undefined() && !value.strict_eq(&Js::from("")) {
                return value.to_js_string();
            }
        }
        String::new()
    }
}

/// `monitor.hwid.join("#")`, or `None` when there is no hwid array.
pub fn join_hwid(hwid: &Js) -> Option<String> {
    hwid.is_array().then(|| {
        hwid.items()
            .iter()
            .map(|p| {
                if p.is_nullish() {
                    String::new()
                } else {
                    p.to_js_string()
                }
            })
            .collect::<Vec<_>>()
            .join("#")
    })
}
