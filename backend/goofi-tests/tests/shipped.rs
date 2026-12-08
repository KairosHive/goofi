//! A machine with no toolchain: the shipped nodes load from the artifacts built into the binary,
//! and only authoring is absent — named as such, never a silent gap.

use goofi_tests::{drive, f32s, j, Goofi};

#[test]
fn a_shipped_node_runs_with_no_cargo_and_an_authored_one_says_what_it_needs() {
    // Before the first boot: a runtime nothing pre-warmed and a cargo that does not exist.
    let fresh = tempfile::tempdir().unwrap();
    std::env::set_var(goofi_supervisor::layout::RUNTIME_ENV, fresh.path());
    std::env::set_var("CARGO", fresh.path().join("no-cargo"));
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("GOOFI_HOME", home.path());
    let g = Goofi::new();
    let uid = g.add("LFO");
    let probe = g.probe(uid, "out");
    g.until("the shipped LFO to emit", |_| probe.latest());
    let osc = g.add("Osc");
    let tap = g.probe(osc, "out");
    g.until("the shipped audio oscillator to sound", |g| {
        drive(g, 4800);
        tap.latest().filter(|d| f32s(d).iter().any(|v| v.abs() > 0.5))
    });

    let dir = g.state.mount().join("nodes_signal");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Twice.rs"), "goofi_sdk::signal::export!(Twice);\n").unwrap();
    g.call("library refresh", j!({}));
    let row = g.row("signal:Twice");
    assert_eq!(row["available"], false, "{row}");
    assert!(row["doc"].as_str().is_some_and(|d| d.contains("cargo")), "what is missing is named: {row}");
}
