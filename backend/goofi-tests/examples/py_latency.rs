//! Latency + concurrency-scaling probe for the in-process Python node path.
//!   PYO3_PYTHON=<python3.14t> LD_LIBRARY_PATH=<base>/lib PYTHONPATH=<ft-sp> \
//!     cargo run -p goofi-tests --features embed --example py_latency --release
use std::time::{Duration, Instant};

use goofi_core::SlotType;
use goofi_core::node::{Isolation, IsolationCell, NodeManifest, ParamGroups, SlotDecl};
use goofi_sdk::node::Node;
use goofi_runtime::python::inproc::PyNode;
use goofi_tests::fixtures::{manifest, slot, OUT_ARRAY};

static PY_IN: &[SlotDecl] = &[slot("data", SlotType::Array)];
static PY_TIER: IsolationCell = IsolationCell::new(Isolation::InProcess);
static PY_MANIFEST: NodeManifest = manifest("PyNode", "", PY_IN, OUT_ARRAY, &[], false);

/// The rate a fan-out of `n` nodes running `src` sustains on a `len` array.
fn bench(label: &str, n: usize, src: &'static str, len: i64, window: Duration) {
    let factory = Box::new(move |_: &ParamGroups| Box::new(PyNode::from_source(src, vec![("data", false)], vec!["out"]).unwrap()) as Box<dyn Node>);
    let (mut g, _, probes) = goofi_tests::fan_out(&PY_MANIFEST, factory, &PY_TIER, len, n, Duration::from_secs(2));
    let per_node = goofi_tests::rate(&mut g, &probes, "a python node to emit", window);
    println!("{label:<44} {per_node:>8.0} frames/s per node  ({:>7.0} total)", per_node * probes.len() as f64);
}

fn main() {
    println!("GIL enabled: {}", PyNode::gil_enabled().unwrap());

    // (0) Bare `Python::attach` cost, main thread against a fresh worker thread.
    {
        use pyo3::prelude::*;
        let iters = 20_000u32;
        let t = Instant::now();
        for _ in 0..iters {
            Python::attach(|_py| {});
        }
        let main_ns = t.elapsed().as_nanos() as f64 / iters as f64;

        let worker_ns = std::thread::spawn(move || {
            // Prime one attach, then time the steady state.
            Python::attach(|_| {});
            let t = Instant::now();
            for _ in 0..iters {
                Python::attach(|_py| {});
            }
            t.elapsed().as_nanos() as f64 / iters as f64
        })
        .join()
        .unwrap();
        println!(
            "bare Python::attach  main-thread {main_ns:>8.0} ns   worker-thread {worker_ns:>8.0} ns"
        );
    }

    // Real numpy work, length-preserving (the common signal-node shape).
    let work = concat!(
        "import goofi\n",
        "import numpy as np\n",
        "class Work(goofi.SignalNode):\n",
        "    INPUTS = {'data': goofi.DataType.ARRAY}\n",
        "    OUTPUTS = {'out': goofi.DataType.ARRAY}\n",
        "    def process(self, data):\n",
        "        return {'out': np.tanh(data.data) * 2.0 - data.data.mean()}\n",
    );

    // (1) Single-node sustained rate at a few array sizes.
    for len in [64i64, 1024, 16384] {
        bench(&format!("1 Python node, len={len}"), 1, work, len, Duration::from_secs(2));
    }

    // (2) Concurrency scaling: ideal free-threaded scaling holds the per-node rate flat.
    println!("--- fan-out scaling on the async runtime (len=1024, real numpy) ---");
    for n in [1usize, 2, 4, 8, 16] {
        bench(&format!("{n} Python nodes"), n, work, 1024, Duration::from_secs(2));
    }

    // (3) The same work on raw threads: a collapse here is Python/numpy, not the scheduler.
    println!("--- same numpy work on raw std::threads (isolates Python/numpy contention) ---");
    let bytes: Vec<u8> = (0..1024).flat_map(|i| (i as f32).to_le_bytes()).collect();
    for n in [1usize, 2, 4, 8, 16] {
        let rounds = 2000u32;
        // Warm.
        {
            let mut nd = PyNode::from_source(work, vec![("data", false)], vec!["out"]).unwrap();
            run_once(&mut nd, &bytes);
        }
        let t = Instant::now();
        std::thread::scope(|s| {
            for _ in 0..n {
                let b = bytes.clone();
                s.spawn(move || {
                    let mut nd = PyNode::from_source(work, vec![("data", false)], vec!["out"]).unwrap();
                    for _ in 0..rounds {
                        run_once(&mut nd, &b);
                    }
                });
            }
        });
        // All N threads overlap the `rounds` loop.
        let per = t.elapsed().as_secs_f64() / rounds as f64;
        println!(
            "{n:>2} raw threads x {rounds} calls          {:>8.1} us/round  (round = one call on every thread)",
            per * 1e6
        );
    }
}

/// One process() call driving `bytes` through the node's `data` input.
fn run_once(node: &mut PyNode, bytes: &[u8]) {
    let frame = goofi_core::Data::array_f32(vec![bytes.len() / 4], bytes.to_vec(), goofi_core::Meta::new()).unwrap();
    goofi_tests::run_once(node, &[("data", Some(frame))], &Default::default(), &ParamGroups::new()).0.unwrap();
}
