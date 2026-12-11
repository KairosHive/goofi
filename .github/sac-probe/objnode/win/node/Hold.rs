//! r14/A: a node for the holds of the runtime library. Its thread-local values have destructors
//! that count into the SDK's counters, which outlive the image:
//! - counter 0: a destructor ran on the thread that owns its value; counter 1: on another one;
//! - counter 2: the destructor of a value made inside another destructor of this image;
//! - counter 3: what a thread of the image says after the host let it go (42: its code and its
//!   data are still mapped); counter 5: the host lets the thread go.
//! The first input value selects what one call does.
use probe_sdk::{tally, Node};
use std::cell::{Cell, RefCell};
use std::thread::ThreadId;

/// A value that knows its thread.
struct Owned {
    owner: ThreadId,
    /// Touch `LATE` in the destructor: a value of this image made inside a destructor.
    late: bool,
}

impl Drop for Owned {
    fn drop(&mut self) {
        tally::add(if std::thread::current().id() == self.owner { 0 } else { 1 }, 1);
        if self.late {
            LATE.with(|l| l.0.set(l.0.get() + 1));
        }
    }
}

struct Late(Cell<u32>, ThreadId);

impl Drop for Late {
    fn drop(&mut self) {
        tally::add(if std::thread::current().id() == self.1 { 2 } else { 1 }, 1);
    }
}

thread_local! {
    static OWNED: RefCell<Option<Owned>> = const { RefCell::new(None) };
    static LATE: Late = Late(Cell::new(0), std::thread::current().id());
}

/// Data of the image that the thread reads after the host let it go.
static ANSWER: [u64; 3] = [40, 1, 1];

fn own(late: bool) {
    OWNED.with(|o| *o.borrow_mut() = Some(Owned { owner: std::thread::current().id(), late }));
}

#[derive(Default)]
pub struct Hold;

impl Node for Hold {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        match input.first().copied().unwrap_or(0.0) as u32 {
            // A value of this thread, with a destructor; with input [0, 1] its destructor makes
            // a value of `LATE`.
            0 => {
                own(input.get(1).is_some_and(|l| *l == 1.0));
                vec![tally::get(0) as f32, tally::get(1) as f32, tally::get(2) as f32]
            }
            // A thread that outlives the call: it waits for the host, then owns a value and
            // answers from the image's code and data.
            1 => {
                std::thread::spawn(|| {
                    while tally::get(5) == 0 {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    own(true);
                    tally::add(3, ANSWER.iter().sum());
                });
                vec![]
            }
            _ => vec![tally::get(0) as f32, tally::get(1) as f32, tally::get(2) as f32, tally::get(3) as f32],
        }
    }
}
