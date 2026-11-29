//! Demo mode: the ONE mode a PUBLIC goofi serves in — the graph, and nothing of the host around
//! it. It is not a sandbox and never claims to be: a param expression is still Python, and what
//! this mode withholds is the convenient doors.

use goofi_bridge::phrase;
use futures_util::StreamExt;
use goofi_tests::{host, http, j, render, Client, Goofi, Message, WAIT};

#[tokio::test]
async fn a_public_goofi_serves_the_graph_and_none_of_the_host_around_it() {
    // The full server is asked for `/mcp`, so the demo's absence below is the mode, not the default.
    let full = Goofi::mcp();
    let mut g = Goofi::demo();

    // What a demo lacks is what `demo.toml` names, and every line there names a thing a full
    // server has: a line that names nothing is a line that withholds nothing.
    let lists = goofi_init::demo::demo();
    // The rows are ABSENT, not filtered on read — the index, dispatch and the resolver agree,
    // exactly as they do for headless.
    let served = |g: &Goofi| -> Vec<String> {
        g.call("op list", j!({}))["ops"].as_array().unwrap().iter().filter_map(|o| o["op"].as_str().map(str::to_string)).collect()
    };
    let names = served(&g);
    let under = |name: &str, held: &str| name == held || name.strip_prefix(held).is_some_and(|rest| rest.starts_with(' '));
    for held in &lists.ops {
        assert!(served(&full).iter().any(|n| under(n, held)), "`{held}` names an op of a full server");
        assert!(!names.iter().any(|n| under(n, held)), "`{held}` is served: {names:?}");
    }
    assert!(names.iter().any(|n| n == "session new"), "the visitor's reset stays: {names:?}");
    // The REST of the group stays: a visitor still reads the library it cannot write into.
    assert!(names.iter().any(|n| n == "library list"), "{names:?}");
    assert!(names.iter().any(|n| n == "node add"), "the graph is the whole point: {names:?}");

    // A refusal teaches what is missing rather than naming the mode, because several modes
    // withhold and the caller wants the group.
    let why = g.refuse("agent list", j!({}));
    assert!(why.contains("unknown op"), "{why}");
    let words = vec!["agent".to_string(), "list".to_string()];
    let Err(why) = phrase::resolve(&g.state.ops(), &words).map_err(|r| r.render(&goofi_bridge::text::Style::COMPACT)) else { panic!("resolved on a demo") };
    assert!(why.contains("does not serve the `agent` ops"), "{why}");

    // Completion follows the served set, so nothing offers a door that is not there.
    let offered = |g: &Goofi, word: &str| {
        phrase::complete(&g.state.ops(), None, "").iter().any(|(w, _)| w == word)
    };
    for word in ["agent", "dir"] {
        assert!(offered(&full, word), "a full server offers `{word}`");
        assert!(!offered(&g, word), "a demo does not offer `{word}`");
    }

    // The catalog is the graph's, whole: every plane a full server has.
    let types = |g: &Goofi| -> Vec<String> {
        goofi_bridge::catalog_type_names(&g.graph())
    };
    for plane in ["signal:", "audio:"] {
        assert!(types(&full).iter().any(|t| t.starts_with(plane)), "a full server has `{plane}` nodes");
        assert!(types(&g).iter().any(|t| t.starts_with(plane)), "and a demo has them: {:?}", types(&g));
    }

    // The bundles and the node types the file names are not in a demo's library at all.
    let bundles = |g: &Goofi| -> Vec<String> {
        g.state.roots.iter().filter_map(|r| Some(r.file_name()?.to_string_lossy().into_owned())).collect()
    };
    for held in &lists.bundles {
        assert!(bundles(&full).contains(held), "`{held}` names a bundle of a full server");
        assert!(!bundles(&g).contains(held), "a demo has no bundle `{held}`");
    }
    for held in &lists.nodes {
        assert!(types(&full).contains(held), "`{held}` names a node type of a full server");
        assert!(!types(&g).contains(held), "a demo has no `{held}`");
    }

    // The graph itself is untouched by the mode: a node is added, and it runs.
    g.add_ready("LFO");

    // A public instance is not empty: it opens the patch named at boot, and `session new` — the
    // only reset a visitor has — brings that patch back rather than the empty canvas. The file
    // STEM is the slug, which is what lets one image serve every example on its own address.
    let tmp = tempfile::tempdir().unwrap();
    let example = tmp.path().join("psd-topomap.gfi");
    full.add("LFO");
    full.add("Buffer");
    full.call("session save", j!({ "path": example.to_string_lossy() }));

    g.state.load = Some(example.clone());
    goofi_bridge::open_load(&g.state).expect("the patch named at boot opens");
    assert_eq!(g.nodes().len(), 2, "a demo boots into the patch it was given");
    g.call("session new", j!({}));
    assert_eq!(g.nodes().len(), 2, "…and the visitor's reset restores it rather than emptying it");

    // No screen: the steps that open a `Window` node's window on a full server open none on a
    // demo, where the node stands as a pass-through.
    let wired = |g: &Goofi| {
        let (c, win) = (g.add_ready("graphics:Constant"), g.add_ready("graphics:Window"));
        g.link(c, "out", win, "input");
        win
    };
    let opened = |g: &Goofi, win| goofi_bridge::try_graphics_engine(&mut g.graph()).expect("the graphics engine").window_of(win);
    let shown = wired(&full);
    full.until("a full server opens the window", |full| {
        render(full, 1);
        opened(full, shown)
    });
    let win = wired(&g);
    render(&g, 5);
    assert!(opened(&g, win).is_none(), "a demo opens no window");
    assert_eq!(g.call("session status", j!({}))["graphics"]["windows"], j!(0));
    assert!(g.error(win).is_none(), "and the node is no fault");

    g.state.demo_base = Some("https://demo.example.com".into());
    // Served as production serves a demo: with the app on the fallback route.
    let base = g.serve_spa_with(goofi_bridge::SPA, false).await;
    let addr = host(&base);
    let full_base = full.serve().await;
    let other = host(&full_base).to_string();

    // The siblings ride the `hello`, so the app needs no round-trip to draw the chooser. One
    // address each, and the one this instance IS marked, because a chooser has to say where it is.
    let (_client, hello) = Client::connect(&base).await;
    let examples = hello["examples"].as_array().expect("a demo names its siblings").clone();
    assert_eq!(examples.len(), 5, "every example in the manifest: {examples:?}");
    assert_eq!(examples[0]["url"], j!("https://demo.example.com/psd-topomap"));
    let current: Vec<&str> = examples
        .iter()
        .filter(|e| e["current"] == j!(true))
        .filter_map(|e| e["slug"].as_str())
        .collect();
    assert_eq!(current, ["psd-topomap"], "exactly one of them is here");

    // Nothing to switch to on a goofi that is not one of a set — the default everywhere but the
    // public deployment.
    let (_full_client, full_hello) = Client::connect(&full_base).await;
    assert!(full_hello["examples"].is_null(), "a local goofi offers no siblings: {full_hello:?}");

    // The host-facing routes are NOT MOUNTED. A 404 is the whole statement: there is no handler
    // to refuse from — and the SAME path on a full server answers, so the 404 is the mode rather
    // than a misspelled route.
    for (method, path) in [("POST", "/exec"), ("POST", "/mcp"), ("GET", "/patch.gfi")] {
        let (status, ..) = http(addr, method, path, "", b"").await;
        assert_eq!(status, 404, "{method} {path} is absent on a demo");
        let (status, ..) = http(&other, method, path, "", b"").await;
        assert_ne!(status, 404, "{method} {path} is mounted on a full server");
    }

    // The origin guard is the other half of the mode: a demo lives behind a DNS name, so an
    // Origin that IS this request's Host is admitted. Nothing else changes — a name the request
    // was not sent to is still refused.
    let named = |h: &str, o: &str| {
        format!("Host: {h}\r\nOrigin: http://{o}\r\nContent-Type: application/json\r\n")
    };
    let (status, ..) =
        http(addr, "POST", "/control", &named("goofi.example.com", "goofi.example.com"), b"").await;
    assert_ne!(status, 403, "a demo answers for the name it was reached at");
    let (status, ..) =
        http(addr, "POST", "/control", &named("goofi.example.com", "elsewhere.example.com"), b"").await;
    assert_eq!(status, 403, "…and never for a name it was not");

    // The same request on a FULL server is refused: the mode is what opened that door.
    let (status, ..) = http(
        &other,
        "POST",
        "/control",
        &named("goofi.example.com", "goofi.example.com"),
        b"",
    )
    .await;
    assert_eq!(status, 403, "a local goofi admits no DNS name");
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
async fn a_public_goofi_is_heard_in_its_visitors_browsers_and_opens_no_sound_card() {
    let g = Goofi::demo();
    let (osc, out) = (g.add_ready("audio:Osc"), g.add_ready("audio:AudioOut"));
    g.link(osc, "out", out, "input");
    // `default` names the one device a demo has, and that device is the browser's.
    let device = |g: &Goofi| g.call("session status", j!({}))["audio"]["device"].clone();
    g.until("the clock is on the browser device", |g| (device(g) == j!("browser")).then_some(()));
    // A card's name opens nothing, and says why; the name of the device there is opens it again.
    g.set_param(out, "audio", "device", "ALSA: a card of the host");
    let why = g.until("a card is refused", |g| g.error(out));
    assert!(why.contains("opens no sound card"), "{why}");
    g.set_param(out, "audio", "device", "browser");
    g.until("the browser device plays again", |g| (device(g) == j!("browser") && g.error(out).is_none()).then_some(()));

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
