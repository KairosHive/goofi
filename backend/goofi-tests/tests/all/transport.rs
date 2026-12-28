//! The transport under the per-node runtime: a slot's one cell, and what a crashed session leaves.
//! Every test picks its own [`Uid`] and [`instance`] scopes the names by pid.

use goofi_core::Data;
use goofi_graph::Uid;
use goofi_tests::f32s;
use goofi_transport::{output_service, service_base, Payload};

/// This run's name scope.
fn instance() -> String {
    // The process is walled off from the real home before its session is decided.
    goofi_tests::walled_home();
    format!("t{:x}", std::process::id())
}

/// The names of a node born at `uid` — what the other end's desired state names.
fn base_of(uid: Uid) -> String {
    service_base(&instance(), uid, 0)
}

#[test]
fn a_slot_is_latest_wins_and_a_link_never_replays() {
    // One cell per slot: a reader takes the newest payload once, a reader that comes late to a
    // node's slot takes nothing it did not see published, and a held slot hands its newest frame
    // to whoever comes.
    let hub = goofi_tests::hub();
    let name = output_service(&base_of(Uid(1)), "out");
    let publisher = hub.publisher(&name, false);
    let mut early = hub.subscribe(&name);
    assert!(early.receive().is_none(), "nothing published yet");
    publisher.publish(Payload::Data(Data::number(1.0)));
    publisher.publish(Payload::Data(Data::number(2.0)));
    let got = early.receive().expect("the newest frame");
    assert!(matches!(got, Payload::Data(ref d) if f32s(d) == [2.0]), "latest wins, one deep");
    assert!(early.receive().is_none(), "and once");
    let mut late = hub.subscribe(&name);
    assert!(late.receive().is_none(), "a link never replays a previous output");
    assert_eq!(publisher.readers(), 2, "both readers count as the slot's demand");
    drop(late);
    assert_eq!(publisher.readers(), 1);

    let held = hub.publisher(&output_service(&base_of(Uid(1)), "held"), true);
    held.publish(Payload::Data(Data::number(3.0)));
    let mut late = hub.subscribe(&output_service(&base_of(Uid(1)), "held"));
    assert!(matches!(late.receive(), Some(Payload::Data(d)) if f32s(&d) == [3.0]), "a held slot replays its newest frame");
}

/// The env var that turns this binary into the child below. Its value is irrelevant.
const CRASH_HELPER: &str = "GOOFI_TRANSPORT_CRASH_HELPER";

/// The child: hold a session of its own, open an exchange in it, NAME the session, then wait to
/// be killed, or for its stdin to close.
#[test]
fn crash_helper() {
    if std::env::var(CRASH_HELPER).is_err() {
        return; // the ordinary run: this test is only the child's entry point
    }
    let session = goofi_supervisor::session::Session::hold().expect("a session");
    let hub = goofi_transport::Hub::new(session.id());
    let _exchange = goofi_transport::Exchange::open(&hub).expect("an exchange, with its shared memory");
    println!("READY {}", session.id());
    let _ = std::io::stdin().read_line(&mut String::new());
}

#[test]
fn what_a_crash_left_behind_is_gone_by_the_next_start() {
    goofi_tests::walled_home();
    let _sole = goofi_tests::sole_session();
    // A killed process drops NOTHING: its record, its ephemeral directory and the shared memory
    // of its exchanges stay. Its lock does not — the OS releases it — and that is the one thing
    // the sweep reads. Under ANOTHER home: the sweep reads the lock on the machine-wide base, so
    // a boot under a foreign `GOOFI_HOME` — a test run, a warm build — never takes a live session
    // for dead.
    let foreign = goofi_tests::scratch("foreign-home");
    let _ = std::fs::remove_dir_all(&foreign);
    let mut child = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args([&format!("{}::crash_helper", crate::situation(module_path!())), "--exact", "--nocapture"])
        .env(CRASH_HELPER, "1")
        .env("GOOFI_HOME", &foreign)
        // Its OWN session, not this process's.
        .env_remove(goofi_supervisor::session::ENV)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        // SIGKILLed mid-test, so its parting "broken pipe" would otherwise read as this test's failure.
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn the child");

    let mut out = std::io::BufReader::new(child.stdout.take().expect("the child's stdout"));
    let mut line = String::new();
    while !line.contains("READY") {
        line.clear();
        if std::io::BufRead::read_line(&mut out, &mut line).expect("read the child") == 0 {
            break;
        }
    }
    let id = line.split_whitespace().nth(1).map(str::to_string).unwrap_or_default();
    assert!(!id.is_empty(), "the child named its session: {line:?}");
    let system = goofi_supervisor::session::system_dir(&id);
    assert!(goofi_supervisor::session::alive(&id), "the child holds its session while it lives");
    assert!(system.is_dir(), "its ephemeral directory stands");
    assert!(goofi_supervisor::session::sessions().iter().any(|s| s.id == id), "listed from any home");
    let workspace = goofi_supervisor::session::workspace_dir(&id).join("nonce");
    std::fs::create_dir_all(&workspace).unwrap();
    goofi_supervisor::session::sweep_dead();
    goofi_bridge::autosave::sweep_dead();
    assert!(system.is_dir() && workspace.is_dir(), "a sweep from this home left the live session alone");

    // Killed, because the point is a process that drops nothing: a graceful exit would clean up.
    let _ = child.kill();
    let _ = child.wait();
    assert!(!goofi_supervisor::session::alive(&id), "the lock went with the process");
    assert!(system.exists(), "…and everything else stayed");

    let segments = || -> usize {
        std::fs::read_dir("/dev/shm")
            .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("g{id}_"))).count())
            .unwrap_or(0)
    };
    if cfg!(target_os = "linux") {
        assert!(segments() > 0, "the child's exchange segments stayed too");
    }

    goofi_supervisor::session::sweep_dead();
    goofi_bridge::autosave::sweep_dead();
    assert!(!system.exists(), "the ephemeral directory was swept");
    assert!(!workspace.exists(), "the workspace was swept");
    assert_eq!(segments(), 0, "the shared memory its prefix names was swept");
    assert!(goofi_supervisor::session::sessions().iter().all(|s| s.id != id));
    let _ = std::fs::remove_dir_all(&foreign);
}

#[test]
fn the_stale_sweep_takes_what_cargo_left_and_nothing_of_a_distribution_in_target() {
    let target = goofi_tests::scratch("sweep");
    let old = |within: &str| {
        let path = target.join(within);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("the folder");
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::create(&path).and_then(|file| file.set_modified(hour_ago)).expect("an old file");
        path
    };
    let (profile, stale, shipped) = (old("debug/.cargo-lock"), old("debug/build/a"), old("dist/build/rt"));
    let sweep = || goofi_supervisor::session::sweep_target(&target, std::time::SystemTime::now() - std::time::Duration::from_secs(60));
    let building = std::fs::File::open(profile).expect("cargo's lock");
    building.lock().expect("a build holds the lock");
    sweep();
    assert!(stale.exists(), "a profile that a build holds is left alone");
    drop(building);
    sweep();
    assert!(!stale.exists(), "the sweep takes a profile's old artifacts");
    assert!(shipped.exists(), "a distribution written into `target` keeps its `build`");
}
