//! A probe node that uses crates outside the runtime library: zdep (the bundle's own helper
//! crate), smallvec (generics and unsafe), fastrand (a thread-local generator, statics), rtrb (a
//! lock-free ring shared with a thread) and std collections. The first input value picks a test:
//!   0: numbers from each crate; 1: a panic in zdep's own code; 2: a thread and the ring;
//!   3: a panic in the node unwinding through zdep's frame, then zdep's counters.
use probe_sdk::Node;
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub struct Deps {
    calls: u32,
}

impl Node for Deps {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        self.calls += 1;
        match input.first().copied().unwrap_or(0.0) as u32 {
            0 => numbers(input),
            1 => vec![zdep::checked_sqrt(-input[0])],
            2 => ring(),
            _ => unwind_through(self.calls),
        }
    }
}

fn numbers(input: &[f32]) -> Vec<f32> {
    let mut v: smallvec::SmallVec<[f32; 4]> = input.iter().copied().collect();
    v.insert(0, 9.0);
    let spilled = v.spilled() as u8 as f32;
    let mut rng = fastrand::Rng::with_seed(7);
    let r = rng.u32(..1000) as f32;
    let any = fastrand::u32(10..20);
    let in_range = (10..20).contains(&any) as u8 as f32;
    vec![v.len() as f32, spilled, zdep::raw_sum(&v), r, in_range, zdep::checked_sqrt(16.0)]
}

fn ring() -> Vec<f32> {
    let (mut tx, mut rx) = rtrb::RingBuffer::<u32>::new(64);
    let producer = std::thread::spawn(move || {
        let mut n = 1;
        while n <= 1000 {
            if tx.push(n).is_ok() {
                n += 1;
            } else {
                std::thread::yield_now();
            }
        }
    });
    let (mut sum, mut got) = (0u64, 0);
    let mut parity: HashMap<bool, u32> = HashMap::new();
    while got < 1000 {
        if let Ok(v) = rx.pop() {
            sum += v as u64;
            got += 1;
            *parity.entry(v % 2 == 0).or_default() += 1;
        }
    }
    let ok = producer.join().is_ok() as u8 as f32;
    let tree: BTreeMap<u32, u32> = (0..10).map(|k| (k, k * k)).collect();
    vec![sum as f32, parity[&true] as f32, ok, tree.values().sum::<u32>() as f32, zdep::count_on_new_thread() as f32]
}

fn unwind_through(calls: u32) -> Vec<f32> {
    let caught = std::panic::catch_unwind(|| zdep::through(&|| if calls % 2 == 1 { panic!("node panic through zdep") } else { 2.0 }));
    let (all, mine) = zdep::count();
    vec![caught.map_or(-1.0, |v| v), zdep::drops() as f32, all as f32, mine as f32, zdep::log(calls) as f32]
}
