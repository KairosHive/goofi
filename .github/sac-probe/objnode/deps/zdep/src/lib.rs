//! zdep: a dependency of a probe node that is NOT in the runtime library. It is compiled on the
//! user's machine to an rlib (no linker), and its objects are linked in memory with the node's.
//! Each item tests one thing that must hold across the crate boundary.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// A writable static of the dependency: every call of every instance counts here.
static CALLS: AtomicU64 = AtomicU64::new(0);

/// A static with a lock and a heap value behind it.
static LOG: Mutex<Vec<u32>> = Mutex::new(Vec::new());

thread_local! {
    /// A thread-local of the dependency (not of the node): each thread counts on its own.
    static MINE: Cell<u32> = const { Cell::new(0) };
}

/// Count one call in the static and in this thread's counter; answer both.
#[inline(never)]
pub fn count() -> (u64, u32) {
    let all = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    let mine = MINE.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    (all, mine)
}

/// The same counter read on a new thread: it starts from zero there.
#[inline(never)]
pub fn count_on_new_thread() -> u32 {
    std::thread::spawn(|| count().1).join().unwrap_or(0)
}

/// Push to the locked static, answer its length.
#[inline(never)]
pub fn log(value: u32) -> usize {
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    log.push(value);
    log.len()
}

/// A panic raised in the dependency's own code (not generic, not inlined): its frames are in
/// the dependency's objects.
#[inline(never)]
pub fn checked_sqrt(x: f32) -> f32 {
    if x < 0.0 {
        panic!("zdep: negative input {x}");
    }
    x.sqrt()
}

/// Call `f` from the dependency's own frame: a panic in `f` (the node's code) unwinds through it.
#[inline(never)]
pub fn through(f: &dyn Fn() -> f32) -> f32 {
    let guard = Noisy;
    let v = f();
    drop(guard);
    v + 1.0
}

/// A value whose drop runs during an unwind through `through`.
struct Noisy;
impl Drop for Noisy {
    fn drop(&mut self) {
        DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

static DROPS: AtomicU64 = AtomicU64::new(0);

/// How many `Noisy` guards have dropped (one for each `through`, unwinding or not).
pub fn drops() -> u64 {
    DROPS.load(Ordering::Relaxed)
}

/// Unsafe code in the dependency, allowed there and refused in a node file: a sum through raw
/// pointers.
#[inline(never)]
pub fn raw_sum(x: &[f32]) -> f32 {
    let mut s = 0.0;
    let p = x.as_ptr();
    for i in 0..x.len() {
        // SAFETY: i < x.len().
        s += unsafe { *p.add(i) };
    }
    s
}
