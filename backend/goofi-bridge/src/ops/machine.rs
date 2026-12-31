//! The state machines: build one through ops, and drive its playheads. A machine, a state, an
//! attribute and a playhead each have an id the manager mints; an op names one by its id or by
//! its name, and a rename moves the name alone.

use serde_json::{json, Value};

use super::{op, Any, EffectOp, NoArgs, ReadOp, WriteOp};
use crate::machines::Msg;
use crate::{AppState, Caller, Txn};
use goofi_core::ease::Curve;
use goofi_core::Data;
use goofi_graph::machine::{self, Attribute, AttributeKind, Decision, Edge, Machine, Named, Playhead, Span, State, Transition};
use goofi_graph::Graph;
use goofi_core::indexmap::IndexMap;

const VALUES: &str = "`values` is `{attribute: literal}`, each a number, a list of numbers (nested for a wider array), a bool or a string; an attribute a state leaves out is kept by a playhead entering it";
const ENVELOPES: &str = "`envelopes` is `{attribute: [attack, decay, sustain, release]}` over number attributes the state sets: on a playhead's arrival the attribute plays the envelope times the value — up from 0 over `attack` seconds, down over `decay` seconds to `sustain` (0..1), then down to 0 over `release` seconds; a release of -1 holds the sustain. A transition out eases the attribute from wherever the envelope stands to the next state's value, or to 0 where that state's own envelope plays on it";

op!(List, "machine list", 0, NoArgs,
    "Every state machine, whole, each record under its id: its name, attributes, states, transitions, playheads and seed. A state's `values` and `envelopes` are keyed by attribute id; a transition's `from` and `to` and a playhead's `start` are state ids. Every other `machine` op names a machine, a state, an attribute or a playhead by its id or by its name. Where a playhead IS right now is its variables: `vars.<machine>.<playhead>_state` and `<playhead>_progress`, read through `variable list` like its attributes. `<playhead>_trigger` is an event, not a value: it happens each time the playhead's state plays (the birth, an arrival, a jump, a reset, the beat of a state with no way out, a restart of the position) and reads as that state's name to the gate of a pulse param, `sm('<machine>').<playhead>_trigger` or `… == 'kick'`, which fires once for it; a value param, a variable's expression and the machines read it empty, and a view open as it happens shows it until the next.",
    "{machines: {id: {name, attributes: {id: {name, default, kind, curve}}, states: {id: {name, pos, values, value_expressions?, envelopes, exit_values?, interval, interval_expression?, mode, noop, weights, expression, order}}, transitions: {id: {from, to, condition?, edge, duration, values?, internal}}, playheads: {id: {name, color, start}}, seed?}}}");

op!(Add, "machine add", 1, AddArgs {
    pub name: Option<String>,
},
    "Create a state machine with no state and one playhead, which starts in the first state made. Its name is its variable group, so no other group has it; without a name, use the first free machine0/machine1/... name. A machine is a set of states, the transitions between them, and the playheads that travel through them; a playhead writes the values its states hold into the variables `vars.<machine>.<playhead>_<attribute>`, which any param reads as it reads a control panel's. Two machines may each have a playhead of one name.",
    "{id, name} — the machine as stored");

op!(Remove, "machine remove", 1, RemoveArgs {
    pub machine: String,
},
    "Delete a machine, its playheads and its variable group. A panel showing it shows the first machine left.",
    "{removed: true, name}");

op!(Edit, "machine edit", 1, EditArgs {
    pub machine: String,
    pub to: Option<String>,
    pub seed: Option<u64>,
},
    "Change a machine's own settings: `to` renames it: its variable group moves with the values it holds and every expression that reads it is rewritten, and its id, its playheads and their runs stay as they are; `seed` starts its random draws — a `random` state's decisions — so a run repeats.",
    "{seed, name}");

op!(AttributeAdd, "machine attribute add", 2, AttributeAddArgs {
    pub machine: String,
    pub name: String,
    pub value: Any,
    #[schemars(with = "Option<Value>")]
    pub kind: Option<AttributeKind>,
    pub curve: Option<Value>,
},
    "Add an attribute: a value every state may set and every playhead carries as `vars.<machine>.<playhead>_<name>`, or `sm('<machine>').<playhead>_<name>`. `value` is its default. `kind` is what the attribute is, as a node's param is: `{type: num, vmin, vmax, int?, face?}` holding a number or a list of them (`face` is `plain`, or `color` and `envelope` for four RGBA or ADSR numbers), `{type: bool}` holding 0 or 1, or `{type: string, options?}` holding a text; left out, a number is a `num` in 0..1 and a text a `string`. `curve` is how the attribute eases over a transition's duration: `step`, `linear` (the default), `easing` (slow at both ends), or `{custom: [[x, y, in_dx, in_dy, out_dx, out_dy], …]}`: anchor points from (0, 0) to (1, 1), each further along than the last and joined to the next by a cubic bezier, with its two handles as offsets from it, a handle's x inside the segment it shapes. The inspector draws each with that param's widget, and a playhead's variable wears the control-panel widget nearest it. `state`, `progress` and `trigger` are the machine's own and refused.",
    "{id, name, value} — the attribute and its default as stored");

op!(AttributeEdit, "machine attribute edit", 2, AttributeEditArgs {
    pub machine: String,
    pub name: String,
    pub to: Option<String>,
    pub value: Option<Any>,
    #[schemars(with = "Option<Value>")]
    pub kind: Option<AttributeKind>,
    pub curve: Option<Value>,
},
    "Change an attribute: `to` renames it, and every expression that reads it on a playhead is rewritten, each playhead keeping the value it holds. Or change its default, its kind and/or its curve (see `machine attribute add`); the kind must hold the default. A new kind reads every state's value as a param reads a frame: a text parses to numbers, a number prints as a text, a bool is its truth, a vector fills or cuts to the default's length; a value the kind still cannot hold, such as a text outside the options, becomes the default.",
    "{name}");

op!(AttributeRemove, "machine attribute remove", 2, AttributeRemoveArgs {
    pub machine: String,
    pub name: String,
},
    "Delete an attribute, from every state and every playhead with it.",
    "{removed: true, name}");

op!(StateAdd, "machine state add", 2, StateAddArgs {
    pub machine: String,
    pub name: Option<String>,
    pub pos: Option<[f64; 2]>,
    pub values: Option<Value>,
    pub envelopes: Option<Value>,
    pub exit_values: Option<Value>,
    pub value_expressions: Option<std::collections::BTreeMap<String, String>>,
},
    "Add a state. Without a name, use the first free state0/state1/... name. A playhead with no start, in a machine that had no state, starts in it. `pos` is where its card sits on the canvas, in flow px on its 24 px grid; leave it out and the card goes to the clear cells nearest the machine's others. `values` is `{attribute: literal}`, each a number, a list of numbers (nested for a wider array), a bool or a string; an attribute a state leaves out is kept by a playhead entering it. `envelopes` is `{attribute: [attack, decay, sustain, release]}` over number attributes the state sets: on a playhead's arrival the attribute plays the envelope times the value — up from 0 over `attack` seconds, down over `decay` seconds to `sustain` (0..1), then down to 0 over `release` seconds; a release of -1 holds the sustain. A transition out eases the attribute from wherever the envelope stands to the next state's value, or to 0 where that state's own envelope plays on it. `exit_values` is `{attribute: literal}` as `values` is: what a playhead is set to at the instant it leaves the state, by a transition or a jump, before the transition's own `values` and the flight; a reset sets none. `value_expressions` is `{attribute: expression}` over attributes the state sets: the expression is that attribute's source in the value's place. It is read for the playhead as it lands in the state — at the start of the flight to it, which eases to what it read — and again each time a variable, a node output or a node param it reads moves; what it reads is taken as the attribute's kind holds it, and where it cannot be read the value stands (see `machine transition add` for what an expression reads). An empty text takes the expression away; clearing a value clears its expression.",
    "{id, name} — the state as stored");

op!(StateEdit, "machine state edit", 2, StateEditArgs {
    pub machine: String,
    pub name: String,
    pub to: Option<String>,
    pub pos: Option<[f64; 2]>,
    pub values: Option<Value>,
    pub envelopes: Option<Value>,
    pub exit_values: Option<Value>,
    pub value_expressions: Option<std::collections::BTreeMap<String, String>>,
    #[schemars(with = "Option<Value>")]
    pub interval: Option<Span>,
    pub interval_expression: Option<String>,
    #[schemars(with = "Option<String>")]
    pub mode: Option<Decision>,
    pub noop: Option<f64>,
    pub weights: Option<std::collections::BTreeMap<String, f64>>,
    pub expression: Option<String>,
    pub order: Option<Vec<String>>,
},
    "Change a state's name, its place, what it sets, and how it decides. `to` renames it and rewrites every `sm('<name>')` of the machine that reads it; a playhead resting in it or flying to it goes on as it was. `values` keys set an attribute each, and a key set to `null` clears that attribute from the state, so a playhead entering it keeps what it holds; an attribute no state sets any more leaves the machine. `envelopes` keys give an attribute an envelope each (see `machine state add`), and a key set to `null` takes it away; clearing a value clears its envelope. A playhead resting in a state decides every `interval` seconds from its arrival (0: once, on arrival; -1: never) — or every `interval_expression` seconds, an expression read for the playhead as each beat is armed, a negative value being never; empty, `interval` holds — which transition out of it to take, by `mode`: `sequence` takes the next transition out in authored order, each playhead remembering its place per state across visits; `random` draws by weight among `noop` (wait one more interval) and `weights` `{transition id: weight}`, which replaces the whole map and in which a transition left out weighs 1; `expression` evaluates `expression` to the index of the transition out to take, a negative index waiting (see `machine transition add` for what an expression reads). A new state draws evenly among its transitions out: `random` with `noop` 0 and no weights, every second. A state with no transition out lands its values again and plays its envelopes every `interval` seconds instead. `interval` is seconds or a range `{min, max}` of seconds: a range is drawn from the machine's seed each time a beat is armed, on arrival and at each beat. `order` is the transition ids that go first, in that order, and replaces the whole list; a transition out that it leaves out follows in the order it was made. `sequence` steps through that order, an `expression` indexes it, and conditions that turn at one instant fall to the first in it. `exit_values` keys set what a playhead leaving the state is set to (see `machine state add`), and a key set to `null` clears one. `value_expressions` keys give a value an expression each, and an empty text takes it away (see `machine state add`). Previewable: a card drag sends `pos` as a preview.",
    "{name}");

op!(Arrange, "machine arrange", 1, ArrangeArgs {
    pub machine: String,
},
    "Put every state's card on a ring, in the order a playhead reaches them from its start, on the canvas's 24 px grid. A machine is all-to-all, so a ring keeps every transition short and readable. The ◇ button on the canvas is this op. One undo step.",
    "{moved: n} — how many states changed place");

op!(StateRemove, "machine state remove", 2, StateRemoveArgs {
    pub machine: String,
    pub name: String,
},
    "Delete a state and every transition into or out of it, and every attribute no other state sets. A playhead that starts in it starts in another from then on: the first state a transition out of it enters, else the first that enters it, else the state whose card is nearest; a playhead resting in it goes to its start. The last state leaves a start empty, and the next state made takes it.",
    "{removed: true, name}");

op!(TransitionAdd, "machine transition add", 1, TransitionAddArgs {
    pub machine: String,
    pub from: String,
    pub to: String,
    pub condition: Option<String>,
    #[schemars(with = "Option<String>")]
    pub edge: Option<Edge>,
    #[schemars(with = "Option<Value>")]
    pub duration: Option<Span>,
    pub values: Option<Value>,
    pub internal: Option<bool>,
},
    "Add a transition from one state to another (`from` may be `*`, any state; `to` may equal `from`, a re-entry that restarts the state's decisions). A playhead takes it when its `from` state's decision picks it (see `machine state edit`), when `machine fire` or the inspector's fire button fires it, or the instant its `condition` turns true: the condition is read for each playhead resting in `from` as it arrives and at every instant the machine settles after — a write to a variable it reads, a playhead's landing, a decision's due — and fires on the turn from false to true, so one already true on arrival waits for the next turn. Several conditions turning true at one instant take the first in authored order; a condition goes before a decision due at the same instant. `sm('A').residents >= 2` fires every resident as a second playhead arrives, `… and me.name == sm('A').playheads[0]` the longest resident alone, `… [-1]` the newest; `sm('A').residents == 1 and sm('A').departures > 0` fires the one left behind as the other leaves. `duration` is seconds (1 is the default; 0 is instant): each attribute the entering state sets eases over it by the attribute's own `curve` (see `machine attribute add`), from what the playhead holds now so a redirection is continuous, arrays of one shape elementwise, anything else switching on arrival; an attribute the entering state shapes with an envelope, or one the leaving state's envelope has at rest, moves by that envelope instead (see `machine state add`). An expression is the one Python a param's expression is, over `vars.<group>.<element>`, `nd('<node>')` (its output, `.out.<slot>` or `.params.<group>.<param>`, read as a param reads it; a frame it emits settles the machine), `t` (patch seconds), `np`, `math` and `lfo()`, `nse()` and `qtz()`; a machine's also reads `me` — the playhead it is read for: `me.name`, `me.state`, `me.arrived` and `me.<attribute>` — and `sm('<name>')`: a state's `.residents` (how many playheads rest there), `.playheads` (their names, longest resident first), `.arrivals` and `.departures` (how many arrived there and left it at this instant), or another playhead's record, as `me` is. `edge` is when the condition takes the transition: `rising` (the default), on its turn to true; `falling`, on its turn to false; `change`, on either turn; `level`, at every instant the machine settles while it is true, the arrival included. A condition that cannot be read takes nothing. `duration` is also a range `{min, max}` of seconds, drawn from the machine's seed each time the transition is taken. `values` is `{attribute: literal}`: what a playhead taking the transition is set to as it leaves, after its state's `exit_values`; each attribute the entering state sets then eases from there. `internal` (false by default) makes a transition from a state to itself set its `values` and nothing else: no exit, no entry, and the state's beat and conditions go on; it takes no time",
    "{id} — the transition's id, `t1`, `t2`, …, which every later op addresses it by");

op!(TransitionEdit, "machine transition edit", 2, TransitionEditArgs {
    pub machine: String,
    pub id: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub condition: Option<String>,
    #[schemars(with = "Option<String>")]
    pub edge: Option<Edge>,
    #[schemars(with = "Option<Value>")]
    pub duration: Option<Span>,
    pub values: Option<Value>,
    pub internal: Option<bool>,
},
    "Change a transition: any of the fields `machine transition add` takes, the rest kept; an empty `condition` leaves it to its state's decision and the fire button. A `values` key set to `null` clears that attribute from the transition.",
    "{id}");

op!(TransitionRemove, "machine transition remove", 2, TransitionRemoveArgs {
    pub machine: String,
    pub id: String,
},
    "Delete a transition.",
    "{removed: true}");

op!(PlayheadAdd, "machine playhead add", 2, PlayheadAddArgs {
    pub machine: String,
    pub name: Option<String>,
    pub color: Option<String>,
    pub start: Option<String>,
},
    "Add a playhead, starting in state `start`; left out, in the machine's first state, and in none while the machine has no state: the first state made is then its start. Its name is its own in its machine, and names its entries in the machine's variable group: `vars.<machine>.<name>_<attribute>`, or `sm('<machine>').<name>_<attribute>` for every attribute, and the machine's own `vars.<machine>.<name>_state` (the state it is in, or is moving to), `<name>_progress` (0..1 along the transition, 1 at rest) and `<name>_trigger` (an event each time its state plays, for the source of a pulse param); the state a flight left, the transition it takes and the second it arrived ride those frames as metadata, for the canvas, not as variables. The group is the machine's: locked whole and written by the machine alone; a playhead's entries go with it. Without a name, use the first free playhead0/playhead1/... name. `color` is what the canvas draws it as.",
    "{id, name} — the playhead as stored");

op!(PlayheadEdit, "machine playhead edit", 2, PlayheadEditArgs {
    pub machine: String,
    pub name: String,
    pub to: Option<String>,
    pub color: Option<String>,
    pub start: Option<String>,
},
    "Change a playhead's name, colour and/or start state. `to` renames it: its variables move with the values they hold, every expression that reads them is rewritten, and its run goes on as it was. The start is where a reset and a load put it.",
    "{name}");

op!(PlayheadRemove, "machine playhead remove", 2, PlayheadRemoveArgs {
    pub machine: String,
    pub name: String,
},
    "Delete a playhead and its variables.",
    "{removed: true, name}");

op!(Fire, "machine fire", 1, FireArgs {
    pub machine: String,
    pub playhead: String,
    pub transition: String,
},
    "Take a transition for a playhead, as a tap on it does: the transition must leave the state the playhead is in, or is moving to — a manual fire is the one thing that redirects a playhead in flight. Not undoable, and no change to the patch.",
    "{ok: true}");

op!(Jump, "machine jump", 1, JumpArgs {
    pub machine: String,
    pub playhead: String,
    pub state: String,
},
    "Put a playhead in a state now: instant, no easing. Not undoable, and no change to the patch.",
    "{ok: true}");

op!(Reset, "machine reset", 1, ResetArgs {
    pub machine: Option<String>,
},
    "Put every playhead of a machine — or of every machine, when none is named — back in its start state, as a load does. Not undoable, and no change to the patch.",
    "{ok: true}");

impl ReadOp for List {
    fn run(tx: &mut Txn, _: NoArgs) -> Result<Value, String> {
        Ok(json!({ "machines": tx.g.machines() }))
    }
}

/// `v` as an attribute's or a variable's value: a number, a list, a bool or a string.
pub(super) fn literal(v: Value) -> Result<Data, String> {
    serde_json::from_value(v.clone()).map_err(|e| format!("`{v}` is not a number, a list, a bool or a string: {e}"))
}

/// The machine `given` names, with its id.
fn machine_of(g: &Graph, given: &str) -> Result<(String, Machine), String> {
    let id = id_of("machine", g.machines(), given).map_err(|why| format!("{why} — `machine add` creates one"))?;
    Ok((id.clone(), g.machines()[&id].clone()))
}

/// The id of the `kind` that `given` names in `map`.
pub(super) fn id_of<V: Named>(kind: &str, map: &IndexMap<String, V>, given: &str) -> Result<String, String> {
    machine::find(map, given).map(str::to_string).ok_or_else(|| format!("no {kind} `{given}`"))
}

/// Replace the machine `id` whole with `next`, as one undo step; a weight on a transition that
/// no longer leaves its state goes with it. The graph follows every name that moved.
/// A new machine: no state, and one playhead, which has no start until the first state is made.
/// Its name is its variable group: without one, the first machine0/machine1/... no group has.
pub(super) fn fresh(g: &mut Graph, name: Option<String>) -> Machine {
    let name = name.unwrap_or_else(|| goofi_core::fresh_name("machine", 0, |n| g.group_taken(n)));
    let playhead = Playhead { name: "playhead0".into(), color: String::new(), start: String::new() };
    Machine { name, playheads: [(g.mint_id("p"), playhead)].into(), ..Machine::default() }
}

fn set(tx: &mut Txn, id: &str, mut next: Machine) -> Result<(), String> {
    next.prune();
    tx.key(format!("machine {id}"));
    for touched in tx.g.set_machine(id, Some(next))? {
        tx.echo(touched);
    }
    Ok(())
}

/// The name an op answered with: what its history label spells, whatever the caller named it by.
fn named(o: &Value) -> &str {
    o["name"].as_str().unwrap_or_default()
}

/// An edit's history label, by the name the op answered: a rename where it gave one.
fn edited(kind: &str, to: &Option<String>, o: &Value) -> String {
    format!("{} {kind} {}", if to.is_some() { "Rename" } else { "Edit" }, named(o))
}

/// Per attribute id an op names, what it sets or, for a `null`, clears.
type Edits<T> = Vec<(String, Option<T>)>;

/// The envelopes an op names, each four numbers; a `null` clears, as `values_of` answers one.
fn envelopes_of(m: &Machine, values: Option<Value>) -> Result<Edits<[f64; 4]>, String> {
    let Some(values) = values else { return Ok(Vec::new()) };
    let map = values.as_object().ok_or(ENVELOPES)?;
    map.iter()
        .map(|(attr, v)| {
            let id = id_of("attribute", &m.attributes, attr)?;
            match v {
                Value::Null => Ok((id, None)),
                v => serde_json::from_value::<[f64; 4]>(v.clone()).map(|e| (id, Some(e))).map_err(|_| format!("attribute `{attr}`: {ENVELOPES}")),
            }
        })
        .collect()
}

/// Give `state` the expressions an op names, each for a value it sets; an empty text takes one away.
fn express(attributes: &IndexMap<String, Attribute>, state: &mut State, expressions: Option<std::collections::BTreeMap<String, String>>) -> Result<(), String> {
    for (attr, text) in expressions.into_iter().flatten() {
        let id = id_of("attribute", attributes, &attr)?;
        if text.is_empty() {
            state.value_expressions.shift_remove(&id);
        } else if state.values.contains_key(&id) {
            state.value_expressions.insert(id, text);
        } else {
            return Err(format!("state `{}` does not set `{attr}`: give its value with the expression", state.name));
        }
    }
    Ok(())
}

/// An attribute no state sets any more leaves the machine, and every playhead with it.
fn drop_unset(m: &mut Machine, attrs: impl IntoIterator<Item = String>) {
    for attr in attrs {
        if !m.states.values().any(|s| s.values.contains_key(&attr)) {
            m.attributes.shift_remove(&attr);
        }
    }
}

/// A kind must hold every value it will be handed.
fn fits(kind: &AttributeKind, value: &Data) -> Result<(), String> {
    if kind.fits(value) { Ok(()) } else { Err(kind.mismatch(value)) }
}

/// The attribute values an op names, each checked against the attribute and its widget. A `null`
/// is answered as `None`: the caller decides whether that clears or is refused.
fn values_of(m: &Machine, values: Option<Value>) -> Result<Edits<Data>, String> {
    let Some(values) = values else { return Ok(Vec::new()) };
    let map = values.as_object().ok_or(VALUES)?;
    let mut out = Vec::with_capacity(map.len());
    for (attr, v) in map {
        let id = id_of("attribute", &m.attributes, attr)?;
        if v.is_null() {
            out.push((id, None));
            continue;
        }
        let value = literal(v.clone())?;
        fits(&m.attributes[&id].kind, &value).map_err(|why| format!("attribute `{attr}`: {why}"))?;
        out.push((id, Some(value)));
    }
    Ok(out)
}

fn parse_curve(v: Value) -> Result<Curve, String> {
    let curve: Curve = serde_json::from_value(v.clone()).map_err(|_| format!("`curve` is one of step/linear/easing or `{{custom: [[x, y, in_dx, in_dy, out_dx, out_dy], …]}}`, not `{v}`"))?;
    if curve == Curve::Smooth {
        return Err("`smooth` is a keyframe's curve, bent by the keyframes beside it: an attribute travels by step, linear, easing or a custom curve".to_string());
    }
    curve.check()?;
    Ok(curve)
}

impl WriteOp for Add {
    const LABEL: &str = "Add machine {=name}";
    fn run(tx: &mut Txn, a: AddArgs) -> Result<Value, String> {
        let id = tx.g.mint_id("m");
        let born = fresh(&mut tx.g, a.name);
        let name = born.name.clone();
        set(tx, &id, born)?;
        Ok(json!({ "id": id, "name": name }))
    }
}

impl WriteOp for Remove {
    const LABEL: &str = "Remove machine {=name}";
    fn run(tx: &mut Txn, a: RemoveArgs) -> Result<Value, String> {
        let (id, m) = machine_of(&tx.g, &a.machine)?;
        tx.g.set_machine(&id, None)?;
        // A panel over the removed machine shows the next one the patch has.
        if let Some(next) = tx.g.machines().keys().next().cloned() {
            let writes = tx.g.arrangement().retarget("machine", "machine", &id, &next);
            if !writes.is_empty() {
                tx.g.arrangement_mut().set_contents(&writes);
            }
        }
        Ok(json!({ "removed": true, "name": m.name }))
    }
}

impl WriteOp for Edit {
    fn run(tx: &mut Txn, a: EditArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        m.name = a.to.unwrap_or(m.name);
        m.seed = a.seed.or(m.seed);
        let out = json!({ "seed": m.seed, "name": m.name });
        set(tx, &id, m)?;
        Ok(out)
    }

    fn label(a: &EditArgs, o: &Value) -> String {
        edited("machine", &a.to, o)
    }
}

impl WriteOp for AttributeAdd {
    const LABEL: &str = "Add attribute {name}";
    fn run(tx: &mut Txn, a: AttributeAddArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let value = literal(a.value.0)?;
        let kind = a.kind.unwrap_or_else(|| AttributeKind::of(&value));
        fits(&kind, &value)?;
        let curve = a.curve.map(parse_curve).transpose()?.unwrap_or_default();
        let attr = tx.g.mint_id("a");
        m.attributes.insert(attr.clone(), Attribute { name: a.name.clone(), default: value.clone(), kind, curve });
        set(tx, &id, m)?;
        Ok(json!({ "id": attr, "name": a.name, "value": value }))
    }
}

impl WriteOp for AttributeEdit {
    fn run(tx: &mut Txn, a: AttributeEditArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let aid = id_of("attribute", &m.attributes, &a.name)?;
        if a.to.is_none() && a.value.is_none() && a.kind.is_none() && a.curve.is_none() {
            return Err("nothing to change — give a name, a value, a kind or a curve".into());
        }
        let attr = &mut m.attributes[&aid];
        attr.name = a.to.unwrap_or(std::mem::take(&mut attr.name));
        if let Some(v) = a.value {
            attr.default = literal(v.0)?;
        }
        if let Some(c) = a.curve {
            attr.curve = parse_curve(c)?;
        }
        let rekind = a.kind.is_some();
        if let Some(k) = a.kind {
            attr.kind = k;
        }
        fits(&attr.kind, &attr.default)?;
        let (kind, default) = (attr.kind.clone(), attr.default.clone());
        if rekind {
            for s in m.states.values_mut() {
                if let Some(v) = s.values.get_mut(&aid) {
                    *v = kind.read(v, &default);
                }
                if !matches!(kind, AttributeKind::Num { .. }) {
                    s.envelopes.shift_remove(&aid);
                }
                if let Some(v) = s.exit_values.get_mut(&aid) {
                    *v = kind.read(v, &default);
                }
            }
            for v in m.transitions.values_mut().filter_map(|t| t.values.get_mut(&aid)) {
                *v = kind.read(v, &default);
            }
        }
        let out = json!({ "name": m.attributes[&aid].name });
        set(tx, &id, m)?;
        Ok(out)
    }

    fn label(a: &AttributeEditArgs, o: &Value) -> String {
        edited("attribute", &a.to, o)
    }
}

impl WriteOp for AttributeRemove {
    const LABEL: &str = "Remove attribute {=name}";
    fn run(tx: &mut Txn, a: AttributeRemoveArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let aid = id_of("attribute", &m.attributes, &a.name)?;
        let gone = m.attributes.shift_remove(&aid).expect("resolved");
        for s in m.states.values_mut() {
            s.values.shift_remove(&aid);
            s.envelopes.shift_remove(&aid);
        }
        set(tx, &id, m)?;
        Ok(json!({ "removed": true, "name": gone.name }))
    }
}

impl WriteOp for StateAdd {
    const LABEL: &str = "Add state {=name}";
    fn run(tx: &mut Txn, a: StateAddArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let name = a.name.unwrap_or_else(|| goofi_core::fresh_name("state", 0, |n| m.states.values().any(|s| s.name == n)));
        let values = values_of(&m, a.values)?.into_iter().filter_map(|(k, v)| Some((k, v?))).collect();
        let envelopes = envelopes_of(&m, a.envelopes)?.into_iter().filter_map(|(k, e)| Some((k, e?))).collect();
        let exit_values = values_of(&m, a.exit_values)?.into_iter().filter_map(|(k, v)| Some((k, v?))).collect();
        let mut made = State { name: name.clone(), pos: [0.0; 2], values, envelopes, exit_values, ..State::default() };
        express(&m.attributes, &mut made, a.value_expressions)?;
        made.pos = a.pos.unwrap_or_else(|| goofi_graph::canvas::place_state(&m));
        let state = tx.g.mint_id("s");
        m.states.insert(state.clone(), made);
        // The first state made is where a playhead with no start starts.
        for p in m.playheads.values_mut().filter(|p| p.start.is_empty()) {
            p.start = state.clone();
        }
        set(tx, &id, m)?;
        Ok(json!({ "id": state, "name": name }))
    }
}

impl StateEditArgs {
    /// Whether the edit names anything beside the state's name, place and values.
    fn decides(&self) -> bool {
        self.envelopes.is_some()
            || self.exit_values.is_some()
            || self.value_expressions.is_some()
            || self.interval.is_some()
            || self.interval_expression.is_some()
            || self.mode.is_some()
            || self.noop.is_some()
            || self.weights.is_some()
            || self.expression.is_some()
            || self.order.is_some()
    }
}

impl WriteOp for StateEdit {
    fn run(tx: &mut Txn, a: StateEditArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let sid = id_of("state", &m.states, &a.name)?;
        if a.to.is_none() && a.pos.is_none() && a.values.is_none() && !a.decides() {
            return Err("nothing to change — give a name, a pos, values, value_expressions, envelopes, exit_values, interval, interval_expression, mode, noop, weights, expression or order".into());
        }
        let values = values_of(&m, a.values)?;
        let envelopes = envelopes_of(&m, a.envelopes)?;
        let exit_values = values_of(&m, a.exit_values)?;
        let attributes = m.attributes.clone();
        if let Some(t) = a.weights.iter().flat_map(|w| w.keys()).find(|t| !m.outgoing(&sid).any(|o| o == *t)) {
            return Err(format!("state `{}` weighs `{t}`, which is no transition out of it", m.states[&sid].name));
        }
        if let Some(t) = a.order.iter().flatten().find(|t| !m.outgoing(&sid).any(|o| o == *t)) {
            return Err(format!("state `{}` orders `{t}`, which is no transition out of it", m.states[&sid].name));
        }
        let s = &mut m.states[&sid];
        s.name = a.to.unwrap_or(std::mem::take(&mut s.name));
        if let Some(pos) = a.pos {
            s.pos = pos;
        }
        s.interval = a.interval.unwrap_or(s.interval);
        s.interval_expression = a.interval_expression.unwrap_or(std::mem::take(&mut s.interval_expression));
        s.mode = a.mode.unwrap_or(s.mode);
        s.noop = a.noop.unwrap_or(s.noop);
        if let Some(w) = a.weights {
            s.weights = w.into_iter().collect();
        }
        s.expression = a.expression.unwrap_or(std::mem::take(&mut s.expression));
        s.order = a.order.unwrap_or(std::mem::take(&mut s.order));
        for (attr, v) in exit_values {
            match v {
                Some(v) => s.exit_values.insert(attr, v),
                None => s.exit_values.shift_remove(&attr),
            };
        }
        let mut cleared = Vec::new();
        for (attr, v) in values {
            match v {
                Some(v) => {
                    s.values.insert(attr, v);
                }
                None => {
                    s.values.shift_remove(&attr);
                    s.envelopes.shift_remove(&attr);
                    s.value_expressions.shift_remove(&attr);
                    cleared.push(attr);
                }
            }
        }
        express(&attributes, s, a.value_expressions)?;
        for (attr, e) in envelopes {
            match e {
                Some(e) => {
                    s.envelopes.insert(attr, e);
                }
                None => {
                    s.envelopes.shift_remove(&attr);
                }
            }
        }
        drop_unset(&mut m, cleared);
        let out = json!({ "name": m.states[&sid].name });
        set(tx, &id, m)?;
        Ok(out)
    }

    fn label(a: &StateEditArgs, o: &Value) -> String {
        match (&a.pos, &a.values) {
            (Some(_), None) if a.to.is_none() && !a.decides() => format!("Move state {}", named(o)),
            _ => edited("state", &a.to, o),
        }
    }
}

impl WriteOp for Arrange {
    const LABEL: &str = "Arrange";
    fn run(tx: &mut Txn, a: ArrangeArgs) -> Result<Value, String> {
        let (id, m) = machine_of(&tx.g, &a.machine)?;
        let next = goofi_graph::canvas::arrange_machine(&m);
        let moved = next.states.iter().filter(|(k, s)| m.states.get(*k).map(|o| o.pos) != Some(s.pos)).count();
        if moved > 0 {
            set(tx, &id, next)?;
        }
        Ok(json!({ "moved": moved }))
    }
}

impl WriteOp for StateRemove {
    const LABEL: &str = "Remove state {=name}";
    fn run(tx: &mut Txn, a: StateRemoveArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let sid = id_of("state", &m.states, &a.name)?;
        let heir = m.heir(&sid).cloned().unwrap_or_default();
        for p in m.playheads.values_mut().filter(|p| p.start == sid) {
            p.start = heir.clone();
        }
        let gone = m.states.shift_remove(&sid).expect("resolved");
        m.transitions.retain(|_, t| t.from != sid && t.to != sid);
        drop_unset(&mut m, gone.values.into_keys());
        set(tx, &id, m)?;
        Ok(json!({ "removed": true, "name": gone.name }))
    }
}

/// The state a transition's end names: `*`, any state, where `any` allows it.
fn end_of(m: &Machine, given: &str, any: bool) -> Result<String, String> {
    if any && given == "*" { Ok(given.to_string()) } else { id_of("state", &m.states, given) }
}

impl WriteOp for TransitionAdd {
    const LABEL: &str = "Add transition {=id}";
    fn run(tx: &mut Txn, a: TransitionAddArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let transition = goofi_core::fresh_name("t", 1, |n| m.transitions.contains_key(n));
        let internal = a.internal.unwrap_or(false);
        let t = Transition {
            from: end_of(&m, &a.from, true)?,
            to: end_of(&m, &a.to, false)?,
            condition: a.condition.unwrap_or_default(),
            edge: a.edge.unwrap_or_default(),
            // An internal transition takes no time, so it is born with none.
            duration: a.duration.unwrap_or(Span::Fixed(if internal { 0.0 } else { 1.0 })),
            values: values_of(&m, a.values)?.into_iter().filter_map(|(k, v)| Some((k, v?))).collect(),
            internal,
        };
        m.transitions.insert(transition.clone(), t);
        set(tx, &id, m)?;
        Ok(json!({ "id": transition }))
    }
}

impl WriteOp for TransitionEdit {
    const LABEL: &str = "Edit transition {id}";
    fn run(tx: &mut Txn, a: TransitionEditArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let from = a.from.map(|s| end_of(&m, &s, true)).transpose()?;
        let to = a.to.map(|s| end_of(&m, &s, false)).transpose()?;
        let values = values_of(&m, a.values)?;
        let t = m.transitions.get_mut(&a.id).ok_or_else(|| format!("no transition `{}`", a.id))?;
        if let Some(from) = from {
            t.from = from;
        }
        if let Some(to) = to {
            t.to = to;
        }
        if let Some(condition) = a.condition {
            t.condition = condition;
        }
        if let Some(duration) = a.duration {
            t.duration = duration;
        }
        t.edge = a.edge.unwrap_or(t.edge);
        t.internal = a.internal.unwrap_or(t.internal);
        for (attr, v) in values {
            match v {
                Some(v) => t.values.insert(attr, v),
                None => t.values.shift_remove(&attr),
            };
        }
        set(tx, &id, m)?;
        Ok(json!({ "id": a.id }))
    }
}

impl WriteOp for TransitionRemove {
    const LABEL: &str = "Remove transition {id}";
    fn run(tx: &mut Txn, a: TransitionRemoveArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        m.transitions.shift_remove(&a.id).ok_or_else(|| format!("no transition `{}`", a.id))?;
        set(tx, &id, m)?;
        Ok(json!({ "removed": true }))
    }
}

impl WriteOp for PlayheadAdd {
    const LABEL: &str = "Add playhead {=name}";
    fn run(tx: &mut Txn, a: PlayheadAddArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let name = a.name.unwrap_or_else(|| goofi_core::fresh_name("playhead", 0, |n| m.playheads.values().any(|p| p.name == n) || m.states.values().any(|s| s.name == n)));
        let start = match a.start {
            Some(s) => id_of("state", &m.states, &s)?,
            None => m.states.keys().next().cloned().unwrap_or_default(),
        };
        let playhead = tx.g.mint_id("p");
        m.playheads.insert(playhead.clone(), Playhead { name: name.clone(), color: a.color.unwrap_or_default(), start });
        set(tx, &id, m)?;
        Ok(json!({ "id": playhead, "name": name }))
    }
}

impl WriteOp for PlayheadEdit {
    fn run(tx: &mut Txn, a: PlayheadEditArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let pid = id_of("playhead", &m.playheads, &a.name)?;
        if a.to.is_none() && a.color.is_none() && a.start.is_none() {
            return Err("nothing to change — give a name, a color or a start".into());
        }
        let start = a.start.map(|s| id_of("state", &m.states, &s)).transpose()?;
        let p = &mut m.playheads[&pid];
        p.name = a.to.unwrap_or(std::mem::take(&mut p.name));
        if let Some(color) = a.color {
            p.color = color;
        }
        if let Some(start) = start {
            p.start = start;
        }
        let out = json!({ "name": m.playheads[&pid].name });
        set(tx, &id, m)?;
        Ok(out)
    }

    fn label(a: &PlayheadEditArgs, o: &Value) -> String {
        edited("playhead", &a.to, o)
    }
}

impl WriteOp for PlayheadRemove {
    const LABEL: &str = "Remove playhead {=name}";
    fn run(tx: &mut Txn, a: PlayheadRemoveArgs) -> Result<Value, String> {
        let (id, mut m) = machine_of(&tx.g, &a.machine)?;
        let pid = id_of("playhead", &m.playheads, &a.name)?;
        let gone = m.playheads.shift_remove(&pid).expect("resolved");
        set(tx, &id, m)?;
        Ok(json!({ "removed": true, "name": gone.name }))
    }
}

/// The ids of the machine and the playhead an effect addresses, and the patch second it is
/// stamped with, read off the settled model before the thread is told.
fn addressed(state: &AppState, machine: &str, playhead: &str) -> Result<(String, Machine, String, f64), String> {
    let g = state.graph.lock();
    let (id, m) = machine_of(&g, machine)?;
    let pid = id_of("playhead", &m.playheads, playhead)?;
    Ok((id, m, pid, g.time().position()))
}

impl EffectOp for Fire {
    fn run(state: &AppState, a: FireArgs, _: &Caller) -> Result<Value, String> {
        let (machine, m, playhead, at) = addressed(state, &a.machine, &a.playhead)?;
        if !m.transitions.contains_key(&a.transition) {
            return Err(format!("no transition `{}`", a.transition));
        }
        state.machines.send(Msg::Fire { at, machine, playhead, transition: a.transition });
        Ok(json!({ "ok": true }))
    }
}

impl EffectOp for Jump {
    fn run(state: &AppState, a: JumpArgs, _: &Caller) -> Result<Value, String> {
        let (machine, m, playhead, at) = addressed(state, &a.machine, &a.playhead)?;
        let target = id_of("state", &m.states, &a.state)?;
        state.machines.send(Msg::Jump { at, machine, playhead, state: target });
        Ok(json!({ "ok": true }))
    }
}

impl EffectOp for Reset {
    fn run(state: &AppState, a: ResetArgs, _: &Caller) -> Result<Value, String> {
        let (machine, at) = {
            let g = state.graph.lock();
            (a.machine.map(|m| machine_of(&g, &m).map(|(id, _)| id)).transpose()?, g.time().position())
        };
        state.machines.send(Msg::Reset { at, machine });
        Ok(json!({ "ok": true }))
    }
}
