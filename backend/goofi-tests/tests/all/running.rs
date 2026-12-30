//! The graph in use: nodes run, stream, fail, recover, and pace themselves — with no tick anywhere.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use goofi_tests::fixtures::Latch;
use goofi_tests::{eventually, f32s, Goofi, Viewer, ep, hex, j};

/// A snapshot reply's NPY, decoded; empty when the reply holds none.
fn npy(r: &serde_json::Value) -> Vec<u8> {
    use base64::Engine;
    r["npy_b64"].as_str()
        .map(|s| base64::engine::general_purpose::STANDARD.decode(s).expect("valid base64"))
        .unwrap_or_default()
}

#[test]
fn a_chain_runs_streams_and_follows_the_params_edited_under_it() {
    let g = Goofi::new();
    let osc = g.add("LFO");
    let buf = g.add("Buffer");
    g.set_param(buf, "buffer", "unit", "samples");
    g.set_param(buf, "buffer", "size", 64);
    g.set_param(osc, "lfo", "sfreq", 64.0);
    g.set_param(osc, "lfo", "mode", "block");
    // Nothing has flowed yet, so the raw read answers null WITH the reason — and the ask itself
    // is what opens the slot's feed.
    let idle = g.call("node snapshot", j!({ "output": ep(hex(buf), "out") }));
    assert!(idle["frame"].is_null() && idle["reason"].as_str().is_some_and(|r| r.contains("emit")),
            "{idle}");
    let probe = g.probe(buf, "out"); // opened BEFORE the wire: the data services keep no history
    g.link(osc, "out", buf, "input");

    let full = g.until("the window to fill", |_| {
        probe.latest().filter(|d| f32s(d).len() == 64).map(|d| f32s(&d))
    });
    assert!(full.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "a unit sine: {:?}", &full[..4]);
    assert_eq!(probe.latest().unwrap().meta().sfreq(), Some(64.0), "sfreq rides the frame");

    g.set_param(buf, "buffer", "size", 16);
    g.until("the window to shrink under the running node", |_| {
        probe.latest().filter(|d| f32s(d).len() == 16).map(|_| ())
    });

    // The one-shot read: exactly the frame the node emitted — no subscription, no reduction, and
    // refused by naming the real slots when the address is wrong.
    let why = g.refuse("node snapshot", j!({ "output": ep(hex(buf), "psd") }));
    // `it has:` anchors the real-slot list — a bare `out` also matches "output" in the same line.
    assert!(why.contains("no output slot `psd`") && why.contains("it has: out"), "{why}");
    // Asked plainly it answers the SHAPE and the range, never the numbers: a caller reading "is
    // this emitting" pays for one line, not for a megabyte of base64.
    let seen = g.until("a 16-wide frame in the snapshot cache", |g| {
        Some(g.call("node snapshot", j!({ "output": ep(hex(buf), "out") })))
            .filter(|r| r["shape"] == j!([16]))
    });
    assert!(seen["npy_b64"].is_null(), "the plain read carries no payload: {seen}");
    let range = &seen["range"];
    for k in ["min", "max", "mean"] {
        assert!(range[k].as_f64().is_some_and(|v| v.abs() <= 1.0), "the unit sine's {k}: {seen}");
    }
    assert!(range["min"].as_f64() < range["max"].as_f64(), "a sine is not one value: {seen}");
    let snap = g.until("a 16-wide raw frame in the snapshot cache", |g| {
        Some(g.call("node snapshot", j!({ "output": ep(hex(buf), "out"), "raw": true })))
            .filter(|r| goofi_core::replay::read_npy(&npy(r)).is_ok_and(|(shape, _)| shape == [16]))
    });
    let bytes = npy(&snap);
    assert!(bytes.starts_with(b"\x93NUMPY\x01\x00"), "an NPY magic: {:?}", &bytes[..10]);
    let hlen = u16::from_le_bytes([bytes[8], bytes[9]]) as usize;
    assert_eq!((10 + hlen) % 64, 0, "the data offset is 64-aligned");
    let header = String::from_utf8_lossy(&bytes[10..10 + hlen]).to_string();
    assert!(header.contains("'descr': '<f4'") && header.contains("(16,)"), "{header}");
    let (_, raw) = goofi_core::replay::read_npy(&bytes).expect("an NPY");
    let vals: Vec<f32> = raw.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
    assert!(vals.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "the unit sine, raw: {vals:?}");
    assert_eq!(snap["meta"]["sfreq"], 64.0, "meta rides the snapshot: {snap}");
    assert!(snap["meta"]["procstart"].as_f64().is_some(), "…and so does the frame's run: {snap}");

    // A frame also says where it left from and which input frames it was made from — the
    // immediate ones, each by node, output, index and the run that made it.
    let late = g.add("LFO");
    let lp = g.probe(late, "out");
    let smooth = g.add("Smoothing");
    g.link(late, "out", smooth, "input");
    let sp = g.probe(smooth, "out");
    let (d, up) = g.until("a smoothed frame", |_| Some((sp.latest()?, lp.latest()?)));
    let m = d.meta();
    assert_eq!(m.origin(), Some((hex(smooth).as_str(), "out")), "a frame names the node and output it left by: {m:?}");
    let source = m.source().expect("the input frames");
    let field = |e: &goofi_core::MetaValue, k: &str| match e {
        goofi_core::MetaValue::Map(e) => e.get(k).cloned(),
        _ => None,
    };
    use goofi_core::MetaValue::{Float, Int, List, Str, Uint};
    // A count comes back off the wire signed; the engine stamps it unsigned.
    let count = |v: Option<goofi_core::MetaValue>| match v {
        Some(Uint(u)) => Some(u),
        Some(Int(i)) if i >= 0 => Some(i as u64),
        _ => None,
    };
    assert_eq!(source.keys().collect::<Vec<_>>(), vec!["input"], "one entry per input slot that held a frame: {source:?}");
    let Some(List(held)) = source.get("input") else { panic!("the input slot's frame: {source:?}") };
    let [from] = &held[..] else { panic!("one frame on a single slot: {held:?}") };
    assert_eq!(field(from, "node"), Some(Str(hex(late))), "made from the oscillator's frame: {from:?}");
    assert_eq!(field(from, "slot"), Some(Str("out".into())));
    let upstream = up.meta().index().unwrap();
    assert!(count(field(from, "index")).is_some_and(|i| i <= upstream), "{from:?} against {upstream}");
    let (Some(Float(began)), Some(Float(left))) = (field(from, "procstart"), field(from, "procend")) else { panic!("the input's run: {from:?}") };
    assert!(began <= left, "the oscillator's run ended after it began: {began} <= {left}");
    assert!(left < m.procstart().unwrap(), "the oscillator's frame left before the smoothed run began: {left} < {:?}", m.procstart());
    assert!(m.procstart().unwrap() <= m.procend().unwrap(), "the smoothed run ended after it began: {m:?}");
    assert!(field(from, "source").is_none(), "an input is named, not its history: {from:?}");
    assert!(up.meta().source().is_none(), "a frame made from no input has no source: {:?}", up.meta());
}

#[test]
fn each_way_a_node_can_fail_is_reported_and_none_of_them_stops_the_patch() {
    // Containment: `setup` runs under the graph mutex the bridge unwraps, so a panic must not poison it.
    let g = Goofi::new();
    let bad = g.add("_TestFail");
    let panics = g.add("_TestPanic");
    g.set_param(panics, "common", "max_frequency", 20.0);
    let unborn = g.add("_TestSetupFail");
    let osc = g.add("LFO");
    let buf = g.add("Buffer");
    let probe = g.probe(buf, "out");
    g.link(osc, "out", buf, "input");

    let why = g.until("the failing node's error", |g| g.error(bad));
    assert!(why.contains("the sensor is unplugged"), "the node's own words reach the client: {why}");
    let why = g.until("the panicking node's error", |g| g.error(panics));
    assert!(why.contains("panic"), "a panic is reported as an error, not as a crash: {why}");
    let why = g.until("the un-initialized node's error", |g| g.error(unborn));
    assert!(why.contains("the device did not open"), "{why}");
    assert_eq!(g.stage(unborn), "error", "a node whose setup failed does not read as healthy");
    // `_TestSetupFail` emits from `process`, so a frame is proof that it ran after setup refused.
    assert!(g.probe(unborn, "out").latest().is_none(), "process must not run against a failed setup");
    g.until("the healthy chain to keep streaming", |_| probe.latest().map(|_| ()));
    assert_eq!(g.nodes().len(), 5, "and the control plane still answers");

    // A required input refuses to run on a hole and says so; fed, the node runs and the error clears.
    let need = g.add("_TestRequired");
    let fed = g.probe(need, "out");
    g.set_param(need, "common", "autotrigger", true);
    g.set_param(need, "common", "max_frequency", 20.0);
    let why = g.until("the refusal", |g| g.error(need));
    assert!(why.contains("input"), "the refusal names the slot that is empty: {why}");
    let src = g.add("_TestCounter");
    g.link(src, "out", need, "input");
    g.until("the fed node to run", |_| fed.latest().map(|_| ()));
    assert!(g.until("the error to clear", |g| g.error(need).is_none().then_some(true)));
}

/// A node whose FIRST instance fails to boot and whose second succeeds, so a restart shows as recovery.
static FLAKY: goofi_core::node::NodeManifest =
    goofi_tests::fixtures::manifest("_TestFlaky", "fails setup once, then succeeds", &[], goofi_tests::fixtures::OUT_ARRAY, &[], true);

/// Its frames carry WHICH instance emitted them; a per-instance run count cannot say.
struct Flaky {
    generation: f32,
    n: f32,
}
impl goofi_sdk::node::Node for Flaky {
    fn setup(&mut self, _c: &mut goofi_sdk::node::NodeCtx, _p: &goofi_core::node::Params<'_>) -> goofi_sdk::node::NodeResult {
        if self.generation == 0.0 { Err("the device did not open".into()) } else { Ok(()) }
    }
    fn process(&mut self, _i: &goofi_sdk::node::Inputs<'_>, o: &mut goofi_sdk::node::Outputs<'_>,
               _c: &mut goofi_sdk::node::NodeCtx, _p: &goofi_core::node::Params<'_>) -> goofi_sdk::node::NodeResult {
        self.n += 1.0;
        let mut body = self.generation.to_le_bytes().to_vec();
        body.extend_from_slice(&self.n.to_le_bytes());
        o.set("out", goofi_core::Data::array_f32(vec![2], body, goofi_core::Meta::new()).unwrap());
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_recovers_a_node_and_the_viewer_follows_it_to_its_new_home() {
    // A rebirth publishes under a NEW service name, so a stale subscriber never errors, it just stops.
    let g = Goofi::new();
    let builds = Arc::new(AtomicUsize::new(0));
    g.register_dyn(&FLAKY, Box::new(move |_| {
        Box::new(Flaky { generation: builds.fetch_add(1, Ordering::SeqCst) as f32, n: 0.0 })
    }), &goofi_core::node::NATIVE);
    let base = g.serve().await;
    let uid = g.add("_TestFlaky");
    // Paced, so the run count steps in ones: an uncapped producer laps its own viewer.
    g.set_param(uid, "common", "max_frequency", 10.0);

    let why = tokio::task::block_in_place(|| g.until("the first instance to fail", |g| g.error(uid)));
    assert!(why.contains("the device did not open"), "{why}");

    g.call("node restart", j!({ "node": hex(uid) }));
    tokio::task::block_in_place(|| {
        g.until("the second instance to boot clean", |g| g.error(uid).is_none().then_some(()))
    });

    let mut v = Viewer::open(&base, &hex(uid), "out").await;
    assert_eq!(f32s(&v.decoded().await)[0], 1.0, "the stream is live on the recovered generation");
    let dir = tempfile::tempdir().unwrap();
    g.call("session save", j!({ "path": dir.path().join("restart.gfi").to_string_lossy() }));
    let before = goofi_bridge::output_service_of(&g.graph(), uid, "out");
    g.call("node restart", j!({ "node": hex(uid) }));
    assert_ne!(goofi_bridge::output_service_of(&g.graph(), uid, "out"), before,
               "a rebirth is a new name");
    assert_eq!(g.call("session status", j!({}))["dirty"], false, "a restart is recovery, no edit of the patch");
    // For up to one rehome interval the reducer is still listening on the dead name.
    v.until(|d| f32s(d)[0] == 2.0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_viewers_of_one_slot_share_one_reducer_and_each_gets_what_it_can_draw() {
    let g = Goofi::new();
    let base = g.serve().await;
    let osc = g.add("LFO");
    // Far more samples per frame than any viewer asks for, so there is a reduction to fold at all.
    g.set_param(osc, "lfo", "sfreq", 20000.0);
    g.set_param(osc, "lfo", "mode", "block");
    // A block holds the samples the clock advanced by, so the rate cap is what makes it big.
    g.set_param(osc, "common", "max_frequency", 20.0);
    let key = (osc, "out".to_string());

    // Every viewer passes through the undeclared state, which a slot nobody has sized answers with
    // a preview; the first frame may predate the params, so wait for one that says it was reduced.
    let mut undeclared = Viewer::open(&base, &hex(osc), "out").await;
    let preview = undeclared.until(|d| d.meta().reduced().is_some()).await;
    let raw = g.state.reducers.latest(key.clone()).expect("the slot keeps its raw frame");
    assert!(f32s(&raw).len() > goofi_core::view::UNDECLARED_MAX,
            "the fixture has to out-run the cap for the cap to be visible at all");
    assert!(f32s(&preview).len() <= goofi_core::view::UNDECLARED_MAX,
            "an undeclared viewer draws a preview, never the full frame");
    drop(undeclared);
    eventually("the undeclared viewer to leave before the counted ones arrive",
               || g.state.reducers.subscribers(&key) == 0).await;

    let spec = |max: usize| j!([{ "dtype": "array", "ndim": [["le", 2]],
                                  "reduce": [{ "dim": -1, "max": max }] }]);
    let mut wide = Viewer::open(&base, &hex(osc), "out").await;
    wide.view(spec(256)).await;
    let mut narrow = Viewer::open(&base, &hex(osc), "out").await;
    narrow.view(spec(32)).await;
    // The count separates "one reduce per frame" from "one per subscriber"; two viewers look alike.
    let mut rest = Vec::new();
    for _ in 0..4 {
        let mut v = Viewer::open(&base, &hex(osc), "out").await;
        v.view(spec(32)).await;
        rest.push(v);
    }

    // The fold takes the largest need per dim: a subsample of width W carries W samples.
    // Every one of the six is awaited: a viewer holding a folded frame is a viewer that is counted.
    for v in [&mut wide, &mut narrow].into_iter().chain(rest.iter_mut()) {
        let d = v.until(|d| f32s(d).len() == 256).await;
        assert!(d.meta().reduced().is_some(), "the frame says it is a reduction");
    }
    assert_eq!(g.state.reducers.active_slots(), 1, "six viewers, one reducer");
    assert_eq!(g.state.reducers.subscribers(&key), 6);

    // A sub-patch boundary port is a NAMING indirection over this same stream — it never runs and
    // never holds a frame — so a viewer on one has to land on the reducer already here rather than
    // opening a second on a slot that produces nothing.
    let buf = g.add("Buffer");
    g.link(osc, "out", buf, "input");
    let inst = g.group(&[hex(buf)]);
    // The group minted the port itself: the cable it cut is what a boundary port IS.
    let port = g.ports(&inst).first().cloned().expect("the cut is exposed as a port");
    let mut through = Viewer::open(&base, &port, "value").await;
    through.view(spec(32)).await;
    assert!(!f32s(&through.until(|d| !f32s(d).is_empty()).await).is_empty(),
            "the port draws the stream behind it");
    assert_eq!(g.state.reducers.active_slots(), 1, "…on the reducer that was already open");
    assert_eq!(g.state.reducers.subscribers(&key), 7);

    // An UNWIRED port is a node with no data, never a node that is absent: its socket opens and
    // idles, exactly as one on a leaf nobody has connected does. Nothing is behind it, so it joins
    // no reducer and opens none.
    let mid = g.add_in("Buffer", &inst);
    let bare = g.add_in("InArray", &inst);
    let mut pending = Viewer::open(&base, &bare, "value").await;
    pending.view(spec(32)).await;
    assert_eq!(g.state.reducers.active_slots(), 1, "nothing is behind it yet, so no second reducer");
    assert_eq!(g.state.reducers.subscribers(&key), 7, "and it joined nothing");

    // Wiring BOTH sides is what puts a stream behind it, and neither half alone does — so the
    // socket has to still be there for the second one. It then joins the reducer already serving
    // that stream, rather than staying frozen on the answer it got when it opened.
    g.call("link add", j!({ "from": ep(&bare, "value"), "to": ep(&mid, "input") }));
    assert_eq!(g.state.reducers.subscribers(&key), 7, "the inside alone feeds it nothing");
    g.call("link add", j!({ "from": ep(hex(osc), "out"), "to": ep(&inst, &bare) }));
    eventually("the open socket to join the stream its port now stands in front of",
               || g.state.reducers.subscribers(&key) == 8).await;
    assert_eq!(g.state.reducers.active_slots(), 1, "still one reducer for the one physical slot");
}

/// Run `op` on a client off this thread and answer what it returned, failing if it never returns.
fn returns<T: Send + 'static>(g: &Goofi, what: &str, op: impl FnOnce(&Goofi) -> T + Send + 'static) -> T {
    let client = g.client("test");
    let op = std::thread::spawn(move || op(&client));
    g.until(what, |_| op.is_finished().then_some(()));
    op.join().expect("the op did not panic")
}

#[test]
fn a_busy_node_never_holds_up_the_control_plane_and_never_wedges_the_exit() {
    // A node observes its halt flag only BETWEEN runs, so exit waits to a CEILING, never a join.
    // Each op below returns while a latch holds a node inside its run or its build.
    let g = Goofi::new();
    let busy = Latch::default();
    busy.busy(&g, "_TestBusy");
    let slow = g.add("_TestBusy");
    g.add("_TestBusy");
    g.until("both busy nodes inside a run", |_| (busy.inside() == 2).then_some(()));
    returns(&g, "the delete of a node inside its run", move |c| c.call("node remove", j!({ "node": hex(slow) })));

    // A Python node's build EXECUTES its module, so the honest fixture is the dyn seam a discovered
    // node arrives through, not a trivial native factory.
    let build = Latch::default();
    build.echo(&g, "_TestSlowBuild");
    let src = g.add("_TestCounter");
    let heavy = returns(&g, "the add of a node whose build is held", |c| c.add("_TestSlowBuild"));
    assert_eq!(g.stage(heavy), "creating", "a node still being built says it is being built");
    let quick = returns(&g, "an op behind the held build", |c| c.add("_TestEcho"));

    // A node is ADDRESSABLE only once ready, so this wire is planned against one that cannot hear it.
    let probe = g.probe(heavy, "out");
    g.link(src, "out", heavy, "input");
    assert_eq!(g.stage(heavy), "creating", "…and it is still building while that wire is planned");
    build.open();
    g.ready(heavy);
    g.until("the wire planned during the build to carry a frame", |_| probe.latest());
    g.call("node remove", j!({ "node": hex(quick) }));

    returns(&g, "the exit with two nodes inside a run", |c| c.graph().shutdown());
    assert_eq!(busy.inside(), 2, "the exit JOINED a busy node instead of waiting to a ceiling");
}

#[test]
fn a_pulse_reads_true_in_one_run_and_a_param_runs_its_node_only_where_it_is_told_to() {
    // A pulse is a level one run long: the run that takes it reads it true, the next reads it
    // false. A run is asked for by `common.trigger`, and by a param only with its `trigger` on.
    let g = Goofi::new();
    let n = g.add("_TestPulsed");
    let probe = g.probe(n, "out");
    let edit = |param: &str, fields: serde_json::Value| {
        let mut payload = j!({ "node": hex(n), "param": param });
        payload.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        g.call("node param edit", payload)
    };
    let fire = |param: &str| g.call("node param request", j!({ "node": hex(n), "param": param, "request": "pulse" }));
    let counts = |runs: f32, highs: f32| g.until(&format!("run {runs} with {highs} high"), |_| probe.latest().filter(|d| f32s(d) == [runs, highs]));

    // The pulse alone runs nothing and waits; the run that comes reads it true, once.
    fire("gate/fire");
    fire("common/trigger");
    counts(1.0, 1.0);
    fire("common/trigger");
    counts(2.0, 1.0);

    // A param edit runs nothing. Told to run the node, the param runs it for the move the node
    // has not read, in whatever order the two reach the node, and for each move after.
    edit("gate/level", j!({ "value": 0.25 }));
    assert!(g.stays(|_| probe.latest().is_some_and(|d| f32s(&d) == [2.0, 1.0])), "a param not told to runs nothing");
    edit("gate/level", j!({ "trigger": true }));
    assert_eq!(g.doc()["nodes"][hex(n)]["params"]["gate"]["level"]["trigger"], j!(true));
    counts(3.0, 1.0);
    edit("gate/level", j!({ "value": 0.5 }));
    counts(4.0, 1.0);
    // A pulse told to run the node is read by the run it asks for.
    edit("gate/fire", j!({ "trigger": true }));
    fire("gate/fire");
    counts(5.0, 2.0);
    // Turned off, the record is gone and the param is a value again.
    edit("gate/level", j!({ "trigger": false }));
    assert!(g.doc()["nodes"][hex(n)]["params"]["gate"]["level"]["trigger"].is_null(), "{}", g.doc()["nodes"][hex(n)]["params"]);
    edit("gate/level", j!({ "value": 0.75 }));
    fire("gate/fire");
    counts(6.0, 3.0);
    let why = g.refuse("node param edit", j!({ "node": hex(n), "param": "gate/level", "trigger": "yes" }));
    assert!(why.contains("expected a boolean"), "{why}");
    // A value given beside the flag is the source from here on, as a value given alone is.
    edit("gate/level", j!({ "expression": "0.25" }));
    edit("gate/level", j!({ "value": 0.5, "trigger": true }));
    let held = g.doc()["nodes"][hex(n)]["params"]["gate"]["level"].clone();
    assert_eq!((&held["mode"], &held["trigger"]), (&j!("constant"), &j!(true)), "{held}");
    // The flag is the document's: an undo takes the edit back whole, and a redo gives it again.
    let flag = |g: &Goofi| g.doc()["nodes"][hex(n)]["params"]["gate"]["level"]["trigger"].clone();
    g.call("undo", j!({}));
    assert_eq!(flag(&g), j!(null));
    g.call("redo", j!({}));
    assert_eq!(flag(&g), j!(true));
    // A clear takes the flag with what the node holds, on a pulse too.
    edit("gate/fire", j!({ "trigger": true }));
    g.call("node baseline", j!({ "node": hex(n) }));
    let base = g.graph().baseline(n).cloned().unwrap();
    assert_eq!((&base["gate/level"]["trigger"], &base["gate/fire"]["trigger"]), (&j!(true), &j!(true)), "{base}");
}

#[test]
fn a_pulse_fires_from_the_op_and_from_a_rising_edge_and_holds_no_value() {
    // A pulse is a REQUEST: the op makes it once, a source makes it on every rising edge, and
    // neither leaves a value behind.
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(goofi_tests::FirstVar::default()));
    let n = g.add("_TestResettable");
    let gate = g.add("_TestScalar");
    let gate_name = g.doc()["nodes"][hex(gate)]["name"].as_str().expect("a minted name").to_string();
    g.set_param(n, "common", "max_frequency", 50.0);
    g.ready(n);
    g.ready(gate);
    let probe = g.probe(n, "out");
    let past = |c: f32| probe.latest().map(|d| f32s(&d)[0]).is_some_and(|v| v > c);
    let under = |c: f32| probe.latest().map(|d| f32s(&d)[0]).is_some_and(|v| v < c);
    g.until("a count past twenty", |_| past(20.0).then_some(()));

    // The op fires it: the count starts over, and the document leaf holds no value.
    g.call("node param request", j!({ "node": hex(n), "param": "count/reset", "request": "pulse" }));
    g.until("the count to start over", |_| under(20.0).then_some(()));
    let leaf = g.doc()["nodes"][hex(n)]["params"]["count"]["reset"].clone();
    assert!(leaf["value"].is_null(), "a pulse holds no value: {leaf}");
    let why = g.refuse("node param edit",
                       j!({ "node": hex(n), "param": "count/reset", "value": true }));
    assert!(why.contains("pulse"), "{why}");
    let why = g.refuse("node param request", j!({ "node": hex(n), "param": "common/max_frequency", "request": "pulse" }));
    assert!(why.contains("not a pulse"), "{why}");

    // A reference on a pulse is a gate, and a low one fires nothing.
    g.bind(n, "count", "reset", format!("nd('{gate_name}')"));
    g.until("the count to climb under a low gate", |_| past(20.0).then_some(()));

    // The gate rises and the pulse fires ONCE: the count starts over, then climbs clear of where
    // it was — which a gate firing on every run could never let it do.
    g.set_param(gate, "control", "value", 1.0);
    g.until("the reset the rising edge fired", |_| under(20.0).then_some(()));
    g.until("the count to climb clear of that reset", |_| past(40.0).then_some(()));
}
