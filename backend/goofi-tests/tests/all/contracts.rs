//! The contracts between goofi and everything that reads it: the op registry (which GENERATES the
//! frontend's op union, its word vocabulary and the MCP tool list) and the palette a client builds
//! every node from.

use std::collections::HashSet;

use goofi_bridge::ops::{registry, typescript, Row};
use goofi_bridge::vocab;
use goofi_core::SlotType;
use goofi_tests::{hex, j, Goofi};
use serde_json::Value;

/// The registry's row for the op `name`.
fn op_row(name: &str) -> &'static Row {
    registry().iter().find(|o| o.name == name).expect("registered")
}

/// A generated file, kept honest: on drift it is REWRITTEN and the test fails once.
fn regenerated(rel: &str, want: String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(want.as_str()) {
        std::fs::write(&path, &want).expect("rewriting the generated file");
        panic!("{rel} was stale; it has been regenerated — review and commit it");
    }
}

#[test]
fn every_op_and_vocabulary_row_is_well_formed_documented_and_reachable() {
    // An op's name is its phrase, words joined with single spaces. The phrase layer resolves a
    // line by the FIRST complete phrase it finds, so the set must be PREFIX-FREE: a phrase that
    // is a word-prefix of another would swallow it whole.
    const ARG_TYPES: &[&str] = &["uid", "string", "float", "int", "bool", "float2", "json",
                                 "any", "param_addr", "endpoint", "panel_type",
                                 "uid[]", "string[]", "float[]", "json[]"];
    // ONE bare namespace: the registry and the client's reserved phrases are prefix-free
    // together, which is what lets `session list` sit beside `session status`.
    let namespace: Vec<&str> =
        registry().iter().map(|o| o.name).chain(goofi_bridge::ops::RESERVED.iter().copied()).collect();
    let mut seen = HashSet::new();
    for name in &namespace {
        assert!(seen.insert(*name), "`{name}` is declared twice");
        let words: Vec<&str> = name.split(' ').collect();
        assert!(!words.is_empty() && words.iter().all(|w| !w.is_empty()
                && w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')),
                "`{name}` is not space-joined [a-z0-9_]+ words");
        for other in &namespace {
            let shorter: Vec<&str> = other.split(' ').collect();
            assert!(name == other || words.get(..shorter.len()) != Some(&shorter[..]),
                    "`{other}` is a word-prefix of `{name}` and would swallow it");
        }
    }
    for op in registry() {
        for a in op.args().iter() {
            assert!(ARG_TYPES.contains(&a.ty.as_str()), "`{}`'s `{}` has unknown type `{}`", op.name, a.name, a.ty);
            // `--json` is client-consumed and `--help` server-intercepted, ANYWHERE on a line —
            // an op declaring either would silently never receive it.
            assert!(a.name != "json" && a.name != "help",
                    "`{}` declares the reserved flag `--{}`", op.name, a.name);
        }
        assert!(!op.doc.is_empty() && !op.result.is_empty(), "`{}` is undocumented", op.name);
        assert!(op.positional <= op.args().len() && op.positional <= 2,
                "`{}` claims more positionals than it declares args", op.name);
        assert!(!op.doc().contains("{panel_types}") && !op.doc().contains("{viewer_kinds}") && !op.doc().contains("{boundary_types}"),
                "`{}` has an unexpanded placeholder — a model would read it verbatim", op.name);
        // Every op's arguments are a JSON Schema an MCP client can read, closed over its fields.
        assert_eq!(op.schema()["additionalProperties"], j!(false), "`{}` admits unknown arguments", op.name);
    }
    // The declarations are READ off the `Args` type: a required field, an optional one, and the
    // vocabulary words a newtype spells.
    let spelled = |name: &str| -> Vec<(String, String, bool)> {
        op_row(name).args().iter().map(|a| (a.name.clone(), a.ty.clone(), a.required)).collect()
    };
    let add = spelled("node add");
    assert_eq!((&add[0], &add[1]), (&("type".into(), "string".into(), true), &("pos".into(), "float2".into(), false)));
    assert_eq!(spelled("node param request"),
               vec![("node".into(), "uid".into(), true), ("param".into(), "param_addr".into(), true), ("request".into(), "string".into(), true)]);
    assert!(spelled("node add").iter().any(|(n, t, _)| n == "param" && t == "json[]"), "a list rides as `T[]`");
    // An unknown argument is refused on every op, hooked or not: the type is the validation.
    let g = Goofi::new();
    let why = g.refuse("node add", j!({ "type": "signal:LFO", "colour": "red" }));
    assert!(why.contains("colour"), "the refusal names the stray field: {why}");

    // A row with no dispatch arm answers `unknown op` while palette and tool list advertise it.
    for op in registry() {
        if let Err(e) = g.try_call(op.name, j!({})) {
            assert!(!e.contains(&format!("unknown op `{}`", op.name)),
                    "`{}` is in the registry but dispatch has no arm for it: {e}", op.name);
        }
    }

    // A tier crosses its shared cell as a byte, and must come back as itself.
    for tier in goofi_core::node::Isolation::ALL {
        let cell = goofi_core::node::IsolationCell::new(*tier);
        assert_eq!(cell.get().as_str(), tier.as_str(), "`{}` does not survive its cell", tier.as_str());
    }

    // The generator emits TS string literals with NO escaping, so a quote or newline breaks the file.
    let mut seen = HashSet::new();
    for (id, doc) in vocab::PANEL_TYPES.iter().map(|p| (p.id, p.doc))
        .chain(vocab::VIEWER_KINDS.iter().map(|k| (k.id, k.doc)))
    {
        assert!(seen.insert(id), "`{id}` is declared twice");
        assert!(!doc.is_empty(), "`{id}` is undocumented");
        for s in [id, doc] {
            assert!(!s.contains('\'') && !s.contains('\\') && !s.contains('\n'), "unquotable: {s}");
        }
    }
    // The engine mints panel entries of its own, each naming a type as a bare string.
    for ty in [goofi_graph::layout::DEFAULT_PANEL_TYPE, goofi_graph::layout::EMPTY_PANEL_TYPE] {
        assert!(vocab::panel_type(ty).is_some(), "`{ty}` is not a declared panel type");
    }
    // A kind's ViewSpec has to accept everything its component draws, or the frame is filtered out.
    for k in vocab::VIEWER_KINDS {
        if let vocab::Draws::Array { draws, accepts } = k.draws {
            assert!(draws.0 <= draws.1 && accepts.0 <= accepts.1, "`{}` has an empty range", k.id);
            assert!(accepts.0 <= draws.0 && accepts.1 >= draws.1,
                    "`{}` draws {draws:?} but its ViewSpec accepts only {accepts:?}", k.id);
        }
    }
    // The same tables are an op's reply, with what this goofi is: a reference is written from it.
    let words = g.call("op vocabulary", j!({}));
    assert_eq!(words["version"], j!(env!("CARGO_PKG_VERSION")));
    assert!(words["protocol_version"].as_i64().is_some_and(|v| v > 0), "{words}");
    let ids = |rows: &Value, key: &str| -> Vec<String> { rows.as_array().unwrap().iter().map(|r| r[key].as_str().unwrap().to_string()).collect() };
    assert_eq!(ids(&words["panel_types"], "id"), vocab::PANEL_TYPES.iter().map(|p| p.id).collect::<Vec<_>>());
    assert_eq!(ids(&words["viewer_kinds"], "id"), vocab::VIEWER_KINDS.iter().map(|k| k.id).collect::<Vec<_>>());
    assert_eq!(ids(&words["data_types"], "name"), SlotType::ALL.iter().map(|t| t.name()).collect::<Vec<_>>());
    assert_eq!(words["boundary_types"].as_array().unwrap().len(), goofi_graph::subpatch::BOUNDARY_TYPES.len());
    assert!(ids(&words["examples"], "slug").iter().all(|slug| !slug.is_empty()) && !words["tags"].as_array().unwrap().is_empty(), "{words}");
}

#[test]
fn the_generated_frontend_artifacts_still_match_the_tables_they_come_from() {
    regenerated("frontend/src/lib/api/ops.ts", typescript());
    regenerated("frontend/src/lib/api/vocab.ts", vocab::typescript());
    regenerated("frontend/src/lib/api/generated.ts", goofi_bridge::schemas::typescript());
    regenerated("frontend/src/lib/codec/frame.ts", goofi_codec::typescript());
}

#[test]
fn every_palette_row_carries_what_a_client_renders_a_node_from() {
    // The vocabulary is closed, so a palette facet is a set the client already knows — a free-text
    // category was one string per author. A page order is a statement the author makes; the
    // client draws what it is given.
    let g = Goofi::new();
    // The lock is DROPPED before the first op: `library list` takes the same one.
    let (declared, names): (Vec<(String, Vec<String>)>, Vec<&str>) = {
        let graph = g.graph();
        let declared = graph.library_entries().into_iter()
            .filter(|(_, l)| !l.manifest.type_name.starts_with('_'))
            .map(|(engine, l)| {
                let mut universal: Vec<String> = Vec::new();
                for d in graph.universal_decls(engine, l.manifest) {
                    if !universal.contains(&d.group.to_string()) {
                        universal.push(d.group.to_string());
                    }
                }
                let mut groups: Vec<String> = Vec::new();
                for d in l.manifest.params {
                    if !universal.contains(&d.group.to_string()) && !groups.contains(&d.group.to_string()) {
                        groups.push(d.group.to_string());
                    }
                }
                groups.extend(universal);
                (goofi_core::node::qualify(engine, l.manifest.type_name), groups)
            })
            .collect();
        (declared, graph.library_entries().into_iter().map(|(_, l)| l.manifest.type_name).collect())
    };
    assert!(!declared.is_empty(), "a fresh goofi offers a library");
    // Both or neither: registering without the `_` prefix ships a product node, and the prefix
    // without registration is invisible to the tests it exists for.
    for want in ["_TestEcho", "_TestSink", "_TestFail", "_TestPanic", "_TestSetupFail",
                 "_TestCounter", "_TestRequired", "_TestPicker", "_TestMute", "_TestConst"] {
        assert!(names.contains(&want), "{want} is not in the catalog: {names:?}");
        assert!(want.starts_with('_'), "{want} would show in the palette");
    }

    let palette = g.call("library list", j!({ "full": true }))["types"].as_array().expect("a palette").clone();
    let row = |ty: &str| palette.iter().find(|v| v["type"] == ty).unwrap_or_else(|| panic!("{ty} is in the palette"));
    // The index is what a chooser reads, so what it shows of a type is the doc's FIRST LINE: a
    // nutshell, short enough that seventy-five of them are a list and not a manual.
    let index = g.call("library list", j!({}))["types"].as_array().expect("an index").clone();
    let listed: Vec<&str> = index.iter().map(|t| t["type"].as_str().unwrap()).collect();
    assert!(!listed.iter().any(|t| goofi_core::node::bare(t).starts_with('_')),
            "a test node reached the palette: {listed:?}");
    assert!(listed.contains(&"signal:LFO") && listed.contains(&"signal:Buffer"), "{listed:?}");
    // The built-in bundles are the backend's own; the other bundles are not under test here.
    for (ty, groups) in declared {
        let row = row(&ty);
        if !["signal", "audio", "graphics"].contains(&row["bundle"].as_str().unwrap_or_default()) {
            continue;
        }
        let doc = row["doc"].as_str().unwrap_or_else(|| panic!("{ty}: a doc"));
        let nutshell = doc.split('\n').next().unwrap_or_default();
        assert!(!nutshell.is_empty() && nutshell.len() <= 80,
                "{ty}: the doc opens with a nutshell of 80 characters or less, not {}: {nutshell}", nutshell.len());
        let listed = index.iter().find(|v| v["type"] == ty).unwrap_or_else(|| panic!("{ty} is in the index"));
        assert_eq!(listed["doc"], j!(nutshell), "{ty}: the index shows the nutshell and stops there");
        for key in ["tags", "source", "available", "missing_deps", "params", "input_slots", "output_slots", "input_multi", "editor"] {
            assert!(listed.get(key).is_none(), "{ty}: the index carries `{key}`, which is `library get`'s");
        }
        let tags = row["tags"].as_array().expect("a tags list");
        // Every entry here is a SHIPPED type, and each declares one. An empty list is how a stale
        // wheel looks: the probe emits no tags and the feature is inert while the suite is green.
        assert!(!tags.is_empty(), "{ty}: a shipped type declares a tag");
        for t in tags {
            assert!(goofi_core::node::Tag::parse(t.as_str().unwrap()).is_some(), "{ty}: tag {t}");
        }
        let pages: Vec<&str> = row["params"].as_object().expect("pages").keys().map(String::as_str).collect();
        assert_eq!(pages, groups, "{ty}: the author's pages in declared order, then the engine's own");
        assert!(!pages.contains(&"common") || pages.last() == Some(&"common"), "{ty}: common is the last page: {pages:?}");
    }

    // The declarations a fresh goofi carries in its own binary pass the `show` rule.
    for (_, l) in g.graph().library_entries() {
        assert_eq!(goofi_core::node::illegal_param(l.manifest.params), None, "{}", l.manifest.type_name);
    }

    // A scan of a file whose import failed on `scipy`, as the probe answers it.
    let dir = g.state.mount().join("nodes_signal");
    std::fs::create_dir_all(&dir).unwrap();
    {
        let mut graph = g.graph();
        let scipy = goofi_core::node::NodeFile { path: dir.join("PsdScipy.py"), type_name: "PsdScipy".into(), stamp: None,
                                                 engine: "signal".into(), read: Err("scipy".into()) };
        graph.scan_root(&dir, &[scipy]);
        graph.add_patch_type("signal:PsdScipy");
    }
    let ty = g.row("signal:PsdScipy");
    assert_eq!(ty["available"], false);
    assert_eq!(ty["missing_deps"], j!(["scipy"]), "the machine-readable reason");
}

/// The replicated document is one projection carried as deltas: after every kind of write, what a
/// client holds equals the whole document read fresh off the graph.
#[test]
fn the_document_a_client_holds_is_the_whole_projection_after_every_write() {
    let g = Goofi::new();
    let same = |what: &str| {
        let held = g.doc();
        let whole = goofi_bridge::schemas::replica(&g.graph());
        assert_eq!(held, whole, "after {what}, the replicated document is not the whole projection");
    };
    same("the boot");
    let src = g.add("_TestConst");
    let sink = g.add("_TestSink");
    same("two nodes added");
    g.link(src, "out", sink, "input");
    same("a link");
    g.call("node param edit", j!({ "node": hex(src), "param": "constant/value", "value": 0.5 }));
    same("a literal");
    let name = g.name(&hex(src));
    g.call("node param edit", j!({ "node": hex(sink), "param": "control/value",
                                   "expression": format!("nd('{name}').out"), "mode": "expression" }));
    same("an expression");
    g.call("node edit", j!({ "node": hex(src), "name": "source", "pos": [10.0, 20.0] }));
    same("a rename and a move");
    g.call("variable entry add", j!({ "name": "knobs.gain", "value": 0.25 }));
    same("a variable");
    g.call("machine add", j!({ "name": "seq" }));
    same("a machine");
    g.call("layout panel add", j!({}));
    same("a panel");
    g.call("record arm", j!({ "output": format!("{}/out", hex(src)) }));
    same("an arming");
    g.call("node remove", j!({ "node": hex(sink) }));
    same("a removal");
    g.call("undo", j!({}));
    same("an undo");
    // The replica is the archive's own shape with every root present, and the declarations beside it.
    let doc = g.doc();
    for root in ["types", "nodes", "links", "variables", "variable_groups", "arrangement"] {
        assert!(doc.get(root).is_some(), "the document is missing its `{root}` root: {doc}");
    }
    g.call("session new", j!({}));
    same("a new session");
}
