//! A probe node with ONE local pure-Rust dependency, `zdep` (../zdep): compiled on the user's
//! machine to an rlib with no linker, its objects linked in memory with the node's. The first
//! input value picks a test:
//!   0: zdep's unsafe sum and its sqrt; 1: a panic in zdep's own code;
//!   2: zdep's thread-local on a new thread; 3: a panic in the node unwinding through zdep's
//!   frame, then zdep's statics (every call of every instance counts there).
use probe_sdk::Node;

#[derive(Default)]
pub struct Local {
    calls: u32,
}

impl Node for Local {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        self.calls += 1;
        match input.first().copied().unwrap_or(0.0) as u32 {
            0 => vec![zdep::raw_sum(input), zdep::checked_sqrt(16.0)],
            1 => vec![zdep::checked_sqrt(-input[0])],
            2 => vec![zdep::count_on_new_thread() as f32],
            _ => {
                let odd = self.calls % 2 == 1;
                let caught = std::panic::catch_unwind(|| zdep::through(&|| if odd { panic!("node panic through zdep") } else { 2.0 }));
                let (all, mine) = zdep::count();
                vec![caught.unwrap_or(-1.0), zdep::drops() as f32, all as f32, mine as f32, zdep::log(self.calls) as f32]
            }
        }
    }
}
