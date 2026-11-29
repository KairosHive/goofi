//! A component made ready off the thread that will use it, and swapped in whole. The rule for
//! every engine and node: compilation and configuration — a shader's pipeline, a plugin's
//! instantiation, a device's opening — run on a thread of their own, the system keeps running
//! on what it has, and the owner takes the result at a safe point of its own choosing. Nothing
//! waits on a build; nothing is half-built where a tick can see it.
//!
//! Use [`prepare`] to start the work and keep the [`Ready`] it answers. The owner asks [`Ready::peek`]
//! (a `Clone` result it reads in place, a pipeline) or [`Ready::take`] (a result it moves in, a
//! node) at its next tick or settle; [`Ready::on_ready`] rings whatever that owner parks on, so
//! the swap costs no poll.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::sync::Mutex;

/// The outcome of one preparation, filled once; what the owner reads at its safe point.
pub struct Ready<T>(Arc<Cell<T>>);

impl<T> Clone for Ready<T> {
    fn clone(&self) -> Ready<T> {
        Ready(self.0.clone())
    }
}

struct Cell<T> {
    /// Raised once the outcome is in. An owner that asks every tick reads this and never takes
    /// the lock below while the work is still running on its thread.
    done: AtomicBool,
    /// `None` until the work is done, and again once the result is taken.
    outcome: Mutex<Option<Result<T, String>>>,
    /// What to wake once the outcome is in; each once, in the order they asked.
    wake: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl<T> Ready<T> {
    fn new() -> Ready<T> {
        Ready(Arc::new(Cell { done: AtomicBool::new(false), outcome: Mutex::new(None), wake: Mutex::new(Vec::new()) }))
    }

    /// A result that is in from the start: a build refused before it began.
    pub fn done(outcome: Result<T, String>) -> Ready<T> {
        let ready = Ready::new();
        ready.set(outcome);
        ready
    }

    fn set(&self, outcome: Result<T, String>) {
        *self.0.outcome.lock() = Some(outcome);
        self.0.done.store(true, Ordering::Release);
        for wake in std::mem::take(&mut *self.0.wake.lock()) {
            wake();
        }
    }

    /// Whether the work is done, whichever way.
    pub fn is_ready(&self) -> bool {
        self.0.done.load(Ordering::Acquire)
    }

    /// Ring `wake` once the outcome is in — at once if it already is.
    pub fn on_ready(&self, wake: impl FnOnce() + Send + 'static) {
        let mut wakes = self.0.wake.lock();
        if self.is_ready() {
            drop(wakes);
            wake();
        } else {
            wakes.push(Box::new(wake));
        }
    }

    /// Block until the outcome is in: what a shutdown does, so the work does not outlive its owner.
    pub fn wait(&self) {
        let (done, waited) = std::sync::mpsc::channel();
        self.on_ready(move || {
            let _ = done.send(());
        });
        let _ = waited.recv();
    }

    /// The outcome, moved out once: `None` while pending, and again once taken.
    pub fn take(&self) -> Option<Result<T, String>> {
        if !self.is_ready() {
            return None;
        }
        self.0.outcome.lock().take()
    }
}

impl<T: Clone> Ready<T> {
    /// The outcome, read in place: `None` while pending.
    pub fn peek(&self) -> Option<Result<T, String>> {
        if !self.is_ready() {
            return None;
        }
        self.0.outcome.lock().clone()
    }

    /// The error, if the work failed.
    pub fn error(&self) -> Option<String> {
        if !self.is_ready() {
            return None;
        }
        self.0.outcome.lock().as_ref()?.as_ref().err().cloned()
    }
}

/// Run `work` on a thread named `name` and answer the [`Ready`] it fills. A thread that could not
/// start, and a work that panicked, are works that failed, which the owner reads like any other
/// refusal: nothing is left pending for ever.
pub fn prepare<T: Send + 'static>(name: impl Into<String>, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Ready<T> {
    let ready = Ready::new();
    let filled = ready.clone();
    let name = name.into();
    let spawned = crate::worker::spawn(name.clone(), move || {
        let outcome = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
            Ok(outcome) => outcome,
            Err(payload) => Err(format!("panicked: {}", panic_text(&*payload, "a payload that is not text"))),
        };
        filled.set(outcome);
    });
    if let Err(e) = spawned {
        ready.set(Err(format!("{name}: no thread to prepare on: {e}")));
    }
    ready
}

/// What a caught panic said: the `&str` or `String` it carried, else `unsaid`.
pub fn panic_text(payload: &(dyn std::any::Any + Send), unsaid: &str) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| unsaid.to_string())
}
