//! `update-matrix`: run the kill-point matrix against one build.
//!
//! ```text
//! update-matrix --bins DIR --key FILE [--runs N] [--only TEXT] [--old-protocol]
//! ```
//!
//! `DIR` holds `goofi`, `goofi-app` and `mkrelease`, built with the `faults` feature; `FILE` is
//! the release key whose public half that build carries. `--old-protocol` names a build from
//! before the ready mark: only the case that needs no new kill point runs, and it must fail.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use update_matrix::{cases, outside_case, run, Bins, World};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let (Some(bins), Some(key)) = (flag("--bins"), flag("--key")) else {
        eprintln!("update-matrix --bins DIR --key FILE [--runs N] [--only TEXT] [--old-protocol]");
        return ExitCode::from(2);
    };
    let runs = flag("--runs").and_then(|n| n.parse().ok()).unwrap_or(5);
    let old = args.iter().any(|a| a == "--old-protocol");
    let dir = std::env::temp_dir().join(format!("update-matrix-{}", std::process::id()));
    let world = match Bins::in_dir(Path::new(&bins)).and_then(|bins| World::new(&dir, &bins, &PathBuf::from(key))) {
        Ok(world) => world,
        Err(e) => {
            eprintln!("update-matrix: {e}");
            return ExitCode::from(2);
        }
    };
    let note = if old { " (the protocol before the ready mark: the case must fail)" } else { "" };
    println!("[matrix] {}-{}, {runs} runs of each case, the build in {bins}{note}", std::env::consts::OS, std::env::consts::ARCH);
    let mut all = if old { Vec::new() } else { cases() };
    all.push(outside_case());
    let mut bad = 0;
    let mut count = 0;
    for case in all.iter().filter(|c| flag("--only").is_none_or(|only| c.name.contains(&only))) {
        let (ok, lines) = run(&world, case, runs);
        lines.iter().for_each(|line| println!("{line}"));
        count += 1;
        // The old protocol must lose the update in every run.
        let ok = if old { !ok && lines[0].contains(&format!("held 0 of {runs} ")) } else { ok };
        if !ok {
            bad += 1;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    println!("[matrix] {count} cases, {bad} not as they must be");
    ExitCode::from(u8::from(bad > 0 || count == 0))
}
