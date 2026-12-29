//! What a browser tab meets: the socket, the replica, the file door, the tab — and the origin guard before them.

use futures_util::{SinkExt, StreamExt};
use goofi_tests::fixtures::{manifest, OUT_ARRAY};
use goofi_tests::{host, http, j, panels, tool, Client, Goofi, Message, Uid, Viewer, Ws, WAIT};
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
    let mut palette = g.call("library list", j!({ "full": true }))["types"].take();
    for row in palette.as_array_mut().unwrap() {
        assert!(row.as_object_mut().unwrap().shift_remove("params").is_some(), "a full entry declares its params: {row}");
    }
    assert_eq!(hello["node_types"], palette, "hello carries every `library list --full` entry, without its params");
    for dead in ["nodes", "links", "instances"] {
        assert!(hello.get(dead).is_none(), "`{dead}` is the doc's job, not the snapshot's");
    }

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
}

#[tokio::test]
async fn a_patch_that_took_a_new_id_with_no_tab_open_tells_the_first_tab_and_only_that_one() {
    use goofi_supervisor::session;
    let g = Goofi::new();
    let base = g.serve().await;
    // A copy of the patch, open: the directory of its id, held by a living session.
    let id = session::nonce_hex(16).unwrap();
    let held = session::workspaces_base().join(&id);
    session::hold_workspace(&held, &goofi_tests::session_id()).unwrap();
    let copy = j!({ "version": 1, "goofi": "by hand", "id": id, "patch": {} }).to_string();

    // Nobody is connected to hear the load, so the notice waits for the first tab.
    assert_eq!(g.call("session load", j!({ "content": copy }))["displaced"], true);
    let (mut first, hello) = Client::connect(&base).await;
    assert_eq!(hello["displaced"], true, "{hello}");
    let (_second, hello) = Client::connect(&base).await;
    assert_eq!(hello["displaced"], false, "the notice is given once: {hello}");

    // A tab that is connected hears the load itself, and a tab that comes later is not told again.
    assert_eq!(first.call("session load", j!({ "content": copy })).await["displaced"], true);
    let (_third, hello) = Client::connect(&base).await;
    assert_eq!(hello["displaced"], false, "{hello}");
    std::fs::remove_dir_all(&held).unwrap();
}

#[tokio::test]
async fn a_tab_mirrors_the_graph_off_the_document_events_and_follows_a_peer_editing_it() {
    let g = Goofi::new();
    g.graph().register_engine(Box::new(goofi_tests::fixtures::LibraryEngine::named("wild", &[goofi_tests::fixtures::UNWINDS])));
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
    // The palette a tab is greeted with declares no params: the document declares each type the
    // patch uses, in the delta that carries the first node of it.
    let full = g.call("library list", j!({ "full": true }))["types"].take();
    let lfo = full.as_array().unwrap().iter().find(|t| t["type"] == "signal:LFO").cloned().expect("the LFO's entry");
    assert!(lfo["params"]["lfo"]["amplitude"].is_object(), "the entry declares the params: {lfo}");
    assert_eq!(c.doc().to_json()["types"], j!({ "signal:LFO": lfo }), "the node's delta declared its type");
    let (mut late, _) = Client::connect(&base).await;
    late.until_doc(|d| d.version() > 0).await;
    assert_eq!(late.doc().to_json()["types"], c.doc().to_json()["types"], "a later tab is seeded with the declaration");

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

    // A merge patch spells a delete as an explicit `null`, and the gate compares the whole projection.
    peer.call("node remove", j!({ "node": uid.clone() })).await;
    c.until_doc(|d| d.to_json()["nodes"].get(&uid).is_none()).await;
    assert_eq!(c.doc().to_json()["types"], j!({}), "the last node of a type takes its declaration with it");

    // An op whose task died still answers the call that carries its id, and the socket serves on.
    let answered = tokio::time::timeout(WAIT, c.try_call("node add", j!({ "type": "wild:Unwinds" }))).await;
    let refused = answered.expect("the call that unwound is answered").expect_err("with an error");
    assert!(refused.contains("did not finish"), "the reply says the op did not finish: {refused}");
    let next = c.call("node add", j!({ "type": "LFO" })).await["uid"].as_str().unwrap().to_string();
    assert!(g.doc()["nodes"][&next].is_object());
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
    // An unknown path is the client router's; `/dev/*` is shut without `--debug`.
    ("/some/client/route", "GET", 200),
    ("/dev/ui", "GET", 404),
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
    let addr = host(&g.serve_spa_with(&[("index.html", b"<!doctype html>goofi", None)], false).await).to_string();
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

/// An app as a build ships it: the page, a file the build names by its content with its gzip, and
/// a font the build kept no gzip of. The gzip is not read here: a client decodes it, not goofi.
const APP: goofi_bridge::Spa = &[
    ("index.html", b"<!doctype html>goofi", None),
    ("_app/immutable/chunk.4f2a.js", b"export const answer = 42;", Some(b"\x1f\x8bthe chunk, packed")),
    ("fonts/face.woff2", b"a font", None),
];

#[tokio::test]
async fn an_app_file_is_kept_by_the_browser_only_if_its_name_is_its_content_and_packed_only_if_asked() {
    let g = Goofi::new();
    let addr = host(&g.serve_spa_with(APP, false).await).to_string();
    let get = |path: &'static str, headers: &'static str| {
        let addr = addr.clone();
        async move {
            let (status, head, body) = http(&addr, "GET", path, headers, b"").await;
            assert_eq!(status, 200, "`{path}` is served");
            (head.to_ascii_lowercase(), body)
        }
    };
    const CHUNK: &str = "/_app/immutable/chunk.4f2a.js";
    const FOR_EVER: &str = "cache-control: public, max-age=31536000, immutable";

    let (head, body) = get(CHUNK, "Accept-Encoding: gzip, deflate\r\n").await;
    assert_eq!(body, APP[1].2.unwrap(), "a client that takes gzip gets the packed file");
    assert!(head.contains("content-encoding: gzip"), "and is told so: {head}");
    assert!(head.contains("content-type: text/javascript"), "as the type the file is: {head}");
    assert!(head.contains(FOR_EVER), "a name that is the content never changes: {head}");
    assert!(head.contains("vary: accept-encoding"), "a cache between keeps the two forms apart: {head}");

    for refusing in ["", "Accept-Encoding: br\r\n", "Accept-Encoding: gzip;q=0, identity\r\n"] {
        let (head, body) = get(CHUNK, refusing).await;
        assert_eq!(body, APP[1].1, "a client that does not take gzip gets the file as it is [{refusing:?}]");
        assert!(!head.contains("content-encoding"), "with no coding named: {head}");
        assert!(head.contains(FOR_EVER) && head.contains("vary: accept-encoding"), "and the same rules: {head}");
    }

    let (head, body) = get("/fonts/face.woff2", "Accept-Encoding: gzip\r\n").await;
    assert_eq!(body, APP[2].1, "a file the build kept no gzip of goes as it is");
    assert!(!head.contains("content-encoding") && !head.contains("vary:"), "in its one form: {head}");
    assert!(head.contains("cache-control: no-cache"), "and a name a build can reuse is asked again: {head}");

    // The page names the files of ITS build, so a kept page would ask a new binary for old files.
    for page in ["/", "/index.html", "/some/client/route"] {
        let (head, body) = get(page, "Accept-Encoding: gzip\r\n").await;
        assert_eq!(body, APP[0].1, "`{page}` is the page");
        assert!(head.contains("cache-control: no-cache"), "`{page}` is asked again at each load: {head}");
    }

    // The load-bearing negative: a file of an older build is gone, and the page stands in for it.
    let (head, body) = get("/_app/immutable/chunk.0000.js", "Accept-Encoding: gzip\r\n").await;
    assert_eq!(body, APP[0].1, "an unknown path answers the page");
    assert!(head.contains("cache-control: no-cache"), "which is not kept under that file's name: {head}");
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
