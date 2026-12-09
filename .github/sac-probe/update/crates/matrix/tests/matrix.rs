//! The kill-point matrix, one run of each case. The cases start the real launcher and the real
//! stand-in version, built with the `faults` feature: this test builds them first, into a
//! directory of their own, so that `cargo test` needs no step before it.

use std::path::{Path, PathBuf};
use std::process::Command;

use update_matrix::{cases, os, outside_case, run, Bins, Must, World};

/// Build the three programs with the `faults` feature, optimized: a case checks every file of
/// every tree against its SHA-256. Answers their directory.
fn built() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // target/<profile>/deps/<this test>: the builds with faults go beside the profiles.
    let target = std::env::current_exe().expect("the path of this test").ancestors().nth(3).expect("a cargo target directory").join("faults");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut build = Command::new(cargo);
    build.arg("build").arg("--release").arg("--manifest-path").arg(workspace.join("Cargo.toml")).arg("--target-dir").arg(&target);
    build.args(["-p", "goofi-launcher", "-p", "goofi-app", "-p", "mkrelease", "--features", "goofi-launcher/faults,goofi-app/faults"]);
    let done = build.status().expect("start cargo");
    assert!(done.success(), "the build with the `faults` feature failed");
    target.join("release")
}

#[test]
fn every_case_holds_and_every_broken_case_fails() {
    let bins = Bins::in_dir(&built()).expect("the programs");
    let key = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keys/release.key");
    let dir = std::env::temp_dir().join(format!("update-matrix-test-{}", std::process::id()));
    os::prepare(Path::new(env!("CARGO_BIN_EXE_update-matrix")));
    let world = World::new(&dir, &bins, &key, false).expect("the releases");
    let mut bad = Vec::new();
    for case in cases().iter().chain([&outside_case()]) {
        let (ok, lines) = run(&world, case, 1, if case.breaks.is_some() { Must::Fail } else { Must::Hold });
        println!("{}", lines.join("\n"));
        if !ok {
            bad.push(lines.join("\n"));
        }
    }
    let left = world.left();
    drop(world);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(left.is_empty(), "processes are left: {left:?}");
    assert!(bad.is_empty(), "{} cases are not as they must be:\n{}", bad.len(), bad.join("\n"));
}
