//! Node files in a workspace: written, rescanned, edited, shadowed, saved and reopened — through
//! the real scan on the real Python, so the running node IS the file's code.

use std::path::Path;

use goofi_tests::{drive, f32s, j, require_python, Goofi};

/// A producer that emits the number it was written with — which FILE a node runs, observable.
fn write_node(dir: &Path, file: &str, value: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let source = format!(
        "import goofi\nimport numpy as np\n\nclass Emit(goofi.SignalNode):\n    \
         OUTPUTS = {{\"out\": goofi.DataType.ARRAY}}\n    PRODUCER = True\n\n    \
         def process(self):\n        return {{\"out\": np.array([{value}], dtype=\"float32\")}}\n"
    );
    std::fs::write(dir.join(file), source).unwrap();
}

/// The same producer in Rust — built into the cache a scan reads.
fn write_rust_node(dir: &Path, file: &str, value: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let source = format!(
        "use goofi_core::{{Data, Meta, SlotType}};\n\
         use goofi_sdk::signal::{{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params}};\n\n\
         #[derive(Default)]\nstruct Emit;\n\n\
         impl Node for Emit {{\n    \
         fn process(&mut self, _i: &Inputs<'_>, o: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {{\n        \
         let bytes = {value}f32.to_le_bytes().to_vec();\n        \
         o.set(\"out\", Data::array_f32(vec![1], bytes, Meta::new())?);\n        \
         Ok(())\n    }}\n}}\n\n\
         static OUTPUTS: &[OutputDecl] = &[OutputDecl {{ name: \"out\", kind: SlotType::Array }}];\n\
         static MANIFEST: Manifest = Manifest {{\n    \
         tags: &[], doc: \"emits a number\", inputs: &[], outputs: OUTPUTS, params: &[], producer: true,\n}};\n\n\
         goofi_sdk::signal::export!(Emit, MANIFEST);\n"
    );
    std::fs::write(dir.join(file), source).unwrap();
}

/// Watch one node's `out` slot until it carries `want`. The probe is opened per call because a
/// restart is a REBIRTH onto the next generation's service, and the frame in flight may be old.
fn emits(g: &Goofi, uid: goofi_tests::Uid, want: f32) {
    let probe = g.probe(uid, "out");
    g.until(&format!("{uid} to emit {want}"), |_| probe.latest().filter(|d| f32s(d)[0] == want));
}

fn rescan(g: &Goofi) -> serde_json::Value {
    g.call("library refresh", j!({}))
}

/// Add a producer with a modest rate cap. An uncapped one free-runs at whatever the machine
/// allows, and a scenario keeping several alive at once would spend the box on them.
fn add_capped(g: &Goofi, type_name: &str) -> goofi_tests::Uid {
    let uid = g.add(type_name);
    g.set_param(uid, "common", "max_frequency", "20");
    uid
}

#[test]
fn a_node_file_in_the_workspace_is_live_after_a_rescan_and_follows_its_edits() {
    let _py = require_python();
    let g = Goofi::new();
    let mount = g.state.mount();
    write_node(&mount.join("nodes_signal"), "my_thing.py", "1.0");
    let declare = |params: &str| {
        let path = mount.join("nodes_signal/my_thing.py");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, source.replace("    PRODUCER", &format!("    PARAMS = {{'tuning': {params}}}\n    PRODUCER"))).unwrap();
    };
    declare("{'retired': goofi.NumParam(1.0, 0.0, 1.0), 'shape': goofi.NumParam([1.0, 0.5, 0.0], 0.0, 1.0)}");

    assert_eq!(rescan(&g)["added"], j!(["signal:MyThing"]), "the file becomes a type");
    // The baseline is what the LAST scan found, so refresh with nothing edited says nothing changed.
    let again = rescan(&g);
    assert_eq!((&again["added"], &again["changed"], &again["removed"]), (&j!([]), &j!([]), &j!([])),
               "a rescan of an unchanged tree changes nothing");

    let live = g.add("MyThing");
    emits(&g, live, 1.0);
    let declared = |g: &Goofi| g.doc()["types"]["signal:MyThing"]["params"]["tuning"].clone();
    assert!(declared(&g)["retired"].is_object(), "the document declares the type its node is of");
    g.call("node param edit", j!({ "node": live.to_string(), "param": "tuning/retired", "expression": "0.25", "mode": "constant" }));

    write_node(&mount.join("nodes_signal"), "my_thing.py", "2.0");
    declare("{'shape': goofi.NumParam([1.0, 0.5], 0.0, 1.0)}");
    let diff = rescan(&g);
    assert_eq!(diff["changed"], j!(["signal:MyThing"]), "an edited file reports as changed");
    assert_eq!((&diff["added"], &diff["removed"]), (&j!([]), &j!([])));
    emits(&g, live, 2.0); // the running node is the new code
    assert!(g.graph().param_source(live, "tuning", "retired").is_none(), "a retired param has no source");
    assert_eq!(declared(&g).as_object().map(|p| p.keys().cloned().collect::<Vec<_>>()), Some(vec!["shape".to_string()]),
               "the document's declaration follows the file");

    // Removal closes the door; it does not reach into the graph.
    std::fs::remove_file(mount.join("nodes_signal").join("my_thing.py")).unwrap();
    assert_eq!(rescan(&g)["removed"], j!(["signal:MyThing"]));
    g.refuse("node add", j!({ "type": "MyThing" }));
    emits(&g, live, 2.0); // …and its instance still runs
    assert!(declared(&g).is_null(), "a type the library dropped is declared nowhere");
}

#[test]
fn a_patch_local_node_wins_the_name_and_is_marked_as_the_patchs_own() {
    // The roots are scanned in order and the patch last: the later file wins a shared name.
    let _py = require_python();
    let mut g = Goofi::new();
    let shipped = tempfile::tempdir().unwrap();
    let later = tempfile::tempdir().unwrap();
    write_node(shipped.path(), "my_thing.py", "1.0");
    write_node(shipped.path(), "only_shipped.py", "7.0");
    write_node(later.path(), "my_thing.py", "5.0");
    g.state.roots = vec![shipped.path().to_path_buf(), later.path().to_path_buf()];
    rescan(&g);

    let shadowed = g.add("MyThing");
    emits(&g, shadowed, 5.0); // the later root wins the name
    let kept = g.add("OnlyShipped");
    emits(&g, kept, 7.0); // and the earlier root's other nodes are still registered
    let r = g.call("library get", j!({ "type": "MyThing", "source": true }));
    assert_eq!(r["path"], goofi_core::path::to_slash(&later.path().join("my_thing.py")),
               "`library get` names the winning root, not the shadowed one: {r}");

    write_node(&g.state.mount().join("nodes_signal"), "my_thing.py", "9.0");
    rescan(&g);
    let uid = g.add("MyThing");
    emits(&g, uid, 9.0); // the patch's own file wins the name
    assert_eq!(g.row("signal:MyThing")["source"], "patch", "…and says where it came from");
    assert_eq!(g.row("signal:OnlyShipped")["source"], "builtin", "the shipped root's own node is not the patch's");
    let dir = shipped.path().file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(g.row("signal:OnlyShipped")["bundle"], j!(dir), "a root's node names the root, by its own directory name");
    assert!(g.row("signal:MyThing")["bundle"].is_null(), "the patch's own names no bundle");
}

#[test]
fn loading_a_patch_registers_the_nodes_it_ships_before_resolving_them() {
    // The ORDER is load-bearing: `load_doc` rejects a type it does not know.
    let _py = require_python();
    let g = Goofi::new();
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("patch.gfi");
    write_node(&g.state.mount().join("nodes_signal"), "my_thing.py", "5.0");
    rescan(&g);
    g.add("MyThing");
    g.call("session save", j!({ "path": target.to_string_lossy() }));

    // A SECOND manager, which is the real case: it has never seen this type.
    let opened = Goofi::new();
    opened.call("session load", j!({ "path": target.to_string_lossy() }));
    assert_eq!(opened.nodes().len(), 1);
    let uid = opened.graph().node_uids()[0];
    emits(&opened, uid, 5.0); // the instance runs the patch's code

    // `new` swaps in an empty workspace, so a type the previous patch brought stops being addable.
    opened.call("session new", j!({}));
    opened.refuse("node add", j!({ "type": "MyThing" }));
}

/// An audio producer that holds the level it was written with — which FILE a node runs, heard.
fn write_audio_node(dir: &Path, file: &str, value: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let source = format!(
        "use goofi_sdk::audio::goofi_core::SlotType;\n\
         use goofi_sdk::audio::{{AudioNode, Block, Manifest, OutputDecl}};\n\n\
         #[derive(Default)]\nstruct Level;\n\n\
         impl AudioNode for Level {{\n    \
         fn prepare(&mut self, _rate: f64) {{}}\n    \
         fn process(&mut self, b: &mut Block<'_>) {{\n        \
         b.outs[0].chan_mut(0).fill({value}f32);\n    \
         }}\n}}\n\n\
         static OUTS: &[OutputDecl] = &[OutputDecl {{ name: \"out\", kind: SlotType::Audio }}];\n\
         static MANIFEST: Manifest = Manifest {{ tags: &[], doc: \"holds a level\", inputs: &[], outputs: OUTS, params: &[] }};\n\n\
         goofi_sdk::audio::export!(Level, MANIFEST);\n"
    );
    std::fs::write(dir.join(file), source).unwrap();
}

/// Drive the audio clock and watch one node's `out` tap until it holds `want`.
fn holds(g: &Goofi, uid: goofi_tests::Uid, want: f32) {
    let probe = g.probe(uid, "out");
    g.until(&format!("{uid} to hold {want}"), |g| {
        drive(g, 4800);
        probe.latest().filter(|d| f32s(d)[0] == want)
    });
}

/// Whether a refresh's `added` or `changed` list names every one of `types`, in any order.
fn names(list: &serde_json::Value, types: &[&str]) -> bool {
    types.iter().all(|ty| list.as_array().is_some_and(|l| l.contains(&j!(ty))))
}

#[test]
fn a_rust_node_file_builds_loads_follows_its_edits_shadows_a_shipped_one_and_rides_an_archive() {
    let g = Goofi::new();
    // An authored file builds into the cache a scan reads, and runs: a signal node and an audio
    // node in one scan.
    let mount = g.state.mount();
    write_rust_node(&mount.join("nodes_signal"), "Twice.rs", "2.0");
    write_audio_node(&mount.join("nodes_audio"), "Level.rs", "0.25");
    let diff = rescan(&g);
    assert!(names(&diff["added"], &["audio:Level", "signal:Twice"]), "each file becomes a type: {diff}");
    let live = g.add("Twice");
    emits(&g, live, 2.0);
    // Authored after boot, so it runs HOSTED: its objects linked in a child of goofi's own
    // binary, and never in this process, which keeps every image it links.
    let r = g.call("library get", j!({ "type": "Twice" }));
    assert_eq!((&r["provenance"], &r["language"], &r["tier"]), (&j!("patch"), &j!("rust"), &j!("hosted")), "{r}");
    let level = g.add("audio:Level");
    holds(&g, level, 0.25);
    write_rust_node(&mount.join("nodes_signal"), "Twice.rs", "3.0");
    write_audio_node(&mount.join("nodes_audio"), "Level.rs", "0.5");
    let diff = rescan(&g);
    assert!(names(&diff["changed"], &["audio:Level", "signal:Twice"]), "an edited file reports as changed: {diff}");
    emits(&g, live, 3.0); // the running node is the new code
    holds(&g, level, 0.5);

    // A file that does not compile greys the type out with rustc's own words, and the instance
    // built from the last good file runs on.
    // The `export!` line is what names the SDK the file is built against.
    std::fs::write(mount.join("nodes_signal").join("Twice.rs"), "fn broken( {\ngoofi_sdk::signal::export!(Twice, MANIFEST);\n").unwrap();
    std::fs::write(mount.join("nodes_audio").join("Level.rs"), "fn broken( {\ngoofi_sdk::audio::export!(Level, MANIFEST);\n").unwrap();
    rescan(&g);
    let (row, audio_row) = (g.row("signal:Twice"), g.row("audio:Level"));
    for row in [&row, &audio_row] {
        assert_eq!(row["available"], false, "{row}");
        assert!(row["doc"].as_str().is_some_and(|d| d.contains("error")), "rustc's words reach the palette: {row}");
    }
    // The greyed row keeps the SHAPE it last loaded, because the canvas draws a node's slots and
    // params from it: the instance is still running and still wired, and a row with no slots
    // erased it from every open tab while its data kept flowing.
    assert_eq!(row["output_slots"], j!({ "out": "ARRAY" }), "the greyed row keeps its slots: {row}");
    assert!(row["params"].as_object().is_some_and(|p| !p.is_empty()), "and its params: {row}");
    let why = g.refuse("node add", j!({ "type": "Twice" }));
    assert!(why.contains("unavailable"), "{why}");
    assert!(g.refuse("node add", j!({ "type": "audio:Level" })).contains("unavailable"));
    emits(&g, live, 3.0);
    holds(&g, level, 0.5);
    write_rust_node(&mount.join("nodes_signal"), "Twice.rs", "3.0");
    write_audio_node(&mount.join("nodes_audio"), "Level.rs", "0.5");
    let diff = rescan(&g);
    assert!(names(&diff["changed"], &["audio:Level", "signal:Twice"]), "the fix is a change, built from the cache: {diff}");

    // A hosted node that ABORTS takes its child, not goofi: the node reports the exit, and the
    // next run starts a fresh child.
    std::fs::write(
        mount.join("nodes_signal").join("Crash.rs"),
        "use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, Outputs, Params};\n\
         #[derive(Default)]\nstruct Crash;\n\
         impl Node for Crash {\n    \
         fn process(&mut self, _i: &Inputs<'_>, _o: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult { std::process::abort() }\n}\n\
         static MANIFEST: Manifest = Manifest { tags: &[], doc: \"aborts\", inputs: &[], outputs: &[], params: &[], producer: true };\n\
         goofi_sdk::signal::export!(Crash, MANIFEST);\n",
    )
    .unwrap();
    assert_eq!(rescan(&g)["added"], j!(["signal:Crash"]));
    let crash = g.add("Crash");
    g.until("the abort to be reported on the node", |g| g.error(crash).filter(|e| e.contains("exited")).map(drop));
    assert!(g.call("library list", j!({}))["types"].as_array().is_some(), "goofi answers after the child died");
    emits(&g, live, 3.0);
}

/// A node that declares a thread-local of its own is refused before its code runs, with the
/// reason on its palette row: the loader gives an image no thread-local block.
#[test]
fn a_rust_node_with_a_thread_local_of_its_own_is_refused_with_the_reason() {
    let g = Goofi::new();
    let dir = g.state.mount().join("nodes_audio");
    std::fs::create_dir_all(&dir).unwrap();
    let source = "use goofi_sdk::audio::{AudioNode, Block, Manifest};\n\n\
        thread_local!(static COUNT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });\n\n\
        #[derive(Default)]\nstruct Local;\n\n\
        impl AudioNode for Local {\n    \
        fn prepare(&mut self, _rate: f64) {}\n    \
        fn process(&mut self, _b: &mut Block<'_>) { COUNT.set(COUNT.get() + 1) }\n}\n\n\
        static MANIFEST: Manifest = Manifest { tags: &[], doc: \"counts\", inputs: &[], outputs: &[], params: &[] };\n\n\
        goofi_sdk::audio::export!(Local, MANIFEST);\n";
    std::fs::write(dir.join("Local.rs"), source).unwrap();
    rescan(&g);
    let row = g.row("audio:Local");
    assert_eq!(row["available"], false, "{row}");
    assert!(row["doc"].as_str().is_some_and(|d| d.contains("thread-local data of its own")), "{row}");
    assert!(g.refuse("node add", j!({ "type": "audio:Local" })).contains("unavailable"));
}

/// The private library: `$GOOFI_HOME/.goofi/custom/`, the one root goofi writes into. A node
/// written in a patch is MOVED there, the patch stops holding it, a `.gfi` still carries it, and
/// a machine that already has it runs the library's copy — which is what lets an edit there
/// reach every patch that uses it.
#[test]
fn a_node_saved_to_the_private_library_leaves_the_patch_rides_the_archive_and_stays_one_file() {
    let _py = require_python();
    let library = tempfile::tempdir().unwrap();
    let mut g = Goofi::new();
    g.state.custom = library.path().to_path_buf();
    let mount = g.state.mount();
    let workspace = mount.join("nodes_signal");
    write_node(&workspace, "my_kept.py", "1.0");
    assert_eq!(rescan(&g)["added"], j!(["signal:MyKept"]), "the patch's own file becomes a type");

    let live = add_capped(&g, "MyKept");
    emits(&g, live, 1.0);
    let source = |g: &Goofi, ty: &str| g.row(ty)["source"].clone();
    assert_eq!(source(&g, "signal:MyKept"), "patch");
    // A shipped node cannot be saved as a custom node.
    assert!(g.refuse("library save", j!({ "type": "LFO" })).contains("not a custom node"));

    // Saved first, so the dot below is about the MOVE and not about the node just added.
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("kept.gfi");
    g.call("session save", j!({ "path": target.to_string_lossy() }));
    assert_eq!(g.call("session status", j!({}))["dirty"], false);

    let saved = g.call("library save", j!({ "type": "MyKept" }));
    assert_eq!(saved["type"], "signal:MyKept", "{saved}");
    assert!(!workspace.join("my_kept.py").exists(), "the file LEFT the patch: a move, not a copy");
    assert!(library.path().join("my_kept.py").exists(), "…and landed in the library");
    assert_eq!(source(&g, "signal:MyKept"), "custom", "…which is where the palette now says it is");
    assert_eq!(g.call("library get", j!({ "type": "MyKept" }))["provenance"], "custom");
    // A move is not an edit: the `.gfi` still carries the file, so the unsaved dot must not rise.
    assert_eq!(g.call("session status", j!({}))["dirty"], false, "a move alone does not dirty the patch");
    emits(&g, live, 1.0); // …and the instance was never restarted out from under the patch

    // The archive carries the library's copy, so the patch opens on a machine that has no library.
    g.call("session save", j!({}));
    let unpacked = tempfile::tempdir().unwrap();
    goofi_graph::archive::read_gfi(&target, &unpacked.path().join("workspace")).unwrap();
    assert!(unpacked.path().join("workspace/nodes_signal/my_kept.py").exists(),
            "the `.gfi` holds the node the patch uses, from the library");

    // A machine that HAS the node runs the library's file, and the copy the archive brought is
    // dropped — one file, so an edit to it reaches this patch too.
    let mut opened = Goofi::new();
    opened.state.custom = library.path().to_path_buf();
    opened.call("session load", j!({ "path": target.to_string_lossy() }));
    assert!(!opened.state.mount().join("nodes_signal/my_kept.py").exists(),
            "the archive's copy is dropped where the library already holds it, byte for byte");
    assert_eq!(source(&opened, "signal:MyKept"), "custom");
    assert_eq!(opened.call("session status", j!({}))["dirty"], false, "…and dropping it is not an edit");
    let running = |g: &Goofi| g.graph().node_uids()[0];
    emits(&opened, running(&opened), 1.0);

    // The library is the ONE source: an edit there reaches the patch that was saved before it.
    write_node(library.path(), "my_kept.py", "3.0");
    assert_eq!(rescan(&opened)["changed"], j!(["signal:MyKept"]));
    emits(&opened, running(&opened), 3.0);
}

/// The sweep removes the cache entries that nothing used for the checkout's time. A scan dates
/// what it finds, so the objects of a node that is still there stay, however old their build is.
/// The sweep of a start beside another session takes nothing: a build there can be that session's.
#[cfg(unix)] // a folder's time is set through an open of the folder
#[test]
fn the_sweep_of_node_builds_keeps_what_a_scan_found_and_takes_the_rest() {
    // The second session of this process, after its own, while no other situation counts them.
    goofi_tests::session_id();
    let _sole = goofi_tests::sole_session();
    let _beside = goofi_supervisor::session::Session::hold().expect("a second session");
    let dir = goofi_tests::scratch("swept");
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("Swept.rs");
    let shipped = std::fs::read_to_string(goofi_supervisor::layout::bundles().join("signal/NullArray.rs")).unwrap();
    std::fs::write(&source, format!("{shipped}// {}\n", std::process::id())).unwrap();
    let sdk = goofi_build::sdk_of(&shipped).expect("an SDK");
    let objects = goofi_build::ensure(sdk, &source).expect("the node builds");
    let build = objects.parent().expect("the build's folder");
    let stale = || std::time::SystemTime::now() - goofi_supervisor::session::STALE_AFTER;
    let age = || {
        let old = stale() - std::time::Duration::from_secs(3600);
        std::fs::File::open(build).and_then(|folder| folder.set_modified(old)).expect("an old build");
    };
    age();
    goofi_supervisor::session::sweep_runtime(goofi_supervisor::session::dated());
    assert!(objects.is_dir(), "the sweep of a start beside another session takes nothing");
    // Its scan dates the shipped builds, which the sweeps below then keep.
    let _started = Goofi::new();
    goofi_build::built(sdk, &source).expect("the scan finds the objects");
    let sweep = || goofi_supervisor::session::sweep_caches(stale());
    sweep();
    assert!(objects.is_dir(), "a build that a scan found stays");
    age();
    sweep();
    assert!(!build.exists(), "a build that nothing used goes");
    let _ = std::fs::remove_dir_all(dir);
}

/// Every shipped Rust node is objects that one rustc call made, linked in this process by the
/// loader against the one runtime library: no node is a library the system loads. Each image
/// answers its OWN declaration, though every node takes the SDK from the one runtime library.
#[test]
fn every_shipped_rust_node_is_objects_the_loader_links_and_each_describes_itself() {
    let g = Goofi::new();
    let mut described = std::collections::BTreeMap::new();
    for (path, type_name, _) in g.state.roots.iter().flat_map(|root| goofi_core::node::node_files(root)).filter(|(p, ..)| p.extension().is_some_and(|e| e == "rs")) {
        let source = std::fs::read_to_string(&path).unwrap();
        let sdk = goofi_build::sdk_of(&source).unwrap_or_else(|| panic!("{} names an SDK", path.display()));
        let objects = goofi_build::built(sdk, &path).unwrap_or_else(|why| panic!("{} was built: {why}", path.display()));
        let files: Vec<std::path::PathBuf> = std::fs::read_dir(&objects).unwrap().flatten().map(|e| e.path()).collect();
        let is = |f: &std::path::PathBuf, ext: &str| f.extension().is_some_and(|x| x == ext);
        assert!(files.iter().any(|f| is(f, "o")) && !files.iter().any(|f| is(f, std::env::consts::DLL_EXTENSION)), "{}: objects and no library: {files:?}", path.display());
        let image = goofi_build::load(&objects).unwrap_or_else(|why| panic!("{} loads: {why}", path.display()));
        let intro = goofi_core::node::parse_introspection(&image.describe).unwrap();
        assert_eq!(intro.engine, sdk.engine, "{}", path.display());
        let first = intro.doc.lines().next().unwrap_or_default().to_string();
        assert!(!first.is_empty() && source.contains(first.trim_end_matches('\\')), "{} describes its own manifest, not another node's: {first:?}", path.display());
        let ty = format!("{}:{type_name}", sdk.engine);
        assert!(described.insert(image.describe.clone(), ty.clone()).is_none(), "{ty} answers the declaration of {}", described[&image.describe]);
    }
    assert!(!described.is_empty(), "no shipped Rust node");
}
