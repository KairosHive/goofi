//! A node with thread-locals of its own in the three forms std makes: a `const` one, a lazy
//! one, and one with a destructor. The first input value selects what one call does.
use probe_sdk::Node;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, Ordering};

thread_local! {
    static COUNT: Cell<u32> = const { Cell::new(1000) };
    static NAME: RefCell<String> = RefCell::new(String::from("tls"));
    static GUARD: Guard = const { Guard(7) };
}

/// The sum of the destructors that ran: each thread that touched `GUARD` adds 7 at its exit.
static DROPS: AtomicU32 = AtomicU32::new(0);

struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        DROPS.fetch_add(self.0, Ordering::SeqCst);
    }
}

fn touch() -> [f32; 2] {
    COUNT.with(|c| c.set(c.get() + 1));
    NAME.with(|n| n.borrow_mut().push('!'));
    GUARD.with(|g| assert_eq!(g.0, 7));
    [COUNT.with(Cell::get) as f32, NAME.with(|n| n.borrow().len()) as f32]
}

#[derive(Default)]
pub struct ProbeTlsNative;

impl Node for ProbeTlsNative {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        match input.first().copied().unwrap_or(0.0) as u32 {
            // This thread's values, counted on.
            0 => touch().to_vec(),
            // A new thread starts from the initial values; its destructor runs at its exit.
            1 => {
                let seen = std::thread::spawn(touch).join().unwrap();
                vec![seen[0], seen[1], DROPS.load(Ordering::SeqCst) as f32]
            }
            _ => vec![COUNT.with(Cell::get) as f32, DROPS.load(Ordering::SeqCst) as f32],
        }
    }
}
