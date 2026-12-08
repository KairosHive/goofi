//! The test node of the object-loader probe: safe Rust against the probe's SDK. The first input
//! value selects what one call does.
use probe_sdk::Node;
use std::collections::HashMap;

/// A table the compiler computes: read-only data of the node's own, with no relocation.
static SQUARES: [u32; 4096] = squares();

const fn squares() -> [u32; 4096] {
    let mut table = [0; 4096];
    let mut i = 0;
    while i < 4096 {
        table[i] = (i * i) as u32;
        i += 1;
    }
    table
}

/// Data with relocations: pointers to strings.
static NAMES: [&str; 3] = ["sine", "square", "saw"];

#[derive(Default)]
pub struct Probe {
    calls: u32,
    seen: HashMap<u32, String>,
}

impl Node for Probe {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        self.calls += 1;
        match input.first().copied().unwrap_or(0.0) as u32 {
            // Arithmetic, the C math library, a generic, a function and a static of the runtime.
            0 => {
                let mut x = input.to_vec();
                probe_sdk::scale(&mut x, 2.0f32);
                let sines: f32 = x.iter().map(|v| v.sin() + v.powf(1.5).floor()).sum();
                vec![self.calls as f32, sines, probe_sdk::rms(&x), probe_sdk::TABLE[3]]
            }
            // A panic: the SDK's glue in this object catches it and the next call still works.
            1 => panic!("boom at call {}", self.calls),
            // A thread of std.
            2 => {
                let calls = self.calls;
                let sum = std::thread::spawn(move || (1..=1000u64).sum::<u64>() + calls as u64).join().unwrap();
                vec![sum as f32]
            }
            // The heap, a HashMap (its hasher keys are a thread-local of std), formatting, statics.
            3 => {
                self.seen.insert(self.calls, format!("{}-{:.3}", NAMES[self.calls as usize % 3], 2.0f64.sqrt()));
                let mut keys: Vec<u32> = self.seen.keys().copied().collect();
                keys.sort_unstable();
                let text: usize = self.seen.values().map(String::len).sum();
                vec![keys.len() as f32, text as f32, SQUARES[1000] as f32]
            }
            _ => Vec::new(),
        }
    }
}
