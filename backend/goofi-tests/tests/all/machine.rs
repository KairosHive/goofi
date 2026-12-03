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
use goofi_tests::{f32s, hex, j, number, Goofi, Viewer};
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
    let snapshot = |name: &str| g.call("node snapshot", j!({ "output": format!("variables/{playhead}.{name}") }));
    let shown = snapshot("state")["value"] == j!(state) && snapshot("progress")["shape"].is_array();
    let graph = g.graph();
    let store = graph.variables();
    let held = |name: &str| store.get(&format!("{playhead}.{name}")).cloned();
    shown && held("state").is_some_and(|d| d.as_str() == Ok(state)) && held("progress").is_some_and(|d| d.as_functional().is_none())
}

/// Poll until the playhead is at rest in `state`.
fn at_rest_in(g: &Goofi, playhead: &str, state: &str) {
    g.until(&format!("{playhead} to rest in {state}"), |g| resting_in(g, playhead, state).then_some(()));
}

/// The machines as the document holds them, read by NAME: every record under its name, and every
/// id a record spells (an attribute's in `values` and `envelopes`, a state's in `from`, `to` and
/// `start`) as the name it keys. The document itself keys by id.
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
            for key in ["values", "envelopes"] {
                s[key] = rekey(&s[key], &attr, &Value::clone);
            }
            s
        });
        out["transitions"] = rekey(&m["transitions"], &str::to_string, &|t| {
            let mut t = t.clone();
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
    let why = g.refuse("machine add", j!({ "name": "seq" }));
    assert!(why.contains("already exists"), "{why}");
    // An attribute is a value every state may set; its kind must hold its default, and the
    // machine's own three element names are not an attribute's to take.
    let num = j!({ "type": "num", "vmin": 0.0, "vmax": 1.0 });
    write("machine attribute add", j!({ "machine": "seq", "name": "gain", "value": 0.0, "kind": num }));
    write("machine attribute add", j!({ "machine": "seq", "name": "label", "value": "a" }));
    assert_eq!(named(&g)["seq"]["attributes"]["label"]["kind"]["type"], j!("string"), "a text default is a string attribute");
    let why = g.refuse("machine attribute add", j!({ "machine": "seq", "name": "state", "value": 0.0 }));
    assert!(why.contains("machine's own"), "{why}");
    let why = g.refuse("machine attribute add", j!({ "machine": "seq", "name": "shape", "value": "x", "kind": num }));
    assert!(why.contains("`num`") && why.contains("string"), "{why}");
    let why = g.refuse("machine attribute edit", j!({ "machine": "seq", "name": "label", "kind": { "type": "string", "options": ["b"] } }));
    assert!(why.contains("options"), "the options must hold the default: {why}");
    write("machine state add", j!({ "machine": "seq", "name": "A", "pos": [0.0, 0.0], "values": { "gain": 0.2, "label": "a" } }));
    write("machine state add", j!({ "machine": "seq", "name": "B", "pos": [200.0, 0.0], "values": { "gain": 1.0 } }));
    write("machine state add", j!({ "machine": "seq", "name": "C", "pos": [400.0, 0.0], "values": { "gain": 0.0, "label": "c" } }));
    // A new kind reads every state's value as a param reads a frame; one it cannot hold, such as a
    // text outside the options, falls back to the default.
    write("machine attribute add", j!({ "machine": "seq", "name": "mood", "value": 0.0, "kind": num }));
    write("machine state edit", j!({ "machine": "seq", "name": "A", "values": { "mood": 0.7 } }));
    let mood = |g: &Goofi| named(g)["seq"]["states"]["A"]["values"]["mood"].clone();
    let kinds = [
        (j!({ "type": "string" }), j!(""), j!("0.7")),
        (num.clone(), j!(0.0), j!(0.7)),
        (j!({ "type": "num", "vmin": 0.0, "vmax": 1.0, "face": "color" }), j!([0.0, 0.0, 0.0, 1.0]), j!([0.7, 0.7, 0.7, 0.7])),
        (j!({ "type": "bool" }), j!(0), j!(1)),
        (j!({ "type": "string", "options": ["calm", "wild"] }), j!("calm"), j!("calm")),
    ];
    for (kind, default, want) in kinds {
        write("machine attribute edit", j!({ "machine": "seq", "name": "mood", "kind": kind, "value": default }));
        assert_eq!(mood(&g), want, "a state's value follows the kind {kind}");
    }
    // Unset in the last state that set it, an attribute leaves the machine.
    write("machine state edit", j!({ "machine": "seq", "name": "A", "values": { "mood": null } }));
    assert!(named(&g)["seq"]["attributes"].get("mood").is_none(), "{}", named(&g)["seq"]["attributes"]);
    // An envelope shapes a number the state sets: a text takes none, a sustain is in 0..1, and a
    // value cleared takes its envelope with it.
    write("machine state edit", j!({ "machine": "seq", "name": "A", "envelopes": { "gain": [0.1, 0.2, 0.5, 0.3] } }));
    assert_eq!(named(&g)["seq"]["states"]["A"]["envelopes"]["gain"], j!([0.1, 0.2, 0.5, 0.3]));
    let why = g.refuse("machine state edit", j!({ "machine": "seq", "name": "A", "envelopes": { "label": [0.1, 0.2, 0.5, 0.3] } }));
    assert!(why.contains("no number"), "{why}");
    let why = g.refuse("machine state edit", j!({ "machine": "seq", "name": "B", "envelopes": { "label": [0.1, 0.2, 0.5, 0.3] } }));
    assert!(why.contains("does not set"), "{why}");
    let why = g.refuse("machine state edit", j!({ "machine": "seq", "name": "A", "envelopes": { "gain": [0.1, 0.2, 1.5, 0.3] } }));
    assert!(why.contains("sustain"), "{why}");
    let why = g.refuse("machine state edit", j!({ "machine": "seq", "name": "A", "envelopes": { "gain": [0.1, 0.2, 0.5, -2.0] } }));
    assert!(why.contains("-1 to hold"), "{why}");
    write("machine state edit", j!({ "machine": "seq", "name": "A", "envelopes": { "gain": [0.1, 0.2, 0.5, -1.0] } }));
    // The interval is seconds, or -1 for none; a time shorter than a machine counts is none it takes.
    for short in [-0.5, 1e-18] {
        let why = g.refuse("machine state edit", j!({ "machine": "seq", "name": "A", "interval": short }));
        assert!(why.contains("-1 for none"), "{why}");
    }
    let why = g.refuse("machine transition add", j!({ "machine": "seq", "from": "A", "to": "B", "duration": 1e-18 }));
    assert!(why.contains("microsecond"), "{why}");
    write("machine state edit", j!({ "machine": "seq", "name": "A", "interval": -1.0 }));
    assert_eq!(named(&g)["seq"]["states"]["A"]["interval"], j!(-1.0));
    write("machine state edit", j!({ "machine": "seq", "name": "A", "interval": 1.0 }));
    write("machine state edit", j!({ "machine": "seq", "name": "A", "values": { "gain": null } }));
    assert!(named(&g)["seq"]["states"]["A"]["envelopes"].get("gain").is_none(), "{}", named(&g)["seq"]["states"]["A"]);
    write("machine state edit", j!({ "machine": "seq", "name": "A", "values": { "gain": 0.2 } }));
    // These states hold until fired: a new state would draw evenly among its transitions out.
    for name in ["A", "B", "C"] {
        write("machine state edit", j!({ "machine": "seq", "name": name, "mode": "expression", "expression": "-1" }));
    }
    let why = g.refuse("machine state add", j!({ "machine": "seq", "name": "D", "values": { "nosuch": 1.0 } }));
    assert!(why.contains("no attribute `nosuch`"), "{why}");
    let why = g.refuse("machine transition add", j!({ "machine": "seq", "from": "A", "to": "Z" }));
    assert!(why.contains("no state `Z`"), "{why}");

    // A playhead is a variable group: the machine's two elements and one entry per attribute,
    // born at the start state's values, locked whole against every hand but the machine's.
    write("machine playhead add", j!({ "machine": "seq", "name": "head", "color": "#f00", "start": "A" }));
    at_rest_in(&g, "head", "A");
    assert_eq!(number(&g, "head.gain"), 0.2);
    assert_eq!(g.variable("head.label"), j!("a"));
    // Where it came from and when it arrived are the canvas's, on the frames: no variable says them.
    assert_eq!((g.variable("head.prev"), g.variable("head.arrived")), (Value::Null, Value::Null));
    // …so an expression outside the machine reads a playhead's state, progress or attributes, and
    // one asking for more is kept with its error, as a reader of a missing node is.
    g.call("control add", j!({ "group": "desk", "kind": "knob", "element": "origin" }));
    g.call("control edit", j!({ "group": "desk", "element": "origin", "expression": "sm('head').prev" }));
    let error = g.doc()["variables"]["desk.origin"]["error"].clone();
    assert!(error.as_str().is_some_and(|e| e.contains("has no `prev`: `state`, `progress` or an attribute")), "{error}");
    g.call("control edit", j!({ "group": "desk", "element": "origin", "expression": "sm('head').gain" }));
    assert!(g.doc()["variables"]["desk.origin"].get("error").is_none(), "an attribute resolves");
    g.call("control remove", j!({ "group": "desk", "element": "origin" }));
    let listed = g.call("variable list", j!({}));
    assert_eq!(Some(&listed["groups"]["head"]["owner"]["machine"]), g.doc()["machines"].as_object().unwrap().keys().next().map(|id| j!(id)).as_ref(), "{}", listed["groups"]);
    assert_eq!(g.doc()["variables"]["head.gain"]["control"]["kind"], j!("knob"), "a number attribute's variable wears a knob");
    assert_eq!(g.doc()["variables"]["head.gain"]["lock"], Value::Null, "the lock is the group's, not the entry's own");
    for (op, payload) in [
        ("variable entry edit", j!({ "name": "head.gain", "value": 0.5 })),
        ("variable entry remove", j!({ "name": "head.gain" })),
        ("variable group rename", j!({ "from": "head", "to": "tail" })),
        ("variable group lock", j!({ "group": "head", "value": false })),
        ("variable entry add", j!({ "name": "head.extra", "value": 1.0 })),
    ] {
        let why = g.refuse(op, payload);
        assert!(why.contains("lock"), "`{op}` is held by the machine: {why}");
    }
    let why = g.refuse("variable group add", j!({ "group": "head" }));
    assert!(why.contains("already exists"), "{why}");
    let why = g.refuse("machine playhead add", j!({ "machine": "seq", "name": "system", "start": "A" }));
    assert!(why.contains("variable group already"), "{why}");

    // A param reads an attribute as it reads any variable, bare or inside a computation.
    let reader = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(reader), "param": "control/value", "expression": "vars.head.gain" }));
    let probe = g.probe(reader, "out");
    g.until("the reader to emit the start value", |_| probe.latest().filter(|d| f32s(d) == [0.2]));

    // A fired transition: instant, the entering state's values land, an unset attribute is kept.
    let t1 = write("machine transition add", j!({ "machine": "seq", "from": "A", "to": "B" }))["id"].clone();
    assert_eq!(t1, "t1", "the manager mints the id");
    let why = g.refuse("machine fire", j!({ "machine": "seq", "playhead": "head", "transition": "t9" }));
    assert!(why.contains("no transition `t9`"), "{why}");
    g.call("machine fire", j!({ "machine": "seq", "playhead": "head", "transition": "t1" }));
    at_rest_in(&g, "head", "B");
    assert_eq!(number(&g, "head.gain"), 1.0);
    assert_eq!(g.variable("head.label"), j!("a"), "B leaves `label` alone, so the playhead keeps it");
    g.until("the reader to follow the move", |_| probe.latest().filter(|d| f32s(d) == [1.0]));
    assert_eq!(g.call("session status", j!({}))["dirty"], true);
    let dir = tempfile::tempdir().unwrap();
    g.call("session save", j!({ "path": dir.path().join("clean.gfi").to_string_lossy() }));
    g.call("machine fire", j!({ "machine": "seq", "playhead": "head", "transition": "t1" }));
    assert!(g.stays(|g| g.call("session status", j!({}))["dirty"] == false), "a fire changes nothing in the patch");

    // An eased transition is sampled: monotonic, ending at the target, `progress` rising to 1.
    // The curve is the attribute's: a preset, or anchor points whose handles stay in their segments.
    let why = g.refuse("machine attribute edit", j!({ "machine": "seq", "name": "gain", "curve": "wavy" }));
    assert!(why.contains("custom") && why.contains("easing"), "{why}");
    // `smooth` bends by the keyframes beside it, and a transition has none.
    let why = g.refuse("machine attribute edit", j!({ "machine": "seq", "name": "gain", "curve": "smooth" }));
    assert!(why.contains("a keyframe's curve"), "{why}");
    let folded = j!({ "custom": [[0.0, 0.0, 0.0, 0.0, 1.5, 0.0], [1.0, 1.0, -0.5, 0.0, 0.0, 0.0]] });
    let why = g.refuse("machine attribute edit", j!({ "machine": "seq", "name": "gain", "curve": folded }));
    assert!(why.contains("inside its segment"), "{why}");
    write("machine attribute edit", j!({ "machine": "seq", "name": "gain", "curve": "easing" }));
    assert_eq!(named(&g)["seq"]["attributes"]["gain"]["curve"], j!("easing"));
    // Seen in flight on a move long enough that no reader's pace can miss it, and never waited
    // out: a flight a test must catch inside its own length is a race with the scheduler.
    let t2 = write("machine transition add", j!({ "machine": "seq", "from": "B", "to": "C", "duration": 30.0 }))["id"].clone();
    g.call("machine fire", j!({ "machine": "seq", "playhead": "head", "transition": t2 }));
    let mut samples: Vec<(f64, f64)> = Vec::new();
    let mut heard: Vec<f32> = Vec::new();
    let flying = |samples: &mut Vec<(f64, f64)>, heard: &mut Vec<f32>, g: &Goofi| {
        let (state, progress) = (text(g, "head.state"), number(g, "head.progress"));
        if state == "C" {
            samples.push((progress, number(g, "head.gain")));
            heard.extend(probe.latest().map(|d| f32s(&d)[0]));
        }
    };
    g.until("the eased move to be seen and heard on its way", |g| {
        flying(&mut samples, &mut heard, g);
        // The reader's param holds the functional and reads it for each of its own runs.
        let seen = samples.iter().any(|(p, g)| *p > 0.0 && *p < 1.0 && *g > 0.0 && *g < 1.0);
        (seen && heard.iter().any(|v| *v > 0.0 && *v < 1.0)).then_some(())
    });
    assert!(samples.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].1 >= w[1].1), "progress rises and gain falls: {samples:?}");
    assert_eq!(g.variable("head.label"), j!("a"), "a string waits for the arrival");

    // The same move at a length a test waits out lands on the target by itself.
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "B" }));
    at_rest_in(&g, "head", "B");
    write("machine transition edit", j!({ "machine": "seq", "id": t2, "duration": 0.6 }));
    g.call("machine fire", j!({ "machine": "seq", "playhead": "head", "transition": t2 }));
    let (mut samples, mut heard) = (Vec::new(), Vec::new());
    g.until("the eased move to land in C", |g| {
        flying(&mut samples, &mut heard, g);
        resting_in(g, "head", "C").then_some(())
    });
    assert!(samples.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].1 >= w[1].1), "progress rises and gain falls: {samples:?}");
    assert_eq!(number(&g, "head.gain"), 0.0);
    assert_eq!(g.variable("head.label"), j!("c"), "a string switches on arrival");

    // A state decides every interval: a weighted transition out is drawn, a weight of 0 never
    // is. A transition's weight leaves with it.
    let t3 = write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A" }))["id"].clone();
    let why = g.refuse("machine state edit", j!({ "machine": "seq", "name": "C", "weights": { "t1": 1.0 } }));
    assert!(why.contains("no transition out"), "{why}");
    write("machine state edit", j!({ "machine": "seq", "name": "C", "mode": "random", "interval": 0.2, "noop": 0.0, "weights": { t3.as_str().unwrap(): 1.0 } }));
    at_rest_in(&g, "head", "A");
    write("machine state edit", j!({ "machine": "seq", "name": "C", "interval": 0.05, "noop": 1.0, "weights": { t3.as_str().unwrap(): 0.0 } }));
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "C" }));
    at_rest_in(&g, "head", "C");
    assert!(g.stays(|g| text(g, "head.state") == "C"), "a weight of 0 never leaves");
    write("machine transition remove", j!({ "machine": "seq", "id": t3 }));
    assert_eq!(named(&g)["seq"]["states"]["C"]["weights"], j!({}), "the weight left with its transition");
    write("machine state edit", j!({ "machine": "seq", "name": "C", "mode": "expression" }));

    // A condition reads a variable through the one expression language, and fires on the turn
    // from false to true: one true on arrival waits for the next turn.
    write("variable entry add", j!({ "name": "desk.gate", "value": 0.0 }));
    let why = g.refuse("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A", "condition": "sm('Z').residents" }));
    assert!(why.contains("no state or playhead"), "{why}");
    let t4 = write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A", "condition": "vars.desk.gate > 0" }))["id"].clone();
    assert!(g.stays(|g| text(g, "head.state") == "C"), "a false condition holds");
    g.call("variable entry edit", j!({ "name": "desk.gate", "value": 1.0 }));
    at_rest_in(&g, "head", "A");
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "C" }));
    at_rest_in(&g, "head", "C");
    assert!(g.stays(|g| text(g, "head.state") == "C"), "a condition already true on arrival is no turn");
    // An edited condition is read afresh: one true as edited waits for its next turn too.
    write("machine transition edit", j!({ "machine": "seq", "id": t4, "condition": "vars.desk.gate > 0.5" }));
    assert!(g.stays(|g| text(g, "head.state") == "C"), "a condition true as edited is no turn");
    g.call("variable entry edit", j!({ "name": "desk.gate", "value": 0.0 }));
    assert!(g.stays(|g| text(g, "head.state") == "C"), "a condition turning false is no turn either");
    g.call("variable entry edit", j!({ "name": "desk.gate", "value": 2.0 }));
    at_rest_in(&g, "head", "A");
    write("machine transition remove", j!({ "machine": "seq", "id": t4 }));

    // A condition reads a node's output as a param does: the frame the node emits is what settles
    // the machine, and the turn from false to true fires it.
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "C" }));
    at_rest_in(&g, "head", "C");
    g.call("variable entry edit", j!({ "name": "desk.gate", "value": 0.25 }));
    g.call("node param edit", j!({ "node": hex(reader), "param": "control/value", "expression": "vars.desk.gate" }));
    g.until("the reader to follow the gate", |_| probe.latest().filter(|d| f32s(d) == [0.25]));
    let reader_name = g.name(&hex(reader));
    let t5 = write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A", "condition": format!("nd('{reader_name}') > 0.5") }))["id"].clone();
    assert!(g.stays(|g| text(g, "head.state") == "C"), "the reader emits 0.25: a false condition holds");
    g.call("variable entry edit", j!({ "name": "desk.gate", "value": 1.0 }));
    at_rest_in(&g, "head", "A");
    let why = g.refuse("machine transition edit", j!({ "machine": "seq", "id": t5, "condition": format!("nd('{reader_name}').nope") }));
    assert!(why.contains("not a reference"), "{why}");
    write("machine transition remove", j!({ "machine": "seq", "id": t5 }));
    g.call("variable entry edit", j!({ "name": "desk.gate", "value": 0.0 }));
    g.call("node param edit", j!({ "node": hex(reader), "param": "control/value", "expression": "vars.head.gain" }));

    // Two playheads meet: `sm()` reads the state's residents and `me` the playhead the condition is
    // read for, so who goes is the condition's: the longest resident, the newest, or all. The one
    // left behind as the other leaves reads the departure.
    write("machine playhead add", j!({ "machine": "seq", "name": "second", "color": "#0f0", "start": "C" }));
    at_rest_in(&g, "second", "C");
    let meet = write("machine transition add", j!({ "machine": "seq", "from": "B", "to": "C",
                                                      "condition": "sm('B').residents >= 2 and me.name == sm('B').playheads[0]" }))["id"].clone();
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "B" }));
    at_rest_in(&g, "head", "B");
    g.call("machine jump", j!({ "machine": "seq", "playhead": "second", "state": "B" }));
    at_rest_in(&g, "head", "C");
    assert!(g.stays(|g| text(g, "second.state") == "B"), "the longest resident went, the arrival stays");
    write("machine transition edit", j!({ "machine": "seq", "id": meet, "condition": "sm('B').residents >= 2 and me.name == sm('B').playheads[-1]" }));
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "B" }));
    at_rest_in(&g, "head", "C");
    assert!(g.stays(|g| text(g, "second.state") == "B"), "the arrival went, the resident stays");
    write("machine transition edit", j!({ "machine": "seq", "id": meet, "condition": "sm('B').residents >= 2" }));
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "B" }));
    at_rest_in(&g, "head", "C");
    at_rest_in(&g, "second", "C");
    let alone = write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A", "condition": "sm('C').residents == 1 and sm('C').departures > 0" }))["id"].clone();
    g.call("machine jump", j!({ "machine": "seq", "playhead": "second", "state": "B" }));
    at_rest_in(&g, "head", "A");
    assert!(g.stays(|g| text(g, "second.state") == "B"), "the one that left is not the one left behind");
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "C" }));
    at_rest_in(&g, "head", "C");
    assert!(g.stays(|g| text(g, "head.state") == "C"), "arriving alone is no departure");
    // `me` reads the playhead's own attributes as they stand, an envelope's climb included: the
    // condition turns true as the attack passes half. A state's name follows a rename into every
    // condition that spells it.
    write("machine transition edit", j!({ "machine": "seq", "id": alone, "condition": "me.gain > 0.5 and sm('C').residents == 1" }));
    write("machine state edit", j!({ "machine": "seq", "name": "C", "values": { "gain": 0.9 }, "envelopes": { "gain": [0.2, 0.0, 1.0, -1.0] } }));
    g.call("machine jump", j!({ "machine": "seq", "playhead": "head", "state": "C" }));
    at_rest_in(&g, "head", "A");
    write("machine state edit", j!({ "machine": "seq", "name": "C", "values": { "gain": 0.0 }, "envelopes": { "gain": null } }));
    write("machine state edit", j!({ "machine": "seq", "name": "C", "to": "Mid" }));
    assert_eq!(named(&g)["seq"]["transitions"][alone.as_str().unwrap()]["condition"], j!("me.gain > 0.5 and sm('Mid').residents == 1"));
    write("machine state edit", j!({ "machine": "seq", "name": "Mid", "to": "C" }));
    write("machine transition remove", j!({ "machine": "seq", "id": alone }));
    write("machine transition remove", j!({ "machine": "seq", "id": meet }));

    // Renames reach what reads them: a playhead's group and an attribute's element both follow,
    // in a param's expression and in the machine's own.
    let follows = write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "A", "condition": "vars.head.gain + me.gain > 9" }))["id"].clone();
    let condition = |g: &Goofi| named(g)["seq"]["transitions"][follows.as_str().unwrap()]["condition"].clone();
    write("machine playhead edit", j!({ "machine": "seq", "name": "head", "to": "lead" }));
    assert_eq!(g.doc()["nodes"][hex(reader)]["params"]["control"]["value"]["expression"], j!("vars.lead.gain"));
    assert_eq!(condition(&g), j!("vars.lead.gain + me.gain > 9"));
    assert!(g.doc()["variables"]["head.gain"].is_null() && g.doc()["variables"]["lead.gain"].is_object());
    write("machine attribute edit", j!({ "machine": "seq", "name": "gain", "to": "level" }));
    assert_eq!(g.doc()["nodes"][hex(reader)]["params"]["control"]["value"]["expression"], j!("vars.lead.level"));
    assert_eq!(condition(&g), j!("vars.lead.level + me.level > 9"));
    write("machine transition remove", j!({ "machine": "seq", "id": follows }));
    assert_eq!(named(&g)["seq"]["states"]["A"]["values"]["level"].as_f64(), Some(0.2));
    write("machine state edit", j!({ "machine": "seq", "name": "A", "to": "Start" }));
    assert_eq!(named(&g)["seq"]["playheads"]["lead"]["start"], j!("Start"));
    assert_eq!(named(&g)["seq"]["transitions"]["t1"]["from"], j!("Start"));
    at_rest_in(&g, "lead", "Start");
    // A removed attribute leaves every state and every playhead.
    write("machine attribute remove", j!({ "machine": "seq", "name": "label" }));
    assert!(g.doc()["variables"]["lead.label"].is_null());
    assert!(named(&g)["seq"]["states"]["C"]["values"].get("label").is_none());
    // A state a playhead starts in refuses to go; another takes its transitions with it.
    let why = g.refuse("machine state remove", j!({ "machine": "seq", "name": "Start" }));
    assert!(why.contains("starts in"), "{why}");
    write("machine attribute add", j!({ "machine": "seq", "name": "only", "value": 1.0 }));
    write("machine state edit", j!({ "machine": "seq", "name": "B", "values": { "only": 2.0 } }));
    write("machine state remove", j!({ "machine": "seq", "name": "B" }));
    assert!(named(&g)["seq"]["transitions"].get("t1").is_none(), "t1 left B with it");
    assert!(named(&g)["seq"]["attributes"].get("only").is_none(), "an attribute B alone set left with it");
    assert!(g.doc()["variables"]["lead.only"].is_null());

    // Saved and opened elsewhere: the model comes back whole, every playhead in its start state.
    g.call("machine jump", j!({ "machine": "seq", "playhead": "second", "state": "Start" }));
    at_rest_in(&g, "second", "Start");
    // Two computed reads of a playhead variable ride along: one of them spells the very text a
    // transition's condition compiles, so the evaluator holds one function for both.
    let computed = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(computed), "param": "control/value", "expression": "vars.lead.level * 2 + 1" }));
    let shared = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(shared), "param": "control/value", "expression": "vars.lead.level >= 5.0" }));
    write("machine transition add", j!({ "machine": "seq", "from": "C", "to": "Start", "condition": "vars.lead.level >= 5.0" }));
    let bound = |g: &Goofi, step: &str, uid: goofi_tests::Uid, want: f32| {
        let state = g.call("node state", j!({ "node": hex(uid) }))["text"].as_str().unwrap_or_default().to_string();
        assert!(!state.contains("[error:"), "{step}: a computed read of a playhead variable stands: {state}");
        let probe = g.probe(uid, "out");
        g.until("the computed read to follow the playhead", |_| probe.latest().filter(|d| f32s(d) == [want]));
    };
    bound(&g, "before the save", computed, 1.4);
    bound(&g, "before the save", shared, 0.0);
    let path = dir.path().join("machine.gfi");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    let manifest = g.call("session manifest", j!({}))["yaml"].as_str().unwrap().to_string();
    assert!(manifest.contains("machines:") && !manifest.contains("lead.level:"), "the model rides, the playhead's variables are its to re-derive: {manifest}");
    let other = Goofi::new();
    other.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    other.call("session load", j!({ "path": path.to_string_lossy() }));
    assert_eq!(other.doc()["machines"], g.doc()["machines"]);
    at_rest_in(&other, "lead", "Start");
    at_rest_in(&other, "second", "C");
    assert_eq!(number(&other, "lead.level"), 0.2);
    assert!(other.doc()["machines"][other.call("variable list", j!({}))["groups"]["lead"]["owner"]["machine"].as_str().unwrap()].is_object());
    bound(&other, "loaded elsewhere", computed, 1.4);
    bound(&other, "loaded elsewhere", shared, 0.0);

    // Undo walks every edit back; the groups go with the playheads and the root is empty.
    while g.call("undo", j!({}))["changed"] == true {}
    assert_eq!(g.doc()["machines"], j!({}));
    assert!(g.doc()["variables"]["lead.level"].is_null() && g.doc()["variables"]["second.state"].is_null());
    assert!(g.call("variable list", j!({}))["groups"].get("lead").is_none());
    while g.call("redo", j!({}))["changed"] == true {}
    assert!(named(&g)["seq"]["playheads"]["lead"].is_object(), "{}", g.doc()["machines"]);
    at_rest_in(&g, "lead", "Start");
    // And loaded over ITSELF, which is the load that replaces a running patch's bindings.
    g.call("session load", j!({ "path": path.to_string_lossy() }));
    at_rest_in(&g, "lead", "Start");
    bound(&g, "loaded over itself", computed, 1.4);
    bound(&g, "loaded over itself", shared, 0.0);
}

/// A load restarts the patch clock, so every instant a run holds is of the patch before: the
/// machines start over at their playheads' starts, and no flight replays on the new clock.
#[test]
fn a_load_starts_every_machine_over_and_replays_no_flight() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    for (op, payload) in [
        ("machine add", j!({ "name": "amp" })),
        ("machine attribute add", j!({ "machine": "amp", "name": "level", "value": 0.25, "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0 } })),
        ("machine state add", j!({ "machine": "amp", "name": "low", "values": { "level": 0.25 } })),
        ("machine state add", j!({ "machine": "amp", "name": "high", "values": { "level": 1.0 } })),
        ("machine transition add", j!({ "machine": "amp", "from": "low", "to": "high", "duration": 30.0 })),
        ("machine state edit", j!({ "machine": "amp", "name": "low", "noop": 1.0, "weights": { "t1": 0.0 } })),
        ("machine playhead add", j!({ "machine": "amp", "name": "h", "start": "low" })),
    ] {
        g.call(op, payload);
    }
    at_rest_in(&g, "h", "low");
    g.call("machine fire", j!({ "machine": "amp", "playhead": "h", "transition": "t1" }));
    g.until("the flight to be under way", |g| (number(g, "h.progress") != 1.0).then_some(()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flight.gfi");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    g.call("session load", j!({ "path": path.to_string_lossy() }));
    at_rest_in(&g, "h", "low");
    assert_eq!(number(&g, "h.level"), 0.25, "the attribute is the start state's value, not the flight on the new clock");
    assert_eq!(number(&g, "h.progress"), 1.0);
}

/// A rename moves a name and nothing of the run: a playhead resting away from its start, holding
/// a value its state set, stays where it is through a rename of its state, of itself, of its
/// attribute and of its machine.
#[test]
fn a_rename_moves_a_name_and_nothing_of_the_run() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    for (op, payload) in [
        ("machine add", j!({ "name": "amp" })),
        ("machine attribute add", j!({ "machine": "amp", "name": "level", "value": 0.5 })),
        ("machine state add", j!({ "machine": "amp", "name": "low", "values": { "level": 0.25 } })),
        ("machine state add", j!({ "machine": "amp", "name": "high", "values": { "level": 1.0 } })),
        ("machine state edit", j!({ "machine": "amp", "name": "low", "interval": -1.0 })),
        ("machine state edit", j!({ "machine": "amp", "name": "high", "interval": -1.0 })),
        ("machine playhead add", j!({ "machine": "amp", "name": "h", "start": "low" })),
    ] {
        g.call(op, payload);
    }
    g.call("machine jump", j!({ "machine": "amp", "playhead": "h", "state": "high" }));
    at_rest_in(&g, "h", "high");
    let arrived = |g: &Goofi, name: &str| g.call("node snapshot", j!({ "output": format!("variables/{name}") }))["meta"]["arrived"].clone();
    let since = arrived(&g, "h.state");
    assert!(since.is_number(), "the arrival rides the frame: {since}");

    g.call("machine state edit", j!({ "machine": "amp", "name": "high", "to": "top" }));
    at_rest_in(&g, "h", "top");
    assert!(g.stays(|g| text(g, "h.state") == "top" && number(g, "h.level") == 1.0), "the playhead stays in the renamed state");
    g.call("machine playhead edit", j!({ "machine": "amp", "name": "h", "to": "lead" }));
    at_rest_in(&g, "lead", "top");
    assert!(g.stays(|g| text(g, "lead.state") == "top" && number(g, "lead.level") == 1.0), "the renamed playhead stays where it rests");
    g.call("machine attribute edit", j!({ "machine": "amp", "name": "level", "to": "gain" }));
    g.until("the renamed attribute's variable", |g| (number(g, "lead.gain") == 1.0).then_some(()));
    assert!(g.stays(|g| number(g, "lead.gain") == 1.0), "the renamed attribute keeps the value the playhead holds");
    g.call("machine edit", j!({ "machine": "amp", "to": "voice" }));
    assert!(g.stays(|g| text(g, "lead.state") == "top" && number(g, "lead.gain") == 1.0), "the renamed machine's run goes on");
    assert_eq!(arrived(&g, "lead.state"), since, "no rename is an arrival");

    // In flight: the state it left, the state it flies to and the playhead itself are renamed,
    // and the flight goes on from where it left. The frames name the state it left by its id.
    let doc = g.doc();
    let (m, record) = doc["machines"].as_object().unwrap().iter().next().unwrap();
    let (top, _) = record["states"].as_object().unwrap().iter().find(|(_, s)| s["name"] == "top").unwrap();
    let down = g.call("machine transition add", j!({ "machine": m, "from": "top", "to": "low", "duration": 30.0 }))["id"].clone();
    g.call("machine fire", j!({ "machine": m, "playhead": "lead", "transition": down }));
    g.until("the flight to be under way", |g| (number(g, "lead.progress") != 1.0).then_some(()));
    let flight = |g: &Goofi, playhead: &str| {
        let frame = g.call("node snapshot", j!({ "output": format!("variables/{playhead}.progress") }));
        (frame["meta"]["prev"].clone(), frame["meta"]["arrived"].clone())
    };
    // The snapshot is a reducer that can be one behind the store, so it is polled.
    let left = g.until("the flight to have left the state the playhead rested in", |g| Some(flight(g, "lead")).filter(|(prev, _)| *prev == j!(top)));
    g.call("machine state edit", j!({ "machine": m, "name": "top", "to": "peak" }));
    g.call("machine state edit", j!({ "machine": m, "name": "low", "to": "floor" }));
    g.call("machine playhead edit", j!({ "machine": m, "name": "lead", "to": "solo" }));
    g.until("the flight under its new names", |g| (text(g, "solo.state") == "floor" && flight(g, "solo") == left).then_some(()));
    assert!(g.stays(|g| number(g, "solo.progress") != 1.0 && flight(g, "solo") == left), "the flight goes on, from the state it left");

    // Named by id, an op answers the name, and its step in the history says the name.
    assert_eq!(g.call("machine state edit", j!({ "machine": m, "name": top, "pos": [48.0, 0.0] }))["name"], j!("peak"));
    assert_eq!(g.call("undo", j!({}))["redo"], j!("Move state peak"));
}

/// An id that a load brought is not minted again: a machine added after a load is one more.
#[test]
fn a_machine_added_after_a_load_takes_an_id_of_its_own() {
    let g = Goofi::new();
    g.call("machine add", j!({ "name": "first" }));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one.gfi");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    let other = Goofi::new();
    other.call("session load", j!({ "path": path.to_string_lossy() }));
    other.call("machine add", j!({ "name": "second" }));
    let doc = other.doc();
    let names: Vec<&str> = doc["machines"].as_object().unwrap().values().filter_map(|m| m["name"].as_str()).collect();
    assert_eq!(names, ["first", "second"]);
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
    assert_eq!(d.last(), s.last(), "the same instant reached by 2002 steps and by 29 says the same");
    assert_eq!(run(&[0.0, dense[2002]]).last(), d.last(), "or by one");
    // Deadlines compose from deadlines: born at 0, each hop dwells a period from its arrival and
    // lands a period after it leaves, so the 500th arrival is that chain of additions and nothing
    // of the grid it was looked at on. The write rides the f32 carrier.
    let chained = (0..1000).fold(0.0f64, |t, _| t + period);
    let last = d.last().unwrap();
    assert_eq!(arrived_of(written(last, "p.state")), chained);
    assert_eq!(written(last, "p.state").as_str().unwrap(), "A");
    // Mid-flight the attribute is a functional: the origin at departure, the target at the end,
    // the linear blend between, and clamped past either end. The write is one frame, not samples.
    let mid = &d[3]; // 1.5 periods in: dwelt one, now halfway through the flight to B
    let gain = written(mid, "p.gain");
    assert!(gain.as_functional().is_some(), "{gain:?}");
    assert_eq!(value_at(&ev, gain, period), 0.0);
    assert!((value_at(&ev, gain, 1.5 * period) - 0.5).abs() < 1e-9);
    assert_eq!(value_at(&ev, gain, 2.0 * period), 1.0);
    assert_eq!(value_at(&ev, gain, 7.0), 1.0, "past the end the target holds");
    assert_eq!(value_at(&ev, gain, 0.0), 0.0, "before the start the origin holds");
    let progress = written(mid, "p.progress");
    assert!((value_at(&ev, progress, 1.75 * period) - 0.75).abs() < 1e-9);
    assert_eq!(d[2].iter().filter(|(n, _)| n == "p.gain").count(), 1);
    // An attribute's own curve shapes its functional: a custom one easing out lies above the diagonal,
    // and the Python the reader runs answers what the Rust blend answers.
    let bezier = goofi_core::ease::Curve::Custom(vec![[0.0, 0.0, 0.0, 0.0, 0.1, 0.9], [1.0, 1.0, -0.7, 0.0, 0.0, 0.0]]);
    let mut eased = model.clone();
    eased["pp"].attributes["gain"].curve = bezier.clone();
    let mut m = Machines::default();
    m.configure(eased, Default::default(), Some(ev.clone()));
    m.advance(0.0, &none);
    let w = m.advance(1.5 * period, &none);
    let gain = written(&w, "p.gain");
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
    assert_eq!((written(&w, "p.state").as_str().unwrap(), arrived_of(written(&w, "p.state"))), ("B", 0.4 * period));
    let w = m.advance(1.9 * period, &none);
    assert_eq!((written(&w, "p.state").as_str().unwrap(), prev_of(written(&w, "p.progress")).as_str()), ("A", "B"), "left B at 1.4 periods");
    assert!((value_at(&ev, written(&w, "p.progress"), 1.9 * period) - 0.5).abs() < 1e-9, "halfway through a one-period flight begun at 1.4");
}

#[test]
fn an_envelope_scales_a_states_value_from_a_playheads_arrival_and_a_transition_eases_it_on() {
    let ev = Arc::new(PyExprEvaluator::new().unwrap());
    let model = stepped(j!({ "m": {
        "attributes": {
            "gain": { "default": 0.0, "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0 } },
            "tint": { "default": [0.0, 0.0, 0.0, 1.0], "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0, "face": "color" } }
        },
        "states": {
            "off": { "values": { "gain": 0.0 }, "mode": "expression", "expression": "-1" },
            "on": { "values": { "gain": 1.0, "tint": [1.0, 0.0, 0.0, 1.0] }, "envelopes": { "gain": [0.2, 0.2, 0.5, 0.4], "tint": [0.0, 0.0, 1.0, -1.0] },
                    "mode": "expression", "expression": "-1" },
            "held": { "values": { "gain": 0.8 }, "envelopes": { "gain": [0.2, 0.2, 0.5, -1.0] }, "mode": "expression", "expression": "-1" },
            "beat": { "values": { "gain": 1.0 }, "envelopes": { "gain": [0.2, 0.2, 0.5, 0.4] }, "interval": 1.0 },
            "still": { "values": { "gain": 1.0 }, "envelopes": { "gain": [0.2, 0.2, 0.5, 0.4] }, "interval": -1.0 }
        },
        "transitions": {
            "up": { "from": "off", "to": "on" },
            "down": { "from": "on", "to": "off", "duration": 0.3 },
            "hold": { "from": "on", "to": "held" },
            "let": { "from": "held", "to": "off", "duration": 0.3 },
            "swap": { "from": "held", "to": "on", "duration": 0.4 }
        },
        "playheads": { "p": { "start": "off" } }
    } }));
    let none = |t: &Target| Err(format!("{t:?} is not readable here"));
    let near = |d: &Data, t: f64, want: f64| {
        let got = value_at(&ev, d, t);
        assert!((got - want).abs() < 1e-6, "at {t}: {got}, wanted {want}");
    };
    let mut m = Machines::default();
    m.configure(model, Default::default(), Some(ev.clone()));
    m.advance(0.0, &none);
    let gain_at = |m: &mut Machines, t: f64| -> Data { written(&m.advance(t, &none), "p.gain").clone() };

    // An instant transition into a state with an envelope: from arrival the value is scaled up from
    // 0 over the attack, down to the sustain over the decay, and down to 0 over the release. An
    // envelope with no times and a held release is the value itself, at once.
    m.fire(1.0, "m", "p", "up");
    let w = m.advance(1.0, &none);
    assert_eq!(written(&w, "p.state").as_str().unwrap(), "on");
    assert_eq!(written(&w, "p.progress"), &Data::number(1.0), "the move itself was instant");
    let gain = written(&w, "p.gain");
    assert!(gain.as_functional().is_some(), "{gain:?}");
    for (t, want) in [(1.0, 0.0), (1.1, 0.5), (1.2, 1.0), (1.3, 0.75), (1.4, 0.5), (1.6, 0.25), (1.8, 0.0), (2.0, 0.0)] {
        near(gain, t, want);
    }
    assert_eq!(written(&w, "p.tint"), &Data::numbers([1.0, 0.0, 0.0, 1.0]));
    // Each stage's end is an instant owed; once the envelope is past, what it left is a plain frame.
    near(&gain_at(&mut m, 1.5), 1.5, 0.375);
    assert_eq!(&gain_at(&mut m, 2.0), &Data::number(0.0), "a played-out envelope leaves nothing of the value");

    // A release of -1 holds the sustain: 0.5 of the value, for ever.
    m.fire(2.5, "m", "p", "hold");
    let gain = &gain_at(&mut m, 2.5);
    for (t, want) in [(2.5, 0.0), (2.7, 0.8), (2.9, 0.4), (10.0, 0.4)] {
        near(gain, t, want);
    }
    assert_eq!(&gain_at(&mut m, 3.5), &Data::number(0.4));

    // A transition eases the attribute from where the envelope left it to the next state's plain
    // value over its own duration; one the next state leaves out goes on untouched.
    m.fire(4.0, "m", "p", "let");
    let w = m.advance(4.0, &none);
    assert_eq!((written(&w, "p.state").as_str().unwrap(), prev_of(written(&w, "p.progress")).as_str()), ("off", "held"));
    near(written(&w, "p.progress"), 4.15, 0.5);
    let gain = written(&w, "p.gain");
    for (t, want) in [(4.0, 0.4), (4.15, 0.2), (4.3, 0.0), (5.0, 0.0)] {
        near(gain, t, want);
    }
    assert_eq!(written(&w, "p.tint"), &Data::numbers([1.0, 0.0, 0.0, 1.0]));
    let w = m.advance(4.5, &none);
    assert_eq!(prev_of(written(&w, "p.progress")), "", "landed");
    assert_eq!(written(&w, "p.gain"), &Data::number(0.0));

    // Leaving mid-attack, the transition's ease carries it on from where it stands.
    m.fire(5.0, "m", "p", "up");
    m.advance(5.0, &none);
    m.fire(5.1, "m", "p", "down");
    let gain = &gain_at(&mut m, 5.1);
    for (t, want) in [(5.1, 0.5), (5.25, 0.25), (5.4, 0.0)] {
        near(gain, t, want);
    }

    // A jump is an arrival: the envelope plays.
    m.jump(6.0, "m", "p", "on");
    let gain = &gain_at(&mut m, 6.0);
    for (t, want) in [(6.0, 0.0), (6.2, 1.0), (6.4, 0.5)] {
        near(gain, t, want);
    }

    // A timed transition into a state whose envelope plays on the attribute eases it to 0 first,
    // so the attack starts where the flight lands it.
    m.jump(7.0, "m", "p", "held");
    m.advance(7.5, &none);
    m.fire(8.0, "m", "p", "swap");
    let gain = &gain_at(&mut m, 8.0);
    for (t, want) in [(8.0, 0.4), (8.2, 0.2), (8.4, 0.0)] {
        near(gain, t, want);
    }
    let gain = &gain_at(&mut m, 8.4);
    for (t, want) in [(8.4, 0.0), (8.5, 0.5), (8.6, 1.0)] {
        near(gain, t, want);
    }

    // A state with no way out beats on its interval: its values land again and its envelopes
    // play; an interval of -1 beats never.
    m.jump(10.0, "m", "p", "beat");
    m.advance(10.0, &none);
    assert_eq!(&gain_at(&mut m, 10.9), &Data::number(0.0));
    let gain = &gain_at(&mut m, 11.0);
    for (t, want) in [(11.0, 0.0), (11.1, 0.5), (11.2, 1.0)] {
        near(gain, t, want);
    }
    assert_eq!(&gain_at(&mut m, 11.9), &Data::number(0.0));
    assert!(gain_at(&mut m, 12.0).as_functional().is_some(), "the beat goes on");
    m.jump(13.0, "m", "p", "still");
    m.advance(13.0, &none);
    assert_eq!(&gain_at(&mut m, 14.5), &Data::number(0.0));
    assert!(m.take_errors().is_empty());
}

/// The transition a frame's flight takes, off its metadata under the key the canvas reads: empty
/// at rest.
fn transition_of(d: &Data) -> String {
    match d.meta().get("transition") {
        Some(goofi_core::MetaValue::Str(s)) => s.clone(),
        other => panic!("no transition on the frame: {other:?}"),
    }
}

#[test]
fn a_flight_names_the_transition_it_takes_and_a_rest_names_none() {
    // Two transitions from A to B: the state it left cannot tell them apart, the transition can.
    let ev = Arc::new(PyExprEvaluator::new().unwrap());
    let model = stepped(j!({ "m": {
        "states": {
            "A": { "mode": "expression", "expression": "-1" },
            "B": { "mode": "expression", "expression": "-1" },
            "C": { "mode": "expression", "expression": "-1" }
        },
        "transitions": {
            "ab": { "from": "A", "to": "B", "duration": 1.0 },
            "ab2": { "from": "A", "to": "B", "duration": 1.0 },
            "bc": { "from": "B", "to": "C", "duration": 1.0 }
        },
        "playheads": { "p": { "start": "A" } }
    } }));
    let none = |t: &Target| Err(format!("{t:?} is not readable here"));
    let mut m = Machines::default();
    m.configure(model, Default::default(), Some(ev));
    let taken = |w: &[(String, Data)]| (written(w, "p.state").as_str().unwrap().to_string(), transition_of(written(w, "p.state")), transition_of(written(w, "p.progress")));
    let at = |state: &str, transition: &str| (state.to_string(), transition.to_string(), transition.to_string());
    assert_eq!(taken(&m.advance(0.0, &none)), at("A", ""), "at rest");
    m.fire(1.0, "m", "p", "ab2");
    assert_eq!(taken(&m.advance(1.0, &none)), at("B", "ab2"), "in flight");
    // A transition taken out of a flight redirects it, and the frame names the new one.
    m.fire(1.5, "m", "p", "bc");
    assert_eq!(taken(&m.advance(1.5, &none)), at("C", "bc"), "redirected");
    assert_eq!(taken(&m.advance(3.0, &none)), at("C", ""), "landed");
    // A jump out of a flight is an arrival: no transition.
    m.jump(4.0, "m", "p", "A");
    m.advance(4.0, &none);
    m.fire(5.0, "m", "p", "ab");
    assert_eq!(taken(&m.advance(5.0, &none)), at("B", "ab"));
    m.jump(5.5, "m", "p", "C");
    assert_eq!(taken(&m.advance(5.5, &none)), at("C", ""), "jumped");
    assert!(m.take_errors().is_empty());
}

#[test]
fn a_condition_keeps_the_state_of_a_function_that_keeps_one() {
    // `gte()` keeps what it saw: on a param it opens on the edge of its input. A condition is the
    // same expression, so the edge of the gate fires the transition.
    let ev = Arc::new(PyExprEvaluator::new().unwrap());
    let model = stepped(j!({ "m": {
        "states": {
            "A": { "mode": "expression", "expression": "-1" },
            "B": { "mode": "expression", "expression": "-1" }
        },
        "transitions": { "ab": { "from": "A", "to": "B", "condition": "gte(vars.desk.gate, decay=0.5) > 0" } },
        "playheads": { "p": { "start": "A" } }
    } }));
    let gate = std::cell::Cell::new(0.0);
    let read = |t: &Target| match t {
        Target::Variable { key } if key == "desk.gate" => Ok(Local::Frame(Data::number(gate.get()))),
        t => Err(format!("{t:?} is not readable here")),
    };
    let mut m = Machines::default();
    m.configure(model, Default::default(), Some(ev));
    assert_eq!(written(&m.advance(0.0, &read), "p.state").as_str().unwrap(), "A");
    assert_eq!(written(&m.advance(1.0, &read), "p.state").as_str().unwrap(), "A", "no edge yet");
    gate.set(1.0);
    assert_eq!(written(&m.advance(2.0, &read), "p.state").as_str().unwrap(), "B", "the edge opens the gate");
    assert!(m.take_errors().is_empty());

    // What the function keeps is the playhead's, for one rest, as a condition's truth is. Two
    // playheads read one text over their own records, and neither fires on the name the other
    // read; a playhead that arrives starts anew, so the envelope that brought it there is not
    // what the next edge is read against.
    let model = stepped(j!({
        "names": {
            "states": { "A": { "mode": "expression", "expression": "-1" }, "B": { "mode": "expression", "expression": "-1" } },
            "transitions": { "ab": { "from": "A", "to": "B", "condition": "gte(me.name, decay=1000) > 0" } },
            "playheads": { "p": { "start": "A" }, "q": { "start": "A" } }
        },
        "rests": {
            "states": { "A": { "mode": "expression", "expression": "-1" }, "B": { "mode": "expression", "expression": "-1" } },
            "transitions": {
                "ab": { "from": "A", "to": "B", "condition": "gte(vars.desk.gate, decay=1000) > 0" },
                "ba": { "from": "B", "to": "A", "condition": "gte(vars.desk.gate, decay=1000) > 0" }
            },
            "playheads": { "r": { "start": "A" } }
        }
    }));
    let mut m = Machines::default();
    m.configure(model, Default::default(), Some(Arc::new(PyExprEvaluator::new().unwrap())));
    let mut states = |gate_at: f64, now: f64| {
        gate.set(gate_at);
        let w = m.advance(now, &read);
        ["p.state", "q.state", "r.state"].map(|name| written(&w, name).as_str().unwrap().to_string())
    };
    assert_eq!(states(0.0, 0.0), ["A", "A", "A"]);
    assert_eq!(states(1.0, 1.0), ["A", "A", "B"], "the edge takes `r` over, and no name is an edge");
    assert_eq!(states(0.0, 2.0), ["A", "A", "B"]);
    assert_eq!(states(1.0, 3.0), ["A", "A", "A"], "the next edge takes `r` back");
    assert!(m.take_errors().is_empty());
}

#[test]
fn a_state_decides_in_sequence_by_weight_or_by_expression_once_per_interval() {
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
            match written(&w, "p.state").as_str().unwrap() {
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
    assert_eq!(walk(j!({ "mode": "sequence", "interval": -1.0 }), &none).0, "------", "an interval of -1 never decides by time");
    assert_eq!(walk(j!({ "mode": "sequence", "interval_expression": "len(me.name) + 1" }), &none), ("-X-Y-Z".to_string(), Vec::new()), "an interval expression is read as each beat is armed");
    // A beat read as shorter than a machine counts is a microsecond: the position still moves on.
    let mut m = Machines::default();
    m.configure(stepped(j!({ "m": { "states": { "S": { "interval_expression": "1e-18" } }, "playheads": { "p": { "start": "S" } } } })), Default::default(), Some(ev.clone()));
    m.advance(1.0, &none);
    m.advance(1.001, &none);
    assert!(m.next_deadline().is_some_and(|at| at > 1.001), "{:?}", m.next_deadline());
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
    // A decision reads the playhead and the states as a condition does: the one resident of the
    // hub picks the spoke by its own name's length, and the evaluator's functions are there.
    assert_eq!(walk(j!({ "mode": "expression", "expression": "len(me.name) + sm('H').residents - 1 + int(floor(lfo(freq=0, vmin=0, vmax=0)))" }), &none), ("YYYYYY".to_string(), Vec::new()));
}

/// The distinct values of `xs` strictly inside `(lo, hi)`.
fn inside(xs: &[f32], lo: f32, hi: f32) -> Vec<f32> {
    let mut found: Vec<f32> = xs.iter().copied().filter(|x| *x > lo && *x < hi).collect();
    found.sort_by(f32::total_cmp);
    found.dedup();
    found
}

#[tokio::test]
async fn a_flight_is_heard_between_its_frames_by_a_viewer_a_computation_and_an_alias() {
    // One functional leaves the machine when a flight departs, and no frame follows until it
    // lands. Every reader runs it at its own instant: a viewer each tick of its pace, a computed
    // param before each run, an alias variable each follower interval — none sees two steps.
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    let base = g.serve().await;
    for (op, payload) in [
        ("machine add", j!({ "name": "m" })),
        ("machine attribute add", j!({ "machine": "m", "name": "gain", "value": 0.0, "kind": { "type": "num", "vmin": 0.0, "vmax": 1.0 } })),
        ("machine state add", j!({ "machine": "m", "name": "A", "values": { "gain": 0.0 } })),
        ("machine state add", j!({ "machine": "m", "name": "B", "values": { "gain": 1.0 } })),
        ("machine transition add", j!({ "machine": "m", "from": "A", "to": "B", "duration": 1.5 })),
        ("machine state edit", j!({ "machine": "m", "name": "A", "noop": 1.0, "weights": { "t1": 0.0 } })),
        ("machine playhead add", j!({ "machine": "m", "name": "head", "start": "A" })),
        ("variable entry add", j!({ "name": "desk.twice", "value": 0.0 })),
        ("variable entry edit", j!({ "name": "desk.twice", "expression": "vars.head.gain * 2" })),
    ] {
        g.call(op, payload);
    }
    let reader = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(reader), "param": "control/value", "expression": "vars.head.gain + 1" }));
    let probe = g.probe(reader, "out");
    g.until("the reader to compute from the start value", |_| probe.latest().filter(|d| f32s(d) == [1.0]));
    g.until("the alias to follow the start value", |g| (number(g, "desk.twice") == 0.0).then_some(()));
    let mut viewer = Viewer::open(&base, "variables", "head.gain").await;
    viewer.until(|d| f32s(d) == [0.0]).await;

    g.call("machine fire", j!({ "machine": "m", "playhead": "head", "transition": "t1" }));
    let (mut seen, mut computed, mut alias) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        let value = f32s(&viewer.decoded().await)[0];
        seen.push(value);
        computed.extend(probe.latest().map(|d| f32s(&d)[0]));
        alias.push(number(&g, "desk.twice") as f32);
        if value >= 1.0 {
            break;
        }
    }
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "the viewer hears the climb in order: {seen:?}");
    assert!(inside(&seen, 0.0, 1.0).len() >= 2, "the viewer hears the move between its frames: {seen:?}");
    assert!(inside(&computed, 1.0, 2.0).len() >= 2, "a computation reads the functional at each run: {computed:?}");
    assert!(inside(&alias, 0.0, 2.0).len() >= 2, "an alias follows the functional in time: {alias:?}");
    at_rest_in(&g, "head", "B");
    g.until("the alias to land", |g| (number(g, "desk.twice") == 2.0).then_some(()));
}

#[test]
fn a_state_without_a_place_lands_clear_of_the_others_and_arrange_rings_them() {
    let g = Goofi::new();
    const GRID: f64 = goofi_graph::canvas::GRID;
    let pos = |name: &str| -> [f64; 2] {
        let p = &named(&g)["m"]["states"][name]["pos"];
        [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]
    };
    let on_grid = |p: [f64; 2]| p[0] % GRID == 0.0 && p[1] % GRID == 0.0;
    g.call("machine add", j!({ "name": "m" }));

    // No `pos`: each card goes to the clear cells nearest the others, on the grid.
    for _ in 0..4 {
        g.call("machine state add", j!({ "machine": "m" }));
    }
    let cards: Vec<[f64; 2]> = (0..4).map(|i| pos(&format!("state{i}"))).collect();
    assert!(cards.iter().all(|p| on_grid(*p)), "{cards:?}");
    for i in 0..4 {
        for k in 0..i {
            let (a, b) = (cards[i], cards[k]);
            assert!((a[0] - b[0]).abs() >= 200.0 || (a[1] - b[1]).abs() >= 44.0, "cards clear each other: {a:?} {b:?}");
        }
    }
    // A named place is the caller's.
    g.call("machine state add", j!({ "machine": "m", "name": "free", "pos": [3.0, 3.0] }));
    assert_eq!(pos("free"), [3.0, 3.0]);

    // `arrange` is a ring in the order a playhead walks them, on the grid, as one undo step.
    for (a, b) in [("state0", "state2"), ("state2", "state1"), ("state1", "free"), ("free", "state0")] {
        g.call("machine transition add", j!({ "machine": "m", "from": a, "to": b }));
    }
    g.call("machine playhead add", j!({ "machine": "m", "name": "p", "start": "state2" }));
    let moved = g.call("machine arrange", j!({ "machine": "m" }))["moved"].as_u64().unwrap();
    assert!(moved >= 4, "{moved}");
    let names = ["state0", "state1", "state2", "state3", "free"];
    let ring: Vec<[f64; 2]> = names.iter().map(|n| pos(n)).collect();
    assert!(ring.iter().all(|p| on_grid(*p)), "{ring:?}");
    let cx = ring.iter().map(|p| p[0]).sum::<f64>() / 5.0;
    let cy = ring.iter().map(|p| p[1]).sum::<f64>() / 5.0;
    let radii: Vec<f64> = ring.iter().map(|p| ((p[0] - cx) / 1.0).hypot((p[1] - cy) / 0.72)).collect();
    let (lo, hi) = radii.iter().fold((f64::MAX, 0.0f64), |(lo, hi), r| (lo.min(*r), hi.max(*r)));
    assert!(hi - lo < 2.0 * GRID, "every card sits on one ring: {radii:?}");
    assert_eq!(pos("state2")[1], ring.iter().map(|p| p[1]).fold(f64::MAX, f64::min), "the start state sits at the top");
    assert_eq!(g.call("machine arrange", j!({ "machine": "m" }))["moved"], 0, "arrange is idempotent");
    g.call("undo", j!({}));
    assert_eq!(pos("free"), [3.0, 3.0], "one step back restores every card");
}
