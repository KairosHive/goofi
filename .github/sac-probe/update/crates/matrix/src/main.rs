//! `update-matrix`: run the kill-point matrix against one build.
//!
//! ```text
//! update-matrix --bins DIR --key FILE [--runs N] [--only TEXT] [--part K/N] [--old-protocol | --base | --cost [--forms A,B] | --opener]
//! ```
//!
//! `DIR` holds `goofi`, `goofi-app` and `mkrelease`, built with the `faults` feature; `FILE` is
//! the release key whose public half that build carries. `--part K/N` runs every N-th case,
//! from the K-th. `--old-protocol` names a build from before the ready mark: only the case that
//! needs no new kill point runs, and it must fail. `--base` names a build of the protocol before
//! round 12: the cases that need no hook of round 12 run, and each must fail where it shows a
//! defect of that build. `--cost` measures what a durable apply of a large tree costs, in each
//! form of `update_matrix::FORMS`, or in those that `--forms` names. `--opener` says what the
//! opener of this system does with the page: an observation, with no case.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use update_matrix::{cases, cost, opener, os, outside_case, run, Base, Bins, Must, World};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|mode| mode == "--console-host") {
        std::process::exit(os::console_host(&args[1..]));
    }
    if let [mode, url] = args.as_slice() {
        if mode == "--opened" {
            return ExitCode::from(update_matrix::opened(url));
        }
    }
    if let [mode, pid, event] = args.as_slice() {
        if mode == "--console-event" {
            return ExitCode::from(os::console_event(pid.parse().unwrap_or(0), event));
        }
    }
    match std::env::current_exe() {
        Ok(program) => os::prepare(&program),
        Err(e) => {
            eprintln!("update-matrix: the path of this program: {e}");
            return ExitCode::from(2);
        }
    }
    let flag = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let has = |name: &str| args.iter().any(|a| a == name);
    let (Some(bins), Some(key)) = (flag("--bins"), flag("--key")) else {
        eprintln!("update-matrix --bins DIR --key FILE [--runs N] [--only TEXT] [--part K/N] [--old-protocol | --base | --cost [--forms A,B] | --opener]");
        return ExitCode::from(2);
    };
    let runs = flag("--runs").and_then(|n| n.parse().ok()).unwrap_or(5);
    let (old, base, costs) = (has("--old-protocol"), has("--base"), has("--cost"));
    let part = flag("--part").and_then(|p| p.split_once('/').and_then(|(k, n)| Some((k.parse::<usize>().ok()?, n.parse::<usize>().ok()?)))).filter(|(k, n)| *k >= 1 && k <= n);
    let dir = std::env::temp_dir().join(format!("update-matrix-{}", std::process::id()));
    let world = match Bins::in_dir(Path::new(&bins)).and_then(|bins| World::new(&dir, &bins, &PathBuf::from(key), costs)) {
        Ok(world) => world,
        Err(e) => {
            eprintln!("update-matrix: {e}");
            return ExitCode::from(2);
        }
    };
    let note = match (old, base) {
        (true, _) => " (the protocol before the ready mark: the case must fail)",
        (_, true) => " (the protocol before round 12: a case that shows its defect must fail)",
        _ => "",
    };
    println!("[matrix] {}-{}, {runs} runs of each case, the build in {bins}{note}", std::env::consts::OS, std::env::consts::ARCH);
    let (mut bad, mut count, mut skipped) = (0, 0, 0);
    if has("--opener") {
        opener(&world).iter().for_each(|line| println!("{line}"));
        count += 1;
    } else if costs {
        let forms: Vec<String> = flag("--forms").map(|forms| forms.split(',').map(str::to_string).collect()).unwrap_or_default();
        match cost(&world, runs, &forms) {
            Ok(lines) => lines.iter().for_each(|line| println!("{line}")),
            Err(e) => {
                println!("[cost] failed: {e}");
                bad += 1;
            }
        }
        count += 1;
    } else {
        let mut all = if old { Vec::new() } else { cases() };
        if !base {
            all.push(outside_case());
        }
        let chosen = all.iter().filter(|c| flag("--only").is_none_or(|only| c.name.contains(&only))).filter(|c| !base || c.base != Base::No);
        for (_, case) in chosen.enumerate().filter(|(n, _)| part.is_none_or(|(k, of)| n % of == k - 1)) {
            let must = match (old, base, case.base, case.breaks) {
                (true, ..) | (_, true, Base::Fails, _) | (false, false, _, Some(_)) => Must::Fail,
                (_, true, ..) => Must::Tell,
                _ => Must::Hold,
            };
            let (ok, mut lines) = run(&world, case, runs, must);
            if let (true, Base::Holds(why)) = (base, case.base) {
                lines.insert(1, format!("    not a control on this system: {why}"));
            }
            lines.iter().for_each(|line| println!("{line}"));
            count += 1;
            bad += u32::from(!ok);
            skipped += u32::from(lines[0].contains(": NOT RUN: "));
        }
    }
    let left = world.left();
    drop(world);
    let _ = std::fs::remove_dir_all(&dir);
    println!("[matrix] {count} cases, {bad} not as they must be, {skipped} not run; processes left: {}{}", left.len(), left.iter().map(|p| format!("\n    left: {p}")).collect::<String>());
    ExitCode::from(u8::from(bad > 0 || count == 0 || !left.is_empty()))
}
