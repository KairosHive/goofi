//! What a browser tab meets: the socket, the replica, the file door, the tab — and the origin guard before them.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use goofi_tests::fixtures::{manifest, OUT_ARRAY};
use goofi_tests::{f32s, hex, host, http, j, panels, tool, Client, Goofi, Message, Uid, Viewer, Ws, WAIT};
use serde_json::Value;

#[tokio::test]
async fn a_tab_is_greeted_with_the_session_frame_and_the_palette_it_can_build_from() {
    // The `hello` carries the runtime overlay, the one per-node truth the doc never holds.
    static DISCOVERED: goofi_core::node::NodeManifest =
        manifest("DiscoveredPyNode", "a runtime type registered before serving", &[], OUT_ARRAY, &[], true);
    let g = Goofi::new();
    g.register_dyn(&DISCOVERED, Box::new(|_| unreachable!()), &goofi_core::node::NATIVE);
    let base = g.serve().await;
    let (mut c, hello) = Client::connect(&base).await;

    assert_eq!(hello["protocol_version"], goofi_bridge::schemas::PROTOCOL_VERSION);
    assert!(hello["instance_id"].is_string());
    assert!(hello["runtime"].as_object().is_some_and(|m| m.is_empty()), "{hello}");

    let types = c.call("library list", j!({})).await["types"].as_array().cloned().unwrap();
    for want in ["signal:LFO", "signal:Buffer", "signal:DiscoveredPyNode"] {
        // Two shipped nodes, loaded from the artifacts built into the binary, beside a scanned one.
        assert!(types.iter().any(|t| t["type"] == want), "`{want}` is missing: {types:?}");
    }
    assert!(!types.iter().any(|t| t["type"] == "signal:_TestEcho"), "test nodes stay out of the palette");

    let uid = c.call("node add", j!({ "type": "LFO", "pos": [10.0, 20.0] })).await["uid"]
        .as_str().unwrap().to_string();
    c.until_doc(|d| d.to_json()["nodes"][&uid]["pos"] == j!([10.0, 20.0])).await;

    let mut v = Viewer::open(&base, &uid, "out").await;
    let frame = v.frame().await;
    assert_eq!((&frame[0..4], frame[4]), (&b"GOOF"[..], 0), "magic, ARRAY tag");
    let mut bad = Viewer::open(&base, &uid, "nope").await;
    assert_eq!(bad.close_code().await, Some(4004));

    // Step: an image viewer asks for 8-bit texels and is served them — a quarter of the bytes,
    // a colour frame over the [0, 1] the viewer clamps to anyway.
    let img = g.add_ready("_TestImage");
    let mut v8 = Viewer::open(&base, &hex(img), "out").await;
    v8.view(j!([{ "dtype": "array", "ndim": [], "reduce": [], "depth": "u8" }])).await;
    let frame = v8.raw_until(|dtype, shape| dtype == "|u1" && shape == [4, 4, 3]).await;
    let (tag, meta, body) = goofi_codec::split_frame(&frame).unwrap();
    assert_eq!(tag, 0, "an ARRAY frame, whatever its texel width");
    let (_, _, texels) = array_body(body);
    assert_eq!(texels.len(), 48, "one byte per sample, not four");
    assert_eq!((texels[0], texels[1], texels[2]), (0, 255, 128), "(0,0) is r=0, g=1, b=0.5");
    assert_eq!((texels[45], texels[46]), (255, 0), "(3,3) is r=1, g=0");
    assert_eq!(depth_range(meta), (0.0, 1.0), "a colour frame spans the convention");

    // Step: a second viewer that draws only f32 folds the ONE stream back for both of them,
    // and the stream returns to 8-bit when that viewer leaves.
    let mut v32 = Viewer::open(&base, &hex(img), "out").await;
    v32.view(j!([{ "dtype": "array", "ndim": [], "reduce": [] }])).await;
    v8.raw_until(|dtype, _| dtype == "<f4").await;
    drop(v32);
    v8.raw_until(|dtype, _| dtype == "|u1").await;

    // Step: a frame that is not a colour one quantizes over ITS OWN range, and carries it, so a
    // viewer can map a texel back to what the node emitted.
    g.set_param(img, "control", "gray", true);
    let frame = v8.raw_until(|dtype, shape| dtype == "|u1" && shape == [4, 4]).await;
    let (_, meta, body) = goofi_codec::split_frame(&frame).unwrap();
    let (_, _, texels) = array_body(body);
    assert_eq!(depth_range(meta), (-2.0, 2.0), "a gray frame spans its own");
    assert_eq!((texels[0], texels[15]), (0, 255), "both ends of the frame's own range");

    // Step: the depth rides BESIDE an axis reduction, which is what a real image viewer asks for
    // — its box is a reduction of both picture axes — so neither block displaces the other.
    g.set_param(img, "control", "gray", false);
    v8.view(j!([{ "dtype": "array", "ndim": [],
                  "reduce": [{ "dim": 0, "max": 2 }], "aspect": true, "depth": "u8" }])).await;
    let frame = v8.raw_until(|dtype, shape| dtype == "|u1" && shape == [2, 4, 3]).await;
    let (_, meta, _) = goofi_codec::split_frame(&frame).unwrap();
    assert_eq!(depth_range(meta), (0.0, 1.0), "the colour range survives the reduction");
    let axis = at(&reduced(meta), "0").expect("the reduced axis stands beside the depth");
    assert_eq!(at(&axis, "orig_len").and_then(|v| v.as_u64()), Some(4));

    // Step: a line viewer draws half floats and is served them — half the bytes of the f32
    // subsample — and the codec widens them back to the f32 the producer emitted.
    v.view(j!([{ "dtype": "array", "ndim": [],
                 "reduce": [{ "dim": -1, "max": 8 }], "depth": "f16" }])).await;
    let frame = v.raw_until(|dtype, _| dtype == "<f2").await;
    let (_, _, body) = goofi_codec::split_frame(&frame).unwrap();
    let (_, shape, halves) = array_body(body);
    assert_eq!(halves.len(), 2 * shape.iter().product::<usize>(), "two bytes per sample, not four");
    let back = goofi_codec::decode(&frame).expect("the half-float hop decodes");
    let goofi_core::Value::Array(a) = back.value() else { panic!("an array") };
    assert!(a.as_bytes().as_chunks::<4>().0.iter().all(|b| f32::from_le_bytes(*b).abs() <= 1.0),
            "a unit LFO's samples, widened");

    // Step: a page that declares a slow display is served no faster than it paints, however fast
    // the node emits; the bound is an upper one, which a loaded runner can only undercut.
    g.set_param(Uid::from_hex(&uid).unwrap(), "common", "max_frequency", 200.0);
    v.view_at(j!([]), 4.0).await;
    v.frame().await;
    let served = v.count_for(Duration::from_secs(1)).await;
    assert!(served <= 5, "a 4 fps display was served {served} frames in one second");
    // The cap is `system.viewer_fps`, and it binds a display that declares more.
    c.call("variable entry edit", j!({ "name": "system.viewer_fps", "value": 4.0 })).await;
    v.view_at(j!([]), 60.0).await;
    v.frame().await;
    let served = v.count_for(Duration::from_secs(1)).await;
    assert!(served <= 5, "a 4 fps cap served a 60 fps display {served} frames in one second");

    // Step: a frame that says what the last one said is not sent: a Constant re-emits a held
    // value, stamped afresh, and the socket sees ONE frame with data — then its stamps alone,
    // still moving — while a joiner is served regardless.
    let konst = g.add("signal:Constant");
    g.set_param(konst, "common", "max_frequency", 20.0);
    g.set_param(konst, "constant", "value", 3.0);
    let mut held = Viewer::open(&base, &hex(konst), "out").await;
    held.until(|d| f32s(d) == [3.0]).await;
    assert!(held.silent_for(Duration::from_millis(700)).await, "a held value was sent again");
    let (first, next) = (held.stamps().await, held.stamps().await);
    assert!(next.index() > first.index(), "the held frame's stamps keep moving: {first:?} then {next:?}");
    assert!(next.procstart() > first.procstart(), "in time as well as in count");
    let mut joiner = Viewer::open(&base, &hex(konst), "out").await;
    assert_eq!(f32s(&joiner.until(|d| f32s(d) == [3.0]).await), [3.0], "a joiner gets the held frame");
    g.set_param(konst, "constant", "value", 4.0);
    held.until(|d| f32s(d) == [4.0]).await;

    // A table carries each child's stamps in its body. Equal child values with new stamps must
    // reach the viewer as a new table: a stamps-only reply can replace only the outer meta.
    let table = g.add("signal:Table");
    g.set_param(table, "table", "keys", "value");
    g.link(konst, "out", table, "arrays");
    let mut tables = Viewer::open(&base, &hex(table), "out").await;
    let leaf = |d: &goofi_core::Data| d.as_table().ok()?.get("value").cloned();
    let first = tables.until(|d| leaf(d).is_some_and(|v| f32s(&v) == [4.0])).await;
    let index = leaf(&first).unwrap().meta().index().expect("the child index");
    tables.until(|d| leaf(d).is_some_and(|v| f32s(&v) == [4.0] && v.meta().index().is_some_and(|n| n > index))).await;

    // Step: on a half-float ask, a value no half holds arrives as the f32 it is — THAT frame alone.
    held.view(j!([{ "dtype": "array", "ndim": [], "reduce": [], "depth": "f16" }])).await;
    held.raw_until(|dtype, _| dtype == "<f2").await;
    g.set_param(konst, "constant", "value", 1e6);
    let wide = held.raw_until(|dtype, _| dtype == "<f4").await;
    assert_eq!(f32s(&goofi_codec::decode(&wide).unwrap()), [1e6], "beyond a half's range, unchanged");
}

/// A GOOF array body's dtype, shape and samples, read by the codec's own head parser.
fn array_body(body: &[u8]) -> (String, Vec<usize>, Vec<u8>) {
    let (dtype, shape, samples) = goofi_codec::array_head(body).expect("an array body");
    (String::from_utf8(dtype.to_vec()).unwrap(), shape, samples.to_vec())
}

fn at(v: &rmpv::Value, key: &str) -> Option<rmpv::Value> {
    v.as_map()?.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v.clone())
}

/// The `reduced` block a frame carries: what each axis reduction did, and the depth hop's range.
fn reduced(meta: &[u8]) -> rmpv::Value {
    let meta = rmpv::decode::read_value(&mut &meta[..]).expect("decode meta msgpack");
    at(&meta, "reduced").expect("a reduced block")
}

/// The `[lo, hi]` an 8-bit frame's texels span, off `reduced.depth`.
fn depth_range(meta: &[u8]) -> (f64, f64) {
    let depth = at(&reduced(meta), "depth").expect("reduced.depth");
    let f = |key: &str| at(&depth, key).and_then(|v| v.as_f64()).expect("a number");
    (f("lo"), f("hi"))
}

#[tokio::test]
async fn an_op_that_unwinds_answers_its_caller_and_the_socket_serves_on() {
    // A call over the socket waits for the reply that carries its id, and nothing else ends the
    // wait: an op whose task died must still answer, or the tab that asked hangs on it for good.
    let g = Goofi::new();
    g.graph().register_engine(Box::new(goofi_tests::fixtures::LibraryEngine::named("wild", &[goofi_tests::fixtures::UNWINDS])));
    let base = g.serve().await;
    let (mut c, _) = Client::connect(&base).await;
    let answered = tokio::time::timeout(WAIT, c.try_call("node add", j!({ "type": "wild:Unwinds" }))).await;
    let refused = answered.expect("the call that unwound is answered").expect_err("with an error");
    assert!(refused.contains("did not finish"), "the reply says the op did not finish: {refused}");
    // The socket and the manager serve on: the next call lands.
    let uid = c.call("node add", j!({ "type": "LFO" })).await["uid"].as_str().unwrap().to_string();
    assert!(g.doc()["nodes"][&uid].is_object());

    // What is no request is answered by its id too, and so is help at a width under the op's name.
    let answer_to = async |c: &mut Client, id: i64| loop {
        let m = c.text().await;
        if m["id"] == id {
            break m["error"].as_str().unwrap_or_default().to_string();
        }
    };
    c.send(j!({ "id": 90, "payload": {} }).to_string()).await;
    assert!(answer_to(&mut c, 90).await.contains("not a request"));
    let narrow = j!({ "commands": ["node param edit --help"], "style": "human", "width": 3 }).to_string();
    let (status, _, body) = http(host(&base), "POST", "/exec", "Content-Type: application/json\r\n", narrow.as_bytes()).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));

    // While a long write holds the graph, a read of the host answers, and the socket holds a
    // bounded line behind its op in flight: one request more is refused.
    let (locked, ready) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let state = g.state.clone();
    let holder = std::thread::spawn(move || {
        let _graph = state.graph();
        locked.send(()).unwrap();
        let _ = held.recv();
    });
    ready.recv().unwrap();
    for op in ["dir list", "log list", "guide list", "session state", "agent list"] {
        g.call(op, j!({}));
    }
    for id in 100..=1125 {
        c.send(j!({ "id": id, "op": "session status" }).to_string()).await;
    }
    assert!(answer_to(&mut c, 1125).await.contains("wait on this socket"));
    release.send(()).unwrap();
    holder.join().unwrap();
}

#[tokio::test]
async fn a_tab_mirrors_the_graph_off_the_document_events_and_follows_a_peer_editing_it() {
    let g = Goofi::new();
    let base = g.serve().await;
    let (mut c, _) = Client::connect(&base).await;
    let mut peer = Client::connect(&base).await.0;

    c.until_doc(|d| d.version() > 0).await; // the unprompted `doc_state` every connection is sent
    assert_eq!(c.doc().to_json()["nodes"], j!({}), "seeded from the empty graph");
    assert_eq!(c.doc().version(), 1, "and at the manager's version, not at its own zero");

    // `call` reads past the delta on the way to the reply, and the replica takes it as it goes by.
    let uid = c.call("node add", j!({ "type": "LFO" })).await["uid"].as_str().unwrap().to_string();
    c.until_doc(|d| d.to_json()["nodes"][&uid].is_object()).await;
    assert_eq!(c.doc().to_json()["nodes"][&uid]["type"], "signal:LFO", "the delta carried the node");

    let panel = panels(c.doc()).first().cloned().expect("the default tab's one panel");
    let fresh = peer.call("layout panel add", j!({ "beside": panel,
                                                   "side": "right", "ratio": 0.5 }))
        .await["id"].as_str().unwrap().to_string();
    c.until_doc(|d| panels(d).contains(&fresh)).await;
    let born = goofi_tests::arrangement_node(&c.doc().to_json()["arrangement"], &fresh).cloned();
    assert_eq!(born.map(|n| n["panel_type"].clone()), Some(j!("empty")),
               "the peer's split converged, and a split births an EMPTY panel");

    assert_eq!(c.doc().to_json()["variable_groups"]["system"]["lock"]["config"], j!(true),
               "the system group's lock rides the replica");
    peer.call("variable entry add", j!({ "name": "patch.subject", "value": "P07" })).await;
    c.until_doc(|d| !d.to_json()["variables"]["patch.subject"].is_null()).await;
    assert_eq!(c.doc().to_json()["variables"]["patch.subject"], j!({}), "a value is no document field");
    assert!(c.doc().to_json()["variables"]["patch.subject"].get("lock").is_none(),
               "a user variable carries no lock until one is set");
    // A rename keeps its place, and a list shows the replica's key order: it must be the manager's.
    peer.call("variable entry add", j!({ "name": "patch.tail", "value": 1.0 })).await;
    peer.call("variable entry rename", j!({ "name": "patch.subject", "to": "patch.zed" })).await;
    c.until_doc(|d| !d.to_json()["variables"]["patch.zed"].is_null()).await;
    let order = |v: &Value| v["variables"].as_object().map(|m| m.keys().cloned().collect::<Vec<_>>());
    assert_eq!(order(&c.doc().to_json()), order(&g.call("session state", j!({}))), "the replica's variable order");

    // A value rides the doc patch alone; the descriptor echo is a source edit's. The first
    // `state_update` this node sends is the expression's.
    let mut ev = g.events();
    c.call("node param edit", j!({ "node": uid.clone(), "param": "lfo/amplitude", "value": 0.25 })).await;
    c.until_doc(|d| d.to_json()["nodes"][&uid]["params"]["lfo"]["amplitude"]["value"] == j!(0.25)).await;
    c.call("node param edit", j!({ "node": uid.clone(), "param": "lfo/amplitude", "expression": "7" })).await;
    // The echo follows the delta it belongs with, so the first one comes after the source moved.
    let mut sourced = false;
    let echo = loop {
        match ev.next_of(&["doc_patch", "state_update"]) {
            (name, echo) if name == "state_update" => break echo,
            (_, patch) => sourced |= patch["ops"].as_array().is_some_and(|ops| ops.iter().any(|op| {
                op["path"] == j!(["nodes", uid, "params", "lfo", "amplitude", "mode"]) && op["value"] == j!("expression")
            })),
        }
    };
    assert!(sourced && echo["node"] == j!(uid), "the value edit echoed: {echo}");

    // `/params` restates a pair only when it moved: the peer holds the last one it was sent.
    let level = g.add("_TestScalar");
    g.call("node edit", j!({ "node": hex(level), "name": "level" }));
    g.set_param(level, "control", "value", 0.25);
    c.call("node param edit", j!({ "node": uid.clone(), "param": "lfo/amplitude", "expression": "nd('level')" })).await;
    let (mut live, _) = tokio_tungstenite::connect_async(format!("{base}/params/{uid}")).await.unwrap();
    let pair = |m: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>| -> Value {
        let Some(Ok(Message::Text(t))) = m else { panic!("the params socket stopped: {m:?}") };
        serde_json::from_str::<Value>(t.as_str()).unwrap()["values"]["lfo"]["amplitude"].clone()
    };
    while pair(live.next().await) != j!(0.25) {}
    assert!(tokio::time::timeout(Duration::from_millis(250), live.next()).await.is_err(),
            "an unchanged pair was restated");
    g.set_param(level, "control", "value", 0.5);
    while pair(live.next().await) != j!(0.5) {}

    // A merge patch spells a delete as an explicit `null`, and the gate compares the whole projection.
    peer.call("node remove", j!({ "node": uid.clone() })).await;
    c.until_doc(|d| d.to_json()["nodes"].get(&uid).is_none()).await;

    // One socket's ops are answered in the order sent, the slow one first: they run on the
    // socket's own worker, in turn, while its event drain goes on.
    let adds: Vec<Value> = (0..24).map(|_| j!({ "op": "node add", "payload": { "type": "LFO" } })).collect();
    c.send(j!({ "id": 9001, "op": "compound", "payload": { "ops": adds } }).to_string()).await;
    c.send(j!({ "id": 9002, "op": "session state", "payload": {} }).to_string()).await;
    let mut answered = Vec::new();
    while answered.len() < 2 {
        if let Some(id) = c.text().await.get("id").and_then(Value::as_i64) {
            answered.push(id);
        }
    }
    assert_eq!(answered, [9001, 9002]);
}

/// A socket on a receive buffer too small to hide a reader that stops: what a stalled tab is.
async fn narrow(base: &str, path: &str) -> Ws {
    let addr: std::net::SocketAddr = host(base).parse().unwrap();
    let sock = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM,
                                    Some(socket2::Protocol::TCP)).unwrap();
    sock.set_recv_buffer_size(2048).unwrap(); // also turns off the kernel's autotuning
    sock.connect(&addr.into()).unwrap();
    sock.set_nonblocking(true).unwrap();
    let stream = tokio::net::TcpStream::from_std(std::net::TcpStream::from(sock)).unwrap();
    tokio_tungstenite::client_async(format!("{base}{path}"), tokio_tungstenite::MaybeTlsStream::Plain(stream))
        .await.unwrap().0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_that_fell_behind_is_recovered_with_a_fresh_snapshot() {
    // The victim has a tiny receive buffer and STOPS reading; a flood pushes past the 256-slot ring.
    let g = Goofi::new();
    let base = g.serve().await;
    let mut victim = narrow(&base, "/control").await;
    // The initial hello, which carries the palette, then stall.
    let first = victim.next().await;
    let Some(Ok(Message::Text(first))) = first else { panic!("no hello: {first:?}") };
    let first: Value = serde_json::from_str(first.as_str()).unwrap();
    assert!(first["payload"]["node_types"].as_array().is_some_and(|t| !t.is_empty()), "a fresh socket takes the palette");

    // Stalled for the WHOLE flood, and the flood sized in bytes: the ring lags only once the
    // socket's send buffer is full, and Linux autotunes that up to 4 MB before a write blocks.
    // Each step moves a 16 KB viewer blob, so 1000 of them are four times that.
    let osc = g.add("LFO");
    let pad = "x".repeat(16384);
    let flood = std::thread::spawn(move || {
        for i in 0..1000 {
            g.call("node edit", j!({ "node": hex(osc), "viewer": [{ "slot": "out", "kind": "line",
                                                                  "settings": { "pad": format!("{pad}{i}") } }] }));
        }
    });
    flood.join().unwrap();

    let recovered = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(Ok(Message::Text(t))) = victim.next().await {
                let v = serde_json::from_str::<Value>(t.as_str()).unwrap();
                if v["event"] == "hello" {
                    // A lag may have dropped a `node_types` event: the re-seed ships the palette again.
                    return v["payload"]["node_types"].as_array().is_some_and(|t| !t.is_empty());
                }
            }
        }
    })
    .await
    .unwrap_or(false);
    assert!(recovered, "a lagged control client must recover via a fresh hello snapshot");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_that_stops_reading_parks_nothing_and_reading_again_draws_the_newest_frame() {
    // A write to a stalled peer gives up at its bound; the pong deadline, past WAIT, never fires here.
    let mut g = Goofi::new();
    g.state.data_liveness = goofi_bridge::DataLiveness {
        ping_interval: Duration::from_millis(100),
        pong_deadline: WAIT * 2,
        send_timeout: Duration::from_millis(50),
    };
    let base = g.serve().await;
    // A ten-second window of a 10 kHz block: frames that grow to 400 kB, each unlike the last.
    let lfo = g.add("LFO");
    g.set_param(lfo, "lfo", "mode", "block");
    g.set_param(lfo, "lfo", "sfreq", 10_000.0);
    let buf = g.add("Buffer");
    g.set_param(buf, "buffer", "size", 10.0);
    g.link(lfo, "out", buf, "input");
    let key = (buf, "out".to_string());
    let path = format!("/data/{}/out", hex(buf));
    let whole = j!([{ "dtype": "array", "ndim": [], "reduce": [] }]);
    let mut leaving = Viewer { ws: narrow(&base, &path).await };
    let mut back = Viewer { ws: narrow(&base, &path).await };
    for v in [&mut leaving, &mut back] {
        v.view(whole.clone()).await;
        v.frame().await;
    }

    // Neither reads now. Four times what the kernel buffers at most is pushed at both.
    let (mut pushed, mut seen) = (0, None);
    g.until("the stalled sockets to fill", |g| {
        let d = g.state.reducers.latest(key.clone())?;
        if d.meta().index() != seen {
            seen = d.meta().index();
            pushed += f32s(&d).len() * 4;
        }
        (pushed > 16 << 20).then_some(())
    });
    // A socket whose write is jammed still reads, so its close lets the viewer go.
    leaving.ws.send(Message::Close(None)).await.unwrap();
    g.until("the closing viewer to be let go", |g| (g.state.reducers.subscribers(&key) == 1).then_some(()));

    // The stall cost the other nothing: its socket stayed open, and the frame it was denied is
    // offered again, so the producer's last one reaches it once it reads.
    g.set_param(lfo, "common", "max_frequency", 0.01);
    loop {
        let index = back.decoded().await.meta().index();
        if index.is_some() && index == g.state.reducers.latest(key.clone()).and_then(|d| d.meta().index()) {
            break;
        }
    }
}

#[tokio::test]
async fn a_patch_travels_as_bytes_between_two_instances_and_a_bad_upload_changes_nothing() {
    // Two servers, because a round trip through one would pass against a route that packed nothing;
    // both with `/mcp`, the door the `tool` helper drives them through.
    let src = Goofi::mcp();
    let source = host(&src.serve().await).to_string();
    tool(&source, "node add --type LFO").await;
    tool(&source, "node add --type Buffer").await;

    let (status, head, gfi) = http(&source, "GET", "/patch.gfi", "", b"").await;
    assert_eq!(status, 200, "{head}");
    assert_eq!(&gfi[..2], b"PK", "a .gfi is a zip, so it starts with the zip magic");
    assert!(head.to_ascii_lowercase().contains("content-disposition"),
            "the reply names a filename, or the browser invents one from the URL: {head}");

    let dst = Goofi::mcp();
    let dest = host(&dst.serve().await).to_string();
    let octet = "Content-Type: application/octet-stream\r\n";
    assert!(!tool(&dest, "nodes inspect").await.contains("LFO"), "it starts empty");
    let (status, head, _) = http(&dest, "POST", "/patch.gfi", octet, &gfi).await;
    assert_eq!(status, 200, "{head}");

    let after = tool(&dest, "nodes inspect").await;
    assert!(after.contains("LFO") && after.contains("Buffer"), "the whole patch: {after}");
    // The staging path is deleted the moment the load returns, so it must not become the patch's home.
    assert_eq!(dst.call("session status", goofi_tests::j!({}))["save_path"], serde_json::Value::Null,
               "an uploaded patch has no server-side home");

    let (status, head, body) = http(&dest, "POST", "/patch.gfi", octet, b"not a zip").await;
    assert_eq!(status, 400, "a bad upload is the caller's error, not the server's: {head}");
    assert!(!body.is_empty(), "the refusal says why");
    assert!(tool(&dest, "nodes inspect").await.contains("LFO"),
            "the live patch survived a refused upload");
}

#[tokio::test]
async fn the_app_is_served_out_of_the_binary_and_the_client_router_owns_the_rest() {
    // Asked FIRST and by name: an empty table makes every assertion below fail as a 404 on the route.
    assert!(
        !goofi_bridge::SPA.is_empty(),
        "no app is compiled in — build the frontend, and do not set GOOFI_HEADLESS for a run \
         that asserts the app is served"
    );
    let g = Goofi::new();
    let addr = host(&g.serve_spa_with(goofi_bridge::SPA, false).await).to_string();

    let (status, head, body) = http(&addr, "GET", "/index.html", "", b"").await;
    assert_eq!(status, 200, "{head}");
    assert!(String::from_utf8_lossy(&body).contains("<!doctype html"), "the real index");
    assert!(head.contains("text/html"), "…served with its content type: {head}");

    let (status, head, _) = http(&addr, "GET", "/_app/version.json", "", b"").await;
    assert_eq!(status, 200, "a hashed asset the tab links: {head}");
    assert!(head.contains("application/json"), "{head}");

    let (status, _, body) = http(&addr, "GET", "/some/client/route", "", b"").await;
    assert_eq!(status, 200, "an unknown path is the SPA's own route, not a 404");
    assert!(String::from_utf8_lossy(&body).contains("<!doctype html"));

    // `/dev/*` is the one family the client router does NOT get handed by default. Refusing it has
    // to happen here: answering with the page would let the router mount the route anyway.
    let (status, _, _) = http(&addr, "GET", "/dev/ui", "", b"").await;
    assert_eq!(status, 404, "a development route is shut without --debug");

    let addr = host(&g.serve_spa_with(goofi_bridge::SPA, true).await).to_string();
    let (status, _, body) = http(&addr, "GET", "/dev/ui", "", b"").await;
    assert_eq!(status, 200, "…and --debug opens it");
    assert!(String::from_utf8_lossy(&body).contains("<!doctype html"), "served as the app's own route");
}

/// The Origin/Host guard, asked of every route including the WebSocket upgrades. A drive-by guard,
/// not authentication: a client with no `Origin` is not a browser and is served.
const ROUTES: &[(&str, &str, u16)] = &[
    ("/control", "WS", 101),
    ("/data/deadbeef/out", "WS", 101),
    ("/params/deadbeef", "WS", 101),
    ("/presence", "WS", 101),
    ("/term/no-such-instance", "WS", 101),
    ("/mcp", "POST", 200),
    // 400, not 200: `/exec` refuses the probe's empty body for its own reason, and that reason
    // must stay distinguishable from the guard's 403.
    ("/exec", "POST", 400),
    // The SPA is in this list so a route added later inherits the guard by construction.
    ("/index.html", "GET", 200),
];

/// One request, hand-rolled: ONE guard answers both the HTTP and the WS question. `origin` and
/// `host` are separate arguments because a DNS-rebound name makes them AGREE.
async fn ask(addr: &str, path: &str, method: &str, headers: &str, host: &str) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (head, body) = match method {
        "WS" => (format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\n{headers}Connection: Upgrade\r\n\
             Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"), String::new()),
        "POST" => {
            let body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.to_string();
            (format!("POST {path} HTTP/1.1\r\nHost: {host}\r\n{headers}\
                      Content-Type: application/json\r\nContent-Length: {}\r\n\
                      Connection: close\r\n\r\n", body.len()), body)
        }
        _ => (format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{headers}Connection: close\r\n\r\n"),
              String::new()),
    };
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(body.as_bytes()).await.unwrap();
    let mut buf = [0u8; 512];
    let n = tokio::time::timeout(WAIT, s.read(&mut buf))
        .await.expect("the route answered").unwrap();
    String::from_utf8_lossy(&buf[..n]).split_whitespace().nth(1)
        .expect("a status line").parse().expect("a status code")
}

#[tokio::test]
async fn every_route_answers_the_same_origin_question_the_same_way() {
    // Served WITH `/mcp`, so the route walk below covers it: a route added later inherits the guard.
    let g = Goofi::mcp();
    let addr = host(&g.serve_spa_with(&[("index.html", b"<!doctype html>goofi")], false).await).to_string();
    let port = addr.rsplit(':').next().unwrap().to_string();

    // (what the caller sends, the Host it sends it to, whether it is served, why)
    let rebound = format!("evil.example:{port}");
    let lan = format!("192.168.7.5:{port}");
    let cases: Vec<(String, String, bool, &str)> = vec![
        (String::new(), addr.clone(), true,
         "a client with no Origin is not a browser: curl, an MCP client, a harness goofi spawned"),
        (format!("Origin: http://{addr}\r\n"), addr.clone(), true,
         "the tab goofi served itself — every request a tab makes"),
        ("Origin: https://evil.example\r\n".into(), addr.clone(), false,
         "the load-bearing negative: a tab the user merely visited gets nothing, /term least of all"),
        (format!("Origin: http://{rebound}\r\n"), rebound.clone(), false,
         "DNS rebinding is why this is an allowlist: Origin and Host AGREE and it is still refused"),
        ("Origin: http://localhost:5173\r\n".into(), addr.clone(), true,
         "another loopback port is a developer — `npm run dev` on :5173 talking to :8000"),
        ("Origin: http://[::1]:5173\r\n".into(), addr.clone(), true, "…including over IPv6"),
        (format!("Origin: http://{lan}\r\n"), lan.clone(), true,
         "the documented trusted-LAN case: goofi bound to a LAN address, serving its own tab"),
        (format!("Origin: http://192.168.7.9:{port}\r\n"), lan.clone(), false,
         "…but not a neighbour on that LAN"),
        // `Sec-Fetch-Site` catches a cross-site form POST carrying no Origin; script cannot set it.
        ("Sec-Fetch-Site: cross-site\r\n".into(), addr.clone(), false, "a cross-site form POST"),
        ("Sec-Fetch-Site: same-site\r\n".into(), addr.clone(), false, "a sibling subdomain"),
        ("Sec-Fetch-Site: none\r\n".into(), addr.clone(), true, "the user typing the address"),
        ("Sec-Fetch-Site: same-origin\r\n".into(), addr.clone(), true, "everything that tab asks for"),
    ];

    for (headers, sent_host, ok, why) in cases {
        // The EXACT served status per route, never "not 403", so a route refusing for its own
        // reasons cannot read as a pass.
        for (path, method, served) in ROUTES {
            let got = ask(&addr, path, method, &headers, &sent_host).await;
            let want = if ok { *served } else { 403 };
            assert_eq!(got, want, "`{path}` answered {got} for [{headers:?}] — {why}");
        }
    }

    // A browser replays the first navigation's `Sec-Fetch-Site` on every reload, so navigation is
    // its own case.
    const NAV: &str = "Sec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: navigate\r\n";
    let doc = format!("{NAV}Sec-Fetch-Dest: document\r\n");
    assert_eq!(ask(&addr, "/index.html", "GET", &doc, &addr).await, 200,
               "reloading the tab is the user arriving, not a tab reaching in");
    assert_eq!(ask(&addr, "/index.html", "GET", &format!("{NAV}Sec-Fetch-Dest: iframe\r\n"), &addr).await,
               403, "…but a tab FRAMING goofi is the drive-by, and only `Dest` tells them apart");
    assert_eq!(ask(&addr, "/mcp", "POST", &doc, &addr).await, 403,
               "…and a cross-site form POST is a navigation too, which is why the method is asked");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_devices_edit_one_patch_at_once_and_end_on_the_same_document() {
    // The two devices edit from SPAWNED TASKS: awaiting each reply in turn would remove the race.
    // A third connects mid-flight, and reads the deltas already in its buffer as stale, not a gap.
    const BURST: usize = 12;
    let g = Goofi::new();
    let base = g.serve().await;
    let (mut a, _) = Client::connect(&base).await;
    let (mut b, _) = Client::connect(&base).await;
    a.until_doc(|d| d.version() > 0).await;
    b.until_doc(|d| d.version() > 0).await;

    let ta = tokio::spawn(async move {
        for i in 0..BURST {
            let uid = a.call("node add", j!({ "type": "LFO" })).await["uid"]
                .as_str().unwrap().to_string();
            a.call("node edit", j!({ "node": uid, "name": format!("osc{i}") })).await;
            a.call("node param edit", j!({ "node": uid, "param": "lfo/amplitude",
                                           "value": 0.1 * i as f64 })).await;
        }
        a
    });
    let tb = tokio::spawn(async move {
        for i in 0..BURST {
            b.call("variable entry add", j!({ "name": format!("patch.g{i}"), "value": i as f64 })).await;
        }
        b
    });

    let (mut c, _) = Client::connect(&base).await;
    c.until_doc(|d| d.version() > 0).await;

    let mut a = ta.await.expect("device A's task");
    let mut b = tb.await.expect("device B's task");

    let want = g.call("session state", j!({}));
    for (device, client) in [("built the graph", &mut a), ("edited the variables", &mut b),
                             ("joined mid-flight", &mut c)] {
        client.until_doc(|d| d.to_json() == want).await;
        assert_eq!(client.doc().to_json(), want, "the device that {device}");
    }

    let d = c.doc().to_json();
    assert_eq!(d["nodes"].as_object().map(|m| m.len()), Some(BURST), "every node device A added");
    for i in 0..BURST {
        let uid = d["nodes"].as_object().unwrap().iter()
            .find(|(_, n)| n["name"] == j!(format!("osc{i}"))).map(|(u, _)| u.clone())
            .unwrap_or_else(|| panic!("osc{i} is missing from the replica"));
        let amplitude = d["nodes"][&uid]["params"]["lfo"]["amplitude"]["value"].as_f64();
        assert!((amplitude.unwrap_or(f64::NAN) - 0.1 * i as f64).abs() < 1e-6,
                "A's rename and its param edit both landed on osc{i}: {amplitude:?}");
        assert_eq!(g.variable(&format!("patch.g{i}")), j!(i), "device B's variable g{i}");
    }
}

/// The next JSON frame on a `/presence` socket.
async fn presence_frame(ws: &mut Ws) -> Value {
    loop {
        match ws.next().await {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(t.as_str()).unwrap(),
            Some(Ok(_)) => continue,
            other => panic!("the presence socket ended: {other:?}"),
        }
    }
}

/// Read `/presence` frames until one satisfies `want`.
async fn presence_until(ws: &mut Ws, what: &str, want: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let frame = tokio::time::timeout_at(deadline, presence_frame(ws)).await
            .unwrap_or_else(|_| panic!("no presence frame said: {what}"));
        if want(&frame) {
            return frame;
        }
    }
}

#[tokio::test]
async fn a_tab_is_a_peer_while_its_presence_socket_is_open_and_its_pointer_reaches_the_others() {
    let g = Goofi::new();
    let base = g.serve().await;
    let (mut one, _) = tokio_tungstenite::connect_async(format!("{base}/presence")).await.unwrap();
    let me = presence_frame(&mut one).await;
    let my_id = me["you"].as_u64().expect("a peer id");
    assert!(me["hue"].as_u64().is_some_and(|h| h < 360), "a hue to draw in: {me}");
    presence_until(&mut one, "a roster of one", |f| f["peers"].as_array().is_some_and(|p| p.len() == 1)).await;

    let (mut two, _) = tokio_tungstenite::connect_async(format!("{base}/presence")).await.unwrap();
    let other = presence_frame(&mut two).await;
    assert_ne!(other["you"], me["you"], "each socket is its own peer");
    assert_ne!(other["hue"], me["hue"], "with its own colour");
    for (ws, who) in [(&mut one, "the first"), (&mut two, "the second")] {
        presence_until(ws, &format!("{who} sees a roster of two"),
                       |f| f["peers"].as_array().is_some_and(|p| p.len() == 2)).await;
    }

    // A pointer is fractions of the window and the tab it is on; it reaches every peer as the
    // sender's id and hue, and a leave takes it back.
    one.send(Message::Text(r#"{"tab":"tab-1","x":0.25,"y":0.5}"#.into())).await.unwrap();
    let seen = presence_until(&mut two, "the pointer", |f| f.get("cursor").is_some()).await;
    assert_eq!(seen["cursor"], j!({ "id": my_id, "hue": me["hue"], "tab": "tab-1", "x": 0.25, "y": 0.5 }));
    one.send(Message::Text(r#"{"leave":true}"#.into())).await.unwrap();
    presence_until(&mut two, "the leave", |f| f["gone"] == j!(my_id)).await;

    // The close is the leave: no heartbeat, nothing to expire.
    drop(one);
    presence_until(&mut two, "the roster of one again", |f| f["peers"].as_array().is_some_and(|p| p.len() == 1)).await;
}

/// The packets of one `/audio` stream: what its first message says it is, then `count` packets as
/// the index of their first frame and their payload.
async fn heard(base: &str, codec: &str, count: usize) -> (serde_json::Value, Vec<(u64, Vec<u8>)>) {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("{base}/audio?codec={codec}")).await.unwrap();
    let mut next = async || tokio::time::timeout(WAIT, ws.next()).await.expect("the stream sends").expect("the stream is open").unwrap();
    let Message::Text(head) = next().await else { panic!("the first message says what the stream is") };
    let mut packets = Vec::new();
    while packets.len() < count {
        if let Message::Binary(bytes) = next().await {
            packets.push((u64::from_le_bytes(bytes[..8].try_into().unwrap()), bytes[8..].to_vec()));
        }
    }
    (serde_json::from_str(&head).unwrap(), packets)
}

#[tokio::test]
async fn the_browser_device_is_heard_in_every_browser_as_pcm_and_as_opus() {
    let g = Goofi::sounding();
    // The device is named at the node's birth, so `default` is never asked and no card opens.
    let born = g.call("node add", j!({ "type": "audio:AudioOut", "param": [{ "name": "audio/device", "value": "browser" }] }));
    let out = Uid::from_hex(born["uid"].as_str().unwrap()).unwrap();
    g.ready(out);
    let osc = g.add_ready("audio:Osc");
    g.link(osc, "out", out, "input");
    let device = |g: &Goofi| g.call("session status", j!({}))["audio"]["device"].clone();
    g.until("the clock is on the browser device", |g| (device(g) == j!("browser") && g.error(out).is_none()).then_some(()));

    let base = g.serve().await;
    // PCM: whole 20 ms frames of 16-bit stereo, one after the other, and the oscillator in them.
    let (head, packets) = heard(&base, "pcm", 8).await;
    assert_eq!(head, j!({ "codec": "pcm", "rate": 48000, "channels": 2, "frame": 960 }));
    for pair in packets.windows(2) {
        assert_eq!(pair[1].0, pair[0].0 + 960, "each packet begins where the one before ended");
    }
    assert!(packets.iter().all(|(_, payload)| payload.len() == 960 * 2 * 2), "a packet is one frame of stereo words");
    assert!(packets.iter().any(|(_, payload)| payload.iter().any(|b| *b != 0)), "the oscillator is in the mix");

    // Opus: one packet a frame, which libopus decodes to that frame again, with sound in it.
    let (head, packets) = heard(&base, "opus", 8).await;
    assert_eq!(head["codec"], j!("opus"));
    let mut error = 0;
    // SAFETY: plain arguments; the decoder is destroyed below.
    let decoder = unsafe { unsafe_libopus::opus_decoder_create(48000, 2, &mut error) };
    assert_eq!(error, unsafe_libopus::OPUS_OK);
    let mut loud = false;
    for (_, payload) in &packets {
        let mut frame = vec![0f32; 960 * 2];
        // SAFETY: `payload` is one packet, and `frame` holds 960 frames of two channels.
        let frames = unsafe { unsafe_libopus::opus_decode_float(decoder, payload.as_ptr(), payload.len() as i32, frame.as_mut_ptr(), 960, 0) };
        assert_eq!(frames, 960, "an Opus packet is one 20 ms frame");
        loud |= frame.iter().any(|v| v.abs() > 0.01);
    }
    // SAFETY: the decoder made above, destroyed once.
    unsafe { unsafe_libopus::opus_decoder_destroy(decoder) };
    assert!(loud, "the oscillator is in what Opus carries");
    // A codec the stream does not have is no stream.
    assert!(tokio_tungstenite::connect_async(format!("{base}/audio?codec=flac")).await.is_err());
}
