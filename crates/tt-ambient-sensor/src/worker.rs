//! The thread every Sensor API call runs on.
//!
//! The Sensor API needs COM, and the app's core thread may not have joined
//! an apartment (or may be in one this crate shouldn't change). So one
//! worker thread, started on first use and kept for the life of the
//! process, joins the multithreaded apartment and runs each call in turn.
//! A caller waits at most [`TIMEOUT`]. If the worker is still busy with a
//! call that timed out, later calls fail at once instead of queueing up
//! behind it, so a hung sensor service costs the caller one timeout, not one
//! per poll.

use crate::TIMEOUT;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::thread;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

/// A call for the worker. It gets whether the thread joined its apartment
/// (the C++'s `ComInit` error otherwise).
type Job = Box<dyn FnOnce(&Result<(), String>) + Send>;

/// The worker's queue, made by the first call. Held for the whole of a
/// call, so calls from different threads take turns.
static WORKER: Mutex<Option<mpsc::Sender<Job>>> = Mutex::new(None);

/// Whether the worker has a call that hasn't finished. Set when a call is
/// handed over, cleared by the worker just before it sends the answer.
static BUSY: AtomicBool = AtomicBool::new(false);

const STOPPED: &str = "The light sensor thread stopped";

/// Runs `call` on the worker thread and returns its answer, or `Err` when it
/// takes longer than [`TIMEOUT`], when the worker is still busy with an
/// earlier call that did, or when `call` panics.
pub(crate) fn run<T: Send + 'static>(
    call: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
    if BUSY.load(Ordering::Acquire) {
        return Err("The light sensor is still answering an earlier call".to_owned());
    }

    let (answer_tx, answer_rx) = mpsc::sync_channel(1);
    let mut job: Job = Box::new(move |apartment| {
        let answer = match apartment {
            Ok(()) => catch_unwind(AssertUnwindSafe(call))
                .unwrap_or_else(|_| Err("The light sensor call panicked".to_owned())),
            Err(e) => Err(e.clone()),
        };
        BUSY.store(false, Ordering::Release);
        // The caller may have stopped waiting.
        let _ = answer_tx.send(answer);
    });

    // A worker whose thread has gone (it never should: calls can't panic
    // out of the job) is replaced once.
    for _ in 0..2 {
        let jobs = match worker.take() {
            Some(jobs) => jobs,
            None => start()?,
        };
        BUSY.store(true, Ordering::Release);
        match jobs.send(job) {
            Ok(()) => {
                *worker = Some(jobs);
                return match answer_rx.recv_timeout(TIMEOUT) {
                    Ok(answer) => answer,
                    Err(RecvTimeoutError::Timeout) => Err(format!(
                        "The light sensor didn't answer within {} ms",
                        TIMEOUT.as_millis()
                    )),
                    Err(RecvTimeoutError::Disconnected) => {
                        BUSY.store(false, Ordering::Release);
                        *worker = None;
                        Err(STOPPED.to_owned())
                    }
                };
            }
            Err(mpsc::SendError(unsent)) => {
                BUSY.store(false, Ordering::Release);
                job = unsent;
            }
        }
    }
    Err(STOPPED.to_owned())
}

/// Starts the worker thread, which joins the multithreaded apartment and
/// then runs jobs until the process ends.
fn start() -> Result<mpsc::Sender<Job>, String> {
    let (jobs, queue) = mpsc::channel::<Job>();
    thread::Builder::new()
        .name("tt-ambient-sensor".to_owned())
        .spawn(move || {
            // SAFETY: this thread joins the multithreaded apartment once and
            // stays in it until it ends (with the process), so there's no
            // CoUninitialize to pair.
            let apartment = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
                .ok()
                .map_err(|e| {
                    format!(
                        "CoInitializeEx failed with HRESULT 0x{:08X}",
                        e.code().0 as u32
                    )
                });
            for job in queue {
                job(&apartment);
            }
        })
        .map_err(|e| format!("Couldn't start the light sensor thread: {e}"))?;
    Ok(jobs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// One test, since the worker is shared and a call that times out
    /// leaves it busy for the others.
    #[test]
    fn calls_answer_time_out_and_refuse_while_busy() {
        // The real calls answer, with or without a sensor on this PC.
        assert!(crate::get_ambient_light_sensors().is_ok());
        assert!(crate::get_lux_value().is_ok());

        assert_eq!(run(|| Ok(42)), Ok(42));
        assert_eq!(run::<()>(|| Err("no".to_owned())), Err("no".to_owned()));
        assert_eq!(
            run::<()>(|| panic!("in the call")),
            Err("The light sensor call panicked".to_owned())
        );
        // A panic doesn't stop the worker.
        assert_eq!(run(|| Ok("still here")), Ok("still here"));

        // Calls run in the multithreaded apartment.
        let apartment = run(|| {
            use windows::Win32::System::Com::{
                APTTYPE, APTTYPE_MTA, APTTYPEQUALIFIER, CoGetApartmentType,
            };
            let mut kind = APTTYPE::default();
            let mut qualifier = APTTYPEQUALIFIER::default();
            // SAFETY: both out pointers are to live locals.
            unsafe { CoGetApartmentType(&mut kind, &mut qualifier) }.map_err(|e| e.to_string())?;
            Ok(kind == APTTYPE_MTA)
        });
        assert_eq!(apartment, Ok(true));

        // A call that takes too long times out...
        let start = Instant::now();
        let slow = run(|| {
            thread::sleep(TIMEOUT + Duration::from_millis(500));
            Ok(())
        });
        assert_eq!(
            slow,
            Err(format!(
                "The light sensor didn't answer within {} ms",
                TIMEOUT.as_millis()
            ))
        );
        assert!(start.elapsed() >= TIMEOUT);
        assert!(start.elapsed() < TIMEOUT + Duration::from_millis(400));

        // ...and while it's still running, calls fail at once.
        let start = Instant::now();
        assert_eq!(
            run(|| Ok(1)),
            Err("The light sensor is still answering an earlier call".to_owned())
        );
        assert!(start.elapsed() < Duration::from_millis(100));

        // Once it finishes, calls answer again.
        thread::sleep(Duration::from_millis(800));
        assert_eq!(run(|| Ok(2)), Ok(2));

        // From several threads at once, each gets its own answer.
        let threads: Vec<_> = (0..4)
            .map(|n| thread::spawn(move || run(move || Ok(n * 10))))
            .collect();
        let answers: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(answers, [Ok(0), Ok(10), Ok(20), Ok(30)]);
    }
}
