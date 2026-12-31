//! A state machine built through ops, read through its playheads' variables, and driven by every
//! decision mode and by conditions over its variables, its playheads, its states and the nodes,
//! then saved, reopened and undone; and the stepper itself on explicit instants.

use std::sync::Arc;

use goofi_core::indexmap::IndexMap;
use goofi_core::Data;
use goofi_graph::expr_rewrite::Target;
use goofi_graph::machine::Machines;
use goofi_core::node::Local;
use goofi_runtime::python::inproc::PyExprEvaluator;
use goofi_tests::{f32s, hex, j, number, Goofi};
use serde_json::Value;

/// A playhead variable as text.
fn text(g: &Goofi, name: &str) -> String {
    g.variable(name).as_str().unwrap_or_default().to_string()
}

/// Whether the playhead rests in `state`, off the KIND of its `progress` frame: a functional
/// while it flies, the plain 1 once the machine has landed it. The number alone cannot say: a
/// flight's progress rounds to 1 just before it lands. The two snapshots are two reducers, and
/// one behind the other answers a departure as a rest, so the store says it too: both frames
/// read under its one lock, as the machines write a pass under it.
fn resting_in(g: &Goofi, playhead: &str, state: &str) -> bool {
    let snapshot = |name: &str| g.call("node snapshot", j!({ "output": format!("variables/{playhead}_{name}") }));
    let shown = snapshot("state")["value"] == j!(state) && snapshot("progress")["shape"].is_array();
    let graph = g.graph();
    let store = graph.variables();
    let held = |name: &str| store.get(&format!("{playhead}_{name}")).cloned();
    shown && held("state").is_some_and(|d| d.as_str() == Ok(state)) && held("progress").is_some_and(|d| d.as_functional().is_none())
}

/// Poll until the playhead is at rest in `state`.
fn at_rest_in(g: &Goofi, playhead: &str, state: &str) {
    g.until(&format!("{playhead} to rest in {state}"), |g| resting_in(g, playhead, state).then_some(()));
}

/// The machines as the document holds them, read by NAME: every record under its name, and every
/// id a record spells (an attribute's in `values`, `envelopes` and `exit_values`, a state's in
/// `from`, `to` and `start`) as the name it keys. The document itself keys by id.
fn named(g: &Goofi) -> Value {
    fn rekey(map: &Value, names: &dyn Fn(&str) -> String, each: &dyn Fn(&Value) -> Value) -> Value {
        Value::Object(map.as_object().into_iter().flatten().map(|(id, v)| (names(id), each(v))).collect())
    }
    let name_in = |map: &Value, id: &str| map[id]["name"].as_str().unwrap_or(id).to_string();
    rekey(&g.doc()["machines"], &|id| name_in(&g.doc()["machines"], id), &|m| {
        let attr = |id: &str| name_in(&m["attributes"], id);
        let state = |id: &str| name_in(&m["states"], id);
        let mut out = m.clone();
        out["attributes"] = rekey(&m["attributes"], &attr, &Value::clone);
        out["states"] = rekey(&m["states"], &state, &|s| {
            let mut s = s.clone();
            for key in ["values", "envelopes", "exit_values", "value_expressions"] {
                s[key] = rekey(&s[key], &attr, &Value::clone);
            }
            s
        });
        out["transitions"] = rekey(&m["transitions"], &str::to_string, &|t| {
            let mut t = t.clone();
            t["values"] = rekey(&t["values"], &attr, &Value::clone);
            for end in ["from", "to"] {
                t[end] = j!(state(t[end].as_str().unwrap_or_default()));
            }
            t
        });
        out["playheads"] = rekey(&m["playheads"], &|id| name_in(&m["playheads"], id), &|p| {
            let mut p = p.clone();
            p["start"] = j!(state(p["start"].as_str().unwrap_or_default()));
            p
        });
        out
    })
}

/// The state a frame's flight left, off its metadata: empty at rest.
fn prev_of(d: &Data) -> String {
    match d.meta().get(goofi_graph::machine::META_PREV) {
        Some(goofi_core::MetaValue::Str(s)) => s.clone(),
        other => panic!("no prev on the frame: {other:?}"),
    }
}

/// The patch second a frame's playhead arrived, off its metadata.
fn arrived_of(d: &Data) -> f64 {
    match d.meta().get(goofi_graph::machine::META_ARRIVED) {
        Some(goofi_core::MetaValue::Float(t)) => *t,
        other => panic!("no arrived on the frame: {other:?}"),
    }
}

#[test]
fn a_machine_moves_its_playheads_through_its_states_and_writes_their_variables() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    let write = |op: &str, payload: Value| -> Value { g.call(op, payload) };

    assert_eq!(write("machine add", j!({ "name": "seq" }))["name"], "seq");
    assert!(named(&g)["seq"].is_object(), "the machine is a document root: {}", g.doc()["machines"]);
    // It is born with a playhead, which has nowhere to start yet.
    assert_eq!(named(&g)["seq"]["playheads"]["playhead0"]["start"], j!(""), "{}", g.doc()["machines"]);
    at_rest_in(&g, "seq.playhead0", "");
    // An attribute is a value every state may set.
    let num = j!({ "type": "num", "vmin": 0.0, "vmax": 1.0 });
    write("machine attribute add", j!({ "machine": "seq", "name": "gain", "value": 0.0, "kind": num }));
    write("machine attribute add", j!({ "machine": "seq", "name": "label", "value": "a" }));
    assert_eq!(named(&g)["seq"]["attributes"]["label"]["kind"]["type"], j!("string"), "a text default is a string attribute");
    write("machine state add", j!({ "machine": "seq", "name": "A", "pos": [0.0, 0.0], "values": { "gain": 0.2, "label": "a" } }));
    write("machine state add", j!({ "machine": "seq", "name": "B", "pos": [200.0, 0.0], "values": { "gain": 1.0 } }));
    write("machine state add", j!({ "machine": "seq", "name": "C", "pos": [400.0, 0.0], "values": { "gain": 0.0, "label": "c" } }));
    // These states hold until fired: a new state would draw evenly among its transitions out.
    for name in ["A", "B", "C"] {
        write("machine state edit", j!({ "machine": "seq", "name": name, "mode": "expression", "expression": "-1" }));
    }

    // The first state made is where the machine's playhead starts. A playhead is a variable group:
    // the machine's own elements and one entry per attribute, born at the start state's values.
    assert_eq!(named(&g)["seq"]["playheads"]["playhead0"]["start"], j!("A"));
    write("machine playhead edit", j!({ "machine": "seq", "name": "playhead0", "to": "head", "color": "#f00" }));
    at_rest_in(&g, "seq.head", "A");
    assert_eq!(number(&g, "seq.head_gain"), 0.2);
    assert_eq!(g.variable("seq.head_label"), j!("a"));

    // A param reads an attribute as it reads any variable, bare or inside a computation.
    let reader = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(reader), "param": "control/value", "expression": "vars.seq.head_gain" }));
    let probe = g.probe(reader, "out");
    g.until("the reader to emit the start value", |_| probe.latest().filter(|d| f32s(d) == [0.2]));
    // `sm()` names the machine, then the playhead and its element: the same variable.
    let via = g.add("_TestScalar");
    let spelled = |g: &Goofi| g.doc()["nodes"][hex(via)]["params"]["control"]["value"]["expression"].clone();
    g.call("node param edit", j!({ "node": hex(via), "param": "control/value", "expression": "sm('seq').head_gain" }));
    let via_probe = g.probe(via, "out");
    g.until("the sm() read to emit the start value", |_| via_probe.latest().filter(|d| f32s(d) == [0.2]));
    // The group is the machine's: its name is taken. An entry is `<playhead>_<element>`, so
    // `head_x` with `gain` and `head` with `x_gain` cannot both be: they would be one name.
    let why = g.refuse("variable group add", j!({ "group": "seq" }));
    assert!(why.contains("already exists"), "{why}");
    write("machine playhead add", j!({ "machine": "seq", "name": "head_x" }));
    let why = g.refuse("machine attribute add", j!({ "machine": "seq", "name": "x_gain", "value": 0.0 }));
    assert!(why.contains("`head_x_gain` would be two variables"), "{why}");
    write("machine playhead remove", j!({ "machine": "seq", "name": "head_x" }));

    // A fired transition: instant, the entering state's values land, an unset attribute is kept.
    let t1 = write("machine transition add", j!({ "machine": "seq", "from": "A", "to": "B", "duration": 0.0 }))["id"].clone();
    assert_eq!(t1, "t1", "the manager mints the id");
    let why = g.refuse("machine fire", j!({ "machine": "seq", "playhead": "head", "transition": "t9" }));
    assert!(why.contains("no transition `t9`"), "{why}");
    g.call("machine fire", j!({ "machine": "seq", "playhead": "head", "transition": "t1" }));
    at_rest_in(&g, "seq.head", "B");
    assert_eq!(number(&g, "seq.head_gain"), 1.0);
    assert_eq!(g.variable("seq.head_label"), j!("a"), "B leaves `label` alone, so the playhead keeps it");
    g.until("the reader to follow the move", |_| probe.latest().filter(|d| f32s(d) == [1.0]));

    // An eased transition is seen in flight. The curve is the attribute's.
    write("machine attribute edit", j!({ "machine": "seq", "name": "gain", "curve": "easing" }));
    assert_eq!(named(&g)["seq"]["attributes"]["gain"]["curve"], j!("easing"));
    // Seen in flight on a move long enough that no reader's pace can miss it, and never waited
    // out: a flight a test must catch inside its own length is a race with the scheduler.
    let t2 = write("machine transition add", j!({ "machine": "seq", "from": "B", "to": "C", "duration": 30.0 }))["id"].clone();
    g.call("machine fire", j!({ "machine": "seq", "playhead": "head", "transition": t2 }));
    let mut samples: Vec<(f64, f64)> = Vec::new();
    let mut heard: Vec<f32> = Vec::new();
    let flying = |samples: &mut Vec<(f64, f64)>, heard: &mut Vec<f32>, g: &Goofi| {
        let (state, progress) = (text(g, "seq.head_state"), number(g, "seq.head_progress"));
        if state == "C" {
            samples.push((progress, number(g, "seq.head_gain")));
            heard.extend(probe.latest().map(|d| f32s(&d)[0]));
        }
    };
    g.until("the eased move to be seen and heard on its way", |g| {
        flying(&mut samples, &mut heard, g);
        // The reader's param holds the functional and reads it for each of its own runs.
        let seen = samples.iter().any(|(p, g)| *p > 0.0 && *p < 1.0 && *g > 0.0 && *g < 1.0);
        (seen && heard.iter().any(|v| *v > 0.0 && *v < 1.0)).then_some(())
    });
    assert_eq!(g.variable("seq.head_label"), j!("a"), "a string waits for the arrival");

    // A condition reads a variable through the one expression language, and fires on the turn
    // from false to true. The playhead arrives after the condition is there, so it is read false.
    write("variable entry add", j!({ "name": "desk.gate", "value": 0.0 }));
    let why = g.refuse("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A", "condition": "sm('Z').residents" }));
    assert!(why.contains("no state or playhead"), "{why}");
    let t4 = write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A", "condition": "vars.desk.gate > 0" }))["id"].clone();
    assert_eq!(named(&g)["seq"]["transitions"][t4.as_str().unwrap()]["duration"], j!(1.0), "a transition takes a second unless it says");
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "C" }));
    at_rest_in(&g, "seq.head", "C");
    g.call("variable entry edit", j!({ "name": "desk.gate", "value": 1.0 }));
    at_rest_in(&g, "seq.head", "A");
    write("machine transition remove", j!({ "machine": "seq", "id": t4 }));

    // Renames reach what reads them: a playhead's group and an attribute's element both follow,
    // in a param's expression and in the machine's own.
    let follows = write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A", "condition": "vars.seq.head_gain + me.gain > 9" }))["id"].clone();
    let condition = |g: &Goofi| named(g)["seq"]["transitions"][follows.as_str().unwrap()]["condition"].clone();
    // The playhead rests away from its start meanwhile: a rename moves nothing of its run.
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "B" }));
    at_rest_in(&g, "seq.head", "B");
    let arrived = |g: &Goofi, name: &str| g.call("node snapshot", j!({ "output": format!("variables/{name}") }))["meta"]["arrived"].clone();
    let since = arrived(&g, "seq.head_state");
    assert!(since.is_number(), "the arrival rides the frame: {since}");
    write("machine playhead edit", j!({ "machine": "seq", "name": "head", "to": "lead" }));
    at_rest_in(&g, "seq.lead", "B");
    assert_eq!(g.doc()["nodes"][hex(reader)]["params"]["control"]["value"]["expression"], j!("vars.seq.lead_gain"));
    assert_eq!(condition(&g), j!("vars.seq.lead_gain + me.gain > 9"));
    assert_eq!(spelled(&g), j!("sm('seq').lead_gain"));
    assert!(g.doc()["variables"]["seq.head_gain"].is_null() && g.doc()["variables"]["seq.lead_gain"].is_object());
    write("machine attribute edit", j!({ "machine": "seq", "name": "gain", "to": "level" }));
    g.until("the renamed attribute's variable", |g| (number(g, "seq.lead_level") == 1.0).then_some(()));
    assert_eq!(g.doc()["nodes"][hex(reader)]["params"]["control"]["value"]["expression"], j!("vars.seq.lead_level"));
    assert_eq!(condition(&g), j!("vars.seq.lead_level + me.level > 9"));
    assert_eq!(spelled(&g), j!("sm('seq').lead_level"));
    // A machine's rename moves its group: every read follows, and the run goes on.
    write("variable entry add", j!({ "name": "taken.x", "value": 0.0 }));
    let why = g.refuse("machine edit", j!({ "machine": "seq", "to": "taken" }));
    assert!(why.contains("is a variable group already"), "{why}");
    write("machine edit", j!({ "machine": "seq", "to": "song" }));
    g.until("the renamed machine's variable", |g| (number(g, "song.lead_level") == 1.0).then_some(()));
    assert_eq!(g.doc()["nodes"][hex(reader)]["params"]["control"]["value"]["expression"], j!("vars.song.lead_level"));
    assert_eq!(spelled(&g), j!("sm('song').lead_level"));
    assert_eq!(named(&g)["song"]["transitions"][follows.as_str().unwrap()]["condition"], j!("vars.song.lead_level + me.level > 9"));
    assert!(g.doc()["variables"]["seq.lead_level"].is_null() && g.call("variable list", j!({}))["groups"].get("seq").is_none());
    write("machine edit", j!({ "machine": "song", "to": "seq" }));
    assert_eq!(spelled(&g), j!("sm('seq').lead_level"));
    g.until("no rename to be an arrival", |g| (arrived(g, "seq.lead_state") == since).then_some(()));
    g.call("machine jump", j!({ "machine": "seq", "playhead": "lead", "state": "A" }));
    at_rest_in(&g, "seq.lead", "A");
    write("machine transition remove", j!({ "machine": "seq", "id": follows }));
    assert_eq!(named(&g)["seq"]["states"]["A"]["values"]["level"].as_f64(), Some(0.2));
    write("machine state edit", j!({ "machine": "seq", "name": "A", "to": "Start" }));
    assert_eq!(named(&g)["seq"]["playheads"]["lead"]["start"], j!("Start"));
    assert_eq!(named(&g)["seq"]["transitions"]["t1"]["from"], j!("Start"));
    at_rest_in(&g, "seq.lead", "Start");

    // Saved and opened elsewhere: the model comes back whole, every playhead in its start state.
    write("machine playhead add", j!({ "machine": "seq", "name": "second", "color": "#0f0", "start": "C" }));
    at_rest_in(&g, "seq.second", "C");
    g.call("machine jump", j!({ "machine": "seq", "playhead": "second", "state": "Start" }));
    at_rest_in(&g, "seq.second", "Start");
    // Two computed reads of a playhead variable ride along: one of them spells the very text a
    // transition's condition compiles, so the evaluator holds one function for both.
    let computed = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(computed), "param": "control/value", "expression": "vars.seq.lead_level * 2 + 1" }));
    let shared = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(shared), "param": "control/value", "expression": "vars.seq.lead_level >= 5.0" }));
    write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "Start", "condition": "vars.seq.lead_level >= 5.0" }));
    let bound = |g: &Goofi, step: &str, uid: goofi_tests::Uid, want: f32| {
        let state = g.call("node state", j!({ "node": hex(uid) }))["text"].as_str().unwrap_or_default().to_string();
        assert!(!state.contains("[error:"), "{step}: a computed read of a playhead variable stands: {state}");
        let probe = g.probe(uid, "out");
        g.until("the computed read to follow the playhead", |_| probe.latest().filter(|d| f32s(d) == [want]));
    };
    bound(&g, "before the save", computed, 1.4);
    bound(&g, "before the save", shared, 0.0);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("machine.gfi");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    let manifest = g.call("session manifest", j!({}))["yaml"].as_str().unwrap().to_string();
    assert!(manifest.contains("machines:") && !manifest.contains("seq.lead_level:"), "the model rides, the playhead's variables are its to re-derive: {manifest}");
    let other = Goofi::new();
    other.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    other.call("session load", j!({ "path": path.to_string_lossy() }));
    assert_eq!(other.doc()["machines"], g.doc()["machines"]);
    at_rest_in(&other, "seq.lead", "Start");
    at_rest_in(&other, "seq.second", "C");
    assert_eq!(number(&other, "seq.lead_level"), 0.2);
    assert!(other.doc()["machines"][other.call("variable list", j!({}))["groups"]["seq"]["owner"]["machine"].as_str().unwrap()].is_object());
    bound(&other, "loaded elsewhere", computed, 1.4);
    bound(&other, "loaded elsewhere", shared, 0.0);

    // Undo walks every edit back; the groups go with the playheads and the root is empty.
    while g.call("undo", j!({}))["changed"] == true {}
    assert_eq!(g.doc()["machines"], j!({}));
    assert!(g.doc()["variables"]["seq.lead_level"].is_null() && g.doc()["variables"]["seq.second_state"].is_null());
    assert!(g.call("variable list", j!({}))["groups"].get("seq").is_none());
    while g.call("redo", j!({}))["changed"] == true {}
    assert!(named(&g)["seq"]["playheads"]["lead"].is_object(), "{}", g.doc()["machines"]);
    at_rest_in(&g, "seq.lead", "Start");
    // And loaded over ITSELF, which is the load that replaces a running patch's bindings. A
    // load starts every machine over: a flight under way does not replay on the new clock.
    g.call("machine jump", j!({ "machine": "seq", "playhead": "lead", "state": "B" }));
    at_rest_in(&g, "seq.lead", "B");
    g.call("machine fire", j!({ "machine": "seq", "playhead": "lead", "transition": t2 }));
    g.until("the flight to be under way", |g| (number(g, "seq.lead_progress") != 1.0).then_some(()));
    g.call("session load", j!({ "path": path.to_string_lossy() }));
    at_rest_in(&g, "seq.lead", "Start");
    assert_eq!(number(&g, "seq.lead_level"), 0.2, "the attribute is the start state's value, not the flight's");
    bound(&g, "loaded over itself", computed, 1.4);
    bound(&g, "loaded over itself", shared, 0.0);

    // A state a playhead starts in can go. The start moves to the next state in line, else to one
    // that led into it, else to the nearest card; the last state leaves it empty for the next made.
    write("machine add", j!({ "name": "line" }));
    let start = |g: &Goofi| named(g)["line"]["playheads"]["playhead0"]["start"].clone();
    for (name, x) in [("a", 0.0), ("b", 200.0), ("c", 400.0), ("far", 5000.0), ("near", 600.0)] {
        write("machine state add", j!({ "machine": "line", "name": name, "pos": [x, 0.0] }));
        write("machine state edit", j!({ "machine": "line", "name": name, "interval": -1.0 }));
    }
    write("machine transition add", j!({ "machine": "line", "from": "a", "to": "c" }));
    write("machine transition add", j!({ "machine": "line", "from": "b", "to": "c" }));
    write("machine playhead add", j!({ "machine": "line", "name": "late" }));
    assert_eq!(named(&g)["line"]["playheads"]["late"]["start"], j!("a"), "a playhead that names no start takes the first state");
    // A playhead's name is its machine's alone: two machines each hold a `lead`, in one group each.
    write("machine playhead add", j!({ "machine": "line", "name": "lead" }));
    at_rest_in(&g, "line.lead", "a");
    at_rest_in(&g, "seq.lead", "Start");
    let groups = g.call("variable list", j!({}))["groups"].clone();
    assert!(groups["line"]["owner"]["machine"].is_string() && groups.get("lead").is_none() && groups.get("late").is_none(), "{groups}");
    write("machine playhead remove", j!({ "machine": "line", "name": "lead" }));
    assert!(g.doc()["variables"]["line.lead_state"].is_null() && g.doc()["variables"]["line.late_state"].is_object());
    for (gone, heir, why) in [("a", "c", "the next in line"), ("c", "b", "the one that led into it"), ("b", "near", "the nearest card"), ("near", "far", "the one left"), ("far", "", "none")] {
        write("machine state remove", j!({ "machine": "line", "name": gone }));
        assert_eq!(start(&g), j!(heir), "without {gone}: {why}");
        at_rest_in(&g, "line.playhead0", heir);
        at_rest_in(&g, "line.late", heir);
    }
    assert!(named(&g)["line"]["states"].as_object().is_none_or(|s| s.is_empty()), "{}", named(&g)["line"]);
    write("machine state add", j!({ "machine": "line", "name": "again" }));
    assert_eq!(start(&g), j!("again"), "the next state made is the start");
    at_rest_in(&g, "line.late", "again");
    assert!(g.call("undo", j!({}))["changed"] == true && g.call("undo", j!({}))["changed"] == true);
    assert_eq!(start(&g), j!("far"), "an undo brings the state back, and the start with it");

    // A state orders its transitions out, and holds what it sets on exit; a transition holds its
    // edge, its own values and a range of seconds. What names nothing there is refused.
    write("machine add", j!({ "name": "ord" }));
    write("machine attribute add", j!({ "machine": "ord", "name": "tag", "value": "none" }));
    for name in ["h", "x", "y"] {
        write("machine state add", j!({ "machine": "ord", "name": name, "values": { "tag": name } }));
    }
    let hx = write("machine transition add", j!({ "machine": "ord", "from": "h", "to": "x" }))["id"].clone();
    let hy = write("machine transition add", j!({ "machine": "ord", "from": "h", "to": "y" }))["id"].clone();
    let xy = write("machine transition add", j!({ "machine": "ord", "from": "x", "to": "y" }))["id"].clone();
    let h = |g: &Goofi| named(g)["ord"]["states"]["h"].clone();
    write("machine state edit", j!({ "machine": "ord", "name": "h", "order": [hy], "interval": { "min": 0.5, "max": 2.0 }, "exit_values": { "tag": "left" } }));
    assert_eq!((h(&g)["order"].clone(), h(&g)["interval"].clone(), h(&g)["exit_values"].clone()), (j!([hy]), j!({ "min": 0.5, "max": 2.0 }), j!({ "tag": "left" })));
    for (edit, why) in [
        (j!({ "order": [hy, hy] }), "there twice"),
        (j!({ "order": [xy] }), "no transition out of it"),
        (j!({ "interval": { "min": 2.0, "max": 1.0 } }), "in order"),
        (j!({ "interval": { "min": -1.0, "max": 1.0 } }), "interval is 0"),
        (j!({ "exit_values": { "nope": 1.0 } }), "no attribute"),
    ] {
        let mut payload = j!({ "machine": "ord", "name": "h" });
        payload.as_object_mut().unwrap().extend(edit.as_object().unwrap().clone());
        let refusal = g.refuse("machine state edit", payload);
        assert!(refusal.contains(why), "{edit}: {refusal}");
    }
    write("machine transition edit", j!({ "machine": "ord", "id": hx, "condition": "t > 1e9", "edge": "falling", "duration": { "min": 0.1, "max": 0.2 }, "values": { "tag": "via" } }));
    let stored = named(&g)["ord"]["transitions"][hx.as_str().unwrap()].clone();
    assert_eq!((stored["edge"].clone(), stored["duration"].clone(), stored["values"].clone()), (j!("falling"), j!({ "min": 0.1, "max": 0.2 }), j!({ "tag": "via" })), "{stored}");
    let why = g.refuse("machine transition edit", j!({ "machine": "ord", "id": hx, "duration": -1.0 }));
    assert!(why.contains("duration is 0"), "{why}");
    let why = g.refuse("machine transition add", j!({ "machine": "ord", "from": "h", "to": "x", "internal": true }));
    assert!(why.contains("internal"), "{why}");
    let why = g.refuse("machine transition add", j!({ "machine": "ord", "from": "h", "to": "h", "internal": true, "duration": 1.0 }));
    assert!(why.contains("takes no time"), "{why}");
    let hh = write("machine transition add", j!({ "machine": "ord", "from": "h", "to": "h", "internal": true, "values": { "tag": "tick" } }))["id"].clone();
    assert_eq!(named(&g)["ord"]["transitions"][hh.as_str().unwrap()]["duration"], j!(0.0), "an internal transition is born with no time");
    // A value's source is the value or an expression in its place: held for a value the state
    // sets, renamed with what it reads, gone with the value.
    let sources = |g: &Goofi, state: &str| named(g)["ord"]["states"][state]["value_expressions"].clone();
    write("machine state edit", j!({ "machine": "ord", "name": "x", "value_expressions": { "tag": "me.tag + '!'" } }));
    assert_eq!(sources(&g, "x"), j!({ "tag": "me.tag + '!'" }));
    write("machine state add", j!({ "machine": "ord", "name": "z" }));
    for (edit, why) in [
        (j!({ "name": "z", "value_expressions": { "tag": "'z'" } }), "does not set"),
        (j!({ "name": "x", "value_expressions": { "tag": "sm('nope').residents" } }), "no state or playhead"),
        (j!({ "name": "x", "value_expressions": { "nope": "1" } }), "no attribute"),
    ] {
        let mut payload = j!({ "machine": "ord" });
        payload.as_object_mut().unwrap().extend(edit.as_object().unwrap().clone());
        let refusal = g.refuse("machine state edit", payload);
        assert!(refusal.contains(why), "{edit}: {refusal}");
    }
    write("machine attribute edit", j!({ "machine": "ord", "name": "tag", "to": "label" }));
    assert_eq!(sources(&g, "x"), j!({ "label": "me.label + '!'" }), "a rename of the attribute follows into the text");
    assert!(g.call("undo", j!({}))["changed"] == true);
    assert_eq!(sources(&g, "x"), j!({ "tag": "me.tag + '!'" }));
    write("machine state edit", j!({ "machine": "ord", "name": "z", "values": { "tag": "z" }, "value_expressions": { "tag": "'zz'" } }));
    assert_eq!(sources(&g, "z"), j!({ "tag": "'zz'" }), "a value and its expression in one op");
    write("machine state edit", j!({ "machine": "ord", "name": "z", "value_expressions": { "tag": "" } }));
    write("machine state edit", j!({ "machine": "ord", "name": "x", "values": { "tag": null } }));
    assert_eq!((sources(&g, "z"), sources(&g, "x")), (j!({}), j!({})), "an empty text takes it away, and so does the value's clearing");
    // A playhead's attribute holds what the expression reads, and follows the variable it reads.
    write("variable entry add", j!({ "name": "desk.level", "value": 0.25 }));
    write("machine add", j!({ "name": "src" }));
    write("machine attribute add", j!({ "machine": "src", "name": "gain", "value": 0.0, "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0 } }));
    write("machine state add", j!({ "machine": "src", "name": "only", "values": { "gain": 0.1 }, "value_expressions": { "gain": "vars.desk.level * 2" } }));
    g.until("the attribute to hold what its expression reads", |g| (number(g, "src.playhead0_gain") == 0.5).then_some(()));
    write("variable entry edit", j!({ "name": "desk.level", "value": 0.4 }));
    g.until("the attribute to follow the variable", |g| ((number(g, "src.playhead0_gain") - 0.8).abs() < 1e-6).then_some(()));
    write("machine remove", j!({ "machine": "src" }));
    // An attribute that goes leaves every value of it; a transition that goes leaves the order.
    write("machine transition remove", j!({ "machine": "ord", "id": hy }));
    assert_eq!(h(&g)["order"], j!([]), "{}", h(&g));
    assert!(g.call("undo", j!({}))["changed"] == true);
    assert_eq!(h(&g)["order"], j!([hy]), "an undo brings the transition back, and its place");
    write("machine attribute remove", j!({ "machine": "ord", "name": "tag" }));
    let m = named(&g)["ord"].clone();
    assert_eq!((&m["states"]["h"]["exit_values"], &m["transitions"][hx.as_str().unwrap()]["values"], &m["transitions"][hh.as_str().unwrap()]["values"]), (&j!({}), &j!({}), &j!({})), "{m}");
}

#[test]
fn a_playhead_s_trigger_fires_a_pulse_param_once_each_time_its_state_plays() {
    // A trigger is an instant. The gate of a pulse param reads it once as the state's name, a
    // second play of the same state is one more, and the store holds no value for it.
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    g.call("machine add", j!({ "name": "drum" }));
    for name in ["kick", "snare"] {
        g.call("machine state add", j!({ "machine": "drum", "name": name, "pos": [0.0, 0.0] }));
        g.call("machine state edit", j!({ "machine": "drum", "name": name, "interval": -1.0 }));
    }
    at_rest_in(&g, "drum.playhead0", "kick");
    // A node that runs on its pulse, the pulse on `expression`. A level beside it runs the node
    // once as its sources land, so the gate is in place before the first jump. The play that put
    // the playhead in `kick` is past: a source made after an event reads it at rest, as the level
    // does, and does not hear it.
    let hears = |expression: &str| {
        let n = g.add("_TestPulsed");
        let probe = g.probe(n, "out");
        g.call("node param edit", j!({ "node": hex(n), "param": "gate/fire", "expression": expression, "trigger": true }));
        g.call("node param edit", j!({ "node": hex(n), "param": "gate/level", "expression": "sm('drum').playhead0_trigger == ''", "trigger": true }));
        g.until("the node to hold its sources", |_| probe.latest().filter(|d| f32s(d) == [1.0, 0.0]));
        probe
    };
    let every = hears("sm('drum').playhead0_trigger");
    let snare = hears("sm('drum').playhead0_trigger == 'snare'");
    // A level beside the event: the gate rises with the state, and the level is what it remembers
    // once the event is taken.
    let level = hears("sm('drum').playhead0_trigger == 'snare' or sm('drum').playhead0_state == 'snare'");
    // A gate that cannot be read at rest holds low there, and rises with each event it can read.
    let first = hears("sm('drum').playhead0_trigger[0] == 's'");
    // The error of that reading is the gate's, across the events: here on a node nothing runs.
    let idle = g.add("_TestPulsed");
    g.call("node param edit", j!({ "node": hex(idle), "param": "gate/fire", "expression": "sm('drum').playhead0_trigger[0] == 's'" }));
    let fails = |g: &Goofi| !g.graph().param_errors(idle).is_empty();
    g.until("the idle gate to say what it reads at rest", |g| fails(g).then_some(()));
    // A variable holds a value: one that follows the trigger reads it at rest, and relays nothing.
    g.call("variable entry add", j!({ "name": "desk.hit", "value": "" }));
    g.call("variable entry edit", j!({ "name": "desk.hit", "expression": "sm('drum').playhead0_trigger" }));
    let relay = hears("vars.desk.hit");
    // The level named before the event: the gate reads the event beside the state written with it.
    let both = hears("sm('drum').playhead0_state == 'snare' and sm('drum').playhead0_trigger == 'snare'");
    // An input the trigger feeds holds the event for the one run that reads it.
    let fed = g.add("_TestFed");
    let fed_out = g.probe(fed, "out");
    for (param, value) in [("variable/group", "drum"), ("variable/element", "playhead0_trigger")] {
        g.call("node param edit", j!({ "node": hex(fed), "param": param, "value": value }));
    }
    g.until("the fed node to hold its feed, at rest", |_| fed_out.latest().filter(|d| f32s(d)[1] == 0.0));
    let heard = |what: &str, gate: &goofi_tests::OutputProbe, runs: f32| g.until(&format!("{what} to have run {runs} times"), |_| gate.latest().filter(|d| f32s(d) == [runs, runs - 1.0]));
    let silent = |gate: &goofi_tests::OutputProbe, runs: f32| g.stays(|_| gate.latest().is_some_and(|d| f32s(&d) == [runs, runs - 1.0]));
    // A wire holds the newest frame alone, so each gate is waited for on each play it hears.
    let jump = |state: &str, runs: f32| {
        g.call("machine jump", j!({ "machine": "drum", "playhead": "playhead0", "state": state }));
        heard("the gate on every play", &every, runs);
    };
    jump("snare", 2.0);
    for gate in [&snare, &level, &first, &both] {
        heard("a gate on the snare", gate, 2.0);
    }
    let runs = f32s(&g.until("the fed node to read the play", |_| fed_out.latest().filter(|d| f32s(d)[1] == 1.0)))[0];
    g.call("node param request", j!({ "node": hex(fed), "param": "common/trigger", "request": "pulse" }));
    g.until("the fed node's next run to read the input at rest", |_| fed_out.latest().filter(|d| f32s(d) == [runs + 1.0, 1.0]));
    assert_eq!(g.variable("drum.playhead0_trigger"), j!(""), "an event holds no value");
    // A jump to the state it is in plays the state again: one more fire, and no rise of a level
    // that is high already.
    jump("snare", 3.0);
    for gate in [&snare, &first, &both] {
        heard("a gate on the snare", gate, 3.0);
    }
    assert!(silent(&level, 2.0), "an event under a level that is high is no rise");
    assert!(g.stays(fails), "an event that reads leaves the error of the rest standing");
    // The play of `kick` fires the one and not the others: their next run is the next snare's.
    jump("kick", 4.0);
    jump("snare", 5.0);
    for gate in [&snare, &first, &both] {
        heard("a gate on the snare", gate, 4.0);
    }
    assert!(silent(&relay, 1.0), "a variable is no relay of an event");
    let why = g.refuse("machine attribute add", j!({ "machine": "drum", "name": "trigger", "value": 0.0 }));
    assert!(why.contains("the machine's own"), "{why}");
}

/// A stepper's model written by hand: each record's key is its name too.
fn stepped(mut model: Value) -> IndexMap<String, goofi_graph::machine::Machine> {
    for (id, m) in model.as_object_mut().unwrap() {
        m["name"] = j!(id);
        for kind in ["attributes", "states", "playheads"] {
            for (key, record) in m.get_mut(kind).and_then(Value::as_object_mut).into_iter().flatten() {
                record["name"] = j!(key);
            }
        }
    }
    serde_json::from_value(model).unwrap()
}

/// A playhead variable among an advance's writes.
fn written<'a>(writes: &'a [(String, Data)], name: &str) -> &'a Data {
    &writes.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no write of {name}: {writes:?}")).1
}

/// The number a write holds at `t`: a functional run, a plain frame as it is.
fn value_at(ev: &PyExprEvaluator, d: &Data, t: f64) -> f64 {
    goofi_core::control::number_of(&goofi_core::node::at(ev, d, t, (0.0, 1.0)).unwrap())
}

#[test]
fn the_stepper_settles_every_instant_it_is_owed_however_it_is_advanced() {
    goofi_tests::walled_home();
    // A two-state ping-pong with sample-length dwells and travel, driven on explicit instants: the
    // same model advanced densely, sparsely, and with one long catch-up lands every deadline at the
    // same instant and writes the same frames, because no wake time enters a stamp.
    let ev = Arc::new(PyExprEvaluator::new().unwrap());
    let period = 1.0 / 48_000.0;
    let model = stepped(j!({ "pp": {
        "attributes": { "gain": { "default": 0.0, "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0 } } },
        "states": {
            "A": { "values": { "gain": 0.0 }, "interval": period, "mode": "sequence" },
            "B": { "values": { "gain": 1.0 }, "interval": period, "mode": "sequence" }
        },
        "transitions": {
            "ab": { "from": "A", "to": "B", "duration": period },
            "ba": { "from": "B", "to": "A", "duration": period }
        },
        "playheads": { "p": { "start": "A" } }
    } }));
    let none = |t: &Target| Err(format!("{t:?} is not readable here"));
    let run = |instants: &[f64]| -> Vec<Vec<(String, Data)>> {
        let mut m = Machines::default();
        m.configure(model.clone(), Default::default(), Some(ev.clone()));
        instants.iter().map(|t| m.advance(*t, &none)).collect()
    };
    let dense: Vec<f64> = (0..=2002).map(|i| i as f64 * period / 2.0).collect();
    let sparse: Vec<f64> = (0..=2002).filter(|i| i % 73 == 0 || *i == 2002).map(|i| i as f64 * period / 2.0).collect();
    let (d, s) = (run(&dense), run(&sparse));
    // What holds at the instant is the same however it was reached. The trigger is the one write
    // that holds nothing: it says a state played since the last look, so it is read by the looks.
    let held = |writes: &[Vec<(String, Data)>]| -> Vec<(String, Data)> { writes.last().unwrap().iter().filter(|(n, _)| n != "pp.p_trigger").cloned().collect() };
    assert_eq!(held(&d), held(&s), "the same instant reached by 2002 steps and by 29 says the same");
    assert_eq!(held(&run(&[0.0, dense[2002]])), held(&d), "or by one");
    // A look that a play fell in carries one event, named by the state that plays last in it and
    // written after the state; a look with no play carries none.
    let plays = |writes: &[Vec<(String, Data)>]| -> Vec<String> { writes.iter().filter_map(|w| w.iter().find(|(n, _)| n == "pp.p_trigger")).map(|(_, t)| goofi_tests::text(t).filter(|_| t.is_event()).unwrap().to_string()).collect() };
    let dense_plays = plays(&d);
    assert_eq!(dense_plays.len(), 501, "the birth and the 500 arrivals, each on its own look");
    assert!(dense_plays.iter().enumerate().all(|(i, state)| state == ["A", "B"][i % 2]), "{dense_plays:?}");
    assert_eq!(plays(&s).len(), 29, "every sparse look holds a play, and says so once");
    assert_eq!(d[0].last().unwrap().0, "pp.p_trigger", "written last");
    // A state played and left in one look is the one the event names: the playhead's own `state`
    // is by then where it flies to.
    let quick = stepped(j!({ "q": {
        "attributes": {},
        "states": { "A": { "values": {}, "interval": 0.0, "mode": "sequence" }, "B": { "values": {}, "interval": 0.0, "mode": "sequence" } },
        "transitions": { "ab": { "from": "A", "to": "B", "duration": 1.0 }, "ba": { "from": "B", "to": "A", "duration": 1.0 } },
        "playheads": { "p": { "start": "A" } }
    } }));
    let mut m = Machines::default();
    m.configure(quick, Default::default(), Some(ev.clone()));
    let named: Vec<String> = [0.0, 1.0, 2.0].iter().map(|t| goofi_tests::text(written(&m.advance(*t, &none), "q.p_trigger")).unwrap().to_string()).collect();
    assert_eq!(named, ["A", "B", "A"]);
    // Deadlines compose from deadlines: born at 0, each hop dwells a period from its arrival and
    // lands a period after it leaves, so the 500th arrival is that chain of additions and nothing
    // of the grid it was looked at on. The write rides the f32 carrier.
    let chained = (0..1000).fold(0.0f64, |t, _| t + period);
    let last = d.last().unwrap();
    assert_eq!(arrived_of(written(last, "pp.p_state")), chained);
    assert_eq!(written(last, "pp.p_state").as_str().unwrap(), "A");
    // Mid-flight the attribute is a functional: the origin at departure, the target at the end,
    // the linear blend between, and clamped past either end. The write is one frame, not samples.
    let mid = &d[3]; // 1.5 periods in: dwelt one, now halfway through the flight to B
    let gain = written(mid, "pp.p_gain");
    assert!(gain.as_functional().is_some(), "{gain:?}");
    assert_eq!(value_at(&ev, gain, period), 0.0);
    assert!((value_at(&ev, gain, 1.5 * period) - 0.5).abs() < 1e-9);
    assert_eq!(value_at(&ev, gain, 2.0 * period), 1.0);
    assert_eq!(value_at(&ev, gain, 7.0), 1.0, "past the end the target holds");
    assert_eq!(value_at(&ev, gain, 0.0), 0.0, "before the start the origin holds");
    let progress = written(mid, "pp.p_progress");
    assert!((value_at(&ev, progress, 1.75 * period) - 0.75).abs() < 1e-9);
    assert_eq!(d[2].iter().filter(|(n, _)| n == "pp.p_gain").count(), 1);
    // An attribute's own curve shapes its functional: a custom one easing out lies above the diagonal,
    // and the Python the reader runs answers what the Rust blend answers.
    let bezier = goofi_core::ease::Curve::Custom(vec![[0.0, 0.0, 0.0, 0.0, 0.1, 0.9], [1.0, 1.0, -0.7, 0.0, 0.0, 0.0]]);
    let mut eased = model.clone();
    eased["pp"].attributes["gain"].curve = bezier.clone();
    let mut m = Machines::default();
    m.configure(eased, Default::default(), Some(ev.clone()));
    m.advance(0.0, &none);
    let w = m.advance(1.5 * period, &none);
    let gain = written(&w, "pp.p_gain");
    assert!(gain.as_functional().is_some(), "{gain:?}");
    for x in [0.25, 0.5, 0.8] {
        let (py, rs) = (value_at(&ev, gain, (1.0 + x) * period), bezier.at(x));
        assert!((py - rs).abs() < 1e-3 && rs > x, "at {x}: python {py}, rust {rs}");
    }
    // A request is stamped where it is made and lands in order with the deadlines: a jump at
    // 0.4 periods, before the first decision is due, puts the head in B then; the one out of B is
    // due a period after THAT instant, not after the advance that carried it.
    let mut m = Machines::default();
    m.configure(model.clone(), Default::default(), Some(ev.clone()));
    m.advance(0.0, &none);
    m.jump(0.4 * period, "pp", "p", "B");
    let w = m.advance(1.3 * period, &none);
    assert_eq!((written(&w, "pp.p_state").as_str().unwrap(), arrived_of(written(&w, "pp.p_state"))), ("B", 0.4 * period));
    let w = m.advance(1.9 * period, &none);
    assert_eq!((written(&w, "pp.p_state").as_str().unwrap(), prev_of(written(&w, "pp.p_progress")).as_str()), ("A", "B"), "left B at 1.4 periods");
    assert!((value_at(&ev, written(&w, "pp.p_progress"), 1.9 * period) - 0.5).abs() < 1e-9, "halfway through a one-period flight begun at 1.4");

    // An envelope scales a state's value from the arrival: up over the attack, down to the sustain
    // over the decay, down to 0 over the release. One with no times is the value itself, at once.
    let shaped = stepped(j!({ "m": {
        "attributes": {
            "gain": { "default": 0.0, "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0 } },
            "tint": { "default": [0.0, 0.0, 0.0, 1.0], "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0, "face": "color" } }
        },
        "states": {
            "off": { "values": { "gain": 0.0 }, "mode": "expression", "expression": "-1" },
            "on": { "values": { "gain": 1.0, "tint": [1.0, 0.0, 0.0, 1.0] }, "envelopes": { "gain": [0.2, 0.2, 0.5, 0.4], "tint": [0.0, 0.0, 1.0, -1.0] },
                    "mode": "expression", "expression": "-1" }
        },
        "transitions": { "up": { "from": "off", "to": "on" }, "down": { "from": "on", "to": "off", "duration": 0.3 } },
        "playheads": { "p": { "start": "off" } }
    } }));
    let near = |d: &Data, t: f64, want: f64| {
        let got = value_at(&ev, d, t);
        assert!((got - want).abs() < 1e-6, "at {t}: {got}, wanted {want}");
    };
    let mut m = Machines::default();
    m.configure(shaped, Default::default(), Some(ev.clone()));
    m.advance(0.0, &none);
    m.fire(1.0, "m", "p", "up");
    let w = m.advance(1.0, &none);
    assert_eq!(written(&w, "m.p_state").as_str().unwrap(), "on");
    assert_eq!(written(&w, "m.p_progress"), &Data::number(1.0), "the move itself was instant");
    let gain = written(&w, "m.p_gain");
    assert!(gain.as_functional().is_some(), "{gain:?}");
    for (t, want) in [(1.0, 0.0), (1.1, 0.5), (1.2, 1.0), (1.3, 0.75), (1.4, 0.5), (1.6, 0.25), (1.8, 0.0), (2.0, 0.0)] {
        near(gain, t, want);
    }
    assert_eq!(written(&w, "m.p_tint"), &Data::numbers([1.0, 0.0, 0.0, 1.0]));
    // Each stage's end is an instant owed; once the envelope is past, what it left is a plain frame.
    near(written(&m.advance(1.5, &none), "m.p_gain"), 1.5, 0.375);
    assert_eq!(written(&m.advance(2.0, &none), "m.p_gain"), &Data::number(0.0), "a played-out envelope leaves nothing of the value");
    assert!(m.take_errors().is_empty());
}

#[test]
fn a_state_decides_in_sequence_by_weight_or_by_expression_once_per_interval() {
    goofi_tests::walled_home();
    // A hub with three dead-end spokes, on explicit instants: each second's decision is read off
    // where the playhead went, then a jump puts it back in the hub, its place in a sequence kept.
    let ev = Arc::new(PyExprEvaluator::new().unwrap());
    let walk = |hub: Value, read: &dyn Fn(&Target) -> Result<Local, String>| -> (String, Vec<String>) {
        let model = stepped(j!({ "m": {
            "states": { "H": hub, "X": {}, "Y": {}, "Z": {} },
            "transitions": { "hx": { "from": "H", "to": "X" }, "hy": { "from": "H", "to": "Y" }, "hz": { "from": "H", "to": "Z" } },
            "playheads": { "p": { "start": "H" } }
        } }));
        let mut m = Machines::default();
        m.configure(model, Default::default(), Some(ev.clone()));
        m.advance(0.0, read);
        let mut path = String::new();
        for k in 1..=6 {
            let w = m.advance(k as f64, read);
            match written(&w, "m.p_state").as_str().unwrap() {
                "H" => path.push('-'),
                spoke => {
                    path.push_str(spoke);
                    m.jump(k as f64, "m", "p", "H");
                    m.advance(k as f64, read);
                }
            }
        }
        (path, m.take_errors())
    };
    let none = |t: &Target| Err(format!("{t:?} is not readable here"));
    assert_eq!(walk(j!({ "mode": "sequence" }), &none).0, "XYZXYZ", "the next spoke in authored order, round the ring");
    assert_eq!(walk(j!({ "mode": "sequence", "order": ["hz", "hx"] }), &none).0, "ZXYZXY", "the state's order first, the rest as made");
    assert_eq!(walk(j!({ "mode": "expression", "expression": "0", "order": ["hy"] }), &none).0, "YYYYYY", "an index counts in the state's order");
    assert_eq!(walk(j!({ "mode": "sequence", "interval": -1.0 }), &none).0, "------", "an interval of -1 never decides by time");
    assert_eq!(walk(j!({ "mode": "sequence", "interval_expression": "len(me.name) + 1" }), &none), ("-X-Y-Z".to_string(), Vec::new()), "an interval expression is read as each beat is armed");
    let (path, _) = walk(j!({}), &none);
    assert!(path.len() == 6 && !path.contains('-'), "a new state draws evenly and never waits: {path}");
    let (path, _) = walk(j!({ "noop": 0.0, "weights": { "hx": 1.0, "hy": 2.0 } }), &none);
    assert!(path.len() == 6 && path.chars().all(|c| c == 'X' || c == 'Y'), "a draw among the weighted spokes alone: {path}");
    let (path, _) = walk(j!({ "noop": 1.0, "weights": { "hx": 0.0, "hy": 0.0, "hz": 1.0 } }), &none);
    assert!(path.chars().all(|c| c == '-' || c == 'Z'), "{path}");
    // An expression picks the spoke by index; a negative one, or None, waits; past the last is an error.
    let go = |t: &Target| match t {
        Target::Variable { key } if key == "desk.go" => Ok(Local::Frame(Data::number(1.0))),
        t => Err(format!("{t:?} is not readable here")),
    };
    assert_eq!(walk(j!({ "mode": "expression", "expression": "vars.desk.go * 2" }), &go).0, "ZZZZZZ");
    assert_eq!(walk(j!({ "mode": "expression", "expression": "vars.desk.go - 2" }), &go), ("------".to_string(), Vec::new()));
    assert_eq!(walk(j!({ "mode": "expression", "expression": "None if vars.desk.go else 0" }), &go), ("------".to_string(), Vec::new()));
    let (path, errors) = walk(j!({ "mode": "expression", "expression": "vars.desk.go * 5" }), &go);
    assert_eq!(path, "------");
    assert!(errors.iter().any(|e| e.contains("past the last of 3")), "{errors:?}");
}

#[test]
fn a_transition_is_taken_on_its_edge_sets_its_values_and_draws_its_time_from_the_seed() {
    goofi_tests::walled_home();
    let ev = Arc::new(PyExprEvaluator::new().unwrap());
    let none = |t: &Target| Err(format!("{t:?} is not readable here"));

    // A condition over one variable, read at the arrival and once per instant after: the index of
    // the instant its transition is taken at. NaN stands for a variable that cannot be read.
    let gate = std::cell::Cell::new(0.0_f64);
    let desk = |t: &Target| match t {
        Target::Variable { key } if key == "desk.gate" && !gate.get().is_nan() => Ok(Local::Frame(Data::number(gate.get()))),
        t => Err(format!("{t:?} is not readable here")),
    };
    let taken = |edge: &str, order: Value, gates: &[f64]| -> Option<(usize, String)> {
        let model = stepped(j!({ "m": {
            "states": { "H": { "interval": -1.0, "order": order }, "X": { "interval": -1.0 }, "Y": { "interval": -1.0 } },
            "transitions": {
                "hx": { "from": "H", "to": "X", "condition": "vars.desk.gate > 0", "edge": edge },
                "hy": { "from": "H", "to": "Y", "condition": "vars.desk.gate > 0", "edge": edge }
            },
            "playheads": { "p": { "start": "H" } }
        } }));
        let mut m = Machines::default();
        m.configure(model, Default::default(), Some(ev.clone()));
        gates.iter().enumerate().find_map(|(k, v)| {
            gate.set(*v);
            let w = m.advance(k as f64, &desk);
            Some(written(&w, "m.p_state").as_str().unwrap().to_string()).filter(|s| s != "H").map(|s| (k, s))
        })
    };
    let at = |edge: &str, gates: &[f64]| taken(edge, j!([]), gates).map(|(k, _)| k);
    assert_eq!(at("rising", &[1.0, 1.0, 0.0, 1.0]), Some(3), "true on arrival waits for the next turn to true");
    assert_eq!(at("falling", &[0.0, 1.0, 1.0, 0.0]), Some(3), "the turn to false");
    assert_eq!(at("falling", &[0.0, 0.0, 0.0]), None, "false on arrival is no turn");
    assert_eq!(at("falling", &[1.0, f64::NAN, 1.0, 0.0]), Some(3), "a condition that cannot be read is no turn");
    assert_eq!(at("change", &[1.0, 1.0, 0.0]), Some(2), "either turn");
    assert_eq!(at("change", &[0.0, 0.0, 1.0]), Some(2));
    assert_eq!(at("level", &[1.0]), Some(0), "true on arrival is taken there");
    assert_eq!(at("level", &[0.0, 0.0, 1.0]), Some(2));
    // Two conditions that turn at one instant fall to the first in the state's order.
    assert_eq!(taken("rising", j!([]), &[0.0, 1.0]), Some((1, "X".to_string())));
    assert_eq!(taken("rising", j!(["hy"]), &[0.0, 1.0]), Some((1, "Y".to_string())));

    // A playhead leaving a state takes its exit values, then the transition's own, and eases from
    // there. An internal transition sets its values alone: the state's beat goes on as armed.
    let model = stepped(j!({ "m": {
        "attributes": {
            "gain": { "default": 0.0, "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0 }, "curve": "linear" },
            "tag": { "default": "none", "kind": { "type": "string" } }
        },
        "states": {
            "A": { "values": { "gain": 0.2 }, "exit_values": { "gain": 0.8, "tag": "left" }, "interval": 2.0, "mode": "expression", "expression": "0" },
            "B": { "values": { "gain": 1.0 }, "exit_values": { "tag": "left b" }, "interval": -1.0 },
            "C": { "interval": -1.0 }
        },
        "transitions": {
            "ab": { "from": "A", "to": "B", "duration": 1.0, "values": { "tag": "via" } },
            "tick": { "from": "A", "to": "A", "internal": true, "values": { "tag": "tick", "gain": 0.5 } },
            "again": { "from": "A", "to": "A", "duration": 0.0 },
            "level": { "from": "C", "to": "C", "internal": true, "condition": "True", "edge": "level", "values": { "tag": "held" } }
        },
        "playheads": { "p": { "start": "A" } }
    } }));
    let text = |w: &[(String, Data)], name: &str| written(w, name).as_str().unwrap().to_string();
    let mut m = Machines::default();
    m.configure(model.clone(), Default::default(), Some(ev.clone()));
    let w = m.advance(0.0, &none);
    assert_eq!((text(&w, "m.p_tag"), value_at(&ev, written(&w, "m.p_gain"), 0.0)), ("none".to_string(), 0.2));
    m.fire(1.5, "m", "p", "tick");
    let w = m.advance(1.5, &none);
    assert_eq!((text(&w, "m.p_state"), text(&w, "m.p_tag"), value_at(&ev, written(&w, "m.p_gain"), 1.5)), ("A".to_string(), "tick".to_string(), 0.5), "no exit value, no entry value");
    assert_eq!(arrived_of(written(&w, "m.p_state")), 0.0, "an internal transition is no arrival");
    assert_eq!(m.next_deadline(), Some(2.0), "and the beat is due as it was armed");
    let w = m.advance(2.0, &none);
    assert_eq!((text(&w, "m.p_state"), prev_of(written(&w, "m.p_state")), text(&w, "m.p_tag")), ("B".to_string(), "A".to_string(), "via".to_string()), "the transition's value lands after the exit value");
    // The flight's progress is a functional: read at an instant, it still says where it left from.
    let halfway = goofi_core::node::at(&*ev, written(&w, "m.p_progress"), 2.5, (0.0, 1.0)).unwrap();
    assert_eq!((goofi_core::control::number_of(&halfway), prev_of(&halfway)), (0.5, "A".to_string()), "a reader of the flight keeps its metadata");
    let gain = written(&w, "m.p_gain");
    for (t, want) in [(2.0, 0.8), (2.5, 0.9), (3.0, 1.0)] {
        let got = value_at(&ev, gain, t);
        assert!((got - want).abs() < 1e-6, "the flight eases from the exit value: at {t} {got}, wanted {want}");
    }
    // A re-entry is an arrival: the exit values land, and the beat is armed again.
    let mut m = Machines::default();
    m.configure(model.clone(), Default::default(), Some(ev.clone()));
    m.advance(0.0, &none);
    m.fire(1.5, "m", "p", "again");
    let w = m.advance(1.5, &none);
    assert_eq!((text(&w, "m.p_tag"), value_at(&ev, written(&w, "m.p_gain"), 1.5), arrived_of(written(&w, "m.p_state"))), ("left".to_string(), 0.2, 1.5));
    assert_eq!(m.next_deadline(), Some(3.5));
    // A jump leaves by the exit values; a reset sets none. A level condition on an internal
    // transition sets its values once at each instant, with no chain to cut.
    m.jump(1.6, "m", "p", "B");
    m.advance(1.6, &none);
    m.jump(1.7, "m", "p", "C");
    let w = m.advance(1.7, &none);
    assert_eq!((text(&w, "m.p_state"), text(&w, "m.p_tag")), ("C".to_string(), "held".to_string()));
    m.reset(1.8, None);
    let w = m.advance(1.8, &none);
    assert_eq!((text(&w, "m.p_state"), text(&w, "m.p_tag")), ("A".to_string(), "held".to_string()), "a reset takes no exit value");
    m.jump(1.9, "m", "p", "B");
    m.jump(1.95, "m", "p", "A");
    let w = m.advance(1.95, &none);
    assert_eq!(text(&w, "m.p_tag"), "left b", "a jump leaves by the exit values");
    assert_eq!(m.take_errors(), Vec::<String>::new());

    // A range is drawn from the machine's seed: once as a beat is armed, once as a transition is
    // taken. One seed gives one run; equal bounds are a count and take no draw.
    let ranged = |seed: u64, interval: Value, pos: f64| {
        stepped(j!({ "m": {
            "seed": seed,
            "states": { "H": { "interval": interval, "mode": "sequence" }, "X": { "interval": -1.0, "pos": [pos, 0.0] } },
            "transitions": { "hx": { "from": "H", "to": "X", "duration": { "min": 0.2, "max": 0.4 } } },
            "playheads": { "p": { "start": "H" } }
        } }))
    };
    let run = |seed: u64, interval: Value| -> (f64, f64) {
        let mut m = Machines::default();
        m.configure(ranged(seed, interval.clone(), 0.0), Default::default(), Some(ev.clone()));
        m.advance(0.0, &none);
        let beat = m.next_deadline().unwrap();
        // A model edit that leaves the interval alone leaves the beat as it was drawn.
        m.configure(ranged(seed, interval, 240.0), Default::default(), Some(ev.clone()));
        m.advance(beat / 2.0, &none);
        assert_eq!(m.next_deadline(), Some(beat), "an edit elsewhere draws nothing");
        m.advance(beat, &none);
        (beat, m.next_deadline().unwrap() - beat)
    };
    let range = j!({ "min": 0.5, "max": 1.5 });
    let (beat, flight) = run(7, range.clone());
    assert!(beat > 0.5 && beat < 1.5 && flight > 0.2 && flight < 0.4, "{beat} {flight}");
    assert_eq!(run(7, range.clone()), (beat, flight), "one seed, one run");
    assert_ne!(run(8, range), (beat, flight), "another seed, another run");
    let (fixed, even) = (run(7, j!(1.0)), run(7, j!({ "min": 1.0, "max": 1.0 })));
    assert_eq!((fixed.0, even.0), (1.0, 1.0));
    assert!((fixed.1 - even.1).abs() < 1e-12, "equal bounds take no draw: {fixed:?} {even:?}");
}

#[test]
fn a_state_sets_an_attribute_by_an_expression_read_as_the_playhead_lands_and_when_what_it_reads_moves() {
    goofi_tests::walled_home();
    let ev = Arc::new(PyExprEvaluator::new().unwrap());
    // NaN stands for a variable that cannot be read.
    let knob = std::cell::Cell::new(0.25_f64);
    let desk = |t: &Target| match t {
        Target::Variable { key } if key == "desk.knob" && !knob.get().is_nan() => Ok(Local::Frame(Data::number(knob.get()))),
        t => Err(format!("{t:?} is not readable here")),
    };
    let num = |max: f64| j!({ "default": 0.0, "kind": { "type": "num", "vmin": 0.0, "vmax": max }, "curve": "linear" });
    let model = stepped(j!({ "m": {
        "attributes": { "gain": num(1.0), "swell": num(1.0), "count": num(100.0) },
        "states": {
            "A": { "values": { "gain": 0.1 }, "interval": -1.0 },
            "B": {
                "values": { "gain": 0.7, "swell": 1.0, "count": 0.0 },
                "value_expressions": { "gain": "vars.desk.knob * 2", "swell": "vars.desk.knob", "count": "me.count + 1" },
                "envelopes": { "swell": [1.0, 0.0, 1.0, -1.0] },
                "interval": -1.0
            }
        },
        "transitions": { "ab": { "from": "A", "to": "B", "duration": 2.0 }, "bb": { "from": "B", "to": "B", "duration": 0.0 } },
        "playheads": { "p": { "start": "A" } }
    } }));
    let mut m = Machines::default();
    m.configure(model, Default::default(), Some(ev.clone()));
    m.advance(0.0, &desk);
    let near = |w: &[(String, Data)], name: &str, t: f64, want: f64, why: &str| {
        let got = value_at(&ev, written(w, name), t);
        assert!((got - want).abs() < 1e-6, "{why}: {name} at {t} is {got}, wanted {want}");
    };

    // The flight eases to what the expression reads as it begins, not to the value in its place.
    m.fire(1.0, "m", "p", "ab");
    let w = m.advance(1.0, &desk);
    for (t, want) in [(1.0, 0.1), (2.0, 0.3), (3.0, 0.5)] {
        near(&w, "m.p_gain", t, want, "the flight eases to the expression");
    }
    // What it reads moves mid-flight: the flight eases to the new reading from where it began.
    knob.set(0.4);
    let w = m.advance(2.0, &desk);
    for (t, want) in [(2.0, 0.45), (3.0, 0.8)] {
        near(&w, "m.p_gain", t, want, "the flight follows the expression");
    }
    // At rest the attribute is what the expression read; an envelope plays on that.
    let w = m.advance(3.0, &desk);
    near(&w, "m.p_gain", 3.0, 0.8, "at rest");
    for (t, want) in [(3.5, 0.2), (4.0, 0.4)] {
        near(&w, "m.p_swell", t, want, "the envelope plays on what the expression read");
    }
    near(&w, "m.p_count", 3.0, 1.0, "one landing, one reading");
    // A pass in which nothing it reads moved reads nothing again.
    let w = m.advance(3.2, &desk);
    near(&w, "m.p_count", 3.2, 1.0, "an expression is not read at every pass");
    // What it reads moves at rest: the attribute follows, the envelope plays on from its start.
    knob.set(0.3);
    let w = m.advance(3.5, &desk);
    near(&w, "m.p_gain", 3.5, 0.6, "the attribute follows");
    for (t, want) in [(3.5, 0.15), (4.0, 0.3)] {
        near(&w, "m.p_swell", t, want, "the envelope plays on over the new reading");
    }
    near(&w, "m.p_count", 3.5, 1.0, "an expression that reads no variable is read at a landing alone");
    assert_eq!(m.take_errors(), Vec::<String>::new());
    // Unreadable, it is reported and the attribute stays; readable again, it follows again.
    knob.set(f64::NAN);
    let w = m.advance(4.5, &desk);
    near(&w, "m.p_gain", 4.5, 0.6, "an unreadable expression moves nothing");
    let errors = m.take_errors();
    assert!(errors.iter().any(|e| e.contains("desk.knob")), "{errors:?}");
    knob.set(0.45);
    let w = m.advance(4.6, &desk);
    near(&w, "m.p_gain", 4.6, 0.9, "readable again");
    // A re-entry is a landing: every expression is read again.
    m.fire(5.0, "m", "p", "bb");
    let w = m.advance(5.0, &desk);
    near(&w, "m.p_count", 5.0, 2.0, "a landing reads again");
    near(&w, "m.p_gain", 5.0, 0.9, "and the attribute holds the reading");
    // Unreadable at a landing, the value in its place stands.
    knob.set(f64::NAN);
    m.jump(6.0, "m", "p", "B");
    let w = m.advance(6.0, &desk);
    near(&w, "m.p_gain", 6.0, 0.7, "the value stands");
}
