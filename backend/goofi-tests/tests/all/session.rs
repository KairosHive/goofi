//! A whole authoring session: build a patch, save it, find it again, and open it somewhere else.

use goofi_tests::{f32s, hex, j, Goofi};
use serde_json::Value;

fn panel(g: &Goofi) -> String {
    goofi_tests::panel_ids(&g.doc()["arrangement"]).first().cloned().expect("the default panel")
}

#[test]
fn a_patch_is_built_saved_and_opened_somewhere_else_unchanged() {
    let g = Goofi::new();

    let osc = g.add("LFO");
    let buf = g.add("Buffer");
    let sink = g.add("Buffer");
    g.call("node edit", j!({ "node": hex(osc), "name": "carrier" }));
    // A node's viewer settings are the patch's: the archive carries them.
    g.call("node edit", j!({ "node": hex(osc), "viewer": [{ "slot": "out", "kind": "line", "settings": { "yScale": 2 } }] }));
    g.set_param(buf, "buffer", "size", 128);
    g.link(osc, "out", buf, "input");
    g.link(buf, "out", sink, "input");

    g.call("variable entry add", j!({ "name": "patch.gain", "value": 2.0 }));
    g.call("node param edit", j!({ "node": hex(sink), "param": "buffer/size",
                                   "expression": "vars.patch.gain * 64" }));
    // A control element is a variable that carries a widget, and the archive carries the record.
    g.call("variable entry edit", j!({ "name": "patch.gain", "control":
        { "kind": "knob", "min": 0.0, "max": 4.0, "step": 0.01, "x": 2.0, "y": 1.0, "w": 2.0, "h": 2.0 } }));
    let why = g.refuse("variable entry edit", j!({ "name": "patch.gain", "control": { "kind": "text" } }));
    assert!(why.contains("text") && why.contains("array"), "a widget that cannot draw the value: {why}");
    // A pad's sheet is a WIDE array: it rides the archive as a native file beside the manifest,
    // and a narrow value as a literal in it.
    g.call("control add", j!({ "group": "patch", "kind": "paint", "element": "pad", "resolution": 16 }));
    g.call("control paint", j!({ "group": "patch", "element": "pad", "ops": "fill #ff0000 : M 0 0 L 1000 0 L 1000 500 L 0 500 Z" }));
    let sheet = g.until("the painted sheet", |g| Some(g.snapshot_array("variables/patch.pad")).filter(|d| f32s(d)[3] > 0.0));
    // A lock rides the archive too, the entry's own and its group's, and so does what computes it.
    g.call("variable entry lock", j!({ "name": "patch.gain", "value": true }));
    g.call("variable entry edit", j!({ "name": "patch.gain", "expression": "nd('level')[0]" }));
    g.call("variable group lock", j!({ "group": "patch", "config": true }));
    // …and a literal over the sink's expression: the archive carries the whole record, the text retained.
    let level = g.add("_TestScalar");
    g.call("node edit", j!({ "node": hex(level), "name": "level" }));
    g.call("node param edit", j!({ "node": hex(sink), "param": "buffer/size", "value": 256 }));

    let scope = g.call("nodes group", j!({ "nodes": [hex(buf)], "pos": [40.0, 10.0] }))["inst_id"]
        .as_str().unwrap().to_string();
    assert_eq!(g.ports(&scope).len(), 2, "both cuts are exposed: {:?}", g.ports(&scope));

    // Nest it, and leave one port with nothing behind it. Between them these are every shape the
    // archive's one entity kind has to carry: a facade inside a facade, a port wired to another
    // scope's port, and a port whose inner wire is simply absent.
    let outer = g.call("nodes group", j!({ "nodes": [&scope], "pos": [80.0, 10.0] }))["inst_id"]
        .as_str().unwrap().to_string();
    let spare = g.call("node add", j!({ "type": "OutTable", "inst_id": outer, "pos": [5.0, 6.0] }))
        ["uid"].as_str().unwrap().to_string();
    g.call("node edit", j!({ "node": spare, "name": "spare" }));

    // The file says it in ONE vocabulary: a facade and a port are node records like any other, and
    // a port's inner wire is a link like any other.
    let yaml = g.call("session manifest", j!({}))["yaml"].as_str().unwrap().to_string();
    let saved: serde_json::Value = serde_yaml_ng::from_str(&yaml).unwrap();
    assert_eq!(saved["goofi"], env!("CARGO_PKG_VERSION"), "the manifest names its writer");
    let recs = saved["patch"]["nodes"].as_object().unwrap();
    assert_eq!(recs[&outer]["type"], "SubPatch", "the facade is a node record: {:?}", recs[&outer]);
    assert_eq!(recs[&spare]["type"], "OutTable", "…and so is the port");
    assert_eq!(recs[&scope]["scope"], outer, "membership rides the record it belongs to");
    // A source rides INLINE on the param it drives: the literal, the mode and the retained text.
    let source = &recs[&hex(sink)]["params"]["buffer"]["size"];
    assert_eq!((&source["value"], &source["mode"], &source["expression"]),
               (&j!(256), &j!("constant"), &j!("vars.patch.gain * 64")), "{source}");
    assert!(saved["patch"]["links"].as_object().is_some_and(|l| !l.is_empty()), "links are a keyed map");

    let saved_gain = saved["patch"]["variables"]["patch.gain"].clone();
    assert!(saved_gain.is_object(), "the element is in the file: {}", saved["patch"]["variables"]);
    assert_eq!((&saved_gain["control"]["kind"], &saved_gain["control"]["x"]), (&j!("knob"), &j!(2.0)),
               "the widget and its place ride the archive: {saved_gain}");
    assert_eq!(saved_gain["lock"], j!({ "config": false, "value": true }), "{saved_gain}");
    assert_eq!(saved_gain["expression"], j!("nd('level')[0]"), "{saved_gain}");
    assert!(saved_gain["value"].is_number(), "a narrow value is a literal in the manifest: {saved_gain}");
    assert!(saved["patch"]["variables"]["patch.pad"].get("value").is_none(), "a wide array is a file beside it");
    assert_eq!(saved["patch"]["variable_groups"]["patch"]["lock"]["config"], true, "{}", saved["patch"]["variable_groups"]);
    for group in goofi_core::variables::OWN_GROUPS {
        assert!(saved["patch"]["variable_groups"].get(group).is_none(), "`{group}`'s lock is goofi's, not the file's");
    }

    g.call("layout panel edit", j!({ "panel": panel(&g), "type": "viewer",
                                        "state": { "node": hex(osc), "slot": "out" } }));

    let before = g.doc();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("patch.gfi");

    g.call("session save", j!({ "path": path.to_string_lossy() }));
    assert_eq!(g.call("session status", j!({}))["dirty"], false, "a saved patch is clean");

    // Opened in an instance that has already held other nodes — a fresh one renumbers to the saved uids.
    let other = Goofi::new();
    for _ in 0..5 {
        other.add("LFO");
    }
    other.call("session load", j!({ "path": path.to_string_lossy() }));

    let after = other.doc();
    assert_eq!(after["nodes"], before["nodes"],
               "every node came back as it was, uid for uid — facades and ports among them");
    assert_eq!(after["links"], before["links"], "and so did every wire, inner ones included");
    assert_eq!(after["variables"], before["variables"]);
    assert_eq!(f32s(&other.snapshot_array("variables/patch.pad")), f32s(&sheet), "the sheet came back whole from `variables/patch.pad.npy`");
    assert!(path.exists() && std::fs::read(&path).unwrap().windows(27).any(|w| w == b"workspace/variables/patch.p"), "the archive carries the file");
    assert_eq!(after["arrangement"], before["arrangement"],
               "…so the panel still names a node that exists");
    assert_eq!(other.call("session status", j!({}))["dirty"], false,
               "a patch is not unsaved the moment it finishes loading");
    assert!(after["nodes"][hex(osc)]["viewers"].to_string().contains("\"yScale\":2"),
            "the viewer settings came back: {}", after["nodes"][hex(osc)]);
}

fn save_path(g: &Goofi) -> Option<String> {
    g.call("session status", j!({}))["save_path"].as_str().map(str::to_string)
}

fn dirty(g: &Goofi) -> bool {
    g.call("session status", j!({}))["dirty"] == true
}

/// A path as goofi spells it back: canonical and `/`-separated, the same resolution a save
/// applies — so an OS shorthand for the same file (a Windows 8.3 name) still compares equal.
fn spelled(p: &std::path::Path) -> String {
    goofi_core::path::to_slash(&goofi_core::path::canonical(p).unwrap())
}

#[test]
fn only_a_file_gives_a_patch_a_home_a_refused_load_changes_nothing_and_a_broken_layout_still_opens() {
    // The manager owns the stored path, because a plain Save overwrites it silently from any tab.
    let g = Goofi::new();
    assert_eq!(save_path(&g), None, "an unsaved patch has no home yet");
    g.add("LFO");

    // A save's ONLY job is writing to a backend path, so a save with no path is malformed.
    let why = g.refuse("session save", j!({}));
    assert!(why.contains("session save") && why.contains("path"), "{why}");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("patch.gfi");
    let mut ev = g.events();
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    assert_eq!(ev.next("save_path_changed")["save_path"].as_str(), Some(spelled(&path).as_str()));
    assert_eq!(save_path(&g).as_deref(), Some(spelled(&path).as_str()));
    // Readable only through `read_gfi` — a bare-YAML write would leave it "not a zip archive".
    let dest = dir.path().join("unpacked");
    let manifest = goofi_graph::archive::read_gfi(&path, &dest).unwrap();
    assert!(manifest.contains("LFO"), "the manifest is the serialized patch: {manifest}");
    assert!(dest.is_dir(), "the workspace tree rides along, empty or not");

    // A save that FAILS leaves the previous home standing; naming it would aim the next overwrite at it.
    let nowhere = dir.path().join("no-such-dir").join("patch.gfi");
    g.refuse("session save", j!({ "path": nowhere.to_string_lossy() }));
    assert_eq!(save_path(&g).as_deref(), Some(spelled(&path).as_str()), "the old home stands");

    // The workspace counts as unsaved work: a file the archive lacks, or an edit of a packed one.
    g.call("layout panel add", j!({ "name": "Second" }));
    std::fs::write(g.state.mount().join("agent.md"), b"notes").unwrap();
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    assert!(!dirty(&g), "the patch was just written to disk, workspace and all");
    std::fs::write(g.state.mount().join("scratch.txt"), b"written since the save").unwrap();
    assert!(dirty(&g), "a workspace file the archive lacks is an unsaved change");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    assert!(!dirty(&g), "saving again re-baselines the workspace");
    std::fs::write(g.state.mount().join("agent.md"), b"NOTES").unwrap();
    assert!(dirty(&g), "an edit to a packed file is an unsaved change too");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    std::fs::write(g.state.mount().join("agent.md"), b"note!").unwrap();
    assert!(dirty(&g), "a same-length in-place edit is an unsaved change");

    // A refused load leaves the open patch exactly as it was, workspace included.
    std::fs::write(g.state.mount().join("notes.md"), b"work in progress").unwrap();
    let before = g.doc();
    let mount = g.state.mount();
    // In the order the arm reaches them; the third pins commit-AFTER-parse.
    let junk = dir.path().join("junk.gfi");
    std::fs::write(&junk, "this: is: not: a patch").unwrap();
    let packed = dir.path().join("ws");
    std::fs::create_dir(&packed).unwrap();
    std::fs::write(packed.join("intruder.txt"), b"from the refused archive").unwrap();
    let bad = dir.path().join("bad.gfi");
    goofi_graph::archive::write_gfi(&bad, "this: is: not: a patch", &packed, &[]).unwrap();
    for target in [dir.path().join("absent.gfi"), junk, bad] {
        g.refuse("session load", j!({ "path": target.to_string_lossy() }));
    }
    // Valid YAML from a FUTURE goofi: the version gate refuses, and the refusal names the writer.
    let future = dir.path().join("future.gfi");
    goofi_graph::archive::write_gfi(&future, "version: 99\ngoofi: \"9.9.9\"\nroot: {}", &packed, &[]).unwrap();
    let refusal = g.refuse("session load", j!({ "path": future.to_string_lossy() }));
    assert!(refusal.contains("written by goofi 9.9.9"), "the writer is named: {refusal}");

    assert_eq!(g.doc(), before, "the open patch is untouched");
    assert_eq!(g.state.mount(), mount, "on the mount it was already using");
    assert_eq!(std::fs::read(mount.join("notes.md")).unwrap(), b"work in progress");
    assert!(!mount.join("intruder.txt").exists(), "and nothing from the refused archive landed");
    assert_eq!(save_path(&g).as_deref(), Some(spelled(&path).as_str()), "and the home stands");

    // `new` is the EMPTY patch, reached from a patch with a graph, an arrangement, a history and a
    // file; each half fails separately.
    let old_mount = g.state.mount();
    g.call("session new", j!({}));
    assert!(g.nodes().is_empty(), "no nodes");
    assert_eq!(g.call("layout inspect", j!({}))["text"].as_str().unwrap().matches("tab `").count(), 1,
               "no tabs of the previous patch");
    assert_eq!(save_path(&g), None, "no file behind it");
    assert!(!dirty(&g), "and nothing to save");
    assert_eq!(g.call("undo", j!({}))["changed"], false, "the history went with the patch");

    let mount = g.state.mount();
    assert_ne!(mount, old_mount, "a fresh workspace");
    assert!(!old_mount.exists(), "and the one it replaced is released, not leaked");

    // A document written by hand opens with what can stand, and says what it dropped.
    let doc = j!({ "version": 1, "goofi": "by hand", "patch": {
        "nodes": { "000000000000": { "type": "LFO", "name": "zero" },
                   "aaaaaaaaaaa1": { "type": "SubPatch", "name": "ring", "scope": "aaaaaaaaaaa1" } },
        "variables": { "desk.wave": { "value": [null, 0.5] },
                       "desk.tall": { "value": 0, "control": { "kind": "knob", "x": 0, "y": 0, "w": 16, "h": 1e15 } } },
        "timeline": { "k-18446744073709551615": { "name": "keys", "input": "", "kind": "note" } } } });
    let mut doc = doc;
    doc["patch"]["arrangement"] = g.doc()["arrangement"].clone();
    doc["patch"]["arrangement"]["#seq"] = j!(u64::MAX);
    let warnings = g.call("session load", j!({ "content": doc.to_string() }))["warnings"].to_string();
    assert!(warnings.contains("scope") && warnings.contains("widget") && warnings.contains("counter"), "what was dropped is said: {warnings}");
    assert!(g.nodes().len() == 1 && g.instances().len() == 1 && !g.nodes().contains(&"000000000000".to_string()), "{:?}", g.nodes());
}

#[test]
fn the_file_browser_answers_a_path_the_way_save_and_load_take_it() {
    // Expectations built from `goofi_core::path`'s own primitives: the function under test on both
    // sides would accept a normalizer that reversed the segments it re-attaches.
    use goofi_core::path::{canonical, to_slash};
    let g = Goofi::new();
    let list = |p: &str| g.call("dir list", j!({ "path": p }));
    let names = |l: &Value| -> Vec<String> {
        l["entries"].as_array().unwrap().iter()
            .map(|e| e["name"].as_str().unwrap().to_string()).collect()
    };

    let tmp = tempfile::tempdir().unwrap();
    for f in ["Beta.txt", "alpha.txt", ".hidden", "patch.gfi"] {
        std::fs::write(tmp.path().join(f), b"x").unwrap();
    }
    for d in ["Zeta", "apples"] {
        std::fs::create_dir_all(tmp.path().join(d)).unwrap();
    }

    let here = to_slash(&canonical(tmp.path()).unwrap());
    let listing = list(&tmp.path().to_string_lossy());
    assert_eq!(names(&listing), ["apples", "Zeta", "alpha.txt", "Beta.txt", "patch.gfi"],
               "directories first, then case-insensitively by name, and no dot-name");

    // A FILE path lists its parent, so a path typed into Save-As navigates.
    assert_eq!(list(&tmp.path().join("patch.gfi").to_string_lossy())["path"], here);

    // Navigation must NOT error, or the browser keeps showing the previous directory. `..` has no
    // `file_name()`, so an ancestor walk would silently drop it and land elsewhere.
    assert_eq!(list(&tmp.path().join("new/deeper").to_string_lossy())["path"],
               format!("{here}/new/deeper"));
    assert_eq!(list(&tmp.path().join("missing/../also-missing").to_string_lossy())["path"],
               format!("{here}/also-missing"));
}

/// The autosave beside the mount, once it exists: the recovery's nonce directory.
fn autosave_dir(g: &Goofi) -> std::path::PathBuf {
    g.state.mount().parent().unwrap().to_path_buf()
}

/// A copy of `dir` as a session nobody holds left it: what a crash leaves, minted for a test that
/// cannot let go of its own session's lock. Answers the nonce directory, and where the next boot
/// moves it to for safekeeping, both as goofi spells them.
fn crashed_copy(dir: &std::path::Path) -> (String, String) {
    let id = goofi_supervisor::session::fresh_id().unwrap();
    let dead = goofi_supervisor::session::workspace_dir(&id).join(dir.file_name().unwrap());
    goofi_graph::archive::copy_tree(dir, &dead).unwrap();
    let kept = goofi_supervisor::layout::recovery().join(&id).join(dir.file_name().unwrap());
    (goofi_core::path::to_slash(&dead), goofi_core::path::to_slash(&kept))
}

#[test]
fn unsaved_work_is_autosaved_beside_the_mount_and_a_crash_leaves_it_for_the_next_manager_to_offer() {
    let g = Goofi::new();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home.gfi");
    let manifest = |g: &Goofi| autosave_dir(g).join(goofi_graph::archive::MANIFEST);

    let osc = g.add("LFO");
    g.call("node edit", j!({ "node": hex(osc), "name": "carrier" }));
    g.until("an edit to be autosaved", |g| manifest(g).exists().then_some(()));
    assert!(std::fs::read_to_string(manifest(&g)).unwrap().contains("carrier"), "the manifest is the patch");
    let unnamed = g.call("session recoverable", j!({}));
    assert!(unnamed["recoveries"].as_array().unwrap().is_empty(), "a running session's autosave is not a recovery");

    // A save cleans the patch, and the autosave goes with the unsaved work it kept.
    g.call("session save", j!({ "path": home.to_string_lossy() }));
    g.until("the autosave to go with the save", |g| (!manifest(g).exists()).then_some(()));

    // Work after the save: a workspace file ALONE — no op, so only the watcher on the mount can
    // say it moved — and then the graph, both kept with the patch's home.
    std::fs::write(g.state.mount().join("notes.md"), b"kept").unwrap();
    g.until("a workspace edit to be autosaved", |g| manifest(g).exists().then_some(()));
    g.set_param(osc, "lfo", "sfreq", 3.0);
    g.until("the latest edit to be autosaved", |g| {
        std::fs::read_to_string(manifest(g)).ok().filter(|m| m.contains("sfreq:\n            value: 3\n")).map(|_| ())
    });
    let dir = autosave_dir(&g);

    // The crash: the same directory, as a dead session left it in temp — twice, one to open and
    // one to drop. Nothing is offered until a boot moves it to the recovery base for safekeeping.
    let (left, recover) = crashed_copy(&dir);
    let (_, discard) = crashed_copy(&dir);
    // …and one a session under ANOTHER home took: temp is machine-wide, the recovery is the home's.
    let (foreign, elsewhere) = crashed_copy(&dir);
    let sidecar = std::path::Path::new(&foreign).join("autosave.json");
    std::fs::write(&sidecar, std::fs::read_to_string(&sidecar).unwrap().replace(
        &goofi_core::path::to_slash(&goofi_supervisor::layout::home()), "/somewhere/else/.goofi")).unwrap();
    let opened = Goofi::new();
    assert!(!std::path::Path::new(&left).exists(), "the boot moved it out of temp");
    assert!(std::path::Path::new(&foreign).exists(), "another home's crash is left for that home's boot");
    let listed = opened.call("session recoverable", j!({}));
    let names: Vec<&str> = listed["recoveries"].as_array().unwrap().iter().map(|r| r["workspace"].as_str().unwrap()).collect();
    assert!(names.contains(&recover.as_str()) && names.contains(&discard.as_str()), "both offered: {listed}");
    assert!(!names.contains(&elsewhere.as_str()), "and not the other home's: {listed}");
    std::fs::remove_dir_all(std::path::Path::new(&foreign).parent().unwrap()).unwrap();
    let entry = listed["recoveries"].as_array().unwrap().iter().find(|r| r["workspace"] == recover).unwrap();
    assert_eq!(entry["home"], j!(spelled(&home)), "the home the save gave the patch");
    assert!(entry["at"].as_f64().unwrap() > 0.0, "when it was taken");

    // The one path an op removes wholesale is checked: nothing outside the recovery base.
    let why = opened.refuse("session discard", j!({ "workspace": tmp.path().to_string_lossy() }));
    assert!(why.contains("not a recovery"), "{why}");
    let why = opened.refuse("session recover", j!({ "workspace": goofi_core::path::to_slash(&dir) }));
    assert!(why.contains("not a recovery"), "a live workspace: {why}");
    opened.call("session discard", j!({ "workspace": &discard }));
    assert!(!std::path::Path::new(&discard).exists(), "discarded");
    let why = opened.refuse("session recover", j!({ "workspace": &discard }));
    assert!(why.contains("no autosave"), "{why}");

    // Recovered: the graph, the workspace file and the home come back, as UNSAVED work — a plain
    // save writes the home — and the recovery is taken off the list.
    opened.call("session new", j!({}));
    opened.call("session recover", j!({ "workspace": &recover }));
    let uid = opened.nodes()[0].clone();
    assert_eq!(opened.doc()["nodes"][&uid]["name"], "carrier");
    assert_eq!(opened.doc()["nodes"][&uid]["params"]["lfo"]["sfreq"]["value"], 3.0);
    assert_eq!(std::fs::read(opened.state.mount().join("notes.md")).unwrap(), b"kept");
    assert_eq!(save_path(&opened), Some(spelled(&home)));
    assert!(dirty(&opened), "a recovery is unsaved work");
    assert!(!std::path::Path::new(&recover).exists(), "taken up, the recovery is gone");
    opened.call("session save", j!({}));
    assert!(!dirty(&opened), "and the plain save wrote its home");
    assert!(std::fs::read(&home).unwrap().starts_with(b"PK"));

    // The boot pass: a dead session's directory with no autosave held nothing and goes. A clean
    // shutdown leaves neither.
    let husk = goofi_supervisor::session::workspace_dir(&goofi_supervisor::session::fresh_id().unwrap()).join("nonce");
    std::fs::create_dir_all(husk.join("workspace")).unwrap();
    std::fs::write(husk.join("workspace").join("AGENTS.md"), b"seeded").unwrap();
    let _booted = Goofi::new();
    assert!(!husk.parent().unwrap().exists(), "a husk goes at boot, its session directory with it");
    let nonce = autosave_dir(&g);
    drop(g);
    assert!(!nonce.exists(), "a clean shutdown releases the mount, autosave and all");
}

/// A vector param takes an expression for each element. Each one is a source of its own on the
/// node's record, and a paste and a load carry it like the source of a whole param.
#[test]
fn an_element_expression_of_a_vector_param_rides_a_paste_and_a_load() {
    let g = Goofi::new();
    let fill = g.add("graphics:Constant");
    g.call("node param edit", j!({ "node": hex(fill), "param": "constant/colour", "expression": "[t, 0.5, 0, 1]" }));
    let held = g.doc()["nodes"][hex(fill)]["params"]["constant"].clone();
    assert_eq!((&held["colour[0]"]["expression"], &held["colour[0]"]["mode"]), (&j!("t"), &j!("expression")),
               "the first element reads the clock: {held}");
    assert_eq!(held["colour[1]"]["expression"], "0.5", "{held}");

    let pasted = g.call("nodes paste", j!({ "doc": g.call("nodes copy", j!({ "nodes": [hex(fill)] }))["doc"], "pos": [240.0, 0.0] }));
    assert_eq!(pasted["warnings"], j!([]), "nothing is dropped: {pasted}");
    let copy = pasted["rename"][hex(fill)].as_str().expect("the copy's uid").to_string();
    assert_eq!(g.doc()["nodes"][&copy]["params"]["constant"], held, "the copy holds every element's expression");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("elements.gfi");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    let other = Goofi::new();
    other.call("session load", j!({ "path": path.to_string_lossy() }));
    assert_eq!(other.doc()["nodes"][hex(fill)]["params"]["constant"], held, "and so does the loaded patch");
}
