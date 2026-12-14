//! r15/L: edges of the holds of the runtime library. The first input value selects:
//! - 0: thread starts that the system refuses (a stack of 4 EiB, more than the address space of
//!   any system), as many as the second input value (at least one): each start took its hold
//!   before std asked the system, and no thread comes to take it over;
//! - 1: a value of a `thread_local!` whose destructor panics, made on the calling thread;
//! - 2: a thread that runs until the host lets it go (SDK counter 5), then answers 42 into
//!   counter 3; then one start that the system refuses.
//!
//! The answer: the starts that the system refused, then (2) 1 for the thread that started.
use probe_sdk::{tally, Node};
use std::cell::RefCell;

struct Panics;

impl Drop for Panics {
    fn drop(&mut self) {
        panic!("a destructor of the node panics");
    }
}

thread_local! {
    static PANICS: RefCell<Option<Panics>> = const { RefCell::new(None) };
}

/// One start that the system refuses: 1 when it was refused.
fn refused() -> u32 {
    std::thread::Builder::new().stack_size(1 << 62).spawn(|| 7u32).is_err() as u32
}

#[derive(Default)]
pub struct Edge;

impl Node for Edge {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        match input.first().copied().unwrap_or(0.0) as u32 {
            0 => vec![(0..input.get(1).map_or(1, |n| (*n as u32).max(1))).map(|_| refused()).sum::<u32>() as f32],
            2 => {
                // Detached: the host waits for its answer.
                std::thread::spawn(|| {
                    while tally::get(5) == 0 {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    tally::add(3, 42);
                });
                vec![refused() as f32, 1.0]
            }
            _ => {
                PANICS.with(|p| *p.borrow_mut() = Some(Panics));
                vec![1.0]
            }
        }
    }
}
