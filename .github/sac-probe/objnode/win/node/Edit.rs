//! The node of the reload and memo cases: its answer names its build. Build B is the same file
//! after an edit (`--cfg edit_b`).
use probe_sdk::Node;

#[derive(Default)]
pub struct Edit {
    calls: u32,
}

#[cfg(not(edit_b))]
const MARK: &str = "PARITY_MARK_A";
#[cfg(edit_b)]
const MARK: &str = "PARITY_MARK_B";

impl Node for Edit {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        self.calls += 1;
        // The text stays in the object as it is written: the memo's fixture changes it there.
        let mark = std::hint::black_box(MARK);
        vec![input.first().copied().unwrap_or(0.0) + 1.0, mark.as_bytes()[mark.len() - 1] as f32, self.calls as f32]
    }
}
