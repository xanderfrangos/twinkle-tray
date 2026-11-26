//! JavaScript's timers and promises on a single-threaded tokio runtime.
//!
//! `electron.js` depends on how JavaScript runs async code: calling an async
//! function runs it at once, up to its first real wait. A held write that is
//! flushed at the end of a refresh therefore reaches the worker before the
//! refresh returns, and before anything its caller sends next. A plain
//! `spawn_local` would run it later and could send an old value after a new
//! one. [`spawn`] and [`Promise::spawn`] run the future immediately, up to
//! its first pending await, and only then hand it to the runtime.
//!
//! Everything here must run inside a `tokio::task::LocalSet`.

use futures::FutureExt;
use futures::channel::oneshot;
use futures::future::{LocalBoxFuture, Shared};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::task::JoinHandle;

thread_local! {
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
}

/// A process-wide unique number, for promise and timer identity.
pub fn next_id() -> u64 {
    NEXT_ID.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

/// A JavaScript timer delay: below 1 ms, above the 32-bit limit, or not a
/// number becomes 1 ms, as in Node.
pub fn delay(ms: f64) -> Duration {
    if (1.0..=2_147_483_647.0).contains(&ms) {
        // Truncated like Node's timers
        Duration::from_millis(ms.trunc() as u64)
    } else {
        Duration::from_millis(1)
    }
}

/// `await Utils.wait(ms)`.
pub async fn wait(ms: f64) {
    tokio::time::sleep(delay(ms)).await;
}

/// Give way once, so the code that started this task runs on first: where
/// JavaScript runs a `.then` or `.finally` callback after the current code,
/// even when the promise has already settled.
pub async fn tick() {
    tokio::task::yield_now().await;
}

/// Run `fut` now, up to its first pending await, then let the runtime carry
/// on with it: JavaScript's call of an async function whose promise is not
/// awaited.
pub fn spawn(fut: impl Future<Output = ()> + 'static) {
    let mut fut: Pin<Box<dyn Future<Output = ()>>> = Box::pin(fut);
    let waker = futures::task::noop_waker();
    let mut cx = Context::from_waker(&waker);
    if fut.as_mut().poll(&mut cx).is_pending() {
        // The runtime polls a new task once, so every leaf future registers
        // the real waker then; nothing woken in between is lost.
        tokio::task::spawn_local(fut);
    }
}

/// A `setTimeout` handle. Dropping it does not cancel the timer; [`clear`]
/// does (`clearTimeout`).
///
/// [`clear`]: Timeout::clear
pub struct Timeout {
    id: u64,
    handle: JoinHandle<()>,
    fired: Rc<Cell<bool>>,
}

impl Timeout {
    pub fn clear(&self) {
        self.handle.abort();
    }

    /// Has the callback run (or started running)?
    pub fn fired(&self) -> bool {
        self.fired.get()
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

impl std::fmt::Debug for Timeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Timeout({})", self.id)
    }
}

/// `setTimeout(f, ms)`.
pub fn set_timeout(ms: f64, f: impl FnOnce() + 'static) -> Timeout {
    let fired = Rc::new(Cell::new(false));
    let flag = fired.clone();
    let handle = tokio::task::spawn_local(async move {
        tokio::time::sleep(delay(ms)).await;
        flag.set(true);
        f();
    });
    Timeout {
        id: next_id(),
        handle,
        fired,
    }
}

/// `setInterval(f, ms)`. The first call is `ms` from now.
pub fn set_interval(ms: f64, f: impl Fn() + 'static) -> Timeout {
    let period = delay(ms);
    let handle = tokio::task::spawn_local(async move {
        loop {
            tokio::time::sleep(period).await;
            f();
        }
    });
    Timeout {
        id: next_id(),
        handle,
        fired: Rc::new(Cell::new(false)),
    }
}

/// A shared, already running computation with an identity: JavaScript's
/// promise stored in a variable, awaited by several callers and compared
/// with `===`.
pub struct Promise<T: Clone + 'static> {
    id: u64,
    fut: Shared<LocalBoxFuture<'static, T>>,
}

impl<T: Clone + 'static> Clone for Promise<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            fut: self.fut.clone(),
        }
    }
}

impl<T: Clone + 'static> std::fmt::Debug for Promise<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Promise({})", self.id)
    }
}

impl<T: Clone + 'static> Promise<T> {
    /// Start `fut` now (see [`spawn`]) and share its result.
    pub fn spawn(fut: impl Future<Output = T> + 'static) -> Self {
        Self::spawn_with_id(|_| fut)
    }

    /// Like [`Promise::spawn`], for a body that needs its own promise's
    /// identity (`if (activeX === thisPromise)` in a `finally`).
    pub fn spawn_with_id<F: Future<Output = T> + 'static>(make: impl FnOnce(u64) -> F) -> Self {
        let id = next_id();
        let (tx, rx) = oneshot::channel();
        let body = make(id);
        spawn(async move {
            let _ = tx.send(body.await);
        });
        Self {
            id,
            fut: settle(rx).boxed_local().shared(),
        }
    }

    /// `Promise.resolve(value)`.
    pub fn resolved(value: T) -> Self {
        Self {
            id: next_id(),
            fut: futures::future::ready(value).boxed_local().shared(),
        }
    }

    /// A promise settled by a [`Resolver`]: `new Promise(resolve => ...)`.
    pub fn new() -> (Self, Resolver<T>) {
        let (tx, rx) = oneshot::channel();
        (
            Self {
                id: next_id(),
                fut: settle(rx).boxed_local().shared(),
            },
            Resolver(Rc::new(RefCell::new(Some(tx)))),
        )
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// `a === b`.
    pub fn same(&self, other: &Self) -> bool {
        self.id == other.id
    }

    /// `await promise`.
    pub async fn wait(&self) -> T {
        self.fut.clone().await
    }

    /// The result, if it has settled. Polls once: `Shared::peek` alone only
    /// sees a result some caller has already awaited, so a promise that
    /// settled with nobody waiting on it looked pending.
    pub fn peek(&self) -> Option<T> {
        self.fut.clone().now_or_never()
    }
}

/// A promise whose resolver was dropped never settles, as in JavaScript.
async fn settle<T>(rx: oneshot::Receiver<T>) -> T {
    match rx.await {
        Ok(value) => value,
        Err(_) => futures::future::pending().await,
    }
}

/// The `resolve` of `new Promise(resolve => ...)`. Only the first call counts.
pub struct Resolver<T>(Rc<RefCell<Option<oneshot::Sender<T>>>>);

impl<T> Clone for Resolver<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Resolver<T> {
    pub fn resolve(&self, value: T) -> bool {
        match self.0.borrow_mut().take() {
            Some(tx) => {
                let _ = tx.send(value);
                true
            }
            None => false,
        }
    }

    pub fn is_settled(&self) -> bool {
        self.0.borrow().is_none()
    }
}

/// Wait for either of two futures, preferring the first when both are
/// ready. A small `Promise.race`.
pub async fn race<A, B, T>(a: A, b: B) -> T
where
    A: Future<Output = T>,
    B: Future<Output = T>,
{
    let mut a = std::pin::pin!(a);
    let mut b = std::pin::pin!(b);
    std::future::poll_fn(move |cx| {
        if let Poll::Ready(v) = a.as_mut().poll(cx) {
            return Poll::Ready(v);
        }
        b.as_mut().poll(cx)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn local<F: Future<Output = ()>>(f: F) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&rt, f);
    }

    #[test]
    fn spawn_runs_the_synchronous_part_at_once() {
        local(async {
            let log = Rc::new(RefCell::new(Vec::new()));
            let l = log.clone();
            spawn(async move {
                l.borrow_mut().push("start");
                wait(10.0).await;
                l.borrow_mut().push("after wait");
            });
            log.borrow_mut().push("caller");
            assert_eq!(*log.borrow(), ["start", "caller"]);
            wait(20.0).await;
            assert_eq!(*log.borrow(), ["start", "caller", "after wait"]);
        });
    }

    #[test]
    fn promises_are_shared_and_have_identity() {
        local(async {
            let p = Promise::spawn(async {
                wait(5.0).await;
                7
            });
            let q = p.clone();
            assert!(p.same(&q));
            assert_eq!(p.wait().await, 7);
            assert_eq!(q.wait().await, 7);
            assert!(!p.same(&Promise::resolved(7)));
        });
    }

    #[test]
    fn cleared_timeouts_do_not_fire() {
        local(async {
            let hits = Rc::new(Cell::new(0));
            let h = hits.clone();
            let t = set_timeout(100.0, move || h.set(h.get() + 1));
            let h = hits.clone();
            let _u = set_timeout(100.0, move || h.set(h.get() + 10));
            t.clear();
            wait(150.0).await;
            assert_eq!(hits.get(), 10);
        });
    }

    #[test]
    fn peek_sees_a_result_nobody_awaited() {
        local(async {
            let p = Promise::spawn(async {
                wait(5.0).await;
                3
            });
            assert_eq!(p.peek(), None);
            wait(10.0).await;
            assert_eq!(p.peek(), Some(3));
            assert_eq!(Promise::resolved(4).peek(), Some(4));
        });
    }

    #[test]
    fn resolvers_settle_once() {
        local(async {
            let (p, r) = Promise::<i32>::new();
            assert!(r.resolve(1));
            assert!(!r.resolve(2));
            assert_eq!(p.wait().await, 1);
        });
    }
}
