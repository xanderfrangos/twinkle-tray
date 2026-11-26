//! Node's `EventEmitter`, for the worker's events and `monitorsEventEmitter`.

use crate::rt::Timeout;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use tt_jsval::Js;

type Listener = Rc<dyn Fn(&Js)>;

struct Entry {
    id: u64,
    event: String,
    once: bool,
    listener: Listener,
}

/// Listeners run synchronously, in the order they were added, on a snapshot
/// taken when the event is emitted (as Node does).
#[derive(Default)]
pub struct Emitter {
    next: Cell<u64>,
    entries: RefCell<Vec<Entry>>,
}

impl Emitter {
    fn add(&self, event: &str, once: bool, listener: impl Fn(&Js) + 'static) -> u64 {
        let id = self.next.get() + 1;
        self.next.set(id);
        self.entries.borrow_mut().push(Entry {
            id,
            event: event.to_owned(),
            once,
            listener: Rc::new(listener),
        });
        id
    }

    /// `emitter.on(event, listener)`. Returns an id for [`Emitter::remove`].
    pub fn on(&self, event: &str, listener: impl Fn(&Js) + 'static) -> u64 {
        self.add(event, false, listener)
    }

    /// `emitter.once(event, listener)`.
    pub fn once(&self, event: &str, listener: impl Fn(&Js) + 'static) -> u64 {
        self.add(event, true, listener)
    }

    /// `emitter.removeListener(...)`.
    pub fn remove(&self, id: u64) {
        self.entries.borrow_mut().retain(|e| e.id != id);
    }

    pub fn listener_count(&self, event: &str) -> usize {
        self.entries
            .borrow()
            .iter()
            .filter(|e| e.event == event)
            .count()
    }

    /// `emitter.emit(event, arg)`. Returns whether anything listened.
    pub fn emit(&self, event: &str, arg: &Js) -> bool {
        let snapshot: Vec<Listener> = {
            let mut entries = self.entries.borrow_mut();
            let listeners = entries
                .iter()
                .filter(|e| e.event == event)
                .map(|e| e.listener.clone())
                .collect();
            entries.retain(|e| !(e.once && e.event == event));
            listeners
        };
        for listener in &snapshot {
            listener(arg);
        }
        !snapshot.is_empty()
    }
}

/// Listeners and a timer removed together: the `cleanup` closures of
/// `electron.js`. Clones share the same set.
#[derive(Clone, Default)]
pub struct Cleanup(Rc<RefCell<CleanupInner>>);

#[derive(Default)]
struct CleanupInner {
    listeners: Vec<(Rc<Emitter>, u64)>,
    timer: Option<Timeout>,
}

impl Cleanup {
    /// Remember a listener to remove.
    pub fn listener(&self, emitter: &Rc<Emitter>, id: u64) {
        self.0.borrow_mut().listeners.push((emitter.clone(), id));
    }

    /// Remember a timer to clear.
    pub fn timer(&self, timer: Timeout) {
        self.0.borrow_mut().timer = Some(timer);
    }

    /// Remove the listeners and clear the timer.
    pub fn run(&self) {
        let inner = std::mem::take(&mut *self.0.borrow_mut());
        for (emitter, id) in inner.listeners {
            emitter.remove(id);
        }
        if let Some(timer) = inner.timer {
            timer.clear();
        }
    }
}
