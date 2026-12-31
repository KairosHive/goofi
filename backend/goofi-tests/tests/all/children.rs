//! The one way goofi runs a process: a child joins the session, is listed while it lives, leaves
//! when asked and is killed when it will not, and never outlives the value that owns it.

use std::process::Command;
use std::time::{Duration, Instant};

use goofi_tests::WAIT;

use goofi_supervisor::child;
use goofi_supervisor::scope::{self, Kind};

/// Turns this binary into the sleeping child. Set, the test below runs and sleeps; unset — every
/// ordinary suite run — it does nothing.
const SLEEPER: &str = "GOOFI_TEST_SLEEPER";

#[test]
fn sleeper() {
    if std::env::var(SLEEPER).is_err() {
        return;
    }
    // As every goofi child does: end when the parent dies.
    child::watch_parent().expect("watch the parent");
    // Deaf to a polite stop, as an agent saving its state is, so the insist meets a LIVE child.
    #[cfg(unix)]
    // SAFETY: installing a signal disposition in a single-threaded test child.
    unsafe {
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
    }
    println!("SLEEPING {}", std::env::var(goofi_supervisor::session::ENV).unwrap_or_default());
    loop {
        std::thread::park();
    }
}

fn sleeper_command() -> Command {
    let mut cmd = Command::new(std::env::current_exe().expect("this test binary"));
    cmd.args([&format!("{}::sleeper", crate::situation(module_path!())), "--exact", "--nocapture"]).env(SLEEPER, "1");
    cmd
}

fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    // SAFETY: signal 0 probes for existence and delivers nothing.
    return unsafe { libc::kill(pid as i32, 0) } == 0;
    #[cfg(not(unix))]
    return Command::new("tasklist").args(["/FI", &format!("PID eq {pid}")]).output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()));
}

/// Turns this binary into the intermediate parent: it spawns a sleeper through the child type,
/// names the grandchild's pid, and holds it until killed or its stdin closes.
const INTERMEDIATE: &str = "GOOFI_TEST_INTERMEDIATE";

#[test]
fn intermediate() {
    if std::env::var(INTERMEDIATE).is_err() {
        return;
    }
    let grandchild = child::run("sleeper", &mut sleeper_command()).spawn().expect("spawn");
    println!("GRANDCHILD {}", grandchild.id());
    let _ = std::io::stdin().read_line(&mut String::new());
}

/// The liveness pipe, end to end: a parent killed with no chance to clean up takes its child
/// with it, because the pipe's write end closes with the parent and the child exits on EOF.
#[test]
fn a_hard_killed_parent_still_stops_its_child() {
    goofi_tests::session_id();
    let mut parent = Command::new(std::env::current_exe().expect("this test binary"))
        .args([&format!("{}::intermediate", crate::situation(module_path!())), "--exact", "--nocapture"])
        .env(INTERMEDIATE, "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn the intermediate parent");
    let mut out = std::io::BufReader::new(parent.stdout.take().expect("piped"));
    let mut line = String::new();
    while !line.starts_with("GRANDCHILD") {
        line.clear();
        if std::io::BufRead::read_line(&mut out, &mut line).expect("read the parent") == 0 {
            break;
        }
    }
    let grandchild: u32 = line.trim().strip_prefix("GRANDCHILD ").and_then(|p| p.parse().ok()).expect("a pid");
    assert!(alive(grandchild));
    // std's kill is the hard one: SIGKILL, or TerminateProcess.
    parent.kill().expect("kill the intermediate parent");
    let _ = parent.wait();
    let deadline = Instant::now() + WAIT;
    while alive(grandchild) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let orphaned = alive(grandchild);
    if orphaned {
        let _ = child::Tree::by_pid(grandchild).map(|tree| tree.kill());
    }
    assert!(!orphaned, "pid {grandchild} outlived its hard-killed parent: the liveness pipe did not fire");
}

#[test]
fn a_child_is_listed_while_it_lives_and_leaves_when_stopped() {
    goofi_tests::session_id();
    let listed = || scope::inventory().into_iter().filter(|e| e.kind == Kind::Child).map(|e| e.name).collect::<Vec<_>>();

    let mut child = child::run("sleeper", &mut sleeper_command()).spawn().expect("spawn");
    let pid = child.id();
    // Other situations in this binary spawn their own; this one's entry is the one checked.
    let mine = |n: &String| n.starts_with("sleeper") && n.contains(&format!("pid {pid})"));
    assert!(listed().iter().any(mine), "{:?}", listed());

    // It was told the session — the same one this process runs under — and what it printed is
    // in the process log under its name, on the stream it used, without a pipe of the owner's.
    let said = || {
        goofi_supervisor::log::since(None).groups.into_iter()
            .filter_map(|g| g.message)
            .find(|m| m.source.component == "sleeper" && m.text.starts_with("SLEEPING"))
    };
    let line = goofi_tests::until("the child's line to reach the log", said);
    assert_eq!(line.text, format!("SLEEPING {}", goofi_tests::session_id()));
    assert_eq!(line.stream.as_deref(), Some("stdout"));

    // Deaf to the ask; the stop closes the pipe first, which is what ends it, and insists after
    // the grace for a child that watches nothing. Either way it is gone when `stop` returns.
    let _ended = child.stop(Duration::from_millis(300));
    assert!(!alive(pid), "pid {pid} is gone");
    drop(child);
    assert!(!listed().iter().any(mine), "the entry went with the lease");

    // Step: dropping the handle kills and reaps the child.
    let pid = {
        let child = child::run("sleeper", &mut sleeper_command()).spawn().expect("spawn");
        child.id()
    };
    assert!(!alive(pid), "dropping the handle killed and reaped pid {pid}");

    // Step: a tool that never finishes is killed at its deadline and refused.
    let refused = child::output("sleeper", &mut sleeper_command(), Duration::from_millis(500));
    let err = refused.expect_err("a tool that never finishes is refused");
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut, "{err}");
}

/// The provisioning sweep works under cargo's own build lock: a profile that a build holds keeps
/// every artifact, and one that no build holds loses what is stale.
#[test]
fn the_sweep_leaves_a_profile_that_a_build_holds() {
    let target = tempfile::tempdir().unwrap();
    let profile = target.path().join("debug");
    std::fs::create_dir_all(profile.join("deps")).unwrap();
    // A directory that is no profile of cargo's holds the same stale artifact, and no lock.
    std::fs::create_dir_all(target.path().join("doc").join("deps")).unwrap();
    for deps in [profile.join("deps"), target.path().join("doc").join("deps")] {
        let old = std::fs::File::create(deps.join("old.rlib")).unwrap();
        old.set_len(3).unwrap();
        old.set_modified(std::time::SystemTime::now() - Duration::from_secs(60)).unwrap();
    }
    let stale = Duration::from_secs(1);

    let build = std::fs::File::create(profile.join(".cargo-lock")).unwrap();
    build.lock().unwrap();
    assert_eq!(goofi_init::sweep_target(target.path(), stale), (0, 0), "a build holds the profile");
    build.unlock().unwrap();
    assert_eq!(goofi_init::sweep_target(target.path(), stale), (1, 3), "no build holds it, and what cargo never locked is left whole");
    assert!(!target.path().join("doc").join(".cargo-lock").exists(), "a directory that is no profile gets no lock");
}
