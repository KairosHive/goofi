//! What an agent READS: the patch as a diagram, a node as a tab of text, the variables an
//! expression can name, and a node type's source.
//!
//! Goldens on purpose: the text IS the interface a model reads and acts on.

use goofi_tests::{Goofi, ep, hex, j};
use serde_json::Value;

/// Ages and the workspace path are per-run, so the golden pins everything but their values.
fn stable(s: &str, mount: &str) -> String {
    s.replace(mount, "<workspace>")
        .split_inclusive('\n')
        .map(|l| match l.split_once(" — for ") {
            Some((head, tail)) => format!("{head} — for <age>{}", &tail[tail.len() - 1..]),
            None => l.to_string(),
        })
        .collect()
}

fn text(g: &Goofi, op: &str, payload: Value) -> String {
    let mount = goofi_core::path::to_slash(&g.state.mount());
    stable(g.call(op, payload)["text"].as_str().expect("a text answer"), &mount)
}

/// A patch with a sub-patch (a Buffer behind an input boundary port), a top-level source wired
/// through that port, and a node that is erroring.
fn fixture() -> (Goofi, String) {
    let g = Goofi::new();
    let osc = g.add("LFO");
    let boom = g.add("_TestFail");
    let buf = g.add("Buffer");
    let scope = g.call("nodes group", j!({ "nodes": [hex(buf)], "pos": [40.0, 10.0] }))["inst_id"]
        .as_str().unwrap().to_string();
    let bnd = g.call("node add", j!({ "type": "InArray", "inst_id": scope,
                                     "pos": [0.0, 0.0] }))["uid"].as_str().unwrap().to_string();
    g.call("link add", j!({ "from": ep(&bnd, "value"), "to": ep(hex(buf), "input") }));
    g.call("link add", j!({ "from": ep(hex(osc), "out"), "to": ep(&scope, &bnd) }));
    // The fault is a REPORT — the graph does not hold it until the node has run and said so.
    g.until("the failing node's first fault", |g| g.error(boom));
    // The buffer can report a run on a hole from before its wire landed. A frame from it is a
    // run after the wire, and the report of that run clears the fault.
    let wired = g.probe(buf, "out");
    g.until("a frame from the wired buffer", |_| wired.latest());
    g.until("the buffer's fault clears", |g| g.error(buf).is_none().then_some(()));
    (g, scope)
}

#[test]
fn inspect_patch_draws_the_scope_asked_for_and_get_patch_says_what_is_broken() {
    let (g, scope) = fixture();
    assert_eq!(
        text(&g, "nodes inspect", j!({})),
        "\
scope: root

```mermaid
flowchart LR
  lfo0[\"lfo0: signal:LFO\"]
  testfail0[\"⚠ testfail0: signal:_TestFail\"]
  subpatch0[[\"subpatch0\"]]
  lfo0 -- out→value --> subpatch0
```

names: a node's mermaid id is its name, which every op takes.
"
    );

    // What is BROKEN is the patch's business, not this scope's — one read, and the node's path
    // says where it lives, so a scope view never has to carry a neighbour's fault.
    let health = g.call("session status", j!({}));
    let errs = health["errors"].as_array().cloned().unwrap_or_default();
    assert_eq!(errs.len(), 1, "one standing error: {health}");
    assert_eq!(errs[0]["node"], "testfail0", "the name is what a caller passes back: {health}");
    assert_eq!(errs[0]["path"], "testfail0");
    assert_eq!(errs[0]["error"], "the sensor is unplugged");
    assert!(errs[0]["standing"].as_f64().is_some(), "and how long it has stood: {health}");
    // A node that fails run after run is held to one run a second, and both reads say so.
    g.until("the limit to be said", |g| (g.call("session status", j!({}))["errors"][0]["warning"] == "limited").then_some(()));
    let said = g.call("node state", j!({ "node": "testfail0" }));
    assert!(said["text"].as_str().unwrap().contains("held to one run a second"), "{said}");

    // A sub-patch scope draws its boundary ports as the nodes they are.
    assert_eq!(
        text(&g, "nodes inspect", j!({ "scope": scope })),
        "\
scope: subpatch0

```mermaid
flowchart LR
  buffer0[\"buffer0: signal:Buffer\"]
  in0([\"in0: InArray\"])
  in0 -- value\u{2192}input --> buffer0
```

names: a node's mermaid id is its name, which every op takes.
"
    );
    // The erroring node is in ROOT, and this is a sub-patch: a scope reports its own faults alone.
    assert!(!text(&g, "nodes inspect", j!({ "scope": scope })).contains("testfail0"));
}

#[test]
fn inspect_node_reports_params_whether_each_slot_is_emitting_and_the_error() {
    let g = Goofi::new();
    let osc = g.add("LFO");
    g.call("node param edit", j!({ "node": hex(osc), "param": "lfo/amplitude",
                                   "expression": "vars.signal.default_ufreq / 30" }));
    // A rate is MEASURED, so it needs two emits and a report across the status service.
    g.until("the LFO's measured rate", |g| {
        g.graph().node_ufreq(osc)
    });

    // The stage and the binding error are reports too: read the text when it holds all three.
    let out = g.until("the node's stage, rate and binding error", |g| {
        Some(text(g, "node state", j!({ "node": hex(osc) }))).filter(|t| {
            t.contains("stage ready") && t.contains("emitting at ")
                && t.lines().any(|l| l.starts_with("error: ") && l.contains("no expression evaluator available"))
        })
    });
    assert!(out.starts_with(&format!("lfo0: signal:LFO (uid {}, native, stage ready)", hex(osc))),
            "{out}");
    // The goldened inline param format, round-trippable into `node param edit`…
    assert!(out.contains("  lfo.frequency = 1 (num 0.1..100)"), "{out}");
    assert!(out.contains("  common.frequency_mode = \"updates-per-second\" (string one of [updates-per-second, "),
            "{out}");
    // …and into its expression half. This binding cannot compile (no evaluator here), shown inline.
    assert!(out.contains("  lfo.amplitude = expr: vars.signal.default_ufreq / 30 → 1 [error: "),
            "{out}");
    // The slot line never carries the frame: there is one door onto a node's data and it is `/data`.
    assert!(out.contains("  out: ARRAY — emitting at "), "the emitting line: {out}");
    assert!(!out.contains("f32["), "no frame contents leak into an inspection: {out}");
    // The wording is the GRAPH's: it could not bind the source, so the node never saw it.
    let err = out.lines().find(|l| l.starts_with("error: ")).unwrap_or_else(|| panic!("{out}"));
    assert!(err.contains("no expression evaluator available") && err.contains(" — for <age>"),
            "an error line carries its age, so a settling node reads differently from a broken one: {out}");

    // A node that has never emitted says so, rather than reading as healthy silence.
    let idle = g.add("Buffer");
    let idle_out = text(&g, "node state", j!({ "node": hex(idle), "params": false }));
    assert!(idle_out.contains("  out: ARRAY — nothing emitted yet"), "{idle_out}");
    assert!(idle_out.ends_with("error: none\n"), "{idle_out}");

    // The flags actually gate their sections.
    let bare = text(&g, "node state", j!({ "node": hex(osc), "params": false, "error": false }));
    assert!(!bare.contains("params:") && !bare.contains("error:"), "{bare}");

    // An unknown slot is refused by naming the ones that exist.
    let why = g.refuse("node state", j!({ "node": hex(osc), "slot": "psd" }));
    assert!(why.contains("no output slot `psd`") && why.contains("out"), "{why}");

}

#[test]
fn one_named_type_is_the_catalog_entry_plus_the_file_behind_it() {
    let g = Goofi::new();
    // The catalog and one entry of it are the same read at three widths, so the narrow ones must
    // agree with the wide one rather than be assembled a second way.
    let pick = |v: &Value| v["types"].as_array().cloned().unwrap_or_default().into_iter()
        .find(|t| t["type"] == "signal:LFO").expect("the LFO is in the palette");
    let listed = pick(&g.call("library list", j!({ "full": true })));

    // A bare name resolves while one engine offers it, and answers the QUALIFIED row.
    let v = g.call("library get", j!({ "type": "LFO" }));
    assert_eq!(v["type"], listed["type"]);
    assert_eq!(v["doc"], listed["doc"], "one entry says what the catalog says");
    assert_eq!(v["params"], listed["params"]);
    assert_eq!(v["language"], "rust");
    assert_eq!(v["tier"], "native");
    // A shipped Rust node is SOURCE in the shipped root, exactly as a Python one would be.
    assert_eq!(v["provenance"], "shipped", "{v}");
    assert!(v["path"].as_str().is_some_and(|p| p.ends_with("/signal/LFO.rs")), "{v}");
    // The manifest a caller needs instead comes along.
    assert_eq!(v["output_slots"]["out"], "ARRAY");
    // The FILE is a fourth width again: named always, read only when asked for — and under
    // `text`, because `source` on an entry is where the TYPE came from.
    assert!(v.get("text").is_none(), "the file is `--source`'s, not every reader's: {v}");
    let full = g.call("library get", j!({ "type": "LFO", "source": true }));
    assert!(full["text"].as_str().is_some_and(|s| s.contains("impl Node for LFO")), "{full}");
    assert_eq!(full["source"], listed["source"], "the file never overwrites the origin: {full}");
    assert!(g.refuse("library get", j!({ "type": "Nope" })).contains("unknown node type `Nope`"));
}
