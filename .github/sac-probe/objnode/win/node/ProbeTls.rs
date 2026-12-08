//! A node with a `thread_local!` of its own: the case the Windows loader does not link yet.
use probe_sdk::Node;
use std::cell::Cell;

thread_local! {
    static COUNT: Cell<u32> = const { Cell::new(1000) };
}

#[derive(Default)]
pub struct ProbeTls;

impl Node for ProbeTls {
    fn process(&mut self, _input: &[f32]) -> Vec<f32> {
        COUNT.with(|c| c.set(c.get() + 1));
        vec![COUNT.with(Cell::get) as f32]
    }
}
