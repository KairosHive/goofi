//! A release layout: the runtime library lies beside the program, signed with it. goofi loads it
//! from there and writes no copy of its own; the shipped nodes run on it.

use goofi_tests::{drive, f32s, Goofi};

/// Removes the library laid beside the program, whatever the test's end.
struct Laid(std::path::PathBuf);

impl Drop for Laid {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        if let Some(rt) = self.0.parent() {
            let _ = std::fs::remove_dir(rt);
        }
    }
}

#[test]
fn a_runtime_library_beside_the_program_is_loaded_and_goofi_writes_none() {
    let fresh = tempfile::tempdir().unwrap();
    std::env::set_var(goofi_supervisor::layout::RUNTIME_ENV, fresh.path());
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("GOOFI_HOME", home.path());
    let (tag, bytes) = goofi_bridge::SHIPPED_RUNTIME;
    let program = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let laid = program.join("rt").join(tag);
    let _laid = Laid(laid.clone());
    std::fs::create_dir_all(&laid).unwrap();
    std::fs::write(laid.join(goofi_build::library_file()), bytes).unwrap();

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
    let copy = goofi_build::library_path(&goofi_supervisor::layout::runtime().build(), tag);
    assert!(!copy.exists(), "goofi wrote a runtime library of its own at {}", copy.display());
}
