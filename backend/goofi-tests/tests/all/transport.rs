//! The transport under the per-node runtime: a slot's one cell, and what a crashed session leaves.
//! Every test picks its own [`Uid`] and [`instance`] scopes the names by pid.

use goofi_core::Data;
use goofi_graph::Uid;
use goofi_tests::{f32s, Goofi};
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

/// A frame made for the viewers alone, smaller or in their 8 bits, can be on its way while a wire is
/// made: the node behind that wire takes none, and keeps the frame it holds.
#[test]
fn a_node_takes_no_frame_that_was_made_for_the_viewers() {
    let g = Goofi::new();
    // A source that never runs: this test is what publishes on its slot.
    let (silent, echo) = (g.add("_TestSetupFail"), g.add("_TestEcho"));
    g.link(silent, "out", echo, "input");
    // Run by its own timer, so a run that takes nothing shows too.
    g.set_param(echo, "common", "autotrigger", 1.0);
    let slot = goofi_tests::hub().publisher(&goofi_bridge::output_service_of(&g.state.graph(), silent, "out"), false);
    let probe = g.probe(echo, "out");
    let holds = |want: f32| g.until("the node to take a frame", |_| probe.latest().filter(|d| f32s(d) == [want]));
    g.until("the node to read the slot", |_| (slot.readers() > 0).then_some(()));
    slot.publish(Payload::Data(Data::number(1.0)));
    holds(1.0);
    let encoded = goofi_codec::encode(&Data::number(3.0)).unwrap();
    for theirs in [Payload::View(Data::number(2.0)), Payload::Wire(encoded.into())] {
        slot.publish(theirs);
        // The first run from here can be under way already, and the second starts after it.
        let from = probe.count();
        g.until("two more runs", |_| (probe.count() > from + 1).then_some(()));
        assert_eq!(f32s(&probe.latest().unwrap()), [1.0], "the node still holds its own frame");
    }
    slot.publish(Payload::Data(Data::number(4.0)));
    holds(4.0);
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
    let build = goofi_build::built(sdk, &path).expect("the boot built it");
    let intro = goofi_core::node::parse_introspection(&goofi_build::load(&build).expect("it loads").describe).unwrap();
    let manifest = goofi_core::node::manifest_of(name, &intro).unwrap();
    let (factory, tier) = goofi_runtime::hosted::factory(goofi_tests::hub(), build, None, manifest).unwrap();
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
    use goofi_core::texture::{PixelFormat, Pixels, Texture};
    use goofi_core::{Data, Meta};
    use goofi_runtime::python::subproc::{subproc_in, RemoteNode};
    use goofi_tests::f32s;

    /// How many values a frame has for each way it crosses to a child: in the message, and in a
    /// segment, where the child reads it.
    const SIZES: [usize; 2] = [3, LONG];
    const LONG: usize = 100_000;

    fn frame(len: usize, value: f32) -> Data {
        let bytes: Vec<u8> = (0..len).flat_map(|i| (value + (i % 7) as f32).to_le_bytes()).collect();
        Data::array_f32(vec![len], bytes, Meta::new()).unwrap()
    }

    /// A Python node in a child of the node environment's interpreter, running `process`.
    fn child(process: &str) -> RemoteNode {
        child_in(goofi_tests::hub(), process)
    }

    fn child_in(hub: std::sync::Arc<goofi_transport::Hub>, process: &str) -> RemoteNode {
        RemoteNode::new(spawned(hub, DATA, process), vec![("data", false)])
    }

    /// The one input most of these nodes have: its declaration, and its name in `process`.
    const DATA: (&str, &str) = ("'data': goofi.DataType.ARRAY", "data");

    /// The child itself, with `inputs`, to call with requests and to read its answers when the
    /// situation says.
    fn spawned(hub: std::sync::Arc<goofi_transport::Hub>, (inputs, names): (&str, &str), process: &str) -> goofi_runtime::hosted::Spawned {
        goofi_tests::walled_home();
        let python = goofi_supervisor::layout::venv_python(&goofi_supervisor::layout::runtime().python(goofi_supervisor::layout::PythonEnv::Nodes)).expect("the node environment");
        let source = format!(
            "import goofi\nimport numpy as np\nclass Probe(goofi.SignalNode):\n    INPUTS = {{{inputs}}}\n    OUTPUTS = {{'out': goofi.DataType.ARRAY}}\n    def setup(self):\n        self.kept = None\n    def process(self, {names}):\n{process}\n"
        );
        subproc_in(hub, python.display().to_string(), source, Vec::new())
    }

    fn run(node: &mut RemoteNode, input: &Data) -> Data {
        let (result, out) = goofi_tests::run_once(node, &[("data", Some(input.clone()))], &Default::default(), &ParamGroups::new());
        result.unwrap_or_else(|e| panic!("the node did not run: {}; {}", e.0, goofi_tests::said()));
        out.expect("an output")
    }

    /// The names of the session `id`'s segments, after its prefix: a frame's is its pool (`m`,
    /// the session's own, or a child's number and `p`) and its serial. Linux lists them; no
    /// other system does.
    fn names(id: &str) -> Option<Vec<String>> {
        let prefix = goofi_supervisor::session::shm_prefix(id);
        let all = std::fs::read_dir("/dev/shm").ok()?.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
        Some(all.filter_map(|name| name.strip_prefix(&prefix).map(str::to_string)).collect())
    }

    /// How many segments of the session the pool `pool` has made.
    fn segments(pool: u64) -> Option<usize> {
        Some(names(&goofi_tests::session_id())?.iter().filter(|name| name.starts_with(&format!("{pool:x}p"))).count())
    }

    #[test]
    fn a_node_reads_its_input_where_it_lies_and_writes_a_copy_of_it() {
        let mut writes = child("        x = data.data\n        x *= 2\n        return {'out': x}");
        let mut copies = child("        x = data.data.copy()\n        x *= 2\n        return {'out': x}");
        let mut hands_back = child("        return {'out': data}");
        for len in SIZES {
            let input = frame(len, 1.0);
            let before = f32s(&input);
            let (refused, _) = goofi_tests::run_once(&mut writes, &[("data", Some(input.clone()))], &Default::default(), &ParamGroups::new());
            let refused = refused.expect_err("a write to an input is refused").0;
            assert!(refused.contains("read-only") && refused.contains("data.data.copy()"), "the refusal says how to write an input ({len} values): {refused}");
            assert_eq!(f32s(&run(&mut copies, &input)), before.iter().map(|v| v * 2.0).collect::<Vec<_>>(), "a copy is the node's to write ({len} values)");
            assert_eq!(f32s(&run(&mut hands_back, &input)), before, "a frame handed back as it came ({len} values)");
            assert_eq!(f32s(&input), before, "and the frame the node was sent stays as it was ({len} values)");
        }
        // A texture's pixels cross as an array's samples do.
        const PICTURE: (&str, &str) = ("'data': goofi.DataType.TEXTURE", "data");
        let node = |process: &str| RemoteNode::new(spawned(goofi_tests::hub(), PICTURE, process), vec![("data", false)]);
        let mut writes = node("        data.data.numpy()[0] = 0\n        return {'out': data.data.numpy()}");
        let mut copies = node("        x = data.data.numpy().copy()\n        x[0] = 0\n        return {'out': x}");
        let mut hands_back = node("        return {'out': data.data.numpy()}");
        for height in [2, 300] {
            let (width, stride) = (100u32, 320usize);
            let bytes: Vec<u8> = (0..height * stride).map(|i| if i % stride < 300 { (i % 251) as u8 } else { 99 }).collect();
            let pixels = Pixels { width, height: height as u32, stride, format: PixelFormat::Rgb8, bytes: bytes.into() };
            let shown: Vec<f32> = pixels.rows().flatten().map(|v| f32::from(*v)).collect();
            let input = Data::texture(Texture::Pixels(pixels), Meta::new()).unwrap();
            let (refused, _) = goofi_tests::run_once(&mut writes, &[("data", Some(input.clone()))], &Default::default(), &ParamGroups::new());
            assert!(refused.is_err_and(|e| e.0.contains("read-only")), "a write to a picture is refused ({height} rows)");
            assert_eq!(f32s(&run(&mut hands_back, &input)), shown, "the pixels without the padding ({height} rows)");
            assert_eq!(f32s(&run(&mut copies, &input))[300..], shown[300..], "a copy is the node's to write ({height} rows)");
        }
    }

    #[test]
    fn an_input_a_node_keeps_stays_as_it_came_and_its_segment_is_free_when_the_node_lets_go() {
        // A session of its own, so that its segments are this situation's alone.
        goofi_tests::session_id();
        let _sole = goofi_tests::sole_session();
        let session = goofi_supervisor::session::Session::hold().expect("a session");
        let hub = std::sync::Arc::new(goofi_transport::Hub::new(session.id()));
        // How many segments each pool of the session has made, where the system lists them.
        let made = || {
            let mut made = std::collections::BTreeMap::<String, usize>::new();
            for name in names(session.id())? {
                if let Some(pool) = name.find(['m', 'p']) {
                    *made.entry(name[..=pool].to_string()).or_default() += 1;
                }
            }
            Some(made)
        };
        // A frame a node hands back is free when its readers here are gone: the next one lies
        // in its segment.
        let mut hands_back = child_in(hub.clone(), "        return {'out': data}");
        for round in 0..4 {
            let input = frame(LONG, round as f32);
            assert_eq!(f32s(&run(&mut hands_back, &input)), f32s(&input), "round {round} hands its frame back");
        }
        if let Some(made) = made() {
            assert_eq!(made.values().copied().collect::<Vec<_>>(), [1], "four frames handed back lay in one segment: {made:?}");
        }
        // A node that keeps every third input through three answers, and answers the one it
        // keeps. Each frame is gone here before the next is made: only the node reads it then.
        // The frames are this process's, and then those another child made.
        let mut keeps = child_in(hub.clone(), "        if self.kept is None or self.kept[0] == 3:\n            self.kept = [0, data.data]\n        self.kept[0] += 1\n        return {'out': self.kept[1]}");
        let mut makes = child_in(hub.clone(), "        return {'out': data.data + 1}");
        for through in [false, true] {
            let mut kept = Vec::new();
            for round in 0..9 {
                let input = frame(LONG, round as f32 * 10.0);
                let input = if through { run(&mut makes, &input) } else { input };
                if round % 3 == 0 {
                    kept = f32s(&input);
                }
                assert_eq!(f32s(&run(&mut keeps, &input)), kept, "round {round} answers the frame the node keeps (through a child: {through})");
            }
            // The node reads the frame it keeps where it lies: this process's pool holds that
            // segment for it, and one for the next frame.
            if let (false, Some(made)) = (through, made()) {
                assert_eq!(made["m"], 2, "the kept frame lies in this process's pool: {made:?}");
            }
        }
        // The kept frame's segment and one for the next frame, in every pool.
        if let Some(made) = made() {
            assert!(made.values().all(|segments| *segments <= 2), "a frame the node let go of left its segment free: {made:?}");
        }
    }

    #[test]
    fn a_frame_a_node_lets_go_of_as_it_answers_it_is_held_until_the_answer_is_read() {
        use goofi_codec::rpc;
        use goofi_runtime::loaded::Call;
        // A session of its own, so that its pool holds this situation's frames alone.
        goofi_tests::session_id();
        let _sole = goofi_tests::sole_session();
        let session = goofi_supervisor::session::Session::hold().expect("a session");
        let hub = std::sync::Arc::new(goofi_transport::Hub::new(session.id()));
        // Each call answers the frame of the call before it, which the node then keeps no more.
        let mut child = spawned(hub.clone(), DATA, "        last, self.kept = self.kept, data\n        return {'out': data if last is None else last}");
        child.call(0.0, &[&rpc::encode_setup_request(&ParamGroups::new()).expect("a setup")]).expect("the setup's answer");
        let mut ask = |frame: &Data| {
            let request = rpc::encode_request(&[("data", "", frame)], &**hub.pool()).expect("a request");
            child.call(0.0, &request.iter().map(|run| &**run).collect::<Vec<_>>()).expect("an answer")
        };
        let first = frame(LONG, 1.0);
        let was = f32s(&first);
        ask(&first);
        drop(first);
        // The answer names the first frame, and nothing here has it. Before the answer is read,
        // another thread's frame takes a segment nobody holds.
        let answer = ask(&frame(LONG, 50.0));
        let _other = hub.pool().copy(&vec![0; LONG * 4]).expect("a frame");
        let Ok(rpc::Response::Process(answer)) = rpc::decode_response(answer, &**hub.pool()) else { panic!("the node did not run: {}", goofi_tests::said()) };
        let [(_, rpc::Output::Frame(out))] = &answer.outputs[..] else { panic!("one frame is the answer") };
        assert_eq!(f32s(out), was, "the frame the node answered is as it came");
    }

    #[test]
    fn a_frame_of_a_slot_of_many_that_a_node_answers_is_that_frame() {
        let slots = ("'first': goofi.DataType.ARRAY, 'many': goofi.InputSlot(goofi.DataType.ARRAY, multi=True)", "first, many");
        let mut node = RemoteNode::new(spawned(goofi_tests::hub(), slots, "        return {'out': many[1][1]}"), vec![("first", false), ("many", true)]);
        for len in SIZES {
            let [first, second, third] = [1.0, 2.0, 3.0].map(|value| frame(len, value));
            let many = [("many", vec![("x.out".to_string(), second), ("y.out".to_string(), third.clone())])].into_iter().collect();
            let (result, out) = goofi_tests::run_once(&mut node, &[("first", Some(first))], &many, &ParamGroups::new());
            result.unwrap_or_else(|e| panic!("the node did not run: {}; {}", e.0, goofi_tests::said()));
            assert!(out.expect("an output").same(&third), "the answer is the slot's second frame itself ({len} values)");
        }
    }

    #[test]
    fn a_write_that_looks_at_no_flag_stops_the_node_and_reaches_no_frame_it_was_sent() {
        // A write at the array's address, as a library makes that numpy's flag does not stop.
        let writes = "        import ctypes\n        if len(data.data) == 1:\n            return {'out': np.ones(100000, np.float32)}\n        ctypes.memset(data.data.__array_interface__['data'][0], 0, 4)\n        return {'out': data}";
        for own in [true, false] {
            let mut node = child(writes);
            let sent = if own { run(&mut node, &frame(1, 1.0)) } else { frame(LONG, 1.0) };
            let (stopped, _) = goofi_tests::run_once(&mut node, &[("data", Some(sent.clone()))], &Default::default(), &ParamGroups::new());
            assert!(stopped.is_err(), "the write stops the node (a frame the node made: {own})");
            assert_eq!(f32s(&sent)[0], 1.0, "and the frame is as it was (a frame the node made: {own})");
        }
    }

    #[test]
    fn one_child_reads_the_frame_another_made() {
        let mut first = child("        return {'out': data.data + 1}");
        let mut second = child("        return {'out': data.data.astype(np.float64) * 3}");
        for round in 0..10 {
            let input = frame(LONG, round as f32);
            let between = run(&mut first, &input);
            let out = run(&mut second, &between);
            assert_eq!(f32s(&out), f32s(&input).iter().map(|v| (v + 1.0) * 3.0).collect::<Vec<_>>(), "round {round}");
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
        if let Some(left) = names(&id) {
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
