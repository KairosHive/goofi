//! A node with writable statics of its own: data the loader must map writable, beside the
//! read-only data, on a machine of any page size.
use probe_sdk::Node;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

static CALLS: AtomicU32 = AtomicU32::new(2000);
static SEEN: Mutex<Vec<f32>> = Mutex::new(Vec::new());
static NAMES: [&str; 2] = ["calls", "seen"];

#[derive(Default)]
pub struct ProbeStatic;

impl Node for ProbeStatic {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let calls = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
        let mut seen = SEEN.lock().unwrap();
        seen.extend_from_slice(input);
        vec![calls as f32, seen.len() as f32, NAMES.iter().map(|n| n.len()).sum::<usize>() as f32]
    }
}
