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

/// The shipped signal node `name`, linked into this process as a boot scan links it.
fn shipped(name: &'static str) -> Box<dyn goofi_sdk::node::Node> {
    let path = goofi_supervisor::layout::bundles().join(format!("signal/{name}.rs"));
    let sdk = goofi_build::sdk_of(&std::fs::read_to_string(&path).unwrap()).expect("an SDK");
    let objects = goofi_build::built(sdk, &path).expect("the boot built it");
    let intro = goofi_core::node::parse_introspection(&goofi_build::load(&objects).expect("it loads").describe).unwrap();
    let manifest = goofi_core::node::manifest_of(name, &intro).unwrap();
    let (factory, tier) = goofi_runtime::hosted::factory(goofi_tests::hub(), objects, None, manifest).unwrap();
    assert_eq!(tier, goofi_core::node::Isolation::Native);
    factory(&goofi_core::node::ParamGroups::new())
}

#[test]
fn a_frame_a_rust_node_of_this_process_hands_on_is_the_frame_its_sender_made() {
    use goofi_core::node::ParamGroups;
    use goofi_core::{Data, Meta, Param};
    let _g = goofi_tests::Goofi::new();
    let mut node = shipped("Delay");

    // One update back: the second run answers the frame of the first, which is not its input,
    // so it crosses the node's boundary in and out.
    let mut params = ParamGroups::new();
    let unit = Param::Str { value: "updates".into(), options: None, refresh: false };
    params.insert("delay".into(), [("size".to_string(), Param::float(1.0, 0.0, 1.0e7)), ("unit".to_string(), unit)].into());
    let frame = |value: f32| Data::array_f32(vec![2], [value, value].iter().flat_map(|v| v.to_le_bytes()).collect(), Meta::new()).unwrap();
    let (first, second) = (frame(1.0), frame(2.0));
    let mut run = |input: &Data| {
        let (result, out) = goofi_tests::run_once(&mut *node, &[("input", Some(input.clone()))], &Default::default(), &params);
        result.expect("the node ran");
        out.expect("an output")
    };
    run(&first);
    let out = run(&second);
    assert_eq!(goofi_tests::f32s(&out), [1.0, 1.0], "the frame of one update back");
    assert!(out.same(&first), "the node's answer is the first frame itself: no part of it was sent or made again");
}

/// A node is built apart from this program, and a frame is not encoded between the two: each
/// reads what the other made, a table and its fields one way, the labels of an axis the other.
#[test]
fn a_rust_node_of_this_process_reads_a_table_this_program_made_and_this_program_the_labels_it_wrote() {
    use goofi_core::node::ParamGroups;
    use goofi_core::{Axes, Axis, Coord, Data, Meta, Param};
    let _g = goofi_tests::Goofi::new();
    let array = |meta: Meta| Data::array_f32(vec![2], [1.0f32, 2.0].iter().flat_map(|v| v.to_le_bytes()).collect(), meta).unwrap();
    let run = |name: &'static str, input: Data, params: &ParamGroups| {
        let (result, out) = goofi_tests::run_once(&mut *shipped(name), &[("input", Some(input))], &Default::default(), params);
        result.expect("the node ran");
        out.expect("an output")
    };

    let inner = Data::table([("b".to_string(), array(Meta::new()))].into_iter().collect(), Meta::new());
    let table = Data::table([("a".to_string(), inner), ("s".to_string(), Data::string("x".to_string(), Meta::new()))].into_iter().collect(), Meta::new());
    let text = run("ToJson", table, &ParamGroups::new());
    let read: serde_json::Value = serde_json::from_str(text.as_str().expect("a string")).expect("JSON");
    assert_eq!(read, serde_json::json!({ "a": { "b": [1, 2] }, "s": "x" }));

    let mut params = ParamGroups::new();
    let labels = Param::Str { value: "x, y".into(), options: None, refresh: false };
    params.insert("meta".into(), [("sfreq".to_string(), Param::float(250.0, 0.0, 100_000.0)), ("labels".to_string(), labels)].into());
    let out = run("Meta", array(Meta::new()), &params);
    assert_eq!(out.meta().sfreq(), Some(250.0));
    assert_eq!(out.meta().channels(), &Axes::default().with(0, Axis::coords(vec![Coord::Str("x".into()), Coord::Str("y".into())])));
    assert_eq!(f32s(&out), [1.0, 2.0]);
}

/// Frames in shared memory: what crosses to a child as the place it lies in, and back.
mod shared_frames {
    use goofi_core::node::ParamGroups;
    use goofi_core::{Data, Meta};
    use goofi_runtime::python::subproc::{subproc_in, RemoteNode};
    use goofi_tests::f32s;

    /// One at a time: each reads what the session's segments hold between its own calls.
    static ALONE: goofi_supervisor::sync::Mutex<()> = goofi_supervisor::sync::Mutex::new(());

    /// How many values a frame has for each way it crosses to a child: in the message; in a
    /// segment the child copies it out of; in a segment the child reads through a view of its own.
    const SIZES: [usize; 3] = [3, 10_000, 100_000];
    /// The two that cross in a segment.
    const SHARED: [usize; 2] = [SIZES[1], SIZES[2]];
    const LONG: usize = SIZES[2];

    fn frame(len: usize, value: f32) -> Data {
        let bytes: Vec<u8> = (0..len).flat_map(|i| (value + (i % 7) as f32).to_le_bytes()).collect();
        Data::array_f32(vec![len], bytes, Meta::new()).unwrap()
    }

    /// A Python node in a child of the node environment's interpreter, running `process`.
    fn child(process: &str) -> RemoteNode {
        child_in(goofi_tests::hub(), process)
    }

    fn child_in(hub: std::sync::Arc<goofi_transport::Hub>, process: &str) -> RemoteNode {
        goofi_tests::walled_home();
        let python = goofi_supervisor::layout::venv_python(&goofi_supervisor::layout::runtime().python(goofi_supervisor::layout::PythonEnv::Nodes)).expect("the node environment");
        let source = format!(
            "import goofi\nimport numpy as np\nclass Probe(goofi.SignalNode):\n    INPUTS = {{'data': goofi.DataType.ARRAY}}\n    OUTPUTS = {{'out': goofi.DataType.ARRAY}}\n    def setup(self):\n        self.kept = None\n    def process(self, data):\n{process}\n"
        );
        RemoteNode::new(subproc_in(hub, python.display().to_string(), source, Vec::new()), vec![("data", false)])
    }

    fn run(node: &mut RemoteNode, input: &Data) -> Data {
        let (result, out) = goofi_tests::run_once(node, &[("data", Some(input.clone()))], &Default::default(), &ParamGroups::new());
        result.unwrap_or_else(|e| panic!("the node did not run: {}; {}", e.0, goofi_tests::said()));
        out.expect("an output")
    }

    /// How many segments of the session the pool `pool` has made. Linux lists them; no other
    /// system does.
    fn segments(pool: u64) -> Option<usize> {
        let prefix = format!("{}{pool:x}p", goofi_supervisor::session::shm_prefix(&goofi_tests::session_id()));
        let names = std::fs::read_dir("/dev/shm").ok()?.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
        Some(names.filter(|name| name.starts_with(&prefix)).count())
    }

    #[test]
    fn a_node_writes_its_input_and_the_frame_it_was_sent_from_is_unchanged() {
        let _alone = ALONE.lock();
        let mut node = child("        x = data.data\n        x *= 2\n        return {'out': x}");
        for len in SIZES {
            let input = frame(len, 1.0);
            let before = f32s(&input);
            let out = run(&mut node, &input);
            assert_eq!(f32s(&out), before.iter().map(|v| v * 2.0).collect::<Vec<_>>(), "the node's write is in its output ({len} values)");
            assert_eq!(f32s(&input), before, "and not in the frame it was sent from ({len} values)");
            // The same frame again: its copy in shared memory is the one the first call read.
            assert_eq!(f32s(&run(&mut node, &input)), f32s(&out), "the second read of one frame ({len} values)");
        }
    }

    #[test]
    fn an_input_a_node_keeps_is_its_own_after_the_call() {
        let _alone = ALONE.lock();
        // Each call answers the input of the call before it. Each frame is gone before the next
        // is made, so the next lies in the segment the kept one was read from.
        for len in SHARED {
            let mut node = child("        kept, self.kept = self.kept, data.data\n        return {'out': data.data if kept is None else kept}");
            let mut last = None;
            for round in 0..6 {
                let input = frame(len, round as f32 * 10.0);
                let out = run(&mut node, &input);
                assert_eq!(f32s(&out), last.unwrap_or_else(|| f32s(&input)), "round {round} answers the frame of the round before ({len} values)");
                last = Some(f32s(&input));
            }
        }
    }

    #[test]
    fn a_node_answers_the_frame_object_it_was_given_as_it_left_it() {
        let _alone = ALONE.lock();
        let mut untouched = child("        return {'out': data}");
        let mut written = child("        data.data[0] = -5\n        return {'out': data}");
        for len in SIZES {
            let input = frame(len, 4.0);
            assert_eq!(f32s(&run(&mut untouched, &input)), f32s(&input), "a frame handed back as it came ({len} values)");
            let mut expected = f32s(&input);
            expected[0] = -5.0;
            assert_eq!(f32s(&run(&mut written, &input)), expected, "a frame written in place and handed back ({len} values)");
            assert_eq!(f32s(&input)[0], 4.0, "the sender's frame ({len} values)");
        }
    }

    #[test]
    fn one_child_reads_the_frame_another_made() {
        let _alone = ALONE.lock();
        let mut first = child("        return {'out': data.data + 1}");
        let mut second = child("        return {'out': data.data.astype(np.float64) * 3}");
        for len in SHARED {
            for round in 0..10 {
                let input = frame(len, round as f32);
                let between = run(&mut first, &input);
                let out = run(&mut second, &between);
                assert_eq!(f32s(&out), f32s(&input).iter().map(|v| (v + 1.0) * 3.0).collect::<Vec<_>>(), "round {round} ({len} values)");
            }
        }
        // The first is gone: the frame it made is still the session's to read and to send on.
        let input = frame(LONG, 5.0);
        let between = run(&mut first, &input);
        drop(first);
        assert_eq!(f32s(&run(&mut second, &between)), f32s(&input).iter().map(|v| (v + 1.0) * 3.0).collect::<Vec<_>>(), "a frame whose maker is gone");
        let mut third = child("        return {'out': data.data * 1}");
        assert_eq!(f32s(&run(&mut third, &between)), f32s(&between), "and a child that never read its maker's segment opens it");
    }

    #[test]
    fn a_session_that_ends_leaves_no_segment_it_read_of_a_child() {
        let _alone = ALONE.lock();
        // A session of its own, after the process's: a pool that closes ends every frame of
        // its session, and a sweep takes the names of a session nobody holds.
        goofi_tests::session_id();
        let _sole = goofi_tests::sole_session();
        let session = goofi_supervisor::session::Session::hold().expect("a session");
        let id = session.id().to_string();
        let hub = std::sync::Arc::new(goofi_transport::Hub::new(&id));
        let mut node = child_in(hub.clone(), "        return {'out': data.data + 1}");
        let out = run(&mut node, &frame(LONG, 1.0));
        drop(node);
        hub.pool().close();
        // Linux lists the names; no other system does.
        let prefix = goofi_supervisor::session::shm_prefix(&id);
        if let Ok(names) = std::fs::read_dir("/dev/shm") {
            let left: Vec<_> = names.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| name.starts_with(&prefix)).collect();
            assert!(left.is_empty(), "the session's names are gone: {left:?}");
        }
        assert_eq!(f32s(&out)[..2], [2.0, 3.0], "and a frame still held reads on");
    }

    #[test]
    fn a_pool_writes_a_frame_into_a_segment_nobody_holds_and_lets_an_idle_one_go() {
        goofi_tests::walled_home();
        // A pool of its own, under a number no exchange of this run reaches.
        const OWN: u64 = 0xf_ffff;
        let pool = goofi_transport::Pool::of_child(&goofi_tests::session_id(), OWN);
        let at = |lease: &mut goofi_transport::Lease| lease.bytes_mut().as_ptr() as usize;

        let mut first = pool.lease(400_000).expect("a segment");
        let first_at = at(&mut first);
        let held = first.share();
        let mut second = pool.lease(400_000).expect("a second segment");
        let second_at = at(&mut second);
        assert_ne!(second_at, first_at, "a segment somebody holds is not written again");
        drop((held, second));
        // Both are free: the next two frames of the size take them, and no third is made.
        let (mut a, mut b) = (pool.lease(300_000).expect("a segment"), pool.lease(300_000).expect("a segment"));
        let mut taken = [at(&mut a), at(&mut b)];
        taken.sort();
        let mut free = [first_at, second_at];
        free.sort();
        assert_eq!(taken, free, "a free segment is written again");
        drop((a, b));
        // A frame of at most half the size takes a smaller segment, and the large ones go idle.
        let mut small = pool.lease(100_000).expect("a smaller segment");
        assert!((100_000..200_000).contains(&small.bytes_mut().len()), "a segment of the frame's own size");
        if segments(OWN).is_some() {
            assert_eq!(segments(OWN), Some(3));
            goofi_tests::until("the two idle segments to go", || {
                pool.trim();
                (segments(OWN) == Some(1)).then_some(())
            });
        }
        drop((small, pool));
        if segments(OWN).is_some() {
            assert_eq!(segments(OWN), Some(0), "a pool's segments go with it");
        }
    }
}

/// TEMPORARY PROBE, removed by the next commit: what this system answers to each way of mapping
/// a POSIX shared memory object, five times each, printed past the test harness's capture.
#[cfg(unix)]
#[test]
fn probe_what_a_private_mapping_of_a_shared_memory_object_answers() {
    use std::ffi::CString;
    const LEN: usize = 1 << 20;
    #[cfg(target_os = "macos")]
    extern "C" {
        static mach_task_self_: u32;
        #[allow(clippy::too_many_arguments)]
        fn mach_vm_remap(target: u32, address: *mut u64, size: u64, mask: u64, flags: i32, source: u32, from: u64, copy: u32, cur: *mut i32, max: *mut i32, inherit: u32) -> i32;
    }
    let errno = || std::io::Error::last_os_error().to_string();
    // SAFETY: every call below is on a descriptor or a mapping this function made, of LEN bytes.
    let map = |fd: i32, prot: i32, how: i32| unsafe {
        let at = libc::mmap(std::ptr::null_mut(), LEN, prot, how, fd, 0);
        if at == libc::MAP_FAILED { Err(errno()) } else { Ok(at as *mut u8) }
    };
    // Whether a write to the view stays out of the object, and whether a later write to the
    // object shows in a page of the view that nobody wrote.
    let behaves = |view: *mut u8, object: *mut u8| unsafe {
        *object = 1;
        *object.add(8192) = 1;
        let reads = *view == 1;
        *view = 7;
        let own = *object == 1;
        *object.add(8192) = 2;
        format!("ok: reads the object {reads}, a write stays its own {own}, a later write to the object shows in an unwritten page {}", *view.add(8192) == 2)
    };
    let rw = libc::PROT_READ | libc::PROT_WRITE;
    let mut said: Vec<(&str, String)> = Vec::new();
    for round in 0..5 {
        let name = CString::new(format!("/gfp{:x}r{round}", std::process::id())).unwrap();
        // SAFETY: a valid C string; the descriptors are closed and the name unlinked below.
        let (made, again) = unsafe {
            let made = libc::shm_open(name.as_ptr(), libc::O_CREAT | libc::O_EXCL | libc::O_RDWR, 0o600);
            assert!(made >= 0 && libc::ftruncate(made, LEN as libc::off_t) == 0, "the object is made: {}", errno());
            (made, libc::shm_open(name.as_ptr(), libc::O_RDWR, 0))
        };
        said.push(("private, as the first mapping of the object", map(made, rw, libc::MAP_PRIVATE).map(|_| "ok".to_string()).unwrap_or_else(|e| e)));
        let object = map(made, rw, libc::MAP_SHARED);
        said.push(("shared (control)", object.clone().map(|_| "ok".to_string()).unwrap_or_else(|e| e)));
        let object = object.expect("the shared mapping");
        said.push(("private, read and write, a second descriptor (what goofi asks)", map(again, rw, libc::MAP_PRIVATE).map(|view| behaves(view, object)).unwrap_or_else(|e| e)));
        said.push(("private, read only", map(again, libc::PROT_READ, libc::MAP_PRIVATE).map(|_| "ok".to_string()).unwrap_or_else(|e| e)));
        #[cfg(target_os = "macos")]
        // SAFETY: a remap of the mapping above into this task, at an address the kernel picks.
        unsafe {
            let (mut at, mut cur, mut max) = (0u64, 0i32, 0i32);
            let answer = mach_vm_remap(mach_task_self_, &mut at, LEN as u64, 0, 1, mach_task_self_, object as u64, 1, &mut cur, &mut max, 1);
            let text = if answer == 0 { format!("protection {cur}/{max}, {}", behaves(at as *mut u8, object)) } else { format!("kern_return {answer}") };
            said.push(("mach_vm_remap with copy, of the shared mapping", text));
        }
        let path = std::env::temp_dir().join(format!("gfp{:x}r{round}", std::process::id()));
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).expect("a file");
        file.set_len(LEN as u64).expect("its length");
        let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
        let of_file = map(fd, rw, libc::MAP_SHARED).and_then(|object| map(fd, rw, libc::MAP_PRIVATE).map(|view| behaves(view, object)));
        said.push(("private, of a regular file (control)", of_file.unwrap_or_else(|e| e)));
        let _ = std::fs::remove_file(&path);
        // SAFETY: closing and unlinking what this round made; the mappings go with the process.
        unsafe {
            libc::close(made);
            libc::close(again);
            libc::shm_unlink(name.as_ptr());
        }
    }
    let mut lines = format!("\nPROBE {} {}\n", std::env::consts::OS, std::env::consts::ARCH);
    let mut kinds: Vec<&str> = said.iter().map(|(kind, _)| *kind).collect();
    kinds.dedup();
    kinds.truncate(said.len() / 5);
    for kind in kinds {
        let answers: Vec<&String> = said.iter().filter(|(k, _)| *k == kind).map(|(_, a)| a).collect();
        let same = answers.iter().all(|a| *a == answers[0]);
        lines += &format!("PROBE {kind}: {} of 5 the same: {}\n", if same { 5 } else { 0 }, answers[0]);
    }
    // What a reader pays for memory of its own of each size: a copy out to fresh memory against
    // a view of its own, with every page read, and with every page written. Median of seven.
    for mb in [1usize, 4, 16, 64] {
        let len = mb << 20;
        let name = CString::new(format!("/gfp{:x}c{mb}", std::process::id())).unwrap();
        // SAFETY: a valid C string; a shared mapping of `len` bytes, filled so that every page is there.
        let (fd, object) = unsafe {
            let fd = libc::shm_open(name.as_ptr(), libc::O_CREAT | libc::O_EXCL | libc::O_RDWR, 0o600);
            assert!(fd >= 0 && libc::ftruncate(fd, len as libc::off_t) == 0, "the object is made: {}", errno());
            let object = libc::mmap(std::ptr::null_mut(), len, rw, libc::MAP_SHARED, fd, 0);
            assert!(object != libc::MAP_FAILED, "{}", errno());
            std::ptr::write_bytes(object as *mut u8, 1, len);
            (fd, object as *mut u8)
        };
        // SAFETY: `at` is `len` bytes that this function mapped or allocated.
        let touch = |at: *mut u8, write: bool| unsafe {
            let (mut sum, mut i) = (0u8, 0);
            while i < len {
                if write { *at.add(i) = 3 } else { sum = sum.wrapping_add(*at.add(i)) }
                i += 4096;
            }
            std::hint::black_box(sum);
        };
        // SAFETY: a view of the object's `len` bytes that is this process's own, unmapped below.
        let view = || unsafe {
            #[cfg(target_os = "macos")]
            {
                let (mut at, mut cur, mut max) = (0u64, 0i32, 0i32);
                assert_eq!(mach_vm_remap(mach_task_self_, &mut at, len as u64, 0, 1, mach_task_self_, object as u64, 1, &mut cur, &mut max, 1), 0);
                at as *mut u8
            }
            #[cfg(not(target_os = "macos"))]
            {
                let at = libc::mmap(std::ptr::null_mut(), len, rw, libc::MAP_PRIVATE, fd, 0);
                assert!(at != libc::MAP_FAILED, "{}", errno());
                at as *mut u8
            }
        };
        let median = |run: &dyn Fn()| {
            let mut took: Vec<f64> = (0..7).map(|_| { let t = std::time::Instant::now(); run(); t.elapsed().as_secs_f64() * 1e6 }).collect();
            took.sort_by(f64::total_cmp);
            took[3]
        };
        // SAFETY: `len` bytes copied into a fresh allocation of `len` bytes.
        let copied = |write: bool| unsafe {
            let mut own = Vec::<u8>::with_capacity(len);
            std::ptr::copy_nonoverlapping(object, own.as_mut_ptr(), len);
            own.set_len(len);
            touch(own.as_mut_ptr(), write);
        };
        // SAFETY: the view is unmapped once it was touched.
        let viewed = |write: bool| unsafe {
            let at = view();
            touch(at, write);
            libc::munmap(at.cast(), len);
        };
        let line = format!(
            "PROBE cost {mb} MB: copy out and read {:.0} us, copy out and write {:.0} us, view and read {:.0} us, view and write {:.0} us\n",
            median(&|| copied(false)), median(&|| copied(true)), median(&|| viewed(false)), median(&|| viewed(true))
        );
        lines += &line;
        // SAFETY: unmapping, closing and unlinking what this round made.
        unsafe {
            libc::munmap(object.cast(), len);
            libc::close(fd);
            libc::shm_unlink(name.as_ptr());
        }
    }
    // SAFETY: the bytes of a live string, to this process's standard error.
    unsafe { libc::write(2, lines.as_ptr().cast(), lines.len()) };
}
