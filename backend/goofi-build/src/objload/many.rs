//! The same work on each of many inputs, on more than one thread when the work is long enough
//! to pay for the threads. The answers come back in the order of the inputs, so nothing a load
//! says or writes depends on which thread did which input.

use std::sync::atomic::{AtomicUsize, Ordering};

/// The threads for `n` inputs whose work is `weight` in all, where one thread pays for itself
/// with `grain` of it: 1 for a small load, at most the processors of the machine.
pub(crate) fn threads(n: usize, weight: usize, grain: usize) -> usize {
    static PROCESSORS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let processors = *PROCESSORS.get_or_init(|| std::thread::available_parallelism().map_or(1, |p| p.get()));
    processors.min(8).min(n).min(weight / grain.max(1)).max(1)
}

/// `f` of each number below `n`, in order.
pub(crate) fn each<T: Send>(n: usize, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    if threads <= 1 || n <= 1 {
        return (0..n).map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n {
                return done;
            }
            done.push((i, f(i)));
        }
    };
    let mut all: Vec<(usize, T)> = goofi_supervisor::worker::scope(|scope| {
        let others: Vec<_> = (1..threads).map(|_| scope.spawn(work)).collect();
        let mut all = work();
        for other in others {
            match other.join() {
                Ok(done) => all.extend(done),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        all
    });
    all.sort_unstable_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, t)| t).collect()
}
