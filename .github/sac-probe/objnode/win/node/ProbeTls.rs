//! A node with a `thread_local!` of its own: the case the Windows loader does not link yet.
//! With `--cfg probetls_drop` a second one has a destructor, and the node starts no thread: the
//! fixture of the pin rule (the destructor runs at the exit of a thread, in the node's code).
use probe_sdk::Node;
use std::cell::Cell;

thread_local! {
    static COUNT: Cell<u32> = const { Cell::new(1000) };
}

#[cfg(probetls_drop)]
static DROPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(probetls_drop)]
struct Guard;

#[cfg(probetls_drop)]
impl Drop for Guard {
    fn drop(&mut self) {
        DROPS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(probetls_drop)]
thread_local! {
    static GUARD: Guard = const { Guard };
}

#[derive(Default)]
pub struct ProbeTls;

impl Node for ProbeTls {
    fn process(&mut self, _input: &[f32]) -> Vec<f32> {
        #[cfg(probetls_drop)]
        GUARD.with(|_| ());
        COUNT.with(|c| c.set(c.get() + 1));
        vec![COUNT.with(Cell::get) as f32]
    }
}
