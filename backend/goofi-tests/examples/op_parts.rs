//! Where one op's time goes (not a test): the pieces of a `node param edit` on N echo nodes,
//! each timed alone on the held graph — the command, the settle, the projection — and
//! what the status drain pays on a quiet graph, which it pays on every wake without an op.
//!   cargo run -p goofi-tests --example op_parts --release
use std::time::Instant;

use goofi_core::Param;
use goofi_tests::{echo_chain, hex, j, Goofi};

fn us(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e6
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() {
    for n in [50usize, 200, 500] {
        let g = Goofi::new();
        let src = echo_chain(&g, n);
        let whole = median(
            (0..7)
                .map(|i| {
                    let t = Instant::now();
                    g.call("node param edit", j!({ "node": hex(src), "param": "constant/value", "value": 0.1 * i as f64 }));
                    us(t)
                })
                .collect(),
        );
        let mut graph = g.graph();
        let t = Instant::now();
        let replica = graph.replica();
        let whole_replica = us(t);
        // Each piece is the median of several rounds: one sample reads the machine's noise.
        let (mut commands, mut settles, mut projects, mut idle_settles, mut idle_drains) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut records = 0;
        for i in 0..15 {
            let t = Instant::now();
            graph.update_param(src, "constant", "value", Param::float(0.25 + i as f64, -1e9, 1e9)).unwrap();
            commands.push(us(t));
            let t = Instant::now();
            graph.settle();
            settles.push(us(t));
            let t = Instant::now();
            records = graph.projection().nodes.len();
            projects.push(us(t));
            // Nothing touched: what the drain's settle and the drain itself cost on a quiet graph.
            let t = Instant::now();
            graph.settle();
            idle_settles.push(us(t));
            let t = Instant::now();
            graph.drain_status();
            idle_drains.push(us(t));
        }
        let (command, settle, project, idle_settle, idle_drain) = (median(commands), median(settles), median(projects), median(idle_settles), median(idle_drains));
        let text = replica.to_string();
        drop(graph);
        println!(
            "{n:>4} nodes: whole op {whole:>9.0} µs | update_param {command:>8.0} µs | settle {settle:>8.0} µs | projection {project:>8.0} µs ({} records) | idle settle {idle_settle:>8.0} µs | idle drain {idle_drain:>8.0} µs | whole replica {whole_replica:>8.0} µs ({} KB)",
            records,
            text.len() / 1024,
        );
    }
}
