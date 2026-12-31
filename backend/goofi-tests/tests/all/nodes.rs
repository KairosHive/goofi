//! Node files in a workspace: written, rescanned, edited, shadowed, saved and reopened — through
//! the real scan on the real Python, so the running node IS the file's code.

use std::path::Path;

use goofi_tests::{drive, f32s, hex, j, require_python, Goofi};

/// A producer that emits the number it was written with — which FILE a node runs, observable —
/// and one more for each run that reads its pulse true.
fn write_node(dir: &Path, file: &str, value: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let source = format!(
        "import goofi\nimport numpy as np\n\nclass Emit(goofi.SignalNode):\n    \
         OUTPUTS = {{\"out\": goofi.DataType.ARRAY}}\n    PARAMS = {{\"gate\": {{\"fire\": goofi.PulseParam()}}}}\n    PRODUCER = True\n\n    \
         def process(self):\n        self.fired = getattr(self, \"fired\", 0) + (self.params.gate.fire is True)\n        \
         return {{\"out\": np.array([{value} + self.fired], dtype=\"float32\")}}\n"
    );
    std::fs::write(dir.join(file), source).unwrap();
}

/// The same producer in Rust — built through cargo into the cache a scan reads.
fn write_rust_node(dir: &Path, file: &str, value: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let source = format!(
        "use goofi_core::{{Data, Meta, SlotType}};\n\
         use goofi_sdk::signal::{{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, ParamSpec, Params}};\n\n\
         #[derive(Default)]\nstruct Emit(f32);\n\n\
         impl Node for Emit {{\n    \
         fn process(&mut self, _i: &Inputs<'_>, o: &mut Outputs<'_>, _c: &mut NodeCtx, p: &Params<'_>) -> NodeResult {{\n        \
         self.0 += f32::from(u8::from(p.bool(\"gate\", \"fire\") == Some(true)));\n        \
         let bytes = ({value}f32 + self.0).to_le_bytes().to_vec();\n        \
         o.set(\"out\", Data::array_f32(vec![1], bytes, Meta::new())?);\n        \
         Ok(())\n    }}\n}}\n\n\
         static OUTPUTS: &[OutputDecl] = &[OutputDecl {{ name: \"out\", kind: SlotType::Array }}];\n\
         static MANIFEST: Manifest = Manifest {{\n    \
         tags: &[], doc: \"emits a number, and one more for each run that reads its pulse true\", inputs: &[], outputs: OUTPUTS,\n    \
         params: &[ParamDecl::new(\"gate\", \"fire\", ParamSpec::Pulse)], producer: true,\n}};\n\n\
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
        std::fs::write(path, source.replace("PARAMS = {", &format!("PARAMS = {{'tuning': {params}, "))).unwrap();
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
    // A pulse is `True` in one `process` of a Python node, and in no later one.
    let read = g.probe(kept, "out");
    g.call("node param request", j!({ "node": hex(kept), "param": "gate/fire", "request": "pulse" }));
    emits(&g, kept, 8.0);
    assert!(g.stays(|_| read.latest().is_none_or(|d| f32s(&d)[0] <= 8.0)), "one run reads the pulse true");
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
         use goofi_sdk::audio::{{AudioNode, Block, Manifest, OutputDecl, ParamDecl, ParamSpec}};\n\n\
         goofi_sdk::audio::params! {{ FIRE = ParamDecl::new(\"gate\", \"fire\", ParamSpec::Pulse), }}\n\n\
         #[derive(Default)]\nstruct Level(f32);\n\n\
         impl AudioNode for Level {{\n    \
         fn audio_params(&self, _declared: usize) -> usize {{ 0 }}\n    \
         fn process(&mut self, b: &mut Block<'_>) {{\n        \
         self.0 += b.scalars[P::FIRE];\n        \
         b.outs[0].chan_mut(0).fill({value}f32 + self.0);\n    \
         }}\n}}\n\n\
         static OUTS: &[OutputDecl] = &[OutputDecl {{ name: \"out\", kind: SlotType::Audio }}];\n\
         static MANIFEST: Manifest = Manifest {{ tags: &[], doc: \"holds a level, and one more for each block that reads its pulse high\", inputs: &[], outputs: OUTS, params: PARAMS }};\n\n\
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
    // An authored file builds through cargo into the cache a scan reads, and runs: a signal node
    // and an audio node in one scan.
    let mount = g.state.mount();
    write_rust_node(&mount.join("nodes_signal"), "Twice.rs", "2.0");
    write_audio_node(&mount.join("nodes_audio"), "Level.rs", "0.25");
    let diff = rescan(&g);
    assert!(names(&diff["added"], &["audio:Level", "signal:Twice"]), "each file becomes a type: {diff}");
    let live = g.add("Twice");
    emits(&g, live, 2.0);
    // Authored after boot, so it runs HOSTED: its library in a child of goofi's own binary, and
    // never in this process, whose loader could not unload it.
    let r = g.call("library get", j!({ "type": "Twice" }));
    assert_eq!((&r["provenance"], &r["language"], &r["tier"]), (&j!("patch"), &j!("rust"), &j!("hosted")), "{r}");
    let level = g.add("audio:Level");
    holds(&g, level, 0.25);
    // A pulse crosses each boundary as a level one run long: one `process` of the hosted child
    // and one block of the audio thread read it, and no later one.
    let (once, blip) = (g.add("Twice"), g.add("audio:Level"));
    let fire = |node: goofi_tests::Uid| g.call("node param request", j!({ "node": hex(node), "param": "gate/fire", "request": "pulse" }));
    let read = g.probe(once, "out");
    fire(once);
    emits(&g, once, 3.0);
    assert!(g.stays(|_| read.latest().is_none_or(|d| f32s(&d)[0] <= 3.0)), "one run reads the pulse true");
    for want in [0.25, 1.25] {
        holds(&g, blip, want);
        fire(blip);
    }
    holds(&g, blip, 2.25);
    // A source on the pulse is a gate on every engine: the rise of an audio output the plan
    // could carry is one block. The count is then settled: a longer pulse would go past it.
    g.bind(blip, "gate", "fire", format!("nd('{}')", g.name(&hex(level))));
    holds(&g, blip, 3.25);
    drive(&g, 48_000);
    holds(&g, blip, 3.25);
    let why = g.refuse("node param edit", j!({ "node": hex(blip), "param": "gate/fire", "trigger": true }));
    assert!(why.contains("signal node"), "{why}");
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
