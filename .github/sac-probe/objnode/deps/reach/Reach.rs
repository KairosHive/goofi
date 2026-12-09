//! r7/H: a node whose only use of its dependencies is ONE typical function of ONE crate, picked by
//! `--cfg reach_<case>`. The reply is a few numbers both forms (today's library and objects
//! linked in memory) must give word for word.
use probe_sdk::Node;

#[derive(Default)]
pub struct Reach;

impl Node for Reach {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        #[cfg(reach_lockbench)]
        if let [row, n] = input {
            return bench(*row as u32, *n as u32);
        }
        case(input.first().copied().unwrap_or(0.0))
    }
}

#[cfg(reach_none)]
fn case(x: f32) -> Vec<f32> {
    vec![x + 1.0]
}
#[cfg(reach_parking_lot)]
fn case(x: f32) -> Vec<f32> {
    let m = parking_lot::Mutex::new(x);
    *m.lock() += 1.0;
    let v = *m.lock();
    vec![v]
}
#[cfg(reach_dashmap)]
fn case(x: f32) -> Vec<f32> {
    let m = dashmap::DashMap::new();
    m.insert(1u32, x);
    let v = *m.get(&1).unwrap();
    vec![v + 1.0, m.len() as f32]
}
#[cfg(reach_crossbeam_channel)]
fn case(x: f32) -> Vec<f32> {
    let (s, r) = crossbeam_channel::bounded(1);
    s.send(x + 1.0).unwrap();
    vec![r.recv().unwrap()]
}
#[cfg(reach_rayon)]
fn case(x: f32) -> Vec<f32> {
    use rayon::prelude::*;
    vec![(0..100u32).into_par_iter().map(|i| i as f32 * x).sum()]
}
#[cfg(reach_smallvec)]
fn case(x: f32) -> Vec<f32> {
    let mut v: smallvec::SmallVec<[f32; 2]> = smallvec::SmallVec::new();
    for i in 0..4 {
        v.push(x + i as f32);
    }
    v.to_vec()
}
#[cfg(reach_hashbrown)]
fn case(x: f32) -> Vec<f32> {
    let mut m = hashbrown::HashMap::new();
    m.insert(3u32, x);
    vec![m[&3] + 1.0]
}
#[cfg(reach_indexmap)]
fn case(x: f32) -> Vec<f32> {
    let mut m = indexmap::IndexMap::new();
    m.insert("a", x);
    m.insert("b", x + 1.0);
    m.values().copied().collect()
}
#[cfg(reach_serde_json)]
fn case(x: f32) -> Vec<f32> {
    let v: serde_json::Value = serde_json::from_str(&format!("{{\"a\":[{x},2]}}")).unwrap();
    v["a"].as_array().unwrap().iter().map(|e| e.as_f64().unwrap() as f32).collect()
}
#[cfg(reach_regex)]
fn case(x: f32) -> Vec<f32> {
    let re = regex::Regex::new(r"^\d+\.?\d*$").unwrap();
    vec![re.is_match(&format!("{x}")) as u8 as f32]
}
#[cfg(reach_rand)]
fn case(x: f32) -> Vec<f32> {
    let r: f32 = rand::random();
    vec![((0.0..1.0).contains(&r)) as u8 as f32 + x]
}
#[cfg(reach_num_complex)]
fn case(x: f32) -> Vec<f32> {
    vec![num_complex::Complex32::new(x, 4.0).norm()]
}
#[cfg(reach_ndarray)]
fn case(x: f32) -> Vec<f32> {
    let a = ndarray::Array1::from_vec(vec![x, 2.0, 3.0]);
    vec![a.dot(&a)]
}
#[cfg(reach_rustfft)]
fn case(x: f32) -> Vec<f32> {
    let mut buf = vec![num_complex::Complex32::new(x, 0.0); 8];
    rustfft::FftPlanner::new().plan_fft_forward(8).process(&mut buf);
    vec![buf[0].re, buf[1].norm()]
}
#[cfg(reach_nalgebra)]
fn case(x: f32) -> Vec<f32> {
    let m = nalgebra::Matrix3::new(x + 2.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 4.0);
    m.try_inverse().map_or(vec![-1.0], |i| i.diagonal().iter().copied().collect())
}
#[cfg(reach_itertools)]
fn case(x: f32) -> Vec<f32> {
    use itertools::Itertools;
    vec![x, 3.0, 1.0].into_iter().sorted_by(|a, b| a.total_cmp(b)).dedup().collect()
}
#[cfg(reach_bytemuck)]
fn case(x: f32) -> Vec<f32> {
    let floats = [x, 1.0];
    let words: &[u32] = bytemuck::cast_slice(&floats[..]);
    vec![(words[1] >> 23) as f32]
}
#[cfg(reach_half)]
fn case(x: f32) -> Vec<f32> {
    vec![half::f16::from_f32(x + 0.5).to_f32()]
}
#[cfg(reach_once_cell)]
fn case(x: f32) -> Vec<f32> {
    static TABLE: once_cell::sync::Lazy<Vec<f32>> = once_cell::sync::Lazy::new(|| (0..4).map(|i| i as f32).collect());
    vec![TABLE[3] + x]
}
#[cfg(reach_ahash)]
fn case(x: f32) -> Vec<f32> {
    let mut m = ahash::AHashMap::new();
    m.insert(7u32, x);
    vec![m[&7] + 1.0]
}
#[cfg(reach_memchr)]
fn case(x: f32) -> Vec<f32> {
    vec![memchr::memchr(b'c', b"abcd").map_or(-1.0, |i| i as f32 + x)]
}
#[cfg(reach_tokio)]
fn case(x: f32) -> Vec<f32> {
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    vec![rt.block_on(async move { x + 1.0 })]
}
// The controls: a dependency that really asks the system.
#[cfg(reach_nix_raise)]
fn case(x: f32) -> Vec<f32> {
    // SIGCHLD: ignored by default, so the raise has no effect but its own answer.
    vec![nix::sys::signal::raise(nix::sys::signal::Signal::SIGCHLD).is_ok() as u8 as f32 + x]
}
#[cfg(reach_syscall)]
fn case(x: f32) -> Vec<f32> {
    vec![(reachdep::tid() > 0) as u8 as f32 + x]
}
// r8/K: the bound of the checked versions (`objload::bounded`): input `i` is case `i` of
// `reachdep::bound` (1 the calls on the list, 2 to 7 one call off it each).
#[cfg(reach_bounded)]
fn case(x: f32) -> Vec<f32> {
    reachdep::bound(x as u32)
}
// r8/K: the speed of a parking_lot lock through the checked `syscall`. The input is
// `[row, n]`; the reply is ns per operation and a check: row 10 a lock and an unlock with no
// other thread (no system call); row 11 the same by four threads on one lock, started together
// (spins, then the futex); row 12 one round trip of two threads through a parking_lot `Condvar`
// (each half parks and wakes: the futex every time); row 13 one private futex wake with no
// waiter (the checked path alone; Linux); row 14 the control: row 13 with 5 % more wakes.
#[cfg(reach_lockbench)]
fn case(x: f32) -> Vec<f32> {
    vec![x]
}
#[cfg(reach_lockbench)]
fn bench(row: u32, n: u32) -> Vec<f32> {
    use std::sync::{Arc, Barrier};
    let lock = Arc::new(parking_lot::Mutex::new(0u64));
    let start;
    let ops = match row {
        10 => {
            start = std::time::Instant::now();
            for _ in 0..n {
                *lock.lock() += 1;
            }
            n as u64
        }
        11 => {
            let go = Arc::new(Barrier::new(4));
            let threads: Vec<_> = (0..3)
                .map(|_| {
                    let (lock, go) = (Arc::clone(&lock), Arc::clone(&go));
                    std::thread::spawn(move || {
                        go.wait();
                        for _ in 0..n {
                            *lock.lock() += 1;
                        }
                    })
                })
                .collect();
            go.wait();
            start = std::time::Instant::now();
            for _ in 0..n {
                *lock.lock() += 1;
            }
            threads.into_iter().for_each(|t| t.join().unwrap());
            4 * n as u64
        }
        12 => {
            let pair = Arc::new((parking_lot::Mutex::new(false), parking_lot::Condvar::new()));
            let other = Arc::clone(&pair);
            let (count, done) = (Arc::clone(&lock), n);
            let t = std::thread::spawn(move || {
                let (m, cv) = &*other;
                for _ in 0..done {
                    let mut turn = m.lock();
                    while !*turn {
                        cv.wait(&mut turn);
                    }
                    *turn = false;
                    *count.lock() += 1;
                    cv.notify_one();
                }
            });
            start = std::time::Instant::now();
            let (m, cv) = &*pair;
            for _ in 0..n {
                let mut turn = m.lock();
                *turn = true;
                cv.notify_one();
                while *turn {
                    cv.wait(&mut turn);
                }
            }
            t.join().unwrap();
            n as u64
        }
        13 => return vec![reachdep::wakes(n), 1.0],
        // The control of the bench: row 13 with 5 % more wakes, counted as n; it costs 1.05 times
        // row 13 in the same form, so a bench that resolves 5 % reads a ratio above 1 there.
        14 => {
            let more = n + n / 20;
            return vec![reachdep::wakes(more) * more as f32 / n.max(1) as f32, 1.0];
        }
        _ => return vec![-1.0],
    };
    let ns = start.elapsed().as_nanos() as f32 / ops as f32;
    let done = *lock.lock() == ops;
    vec![ns, done as u8 as f32]
}
