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

/// The same producer in Rust — built through cargo into the cache a scan reads.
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
    for name in ["retired", "shape[0]", "shape[2]"] {
        g.call("node param edit", j!({ "node": live.to_string(), "param": format!("tuning/{name}"), "expression": "0.25", "mode": "constant" }));
    }

    write_node(&mount.join("nodes_signal"), "my_thing.py", "2.0");
    declare("{'shape': goofi.NumParam([1.0, 0.5], 0.0, 1.0)}");
    let diff = rescan(&g);
    assert_eq!(diff["changed"], j!(["signal:MyThing"]), "an edited file reports as changed");
    assert_eq!((&diff["added"], &diff["removed"]), (&j!([]), &j!([])));
    emits(&g, live, 2.0); // the running node is the new code
    for name in ["retired", "shape[2]"] {
        assert!(g.graph().param_source(live, "tuning", name).is_none(), "a retired param has no source: {name}");
    }
    assert_eq!(g.graph().param_source(live, "tuning", "shape[0]").unwrap().state.expression, "0.25", "a kept element retains its source");
    assert!(g.error(live).is_none(), "the new instance has no error from retired params: {:?}", g.error(live));

    // Removal closes the door; it does not reach into the graph.
    std::fs::remove_file(mount.join("nodes_signal").join("my_thing.py")).unwrap();
    assert_eq!(rescan(&g)["removed"], j!(["signal:MyThing"]));
    g.refuse("node add", j!({ "type": "MyThing" }));
    emits(&g, live, 2.0); // …and its instance still runs
}

#[test]
fn a_patch_local_node_wins_the_name_and_is_marked_as_the_patchs_own() {
    // The patch is scanned SECOND so its own file wins a name the shipped root also uses.
    let _py = require_python();
    let mut g = Goofi::new();
    let shipped = tempfile::tempdir().unwrap();
    write_node(shipped.path(), "my_thing.py", "1.0");
    write_node(shipped.path(), "only_shipped.py", "7.0");
    g.state.roots = vec![shipped.path().to_path_buf()];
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
fn a_later_shipped_root_wins_the_name_without_dropping_the_earlier_one() {
    // Adding a root must not COST one — the failure a REPLACING flag causes.
    let _py = require_python();
    let mut g = Goofi::new();
    let builtin = tempfile::tempdir().unwrap();
    let mine = tempfile::tempdir().unwrap();
    write_node(builtin.path(), "my_thing.py", "1.0");
    write_node(builtin.path(), "only_builtin.py", "7.0");
    write_node(mine.path(), "my_thing.py", "5.0");
    g.state.roots = vec![builtin.path().to_path_buf(), mine.path().to_path_buf()];
    rescan(&g);

    let shadowed = g.add("MyThing");
    emits(&g, shadowed, 5.0); // the later root wins the name
    let kept = g.add("OnlyBuiltin");
    emits(&g, kept, 7.0); // and the earlier root's other nodes are still registered
}

#[test]
fn a_named_type_hands_back_the_file_that_is_actually_running() {
    // `rescan` overwrites forwards, so this first-match-wins search has to walk the roots
    // backwards to agree; dropping that `.rev()` passes every other test here.
    let _py = require_python();
    let mut g = Goofi::new();
    let builtin = tempfile::tempdir().unwrap();
    let mine = tempfile::tempdir().unwrap();
    write_node(builtin.path(), "my_thing.py", "1.0");
    write_node(mine.path(), "my_thing.py", "5.0");
    g.state.roots = vec![builtin.path().to_path_buf(), mine.path().to_path_buf()];
    rescan(&g);

    let r = g.call("library get", j!({ "type": "MyThing", "source": true }));
    assert!(r["text"].as_str().is_some_and(|s| s.contains("[5.0]")),
            "the file that RUNS is the file handed back: {r}");
    assert_eq!(r["provenance"], "shipped", "{r}");
    assert_eq!(r["path"], goofi_core::path::to_slash(&mine.path().join("my_thing.py")),
               "…and it names the winning root, not the shadowed one: {r}");

    write_node(&g.state.mount().join("nodes_signal"), "my_thing.py", "9.0");
    rescan(&g);
    let r = g.call("library get", j!({ "type": "MyThing", "source": true }));
    assert_eq!(r["provenance"], "patch", "{r}");
    assert!(r["text"].as_str().is_some_and(|s| s.contains("[9.0]")), "{r}");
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

const PY_LEVEL: &str = "import goofi\nimport numpy as np\nclass Level(goofi.SignalNode):\n    OUTPUTS = {\"out\": goofi.DataType.ARRAY}\n    def process(self):\n        return {\"out\": np.zeros(1, dtype=np.float32)}\n";

/// Drive the audio clock and watch one node's `out` tap until it holds `want`.
fn holds(g: &Goofi, uid: goofi_tests::Uid, want: f32) {
    let probe = g.probe(uid, "out");
    g.until(&format!("{uid} to hold {want}"), |g| {
        drive(g, 4800);
        probe.latest().filter(|d| f32s(d)[0] == want)
    });
}

/// A load scans every type again. A shipped Rust node's library has been open in this process
/// since boot, so it is the build that runs: native still, never a child per instance.
#[test]
fn a_load_keeps_the_libraries_the_boot_scan_opened_native() {
    let g = Goofi::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("native.gfi");
    let constant = g.add("signal:Constant");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    g.call("session load", j!({ "path": path.to_string_lossy() }));
    let shipped = ["Constant", "Math", "Noise", "Reshape"];
    for ty in shipped {
        let r = g.call("library get", j!({ "type": format!("signal:{ty}") }));
        assert_eq!((&r["language"], &r["tier"]), (&j!("rust"), &j!("native")), "{r}");
    }
    g.call("node param request", j!({ "node": goofi_tests::hex(constant), "param": "common/trigger", "request": "pulse" }));
    // The resource index is the process's, and other situations host nodes of their own beside this one.
    let hosts: Vec<String> = g.call("session status", j!({}))["resources"].as_array().into_iter().flatten()
        .filter(|e| e["kind"] == "child")
        .filter_map(|e| e["name"].as_str())
        .filter(|n| shipped.iter().any(|ty| n.starts_with(&format!("native node {ty} "))))
        .map(str::to_string)
        .collect();
    assert!(hosts.is_empty(), "a shipped node runs in this process after a load, not in a child: {hosts:?}");
}

#[test]
fn a_rust_node_file_builds_loads_follows_its_edits_shadows_a_shipped_one_and_rides_an_archive() {
    let g = Goofi::new();
    // A shipped node is SOURCE in the shipped root, where `library get` finds it, in each engine.
    let r = g.call("library get", j!({ "type": "LFO", "source": true }));
    assert_eq!((&r["provenance"], &r["language"], &r["tier"]), (&j!("shipped"), &j!("rust"), &j!("native")), "{r}");
    assert!(r["text"].as_str().is_some_and(|s| s.contains("impl Node for LFO")), "{r}");
    // The entry's own `source` says where the TYPE came from, and the file never overwrites it.
    assert_eq!(r["source"], "builtin", "{r}");
    let shipped_osc = std::path::PathBuf::from(r["path"].as_str().unwrap());
    let r = g.call("library get", j!({ "type": "Osc", "source": true }));
    assert_eq!((&r["provenance"], &r["language"], &r["tier"]), (&j!("shipped"), &j!("rust"), &j!("native")), "{r}");
    assert!(r["text"].as_str().is_some_and(|s| s.contains("impl AudioNode for Osc")), "{r}");

    // An authored file builds through cargo into the same cache, and runs — a signal node and an
    // audio node in one scan. A signal node with an audio node's stem is another type, and
    // `library get` finds each one's file.
    let mount = g.state.mount();
    write_rust_node(&mount.join("nodes_signal"), "Twice.rs", "2.0");
    write_audio_node(&mount.join("nodes_audio"), "Level.rs", "0.25");
    std::fs::write(mount.join("nodes_signal").join("Level.py"), PY_LEVEL).unwrap();
    assert_eq!(rescan(&g)["added"], j!(["audio:Level", "signal:Level", "signal:Twice"]), "each file becomes a type");
    let live = g.add("Twice");
    emits(&g, live, 2.0);
    // Authored after boot, so it runs HOSTED: its library in a child of goofi's own binary, which
    // is listed while it lives, and never in this process, whose loader could not unload it.
    let r = g.call("library get", j!({ "type": "Twice" }));
    assert_eq!((&r["provenance"], &r["language"], &r["tier"]), (&j!("patch"), &j!("rust"), &j!("hosted")), "{r}");
    let hosts = |g: &Goofi| -> Vec<String> {
        g.call("session status", j!({}))["resources"].as_array().into_iter().flatten()
            .filter(|e| e["kind"] == "child")
            .filter_map(|e| e["name"].as_str()).filter(|n| n.starts_with("native node Twice")).map(str::to_string).collect()
    };
    assert_eq!(hosts(&g).len(), 1, "one host child for the one instance: {:?}", hosts(&g));
    // A removed instance's child leaves on its own, taking its exchange's shared memory with it.
    // The session is shared by every situation, so the check reads only the child's own segments.
    let twice_hosts = || -> std::collections::BTreeSet<u32> {
        std::fs::read_dir("/proc").into_iter().flatten().flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
            .filter(|pid| {
                let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
                let ppid = stat.rsplit(") ").next().and_then(|rest| rest.split(' ').nth(1)).and_then(|p| p.parse::<u32>().ok());
                let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
                ppid == Some(std::process::id()) && cmd.ends_with(b"Twice\0")
            })
            .collect()
    };
    let before = twice_hosts();
    let second = g.add("Twice");
    emits(&g, second, 2.0);
    assert_eq!(hosts(&g).len(), 2, "{:?}", hosts(&g));
    let born: Vec<u32> = twice_hosts().difference(&before).copied().collect();
    // Only Linux has /proc to find the child by; elsewhere the leftover check stands down.
    let left_behind: Box<dyn Fn() -> Vec<String>> = match cfg!(target_os = "linux") {
        false => Box::new(Vec::new),
        true => {
            let [pid] = born[..] else { panic!("one new host child, not {born:?}") };
            let environ = std::fs::read(format!("/proc/{pid}/environ")).expect("the child's environment");
            let exchange = environ.split(|b| *b == 0).find_map(|kv| kv.strip_prefix(b"GOOFI_EXCHANGE=")).expect("an exchange");
            // `<session>;<exchange>;<port>;<token>`: the segments are `g<session>_<exchange>…`.
            let fields: Vec<&[u8]> = exchange.split(|b| *b == b';').collect();
            let prefix = format!("g{}_{}", String::from_utf8_lossy(fields[0]), String::from_utf8_lossy(fields[1]));
            let left_behind = move || -> Vec<String> {
                std::fs::read_dir("/dev/shm").into_iter().flatten().flatten()
                    .filter(|e| {
                        let name = e.file_name().to_string_lossy().into_owned();
                        name.starts_with(&format!("{prefix}q")) || name.starts_with(&format!("{prefix}a"))
                    })
                    .map(|e| e.path().to_string_lossy().into_owned())
                    .collect()
            };
            assert!(!left_behind().is_empty(), "the running child's exchange has segments under /dev/shm");
            Box::new(left_behind)
        }
    };
    g.call("node remove", j!({ "node": goofi_tests::hex(second) }));
    g.until("the removed instance's child to be gone", |g| (hosts(g).len() == 1).then_some(()));
    let start = std::time::Instant::now();
    let mut after = left_behind();
    while !after.is_empty() && start.elapsed() < goofi_tests::WAIT {
        std::thread::sleep(std::time::Duration::from_millis(50));
        after = left_behind();
    }
    assert!(after.is_empty(), "the removed instance's child left shared memory behind: {after:?}");
    let level = g.add("audio:Level");
    holds(&g, level, 0.25);
    let read = |ty: &str| g.call("library get", j!({ "type": ty, "source": true }));
    let (audio, signal) = (read("audio:Level"), read("signal:Level"));
    assert!(audio["text"].as_str().is_some_and(|s| s.contains("impl AudioNode for Level")), "{audio}");
    assert!(signal["text"].as_str().is_some_and(|s| s.contains("class Level")), "{signal}");
    write_rust_node(&mount.join("nodes_signal"), "Twice.rs", "3.0");
    write_audio_node(&mount.join("nodes_audio"), "Level.rs", "0.5");
    assert_eq!(rescan(&g)["changed"], j!(["audio:Level", "signal:Twice"]), "an edited file reports as changed");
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
    assert_eq!(rescan(&g)["changed"], j!(["audio:Level", "signal:Twice"]), "the fix is a change, built from the cache");

    // A stem the name rule refuses is not a node, in either language, exactly as a `_` stem is not,
    // and neither is a file whose stem is a built-in node's name: nothing is built, nothing is
    // listed, nothing changes when it is edited, and the built-in's row stands alone as its own.
    write_rust_node(&mount.join("nodes_signal"), "my-node.rs", "1.0");
    write_node(&mount.join("nodes_signal"), "2d.py", "1.0");
    std::fs::write(mount.join("nodes_audio").join("AudioOut.rs"), "fn never_built() {}\n").unwrap();
    let scanned = rescan(&g);
    assert_eq!((&scanned["added"], &scanned["changed"]), (&j!([]), &j!([])), "{scanned}");
    std::fs::write(mount.join("nodes_audio").join("AudioOut.rs"), "fn never_built_either() {}\n").unwrap();
    assert_eq!(rescan(&g)["changed"], j!([]));
    let listed = g.call("library list", j!({}));
    let names: Vec<&str> = listed["types"].as_array().unwrap().iter().filter_map(|v| v["type"].as_str()).collect();
    assert!(!names.iter().any(|n| ["my-node", "2d", "My-node"].contains(n)), "{names:?}");
    let rows: Vec<&serde_json::Value> = listed["types"].as_array().unwrap().iter().filter(|v| v["type"] == "audio:AudioOut").collect();
    assert!(rows.len() == 1 && rows[0].get("available").is_none(), "one row, and it loaded: {rows:?}");
    assert_ne!(g.call("library get", j!({ "type": "AudioOut" }))["provenance"], "patch");

    // An author's `Drop` that panics costs its own instance, never the process: the boundary
    // catches at every entry, teardown included.
    std::fs::write(
        mount.join("nodes_signal").join("Doomed.rs"),
        "use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, Outputs, Params};\n\
         #[derive(Default)]\nstruct Doomed;\n\
         impl Drop for Doomed { fn drop(&mut self) { panic!(\"doomed\") } }\n\
         impl Node for Doomed {\n    \
         fn process(&mut self, _i: &Inputs<'_>, _o: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult { Ok(()) }\n}\n\
         static MANIFEST: Manifest = Manifest { tags: &[], doc: \"panics on drop\", inputs: &[], outputs: &[], params: &[], producer: true };\n\
         goofi_sdk::signal::export!(Doomed, MANIFEST);\n",
    )
    .unwrap();
    assert_eq!(rescan(&g)["added"], j!(["signal:Doomed"]));
    let doomed = g.add("Doomed");
    g.call("node remove", j!({ "node": goofi_tests::hex(doomed) }));
    g.until("the doomed instance to be gone", |g| (g.graph().all_uids().len() == 2).then_some(()));
    assert!(g.call("library list", j!({}))["types"].as_array().is_some(), "the server answers after the drop");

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

    // A hosted node that hands an input on unchanged emits that very frame: it crosses back to
    // goofi as the input's name, and what leaves the node is what came in.
    std::fs::write(
        mount.join("nodes_signal").join("Through.rs"),
        "use goofi_core::SlotType;\n\
         use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params, SlotDecl};\n\
         #[derive(Default)]\nstruct Through;\n\
         impl Node for Through {\n    \
         fn process(&mut self, i: &Inputs<'_>, o: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {\n        \
         o.set(\"out\", i.get(\"data\").cloned().ok_or(\"no data\")?);\n        Ok(())\n    }\n}\n\
         static INS: &[SlotDecl] = &[SlotDecl { name: \"data\", kind: SlotType::Array, trigger_process: true, multi: false, required: true }];\n\
         static OUTS: &[OutputDecl] = &[OutputDecl { name: \"out\", kind: SlotType::Array }];\n\
         static MANIFEST: Manifest = Manifest { tags: &[], doc: \"passes its input on\", inputs: INS, outputs: OUTS, params: &[], producer: false };\n\
         goofi_sdk::signal::export!(Through, MANIFEST);\n",
    )
    .unwrap();
    assert_eq!(rescan(&g)["added"], j!(["signal:Through"]));
    let through = g.add("Through");
    g.link(live, "out", through, "data");
    emits(&g, through, 3.0);

    // An audio slot belongs to the audio SDK: a signal node that declares one is greyed out with
    // the SDK named, never registered.
    std::fs::write(
        mount.join("nodes_signal").join("Loud.rs"),
        "use goofi_core::SlotType;\n\
         use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params};\n\
         #[derive(Default)]\nstruct Loud;\n\
         impl Node for Loud {\n    \
         fn process(&mut self, _i: &Inputs<'_>, _o: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult { Ok(()) }\n}\n\
         static OUTS: &[OutputDecl] = &[OutputDecl { name: \"out\", kind: SlotType::Audio }];\n\
         static MANIFEST: Manifest = Manifest { tags: &[], doc: \"claims an audio slot\", inputs: &[], outputs: OUTS, params: &[], producer: true };\n\
         goofi_sdk::signal::export!(Loud, MANIFEST);\n",
    )
    .unwrap();
    rescan(&g);
    let loud = g.row("signal:Loud");
    assert_eq!(loud["available"], false, "{loud}");
    assert!(loud["doc"].as_str().is_some_and(|d| d.contains("goofi_sdk::audio")), "{loud}");

    // A shipped file copied into the patch shadows it, and the palette says so — a copy that kept
    // its source's mtime included, which is what a Finder copy and `fs::copy` on macOS make.
    let copy = mount.join("nodes_signal").join("LFO.rs");
    std::fs::copy(&shipped_osc, &copy).unwrap();
    let kept = std::fs::metadata(&shipped_osc).unwrap().modified().unwrap();
    std::fs::File::options().write(true).open(&copy).unwrap().set_modified(kept).unwrap();
    assert!(rescan(&g)["changed"].as_array().unwrap().contains(&j!("signal:LFO")));
    assert_eq!(g.row("signal:LFO")["source"], "patch");

    // The archive carries the SOURCE; a second goofi builds or finds the artifact and runs it.
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("rust.gfi");
    g.call("session save", j!({ "path": target.to_string_lossy() }));
    let opened = Goofi::new();
    opened.call("session load", j!({ "path": target.to_string_lossy() }));
    let of_type = |ty: &str| {
        let doc = opened.doc();
        let uids = opened.graph().node_uids();
        uids.into_iter().find(|u| doc["nodes"][goofi_tests::hex(*u)]["type"] == ty).expect(ty)
    };
    emits(&opened, of_type("signal:Twice"), 3.0);
    holds(&opened, of_type("audio:Level"), 0.5);

    std::fs::write(mount.join("nodes_signal").join("Consume.rs"), r#"
use goofi_core::{Data, Meta, SlotType};
use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params, SlotDecl};
#[derive(Default)]
struct Consume { frames: u32 }
impl Node for Consume {
    fn process(&mut self, i: &Inputs<'_>, o: &mut Outputs<'_>, c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {
        if i.get("data").is_some() {
            self.frames += 1;
            c.clear_input("data");
            return Ok(());
        }
        o.set("out", Data::array_f32(vec![1], (-(self.frames as f32)).to_le_bytes().to_vec(), Meta::new())?);
        Ok(())
    }
}
static INPUTS: &[SlotDecl] = &[SlotDecl { name: "data", kind: SlotType::Array, trigger_process: true, multi: false, required: false }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];
static MANIFEST: Manifest = Manifest { tags: &[], doc: "consumes each input frame", inputs: INPUTS, outputs: OUTPUTS, params: &[], producer: false };
goofi_sdk::signal::export!(Consume, MANIFEST);
"#).unwrap();
    assert_eq!(rescan(&g)["added"], j!(["signal:Consume"]));
    g.set_param(live, "common", "max_frequency", 2.0);
    let consume = g.add("Consume");
    g.set_param(consume, "common", "autotrigger", true);
    g.set_param(consume, "common", "max_frequency", 20.0);
    let consumed = g.probe(consume, "out");
    g.link(live, "out", consume, "data");
    let first = g.until("a Rust node to clear without an output", |_| {
        consumed.latest().filter(|d| f32s(d)[0] < 0.0).map(|d| f32s(&d)[0])
    });
    g.until("the cleared Rust input to receive another frame", |_| {
        consumed.latest().filter(|d| f32s(d)[0] < first)
    });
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

    // A save never overwrites of its own accord: a second node of that name is refused, and the
    // library's own file stands. The workspace file wins the name while it is there, which is what
    // makes it savable — and `library get` names the file it hides, which is what a caller asks
    // before it decides.
    write_node(&workspace, "my_kept.py", "5.0");
    rescan(&g);
    let why = g.refuse("library save", j!({ "type": "MyKept" }));
    assert!(why.contains("already holds"), "{why}");
    let hidden = g.call("library get", j!({ "type": "MyKept" }))["shadowed"].clone();
    assert_eq!(hidden.as_array().map(Vec::len), Some(1), "the library's file, and nothing else: {hidden}");
    assert_eq!(hidden[0]["provenance"], "custom", "{hidden}");
    assert_eq!(hidden[0]["path"], goofi_core::path::to_slash(&library.path().join("my_kept.py")));
    let kept = std::fs::read_to_string(library.path().join("my_kept.py")).unwrap();
    assert!(kept.contains("[1.0]"), "the library's own file is untouched: {kept}");

    // `--overwrite` is the one door through it: the file in the way is replaced, and the move is
    // the same move — the patch's own file leaves the workspace.
    let input = workspace.join("my_kept.py");
    let held_input = workspace.join(".held-source");
    std::fs::rename(&input, &held_input).unwrap();
    std::fs::create_dir(&input).unwrap();
    g.refuse("library save", j!({ "type": "MyKept", "overwrite": true }));
    assert_eq!(std::fs::read_to_string(library.path().join("my_kept.py")).unwrap(), kept);
    std::fs::remove_dir(&input).unwrap();
    std::fs::rename(&held_input, &input).unwrap();

    let renamed_input = workspace.join("my__kept.py");
    std::fs::rename(&input, &renamed_input).unwrap();
    let replaced = g.call("library save", j!({ "type": "MyKept", "overwrite": true }));
    assert!(!renamed_input.exists());
    assert!(!library.path().join("my__kept.py").exists());
    assert_eq!(replaced["type"], "signal:MyKept", "{replaced}");
    assert!(!workspace.join("my_kept.py").exists(), "…and the patch's file left, as any save moves it");
    let kept = std::fs::read_to_string(library.path().join("my_kept.py")).unwrap();
    assert!(kept.contains("[5.0]"), "the library holds what replaced it: {kept}");
    assert_eq!(g.call("library get", j!({ "type": "MyKept" }))["shadowed"], j!([]), "nothing stands behind it");
    emits(&g, live, 5.0);

    // Every custom node can save again, with an explicit overwrite or a new file name.
    g.refuse("library save", j!({ "type": "MyKept" }));
    g.call("library save", j!({ "type": "MyKept", "overwrite": true }));
    assert!(library.path().join("my_kept.py").is_file());
    for name in ["../escape", "other.rs", "_hidden.py"] {
        g.refuse("library save", j!({ "type": "MyKept", "name": name }));
    }
    write_rust_node(library.path(), "OtherLanguage.rs", "1.0");
    let why = g.refuse("library save", j!({ "type": "MyKept", "name": "other_language.py", "overwrite": true }));
    assert!(why.contains("another source language"));
    assert!(!library.path().join("other_language.py").exists());
    std::fs::remove_file(library.path().join("OtherLanguage.rs")).unwrap();
    let renamed = g.call("library save", j!({ "type": "MyKept", "name": "other_kept.py" }));
    assert_eq!(renamed["type"], "signal:OtherKept");
    assert!(library.path().join("my_kept.py").is_file());
    assert_eq!(std::fs::read(library.path().join("other_kept.py")).unwrap(), std::fs::read(library.path().join("my_kept.py")).unwrap());
    g.refuse("library save", j!({ "type": "MyKept", "name": "other_kept.py" }));

    // The library is the one source from here, so put back the file this patch was saved with.
    write_node(library.path(), "my_kept.py", "1.0");
    rescan(&g);
    emits(&g, live, 1.0);

    let second = add_capped(&g, "MyKept");
    emits(&g, second, 1.0); // …and the type is still addable, now from the library
    g.call("node remove", j!({ "node": second.to_string() }));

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

    // A machine with NO such library keeps the archive's own copy, as the patch's own file — and
    // so does one whose library holds a DIFFERENT file of that name, which is not the same node.
    let empty = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    write_node(other.path(), "my_kept.py", "8.0");
    for elsewhere in [empty.path(), other.path()] {
        opened.state.custom = elsewhere.to_path_buf();
        opened.call("session load", j!({ "path": target.to_string_lossy() }));
        assert!(opened.state.mount().join("nodes_signal/my_kept.py").exists(),
                "nothing here is that node, so the archive's own copy stands: {}", elsewhere.display());
        assert_eq!(source(&opened, "signal:MyKept"), "patch", "…and the patch's own wins the name");
        emits(&opened, running(&opened), 1.0);
    }
}

#[test]
fn a_rust_node_declares_an_expression_that_starts_off_and_it_registers_off() {
    let g = Goofi::new();
    g.graph().set_evaluator(std::sync::Arc::new(goofi_tests::FirstVar::default()));
    let dir = g.state.mount().join("nodes_signal");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Carried.rs"),
        "use goofi_core::SlotType;\n\
         use goofi_sdk::signal::{ExprDecl, ExprMode, Face, Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, ParamSpec, Params};\n\n\
         #[derive(Default)]\nstruct Carried;\n\n\
         impl Node for Carried {\n    \
         fn process(&mut self, _i: &Inputs<'_>, _o: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {\n        Ok(())\n    }\n}\n\n\
         static PARAMS: &[ParamDecl] = &[ParamDecl {\n    \
         expression: Some(ExprDecl { source: \"vars.signal.default_ufreq\", mode: ExprMode::Off }),\n    \
         ..ParamDecl::new(\"carried\", \"rate\", ParamSpec::Num { default: &[1.0], min: 0.0, max: 100.0, int: false, options: &[], face: Face::Plain })\n}];\n\
         static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: \"out\", kind: SlotType::Array }];\n\
         static MANIFEST: Manifest = Manifest {\n    \
         tags: &[], doc: \"carries an expression it does not run\", inputs: &[], outputs: OUTPUTS, params: PARAMS, producer: true,\n};\n\n\
         goofi_sdk::signal::export!(Carried, MANIFEST);\n",
    )
    .unwrap();
    assert_eq!(rescan(&g)["added"], j!(["signal:Carried"]));
    let uid = g.add("Carried");
    let rate = g.doc()["nodes"][goofi_tests::hex(uid)]["params"]["carried"]["rate"].clone();
    assert_eq!((&rate["expression"], &rate["mode"]), (&j!("vars.signal.default_ufreq"), &j!("constant")), "{rate}");
}

#[test]
fn the_shipped_audio_in_takes_a_frame_with_no_lanes_without_a_panic() {
    use goofi_core::node::{Body, ParamGroups, Params};
    let g = Goofi::new();
    let path = std::path::PathBuf::from(g.call("library get", j!({ "type": "signal:AudioIn" }))["path"].as_str().unwrap().to_string());
    let file = g.state.library.read_one(&path).expect("a node file");
    let read = file.read.expect("a declaration");
    let manifest = goofi_core::node::manifest_of(&file.type_name, &read.intro).unwrap();
    let Body::Rust { artifact, host } = &read.body else { panic!("a Rust node") };
    let mut params = ParamGroups::new();
    params.insert("audio".into(), goofi_core::indexmap::IndexMap::from([(
        "mode".to_string(),
        goofi_core::Param::Str { value: "window".into(), options: None, refresh: false },
    )]));
    let (factory, _) = goofi_runtime::hosted::factory(g.state.hub.clone(), artifact.clone(), host.clone(), manifest).unwrap();
    let mut node = factory(&params);
    node.setup(&mut goofi_sdk::node::NodeCtx::default(), &Params::new(&params)).expect("setup");
    let empty = goofi_core::Data::array_f32(vec![0, 5], Vec::new(), goofi_core::Meta::new()).unwrap();
    let (result, _) = goofi_tests::run_once(&mut *node, &[("input", Some(empty))], &Default::default(), &params);
    assert!(result.is_ok(), "a frame with no lanes holds no samples to frame: {result:?}");
}

/// Every shipped Rust node is objects that one rustc call made, linked in this process by the
/// loader against the one runtime library: no node is a library the system loads. Each image
/// answers its OWN declaration, though every node takes the SDK from the one runtime library,
/// and the grant holds what each asks. One line for each node: the objects, their bytes, the
/// classes it asks and the bytes of the thread-local arena it takes.
#[test]
fn every_shipped_rust_node_is_objects_the_loader_links_and_each_describes_itself() {
    let g = Goofi::new();
    let base = goofi_supervisor::layout::runtime().build();
    let mut described = std::collections::BTreeMap::new();
    let mut lines = Vec::new();
    for root in &g.state.roots {
        for (path, type_name, _) in goofi_core::node::node_files(root) {
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let sdk = goofi_build::sdk_of(&source).unwrap_or_else(|| panic!("{} names an SDK", path.display()));
            let objects = goofi_build::built(sdk, &path, &base).unwrap_or_else(|why| panic!("{} was built: {why}", path.display()));
            let files: Vec<std::path::PathBuf> = std::fs::read_dir(&objects).unwrap().flatten().map(|e| e.path()).collect();
            let (objs, bytes) = files.iter().filter(|f| f.extension().is_some_and(|x| x == "o")).fold((0, 0), |(n, b), f| (n + 1, b + f.metadata().unwrap().len()));
            assert!(objs > 0 && files.iter().all(|f| f.extension().is_none_or(|x| x != std::env::consts::DLL_EXTENSION)), "{}: objects and no library: {files:?}", path.display());
            let image = goofi_build::load(&objects).unwrap_or_else(|why| panic!("{} loads: {why}", path.display()));
            let intro = goofi_core::node::parse_introspection(&image.describe).unwrap();
            assert_eq!(intro.engine, sdk.engine, "{}", path.display());
            let first = intro.doc.lines().next().unwrap_or_default().to_string();
            assert!(!first.is_empty() && source.contains(first.trim_end_matches('\\')), "{} describes its own manifest, not another node's: {first:?}", path.display());
            let ty = format!("{}:{type_name}", sdk.engine);
            assert!(described.insert(image.describe.clone(), ty.clone()).is_none(), "{ty} answers the declaration of {}", described[&image.describe]);
            lines.push(format!("{ty} objects={objs} bytes={bytes} classes={} tls={}", image.report.caps(), image.tls()));
        }
    }
    let shipped = g.state.roots.iter().flat_map(|r| goofi_core::node::node_files(r)).filter(|(p, ..)| p.extension().is_some_and(|e| e == "rs")).count();
    assert_eq!(lines.len(), shipped);
    println!("{} shipped Rust nodes:\n{}", lines.len(), lines.join("\n"));
}
