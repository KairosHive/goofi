//! r8/M: where one load spends its time, for the load-time tools (`objhost loadtime`). Each phase
//! adds the time since the previous mark of this thread to its name. A mark costs one clock read;
//! nothing reads the list unless a tool asks for it.

use std::cell::RefCell;
use std::time::{Duration, Instant};

/// The time of the previous mark (none before [`start`]) and each phase's sum.
type Laps = (Option<Instant>, Vec<(&'static str, Duration)>);

thread_local! {
    static LAPS: RefCell<Laps> = const { RefCell::new((None, Vec::new())) };
}

/// Start the clock of this thread and forget what it measured before.
pub fn start() {
    LAPS.with(|l| *l.borrow_mut() = (Some(Instant::now()), Vec::new()));
}

/// Add the time since the previous mark to `phase`. Nothing happens before [`start`].
pub fn lap(phase: &'static str) {
    LAPS.with(|l| {
        let mut l = l.borrow_mut();
        let Some(then) = l.0 else { return };
        let now = Instant::now();
        match l.1.iter_mut().find(|(p, _)| *p == phase) {
            Some(entry) => entry.1 += now - then,
            None => l.1.push((phase, now - then)),
        }
        l.0 = Some(now);
    });
}

/// The phases in the order they were first marked, and stop the clock.
pub fn take() -> Vec<(&'static str, Duration)> {
    LAPS.with(|l| std::mem::take(&mut *l.borrow_mut()).1)
}
