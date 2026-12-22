//! State machines: the model the document carries, and the stepping that moves each playhead
//! through it and answers what its variables hold now.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use goofi_core::control;
use goofi_core::ease::Curve;
use goofi_core::variables::{is_valid_identifier, Control, ControlKind};
use goofi_core::{Data, Face, Meta, MetaValue, Param, Value};
use goofi_core::node::{EvalCtx, ExprEvaluator, ExprState, Field, Local};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::expr_rewrite::{self, Target, VarRef};
use crate::timeline::{Lanes, Recording, Take, Timeline, Track, RECORDING, TAKE};

/// What a machine's group holds for a playhead beside its attributes: where it is, how far
/// along its transition, and its trigger: an event each time its state plays, which reads as
/// that state's name. Its origin and arrival ride the first two frames as metadata, for the canvas.
pub const OWN: [&str; 3] = ["state", "progress", "trigger"];
/// The metadata keys on a playhead's `state` and `progress` frames: the id of the state its
/// flight left and the id of the transition it takes (both empty at rest), and the patch second
/// it arrived where it rests or is heading.
pub const META_PREV: &str = "prev";
pub const META_TRANSITION: &str = "transition";
pub const META_ARRIVED: &str = "arrived";

/// What `sm('name')` answers an expression for a state: how many playheads rest in it, their names
/// from the longest resident to the newest, and how many arrived in it and left it at this instant.
pub const STATE_FIELDS: [&str; 4] = ["residents", "playheads", "arrivals", "departures"];

/// What `me` answers an expression before the attributes: the playhead's name, the state it rests
/// in, and when it arrived there.
pub const ME_FIELDS: [&str; 3] = ["name", "state", "arrived"];

/// How many instant transitions the playheads take at one instant before the chain is an error.
const HOPS: usize = 64;

/// The shortest time a machine counts, a microsecond: a shorter step would not move the position.
const STEP: f64 = 1e-6;

/// Whether `seconds` is a time a machine counts: none at all, or a finite one of at least a step.
fn counts(seconds: f64) -> bool {
    seconds == 0.0 || (seconds.is_finite() && seconds >= STEP)
}

/// What a name has to be, said once.
pub const NAME_RULE: &str = "a letter or underscore then letters, digits or underscores, and not a Python keyword";

/// A record keyed by an id the manager minted, its name an attribute that a rename alone moves.
pub trait Named {
    fn name(&self) -> &str;
}

/// The id of the record `given` names in `map`: an id as it is, or the record so named. An id
/// holds a hyphen, so it is never a legal name.
pub fn find<'a, V: Named>(map: &'a IndexMap<String, V>, given: &str) -> Option<&'a str> {
    map.get_key_value(given).or_else(|| map.iter().find(|(_, v)| v.name() == given)).map(|(id, _)| id.as_str())
}

/// Whether every record given has an id that is no name, and a legal name of its own.
pub(crate) fn names<'a, V: Named + 'a>(kind: &str, records: impl IntoIterator<Item = (&'a String, &'a V)>) -> Result<(), String> {
    let mut seen = HashSet::new();
    for (id, v) in records {
        if is_valid_identifier(id) {
            return Err(format!("`{id}` is a name, not the id of a {kind}"));
        }
        if !is_valid_identifier(v.name()) {
            return Err(format!("invalid {kind} name `{}`: {NAME_RULE}", v.name()));
        }
        if !seen.insert(v.name()) {
            return Err(format!("{kind} `{}` already exists", v.name()));
        }
    }
    Ok(())
}

/// What an owned group holds, each entry under the key a rename is read off: the element's own
/// name where the owner names it, the id of the record where a person does.
pub type Keyed = Vec<(String, (String, Data, Option<Control>))>;

/// The name of the record `id` keys in `map`; the id where it keys none.
pub fn name_of<'a, V: Named>(map: &'a IndexMap<String, V>, id: &'a str) -> &'a str {
    map.get(id).map_or(id, |v| v.name())
}

fn one() -> Span {
    Span::Fixed(1.0)
}

/// Seconds as authored: one count, or a range the machine's seed draws in, once each time the
/// span is armed. Equal bounds are a count and take no draw.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum Span {
    Fixed(f64),
    Range { min: f64, max: f64 },
}

impl Default for Span {
    fn default() -> Self {
        Span::Fixed(0.0)
    }
}

impl Span {
    /// Whether every count it gives is a time a machine counts; `never` allows an interval's -1.
    fn counts(self, never: bool) -> bool {
        match self {
            Span::Fixed(v) => counts(v) || (never && v == -1.0),
            Span::Range { min, max } => counts(min) && counts(max) && min <= max,
        }
    }

    /// The seconds this time: the count, or a draw in the range, at least a step where above 0.
    fn sample(self, rng: &mut u64) -> f64 {
        match self {
            Span::Fixed(v) => v,
            Span::Range { min, max } if min == max => min,
            Span::Range { min, max } => match min + draw(rng) * (max - min) {
                v if v > 0.0 => v.max(STEP),
                v => v,
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(optional_fields)]
pub struct Machine {
    pub name: String,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(optional = nullable)]
    pub attributes: IndexMap<String, Attribute>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(optional = nullable)]
    pub states: IndexMap<String, State>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(optional = nullable)]
    pub transitions: IndexMap<String, Transition>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(optional = nullable)]
    pub playheads: IndexMap<String, Playhead>,
    /// What the random draws start from; absent is 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// What an attribute is, as a node's param is: a number — one, a vector, a colour or an envelope —
/// a bool, or a text, maybe one of some options. The inspector draws it with that param's widget.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AttributeKind {
    Num {
        vmin: f64,
        vmax: f64,
        #[serde(default)]
        int: bool,
        #[serde(default)]
        face: Face,
    },
    Bool,
    #[serde(rename = "string")]
    Str {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        options: Option<Vec<String>>,
    },
}

impl AttributeKind {
    /// The kind a bare default implies: a number in 0..1, or a text.
    pub fn of(value: &Data) -> Self {
        match value.value() {
            Value::Str(_) => AttributeKind::Str { options: None },
            _ => AttributeKind::Num { vmin: 0.0, vmax: 1.0, int: false, face: Face::Plain },
        }
    }

    /// Whether `value` is one this kind holds: numbers in one dimension (four for a colour or an
    /// envelope), a bool as one number, a text (one of the options, where there are some).
    pub fn fits(&self, value: &Data) -> bool {
        match (self, value.value()) {
            (AttributeKind::Num { face, .. }, Value::Array(a)) => face.dims().is_none_or(|d| a.shape() == [d]) && a.shape().len() == 1,
            (AttributeKind::Bool, Value::Array(a)) => a.shape() == [1],
            (AttributeKind::Str { options: Some(o) }, Value::Str(s)) => o.iter().any(|x| x.as_str() == s.as_ref()),
            (AttributeKind::Str { .. }, Value::Str(_)) => true,
            _ => false,
        }
    }

    /// `value` read into this kind as a param reads a frame ([`control::read`]), as many numbers
    /// as `default` holds; a value the kind still cannot hold is `default`.
    pub fn read(&self, value: &Data, default: &Data) -> Data {
        let target = match self {
            AttributeKind::Num { vmin, vmax, int, face } => {
                let dims = control::numbers(default).count().max(1);
                Param::Num { value: vec![0.0; dims], vmin: *vmin, vmax: *vmax, int: *int, options: Vec::new(), face: *face }
            }
            AttributeKind::Bool => Param::Bool { value: false },
            AttributeKind::Str { options } => Param::Str { value: String::new(), options: options.clone(), refresh: false },
        };
        control::data_of(&control::read(value, &target)).filter(|d| self.fits(d)).unwrap_or_else(|| default.clone())
    }

    pub fn mismatch(&self, value: &Data) -> String {
        let kind = match self {
            AttributeKind::Num { face: Face::Plain, .. } => "num",
            AttributeKind::Num { face, .. } => face.as_str(),
            AttributeKind::Bool => "bool",
            AttributeKind::Str { options: Some(_) } => "string of the options",
            AttributeKind::Str { .. } => "string",
        };
        format!("a `{kind}` attribute cannot hold {}", control::form(value))
    }

    /// The control-panel widget a playhead's variable of this kind wears, by the default's shape.
    pub fn control(&self, default: &Data) -> Control {
        let dims = match default.value() {
            Value::Array(a) => a.shape().first().copied().unwrap_or(1),
            _ => 1,
        };
        let (kind, range, options) = match self {
            AttributeKind::Num { face: Face::Color, .. } => (ControlKind::Color, None, Vec::new()),
            AttributeKind::Num { face: Face::Envelope, vmin, vmax, .. } => (ControlKind::Envelope, Some((*vmin, *vmax, 0.01)), Vec::new()),
            AttributeKind::Num { vmin, vmax, int, .. } => {
                let range = Some((*vmin, *vmax, if *int { 1.0 } else { 0.01 }));
                (if dims > 1 { ControlKind::Vector } else { ControlKind::Knob }, range, Vec::new())
            }
            AttributeKind::Bool => (ControlKind::Toggle, None, Vec::new()),
            AttributeKind::Str { options: Some(o) } => (ControlKind::Dropdown, None, o.clone()),
            AttributeKind::Str { options: None } => (ControlKind::Text, None, Vec::new()),
        };
        let (w, h) = kind.born_box();
        Control {
            kind,
            min: range.map(|r| r.0),
            max: range.map(|r| r.1),
            step: range.map(|r| r.2),
            options,
            resolution: None,
            x: 0.0,
            y: 0.0,
            w,
            h,
        }
    }
}

/// An attribute: what it is, the default every state starts from, and the curve it eases by on
/// a transition — the attribute's own, so one melody line glides and another steps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Attribute {
    pub name: String,
    #[ts(type = "Literal")]
    pub default: Data,
    pub kind: AttributeKind,
    #[serde(default)]
    pub curve: Curve,
}

/// A state: where its card sits, the attributes it sets, by id (one left out is kept on entry), and
/// the envelopes that play on them, and how a playhead resting in it picks a transition out, once per `interval`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct State {
    pub name: String,
    #[serde(default)]
    pub pos: [f64; 2],
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(type = "Record<string, Literal>")]
    pub values: IndexMap<String, Data>,
    /// Per attribute set here, the ADSR that scales its value from a playhead's arrival: attack, decay
    /// and release in seconds, sustain in 0..1; a release of -1 holds the sustain.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(type = "Record<string, [number, number, number, number]>")]
    pub envelopes: IndexMap<String, [f64; 4]>,
    /// What a playhead leaving the state takes with it, by attribute id: set as it leaves, before
    /// the transition's own values and the flight.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(type = "Record<string, Literal>")]
    pub exit_values: IndexMap<String, Data>,
    /// Per attribute id in `values`, the expression that is its source in the value's place: read
    /// as a playhead lands, and again when what it reads moves. Unreadable, the value stands.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(type = "Record<string, string>")]
    pub value_expressions: IndexMap<String, String>,
    /// Seconds between decisions, from arrival; 0 decides once, on arrival; -1 never. With no
    /// transition out, each interval lands the values again and plays the envelopes.
    #[serde(default = "one")]
    pub interval: Span,
    /// Python over the machine's scope to the seconds instead, read for the playhead each time a
    /// beat is armed: on arrival and at each beat; a negative value is none. Empty, `interval` holds.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub interval_expression: String,
    #[serde(default)]
    pub mode: Decision,
    /// The weight of a decision that waits one more interval, in `random`.
    #[serde(default)]
    pub noop: f64,
    /// Per transition out, by id, its weight in `random`; one left out weighs 1, so a new state
    /// draws evenly.
    #[serde(default)]
    pub weights: IndexMap<String, f64>,
    /// In `expression`: Python over `vars.*`, `nd()`, `me`, `sm()` and `t` to the index of the
    /// transition out to take; a negative one waits.
    #[serde(default)]
    pub expression: String,
    /// The transitions out that go first, by id, in this order: what `sequence` steps through,
    /// an `expression` indexes and a tie of conditions falls to. One left out follows, as made.
    #[serde(default)]
    pub order: Vec<String>,
}

impl Default for State {
    fn default() -> Self {
        State {
            name: String::new(),
            pos: [0.0; 2],
            values: IndexMap::new(),
            envelopes: IndexMap::new(),
            exit_values: IndexMap::new(),
            value_expressions: IndexMap::new(),
            interval: one(),
            interval_expression: String::new(),
            mode: Decision::default(),
            noop: 0.0,
            weights: IndexMap::new(),
            expression: String::new(),
            order: Vec::new(),
        }
    }
}

/// How a state decides: the next transition out in turn, a weighted draw, or an expression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Sequence,
    #[default]
    Random,
    Expression,
}

/// When a condition takes its transition: on its turn to true, on its turn to false, on either
/// turn, or at every instant the machine settles while it is true, the arrival included.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Rising,
    Falling,
    Change,
    Level,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Transition {
    /// A state's id, or `*` for any state.
    pub from: String,
    pub to: String,
    /// Python over `vars.*`, `nd()`, `me`, `sm()` and `t`, read for each playhead resting in `from`
    /// as it arrives and at every instant the machine settles after: the playhead takes the
    /// transition the instant the condition turns as `edge` says. Empty, the state's decision and
    /// a fire alone take it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub condition: String,
    #[serde(default)]
    pub edge: Edge,
    /// Seconds; 0 is instant. Each attribute eases over it by its own curve.
    #[serde(default)]
    pub duration: Span,
    /// What a playhead taking the transition is set to as it leaves, by attribute id: after the
    /// state's exit values, before the flight.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[ts(type = "Record<string, Literal>")]
    pub values: IndexMap<String, Data>,
    /// A self-transition that sets its values and nothing else: no exit, no entry, and the
    /// state's beat and conditions go on as they were.
    #[serde(default)]
    pub internal: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
pub struct Playhead {
    pub name: String,
    #[serde(default)]
    pub color: String,
    pub start: String,
}

macro_rules! named {
    ($($t:ty),*) => {$(impl $crate::machine::Named for $t {
        fn name(&self) -> &str {
            &self.name
        }
    })*};
}
pub(crate) use named;
named!(Machine, Attribute, State, Playhead);

impl Machine {
    /// Why an expression cannot drive this machine: its `sm()` names no state or playhead of it.
    /// A node it reads resolves at the settle, as a param's does.
    pub fn check_expression(&self, expression: &str) -> Result<(), String> {
        // What a variable read names is the graph's to resolve: the `sm()` names alone are held here.
        let (_, refs) = expr_rewrite::rewrite_machine(expression).map_err(|e| e.0)?;
        let missing = refs.iter().find_map(|r| match &r.target {
            Target::State { name } if !self.states.values().any(|s| s.name == *name) && !self.playheads.values().any(|p| p.name == *name) => Some(name),
            _ => None,
        });
        match missing {
            Some(name) => Err(format!("`{expression}` reads `sm('{name}')`, which is no state or playhead of the machine")),
            None => Ok(()),
        }
    }

    /// Every expression the machine evaluates.
    pub fn expressions(&self) -> impl Iterator<Item = &str> {
        let conditions = self.transitions.values().map(|t| t.condition.as_str());
        let decisions = self.states.values().filter(|s| s.mode == Decision::Expression).map(|s| s.expression.as_str());
        let intervals = self.states.values().map(|s| s.interval_expression.as_str());
        let set = self.states.values().flat_map(|s| s.value_expressions.values().map(String::as_str));
        conditions.chain(decisions).chain(intervals).chain(set).filter(|e| !e.is_empty())
    }

    /// Follow a rename into every expression the machine holds: `edit` answers the rewritten text.
    pub fn rewrite_expressions(&mut self, edit: impl Fn(&str) -> Option<String>) {
        let conditions = self.transitions.values_mut().map(|t| &mut t.condition);
        let states = self.states.values_mut().flat_map(|s| [&mut s.expression, &mut s.interval_expression].into_iter().chain(s.value_expressions.values_mut()));
        for text in conditions.chain(states) {
            if let Some(next) = edit(text) {
                *text = next;
            }
        }
    }

    /// The transitions out of `state`, in the order a decision counts them: the state's own
    /// `order` first, then every other as it was made.
    pub fn outgoing<'a>(&'a self, state: &'a str) -> impl Iterator<Item = &'a String> + 'a {
        let order = self.states.get(state).map_or(&[][..], |s| s.order.as_slice());
        let first = order.iter().filter(move |id| self.transitions.get(*id).is_some_and(|t| leaves(t, state)));
        first.chain(self.transitions.iter().filter(move |(id, t)| leaves(t, state) && !order.contains(id)).map(|(id, _)| id))
    }

    /// The state that takes the starts of `gone` as it leaves: the next in line, the first a
    /// transition out of it enters; else one that enters it; else the nearest box. None, the last.
    pub fn heir(&self, gone: &str) -> Option<&String> {
        let other = |s: &&String| *s != gone && *s != "*";
        let next = self.outgoing(gone).map(|id| &self.transitions[id].to).find(other);
        let before = || self.transitions.values().filter(|t| t.to == gone).map(|t| &t.from).find(other);
        let near = || {
            let [x, y] = self.states.get(gone)?.pos;
            let far = |s: &State| (s.pos[0] - x).hypot(s.pos[1] - y);
            self.states.iter().filter(|(id, _)| *id != gone).min_by(|a, b| far(a.1).total_cmp(&far(b.1))).map(|(id, _)| id)
        };
        next.or_else(before).or_else(near)
    }

    /// Drop what names something gone: a state's weight or place in its order for a transition
    /// that no longer leaves it, an exit or a transition value of an attribute that left.
    pub fn prune(&mut self) {
        let outgoing: Vec<HashSet<String>> = self.states.keys().map(|s| self.outgoing(s).cloned().collect()).collect();
        for (s, out) in self.states.values_mut().zip(outgoing) {
            s.weights.retain(|id, _| out.contains(id));
            s.order.retain(|id| out.contains(id));
            s.exit_values.retain(|a, _| self.attributes.contains_key(a));
            s.value_expressions.retain(|a, _| s.values.contains_key(a));
        }
        for t in self.transitions.values_mut() {
            t.values.retain(|a, _| self.attributes.contains_key(a));
        }
    }

    /// Whether the record holds together: every name legal and its kind's alone, every reference
    /// the id of something it holds.
    pub fn check(&self) -> Result<(), String> {
        names("attribute", &self.attributes)?;
        names("state", &self.states)?;
        names("playhead", &self.playheads)?;
        if let Some(a) = self.attributes.values().find(|a| OWN.contains(&a.name.as_str())) {
            return Err(format!("`{}` is the machine's own element of a playhead; an attribute cannot take it", a.name));
        }
        for (id, state) in &self.states {
            let name = &state.name;
            if let Some(attr) = state.values.keys().find(|a| !self.attributes.contains_key(*a)) {
                return Err(format!("state `{name}` sets `{attr}`, which is no attribute of the machine"));
            }
            for (attr, e) in &state.envelopes {
                let spelled = name_of(&self.attributes, attr);
                if !state.values.contains_key(attr) {
                    return Err(format!("state `{name}` shapes `{spelled}` with an envelope but does not set it"));
                }
                if !matches!(self.attributes.get(attr).map(|a| &a.kind), Some(AttributeKind::Num { .. })) {
                    return Err(format!("state `{name}`: `{spelled}` is no number; an envelope shapes numbers alone"));
                }
                if e[..3].iter().any(|v| !(v.is_finite() && *v >= 0.0)) || e[2] > 1.0 || !(e[3].is_finite() && (e[3] >= 0.0 || e[3] == -1.0)) {
                    return Err(format!("state `{name}`: `{spelled}`'s envelope is an attack and a decay of at least 0, a sustain in 0..1 and a release of at least 0, or -1 to hold"));
                }
            }
            if let Some(attr) = state.exit_values.keys().find(|a| !self.attributes.contains_key(*a)) {
                return Err(format!("state `{name}` sets `{attr}` on exit, which is no attribute of the machine"));
            }
            if !state.interval.counts(true) {
                return Err(format!("state `{name}`: interval is 0, seconds of at least a microsecond, -1 for none, or a range `{{min, max}}` of seconds in order"));
            }
            let mut ordered = HashSet::new();
            if let Some(t) = state.order.iter().find(|t| !ordered.insert(*t) || !self.transitions.get(*t).is_some_and(|t| leaves(t, id))) {
                return Err(format!("state `{name}` orders `{t}`, which is no transition out of it, or is there twice"));
            }
            if !(state.noop.is_finite() && state.noop >= 0.0) || state.weights.values().any(|w| !(w.is_finite() && *w >= 0.0)) {
                return Err(format!("state `{name}`: a weight is at least 0"));
            }
            if let Some(t) = state.weights.keys().find(|t| !self.transitions.get(*t).is_some_and(|t| leaves(t, id))) {
                return Err(format!("state `{name}` weighs `{t}`, which is no transition out of it"));
            }
            if let Some(attr) = state.value_expressions.iter().find_map(|(a, text)| (text.is_empty() || !state.values.contains_key(a)).then_some(a)) {
                return Err(format!("state `{name}` holds an expression for `{}`, which is empty or for a value the state does not set", name_of(&self.attributes, attr)));
            }
            for expression in [&state.expression, &state.interval_expression].into_iter().chain(state.value_expressions.values()).filter(|e| !e.is_empty()) {
                self.check_expression(expression).map_err(|why| format!("state `{name}`: {why}"))?;
            }
        }
        for (id, t) in &self.transitions {
            if t.from != "*" && !self.states.contains_key(&t.from) {
                return Err(format!("transition `{id}` leaves `{}`, which is no state of the machine", t.from));
            }
            if !self.states.contains_key(&t.to) {
                return Err(format!("transition `{id}` enters `{}`, which is no state of the machine", t.to));
            }
            if !t.duration.counts(false) {
                return Err(format!("transition `{id}`: duration is 0, seconds of at least a microsecond, or a range `{{min, max}}` of seconds in order"));
            }
            if let Some(attr) = t.values.keys().find(|a| !self.attributes.contains_key(*a)) {
                return Err(format!("transition `{id}` sets `{attr}`, which is no attribute of the machine"));
            }
            if t.internal && (t.from != t.to || t.duration != Span::Fixed(0.0)) {
                return Err(format!("transition `{id}`: an internal transition leaves and enters one state, and takes no time"));
            }
            if !t.condition.is_empty() {
                self.check_expression(&t.condition).map_err(|why| format!("transition `{id}`: {why}"))?;
            }
        }
        for p in self.playheads.values() {
            let name = &p.name;
            if self.states.values().any(|s| s.name == *name) {
                return Err(format!("`{name}` is a state of the machine; `sm()` names states and playheads alike, so a playhead cannot take it"));
            }
            // A machine with no state has nowhere to start: the start is empty until one is made.
            if !(self.states.contains_key(&p.start) || p.start.is_empty() && self.states.is_empty()) {
                return Err(format!("playhead `{name}` starts in `{}`, which is no state of the machine", p.start));
            }
        }
        // An entry is `<playhead>_<element>`: `a_b` with `c` and `a` with `b_c` would be one name.
        let elements = || OWN.iter().copied().chain(self.attributes.values().map(|a| a.name.as_str()));
        let mut entries = HashSet::new();
        let twice = self.playheads.values().flat_map(|p| elements().map(|e| format!("{}_{e}", p.name))).find(|entry| !entries.insert(entry.clone()));
        if let Some(entry) = twice {
            return Err(format!("`{entry}` would be two variables of the machine: a playhead's name, `_` and an element's name spell each one"));
        }
        Ok(())
    }

    /// Every variable the machine's group holds, playhead by playhead.
    pub fn entries(&self) -> Keyed {
        self.playheads.keys().flat_map(|id| self.playhead_entries(id)).collect()
    }

    /// The variables the machine's group holds for the playhead `id`, each `<playhead>_<element>`:
    /// the machine's own three, then one per attribute, born as the start state has it.
    fn playhead_entries(&self, id: &str) -> Keyed {
        let Some(p) = self.playheads.get(id) else { return Vec::new() };
        let start = self.states.get(&p.start);
        let own = [Data::text(name_of(&self.states, &p.start)), Data::number(1.0), Data::text("")];
        let held = |a: &str, attr: &Attribute| start.and_then(|s| s.values.get(a)).unwrap_or(&attr.default).clone();
        let named = |element: &str| format!("{}.{}_{element}", self.name, p.name);
        OWN.iter()
            .zip(own)
            .map(|(e, v)| (format!("{id}.{e}"), (named(e), v, None)))
            .chain(self.attributes.iter().map(|(a, attr)| (format!("{id}.{a}"), (named(&attr.name), held(a, attr), Some(attr.kind.control(&attr.default))))))
            .collect()
    }
}

/// One expression as the machines run it: compiled once per text, what it reads by variable name.
/// `state` is the cell of a text read for nobody, a track's input, as long as the text is held; a
/// text read for a playhead keeps its state in the playhead's own cell.
#[derive(Default)]
struct Expr {
    rewritten: String,
    refs: Vec<VarRef>,
    id: Option<goofi_core::node::BindingId>,
    error: Option<String>,
    state: ExprState,
}

/// A playhead's travel along a transition: the state it left, the transition it takes, and when
/// it left and lands, for `prev`, `transition` and `progress`.
struct Flight {
    from: String,
    transition: String,
    start: f64,
    end: f64,
}

/// One leg of an attribute's motion: `from` toward `to` over `start..end`, by `curve`.
pub(crate) struct Leg {
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) from: Data,
    pub(crate) to: Data,
    pub(crate) curve: Curve,
}

/// An attribute as a playhead carries it: its legs still to run, then what it rests at — the
/// value held, once there is no leg.
pub(crate) struct Motion {
    pub(crate) legs: Vec<Leg>,
    pub(crate) rest: Data,
}

impl Motion {
    fn still(rest: Data) -> Motion {
        Motion { legs: Vec::new(), rest }
    }

    /// Where the motion stands at `t`: its origin before a leg, the blend inside one — or its
    /// origin, where the two ends cannot blend and the leg switches at its end — its rest after.
    fn at(&self, t: f64) -> Data {
        for leg in &self.legs {
            if t < leg.start {
                return leg.from.clone();
            }
            if t < leg.end {
                return lerp(&leg.from, &leg.to, leg.curve.at((t - leg.start) / (leg.end - leg.start))).unwrap_or_else(|| leg.from.clone());
            }
        }
        self.rest.clone()
    }

    /// When the last leg lands; none at rest.
    fn end(&self) -> Option<f64> {
        self.legs.last().map(|l| l.end)
    }

    /// The whole motion as Python over `t`: each leg while it lasts, then the rest. None at rest,
    /// or where a leg switches instead of blending: a reader takes [`Self::at`] then.
    pub(crate) fn source(&self) -> Option<String> {
        if self.legs.is_empty() || self.legs.iter().any(|l| lerp(&l.from, &l.to, 0.0).is_none()) {
            return None;
        }
        let mut out = String::new();
        for leg in &self.legs {
            let (a, b) = (py_list(&leg.from)?, py_list(&leg.to)?);
            let x = format!("min(max((t - {:?}) / {:?}, 0.0), 1.0)", leg.start, leg.end - leg.start);
            out.push_str(&format!("(lambda x: np.array({a}) + (np.array({b}) - np.array({a})) * ({}))({x}) if t < {:?} else ", leg.curve.python(), leg.end));
        }
        out.push_str(&format!("np.array({})", py_list(&self.rest)?));
        Some(out)
    }
}

/// What a state's expression last read for a playhead: its text, what the variables and nodes
/// it reads held then, and the value it gave the attribute.
struct Read {
    text: String,
    inputs: Vec<Option<Data>>,
    value: Option<Data>,
}

/// A decision armed: when it is due, the interval it was armed with, and the authored span that
/// was drawn from, where no expression gave it.
#[derive(Clone, Copy)]
struct Due {
    at: f64,
    interval: f64,
    span: Option<Span>,
}

/// One playhead's run: at rest in `state` since `arrived`, or in flight toward it; what each
/// attribute is doing; and what is armed. Every key is an id, so a rename moves nothing here.
#[derive(Default)]
struct Head {
    id: String,
    state: String,
    arrived: f64,
    attrs: IndexMap<String, Motion>,
    /// Per attribute its state sets by an expression, what that last read.
    reads: HashMap<String, Read>,
    /// When its state's envelopes last began to play.
    played: f64,
    /// The state that played since the last publish, the last of them: the trigger that publish
    /// owes. Not `state`, which a flight has already set to where it goes.
    struck: Option<String>,
    flight: Option<Flight>,
    /// The state it last left, and when: what `sm().departures` counts at that instant.
    left: Option<(String, f64)>,
    /// The state's next beat, at infinity once a 0 interval has decided; none where the interval
    /// is off, or 0 with no transition out.
    due: Option<Due>,
    /// Per state, where `sequence` takes up again: the index of the next transition out.
    cursor: HashMap<String, usize>,
    /// Per transition out of the state with a condition: the condition read, and its truth as last read.
    gates: HashMap<String, (String, bool)>,
    /// Per expression read for it in the state: what the text's functions that keep state keep,
    /// for this rest as a gate is.
    cells: std::cell::RefCell<HashMap<String, ExprState>>,
}

impl Head {
    /// Forget what was armed in the state it leaves or arrives in anew.
    fn disarm(&mut self) {
        self.gates.clear();
        self.cells.get_mut().clear();
    }
}

struct Run {
    heads: IndexMap<String, Head>,
    rng: u64,
    seed: u64,
}

/// A head as the census saw it: where it stood before the moves that follow.
struct Seen {
    playhead: String,
    state: String,
    resting: bool,
    arrived: f64,
    left: Option<(String, f64)>,
}

enum Request {
    Fire { machine: String, playhead: String, transition: String },
    Jump { machine: String, playhead: String, state: String },
    Reset { machine: Option<String> },
}

/// The machines as they run: the model, each playhead's run by machine and playhead id, and the
/// expressions compiled for them. Pure but for the evaluator: clocked by the instants it is
/// handed, reading the frames it is handed, answering the writes it owes. Every deadline is
/// settled at its own instant.
#[derive(Default)]
pub struct Machines {
    config: IndexMap<String, Machine>,
    runs: IndexMap<String, Run>,
    evaluator: Option<Arc<dyn ExprEvaluator>>,
    compiled: HashMap<String, Expr>,
    /// Every variable the compiled expressions read, sorted.
    keys: Vec<String>,
    requests: Vec<(f64, Request)>,
    reconcile: bool,
    errors: Vec<String>,
    /// The functionals the last advance handed out, by source: a flight's stay the same for
    /// its whole duration, and each compile is a Python call.
    functionals: HashMap<String, Arc<[u8]>>,
    /// The instant of the last advance: one earlier than it says the clock restarted.
    last: f64,
    /// The tracks and the tempo as last configured, and the timeline built from them.
    timed: (IndexMap<String, Track>, f64),
    timeline: Timeline,
    /// The notes a port was last told sound: what [`Self::strike`] levels with the tracks.
    sounding: Vec<(String, usize, u8, f64)>,
    /// The position went back since the last strike: what sounds is struck again.
    again: bool,
    /// The recordings that run, each by the id of the track it goes into, and the curve tracks'
    /// inputs, compiled as a param's expression is.
    recording: HashMap<String, Recording>,
    heard: HashMap<String, Expr>,
}

impl Machines {
    pub fn is_empty(&self) -> bool {
        // A note of a track that went still sounds: its end is owed.
        self.config.is_empty() && self.timed.0.is_empty() && self.sounding.is_empty()
    }

    /// The notes that start and end since the last ask, each by its track, its pitch and its
    /// velocity, 0 for an end: what sounds is level with what the tracks hold at the last advance
    /// while the clock plays, and with nothing while it is paused.
    pub fn strike(&mut self, playing: bool) -> Vec<(String, u8, f64)> {
        let held = if playing { self.timeline.held(self.last) } else { Vec::new() };
        // A position that went back, a loop's restart, strikes again every note it holds.
        let again = std::mem::take(&mut self.again);
        // A note that sounds on at the pitch of one that ends keeps the pitch: no end is sent.
        let kept = |s: &(String, usize, u8, f64)| held.iter().any(|h| (&h.0, h.2) == (&s.0, s.2) && self.sounding.contains(h));
        let ends = self.sounding.iter().filter(|s| again || (!held.contains(s) && !kept(s))).map(|s| (s.0.clone(), s.2, 0.0));
        let out = ends.chain(held.iter().filter(|h| again || !self.sounding.contains(h)).map(|h| (h.0.clone(), h.2, h.3))).collect();
        self.sounding = held;
        out
    }

    /// Whether the position `now` is before the last advance: that is owed a pass too.
    pub fn behind(&self, now: f64) -> bool {
        now < self.last
    }

    /// Begin a recording into the track `id`: every advance from the next on takes what the
    /// track's input holds. One that runs already runs on.
    pub fn record(&mut self, id: &str) {
        // A track that went since the op read it has nothing to record into.
        if self.timed.0.contains_key(id) {
            self.recording.entry(id.to_string()).or_default();
        }
    }

    /// End the recording into the track `id` at the position `now`, which it takes too: what it
    /// took, where one ran.
    pub fn recorded(&mut self, id: &str, now: f64, read: &dyn Fn(&Target) -> Result<Local, String>) -> Option<Take> {
        if now < self.last {
            self.recording.values_mut().for_each(Recording::cut);
        }
        self.capture(now, read);
        let notes = matches!(self.timed.0.get(id)?.lanes, Lanes::Note { .. });
        Some(self.recording.remove(id)?.end(self.beat(now), notes))
    }

    /// The beat the position `now` is, at the tempo the timeline plays at.
    fn beat(&self, now: f64) -> f64 {
        now / crate::timeline::seconds_per_beat(self.timed.1)
    }

    /// Take what the input of every track with a recording holds at the position `now`. Notes
    /// are the keys the input holds as they go down and up; a curve takes its input's first
    /// number at most `rate` times a second.
    fn capture(&mut self, now: f64, read: &dyn Fn(&Target) -> Result<Local, String>) {
        let (beat, every) = (self.beat(now), self.beat(1.0));
        let ctx = Ctx::new(&self.heard, &self.evaluator, read, now);
        for (id, taking) in &mut self.recording {
            let Some(track) = self.timed.0.get(id) else { continue };
            let taken = match &track.lanes {
                Lanes::Note { .. } => ctx.eval(&track.input, None).map(|held| taking.keys(beat, control::numbers(&held))),
                Lanes::Curve { rate, .. } => ctx.eval(&track.input, None).map(|value| taking.sample(beat, control::number_of(&value), ctx.stamp(&track.input), every / rate)),
            };
            if let Err(why) = taken {
                self.errors.push(format!("track `{}`: its input: {why}", track.name));
            }
        }
    }

    /// Replace the model and the timeline. A playhead it still holds keeps its place and what it
    /// holds; one whose state is gone starts over. Takes effect on the next advance; the same
    /// model again is nothing, and the timeline is built again only when a track or the tempo moved.
    pub fn configure(&mut self, config: IndexMap<String, Machine>, timed: (IndexMap<String, Track>, f64), evaluator: Option<Arc<dyn ExprEvaluator>>) {
        let same_evaluator = evaluator.as_ref().map(Arc::as_ptr) == self.evaluator.as_ref().map(Arc::as_ptr);
        let (same_config, same_tracks) = (config == self.config, timed == self.timed);
        if same_evaluator && same_config && same_tracks {
            return;
        }
        if !same_evaluator {
            self.release_all();
        }
        if !same_evaluator || !same_tracks {
            self.timeline = Timeline::new(&timed.0, timed.1, &evaluator);
            self.timed = timed;
            // A recording goes with its track.
            self.recording.retain(|id, _| self.timed.0.contains_key(id));
        }
        self.evaluator = evaluator;
        if !(same_evaluator && same_config) {
            let wanted = config.values().flat_map(Machine::expressions).map(str::to_string).collect();
            let held = std::mem::take(&mut self.compiled);
            self.compiled = self.compile_all(held, wanted, expr_rewrite::rewrite_machine);
            self.config = config;
            self.reconcile = true;
        }
        let wanted = self.timed.0.values().filter_map(Track::expression).map(str::to_string).collect();
        let held = std::mem::take(&mut self.heard);
        self.heard = self.compile_all(held, wanted, crate::timeline::input_refs);
        let variables = self.compiled.values().chain(self.heard.values()).flat_map(|e| e.refs.iter()).filter_map(|r| match &r.target {
            Target::Variable { key } => Some(key.clone()),
            _ => None,
        });
        self.keys = variables.collect();
        self.keys.sort();
        self.keys.dedup();
    }

    /// The expressions `wanted`, each compiled once: one `held` already is kept, one no longer
    /// wanted is released.
    fn compile_all(&self, mut held: HashMap<String, Expr>, wanted: HashSet<String>, rewrite: impl Fn(&str) -> Result<(String, Vec<VarRef>), goofi_core::node::ExprError>) -> HashMap<String, Expr> {
        held.retain(|text, e| {
            let keep = wanted.contains(text);
            if let (false, Some(ev), Some(id)) = (keep, &self.evaluator, e.id) {
                ev.release(id);
            }
            keep
        });
        for text in wanted {
            held.entry(text).or_insert_with_key(|text| self.compile(text, &rewrite));
        }
        held
    }

    fn release_all(&mut self) {
        for (_, e) in self.compiled.drain().chain(self.heard.drain()) {
            if let (Some(ev), Some(id)) = (&self.evaluator, e.id) {
                ev.release(id);
            }
        }
    }

    fn compile(&self, text: &str, rewrite: impl Fn(&str) -> Result<(String, Vec<VarRef>), goofi_core::node::ExprError>) -> Expr {
        let none = |error: String| Expr { error: Some(error), ..Expr::default() };
        let (rewritten, refs) = match rewrite(text) {
            Ok(r) => r,
            Err(e) => return none(e.0),
        };
        if expr_rewrite::is_bare(&rewritten) {
            return Expr { rewritten, refs, ..Expr::default() };
        }
        match &self.evaluator {
            None => none("no expression evaluator available".to_string()),
            Some(ev) => match ev.compile(&rewritten) {
                Ok(c) => Expr { rewritten, refs, id: Some(c.id), ..Expr::default() },
                Err(e) => none(e.0),
            },
        }
    }

    /// Take a transition for a playhead at `at`, the way a tap on it does.
    pub fn fire(&mut self, at: f64, machine: &str, playhead: &str, transition: &str) {
        self.requests.push((at, Request::Fire { machine: machine.into(), playhead: playhead.into(), transition: transition.into() }));
    }

    /// Put a playhead in a state at `at`: instant, no easing.
    pub fn jump(&mut self, at: f64, machine: &str, playhead: &str, state: &str) {
        self.requests.push((at, Request::Jump { machine: machine.into(), playhead: playhead.into(), state: state.into() }));
    }

    /// Every playhead of a machine, or of all, back to its start state at `at`.
    pub fn reset(&mut self, at: f64, machine: Option<&str>) {
        self.requests.push((at, Request::Reset { machine: machine.map(str::to_string) }));
    }

    /// The position was put somewhere else: the next advance starts every run over there, with
    /// no settle of what lies between.
    pub fn restart(&mut self) {
        self.last = f64::INFINITY;
    }

    /// Every variable the machines' expressions and the tracks' inputs read — what an advance
    /// wants handed to it.
    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// What went wrong since the last ask, each once.
    pub fn take_errors(&mut self) -> Vec<String> {
        let mut out = std::mem::take(&mut self.errors);
        out.sort();
        out.dedup();
        out
    }

    /// The next instant something is owed: a landing, a motion's rest, a decision due, or a
    /// request — what the thread sleeps toward. None while nothing is armed.
    pub fn next_deadline(&self) -> Option<f64> {
        let heads = self.runs.values().flat_map(|r| r.heads.values());
        let owed = heads.flat_map(|h| {
            let due = h.flight.as_ref().map(|f| f.end).or_else(|| h.due.map(|d| d.at).filter(|at| at.is_finite()));
            due.into_iter().chain(h.attrs.values().filter_map(Motion::end))
        });
        // A curve that records looks at its input again as often as it samples it.
        let sampled = self.recording.keys().filter_map(|id| match self.timed.0.get(id)?.lanes {
            Lanes::Curve { rate, .. } => Some(self.last + 1.0 / rate),
            Lanes::Note { .. } => None,
        });
        let owed = owed.chain(self.requests.iter().map(|(at, _)| *at)).chain(self.timeline.next_deadline(self.last)).chain(sampled);
        owed.fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.min(t))))
    }

    /// Step every machine to `now`: every landing, due and request before it is settled at its
    /// own instant, in order, then the instant itself. Answers every playhead variable as it
    /// stands, a functional for an attribute in flight.
    pub fn advance(&mut self, now: f64, read: &dyn Fn(&Target) -> Result<Local, String>) -> Vec<(String, Data)> {
        // The position went back or was put elsewhere — a load, a jump, a loop's restart —
        // so every instant a run holds is of before: every run starts over at its playheads'
        // starts, and a request stamped past `now` goes with them.
        if now < self.last {
            self.again = true;
            self.recording.values_mut().for_each(Recording::cut);
            self.runs.clear();
            self.requests.retain(|(at, _)| *at <= now);
            self.functionals.clear();
            self.reconcile = true;
        }
        self.last = now;
        if std::mem::take(&mut self.reconcile) {
            let ctx = Ctx::new(&self.compiled, &self.evaluator, read, now);
            self.runs.retain(|name, _| self.config.contains_key(name));
            for (name, machine) in &self.config {
                let seed = machine.seed.unwrap_or(0);
                let run = self.runs.entry(name.clone()).or_insert_with(|| Run { heads: IndexMap::new(), rng: seed_state(seed), seed });
                if run.seed != seed {
                    run.rng = seed_state(seed);
                    run.seed = seed;
                }
                reconcile(machine, run, &ctx);
            }
            self.errors.extend(ctx.errors.into_inner());
        }
        self.requests.sort_by(|a, b| a.0.total_cmp(&b.0));
        while let Some(at) = self.next_deadline().filter(|at| *at < now) {
            self.settle(at, read);
        }
        self.settle(now, read);
        let mut out = Vec::new();
        let mut used = HashMap::new();
        let mut functional = |source: String, meta: Meta| {
            let code = match self.functionals.remove(&source).or_else(|| used.get(&source).cloned()) {
                Some(code) => code,
                None => functional_code(&self.evaluator, &source),
            };
            used.insert(source, code.clone());
            Data::functional(code, meta)
        };
        for (id, run) in &mut self.runs {
            let Some(machine) = self.config.get(id) else { continue };
            for head in run.heads.values_mut() {
                let ph = format!("{}.{}", machine.name, name_of(&machine.playheads, &head.id));
                // On both frames: a store write equal in value wakes nobody, and a jump moves the
                // state alone, a landing the progress alone.
                let mut meta = Meta::default();
                meta.set(META_PREV, MetaValue::Str(head.flight.as_ref().map_or(String::new(), |f| f.from.clone())));
                meta.set(META_TRANSITION, MetaValue::Str(head.flight.as_ref().map_or(String::new(), |f| f.transition.clone())));
                meta.set(META_ARRIVED, MetaValue::Float(head.arrived));
                out.push((format!("{ph}_state"), Data::string(name_of(&machine.states, &head.state), meta.clone())));
                let progress = match &head.flight {
                    None => Data::array_f32(vec![1], 1.0f32.to_le_bytes().to_vec(), meta).expect("a flat array"),
                    Some(f) => functional(progress_source(f), meta),
                };
                out.push((format!("{ph}_progress"), progress));
                for (a, m) in &head.attrs {
                    let value = match m.source() {
                        Some(source) => functional(source, Meta::default()),
                        None => m.at(now),
                    };
                    out.push((format!("{ph}_{}", name_of(&machine.attributes, a)), value));
                }
                // Last, so a gate that reads the state or an attribute beside it reads this instant's.
                let struck = head.struck.take().map(|state| Data::text(name_of(&machine.states, &state)).as_event());
                out.push((format!("{ph}_trigger"), struck.unwrap_or_else(|| Data::text(""))));
            }
        }
        self.functionals = used;
        self.capture(now, read);
        out.extend(self.timeline.writes(now));
        // Whether each track records, and what its recording has taken so far.
        for (id, track) in &self.timed.0 {
            let taking = self.recording.get(id);
            let take = taking.map_or_else(|| Data::numbers([]), |taking| taking.live(matches!(track.lanes, Lanes::Note { .. })));
            out.push((format!("{}.{RECORDING}", track.name), Data::number(f64::from(u8::from(taking.is_some())))));
            out.push((format!("{}.{TAKE}", track.name), take));
        }
        out
    }

    /// Everything owed at `at`: the requests stamped by then, then the landings and the moves
    /// that follow, machine by machine.
    fn settle(&mut self, at: f64, read: &dyn Fn(&Target) -> Result<Local, String>) {
        let ctx = Ctx::new(&self.compiled, &self.evaluator, read, at);
        let split = self.requests.iter().position(|(t, _)| *t > at).unwrap_or(self.requests.len());
        let requests: Vec<Request> = self.requests.drain(..split).map(|(_, r)| r).collect();
        for (name, machine) in &self.config {
            if let Some(run) = self.runs.get_mut(name) {
                step(name, machine, run, &ctx, &requests);
            }
        }
        self.errors.extend(ctx.errors.into_inner());
    }
}

/// The code of a functional over `source`, compiled through the evaluator; with none, an empty
/// one that any reader reports.
pub(crate) fn functional_code(evaluator: &Option<Arc<dyn ExprEvaluator>>, source: &str) -> Arc<[u8]> {
    match evaluator {
        Some(ev) => match ev.compile(source) {
            Ok(c) => {
                ev.release(c.id);
                c.code
            }
            Err(_) => Arc::from(&b""[..]),
        },
        None => Arc::from(&b""[..]),
    }
}

/// A Python literal of a frame's numbers, for a functional's source.
fn py_list(d: &Data) -> Option<String> {
    match d.value() {
        Value::Array(a) => Some(format!("[{}]", a.values().map(|v| format!("{:?}", f64::from(v))).collect::<Vec<_>>().join(", "))),
        _ => None,
    }
}

/// The flight's progress in 0..1 at `t`, clamped at both ends: before the start it is 0, past the
/// end it is 1.
fn progress_source(f: &Flight) -> String {
    format!("min(max((t - {:?}) / {:?}, 0.0), 1.0)", f.start, f.end - f.start)
}

/// `a` toward `b` by `x` in 0..1, elementwise; None where the two are not arrays of one shape.
fn lerp(a: &Data, b: &Data, x: f64) -> Option<Data> {
    match (a.value(), b.value()) {
        (Value::Array(p), Value::Array(q)) if p.shape() == q.shape() => {
            let bytes: Vec<u8> = p.values().zip(q.values()).flat_map(|(p, q)| ((f64::from(p) + (f64::from(q) - f64::from(p)) * x) as f32).to_le_bytes()).collect();
            Data::array_f32(p.shape().to_vec(), bytes, Meta::default()).ok()
        }
        _ => None,
    }
}

/// `cur` toward `target` over `duration` by `curve` from `now`: no leg for an instant move. What
/// cannot blend switches when the leg ends.
fn ramp(now: f64, duration: f64, cur: &Data, target: &Data, curve: Curve) -> Motion {
    let legs = if duration > 0.0 { vec![Leg { start: now, end: now + duration, from: cur.clone(), to: target.clone(), curve }] } else { Vec::new() };
    Motion { legs, rest: target.clone() }
}

/// `v` times `k`, elementwise; None where it is no array.
fn scale(v: &Data, k: f64) -> Option<Data> {
    let Value::Array(p) = v.value() else { return None };
    let bytes: Vec<u8> = p.values().flat_map(|x| ((f64::from(x) * k) as f32).to_le_bytes()).collect();
    Data::array_f32(p.shape().to_vec(), bytes, Meta::default()).ok()
}

/// `target` scaled by an ADSR from `now`: up from nothing over the attack, down to the sustain
/// over the decay, then down to nothing over the release — held at the sustain by a release of -1.
fn adsr(now: f64, target: &Data, [a, d, s, r]: [f64; 4]) -> Option<Motion> {
    let (zero, sustain) = (scale(target, 0.0)?, scale(target, s)?);
    let mut legs = Vec::new();
    let mut t = now;
    for (span, from, to) in [(a, &zero, target), (d, target, &sustain), (r, &sustain, &zero)] {
        if span > 0.0 {
            legs.push(Leg { start: t, end: t + span, from: from.clone(), to: to.clone(), curve: Curve::Linear });
            t += span;
        }
    }
    Some(Motion { legs, rest: if r < 0.0 { sustain } else { zero } })
}

/// Settle the head's motions to `now`: a leg that ended is behind it.
fn fold(head: &mut Head, now: f64) {
    for m in head.attrs.values_mut() {
        while m.legs.first().is_some_and(|l| l.end <= now) {
            m.legs.remove(0);
        }
    }
}

/// What a step reads and evaluates against: the compiled expressions, the frames, the instant,
/// and the census the machine's own records are read from.
struct Ctx<'a> {
    compiled: &'a HashMap<String, Expr>,
    evaluator: &'a Option<Arc<dyn ExprEvaluator>>,
    /// What a variable, a node's output or a node's param holds at this instant.
    read: &'a dyn Fn(&Target) -> Result<Local, String>,
    now: f64,
    errors: std::cell::RefCell<Vec<String>>,
    census: std::cell::RefCell<Vec<Seen>>,
    /// Every playhead's record by its name, what a machine's `sm('playhead')` answers, taken with the census.
    records: std::cell::RefCell<HashMap<String, Vec<(String, Field)>>>,
}

impl<'a> Ctx<'a> {
    fn new(compiled: &'a HashMap<String, Expr>, evaluator: &'a Option<Arc<dyn ExprEvaluator>>, read: &'a dyn Fn(&Target) -> Result<Local, String>, now: f64) -> Ctx<'a> {
        Ctx { compiled, evaluator, read, now, errors: std::cell::RefCell::new(Vec::new()), census: std::cell::RefCell::new(Vec::new()), records: std::cell::RefCell::new(HashMap::new()) }
    }

    /// Take the census `sm()` answers from: every head as it stands, by arrival, before the moves
    /// that follow. A playhead's conditions are first read against the census taken before its own
    /// arrival, so the arrival itself can be what turns one true.
    fn census(&self, machine: &Machine, run: &Run) {
        let name = |h: &Head| name_of(&machine.playheads, &h.id).to_string();
        let mut seen: Vec<Seen> =
            run.heads.values().map(|h| Seen { playhead: name(h), state: h.state.clone(), resting: h.flight.is_none(), arrived: h.arrived, left: h.left.clone() }).collect();
        seen.sort_by(|a, b| a.arrived.total_cmp(&b.arrived));
        *self.census.borrow_mut() = seen;
        *self.records.borrow_mut() = run.heads.values().map(|h| (name(h), playhead_record(h, machine, self.now))).collect();
    }

    /// The instant the newest node frame `text` reads left its node, where it reads one.
    fn stamp(&self, text: &str) -> Option<f64> {
        let refs = self.compiled.get(text).into_iter().flat_map(|e| &e.refs).filter(|r| matches!(r.target, Target::Node { .. }));
        let stamps = refs.filter_map(|r| match (self.read)(&r.target) {
            Ok(Local::Frame(frame)) => frame.meta().procend(),
            _ => None,
        });
        stamps.reduce(f64::max)
    }

    /// Evaluate `text` for `me`, the playhead it is read for and its machine. A track's input
    /// is read for nobody.
    fn eval(&self, text: &str, me: Option<(&Head, &Machine)>) -> Result<Data, String> {
        let Some(e) = self.compiled.get(text) else { return Err(format!("`{text}` is not compiled")) };
        if let Some(error) = &e.error {
            return Err(error.clone());
        }
        let mut locals: Vec<(String, Local)> = Vec::with_capacity(e.refs.len());
        for r in &e.refs {
            let local = match (&r.target, me) {
                (Target::Playhead, Some((me, machine))) => Local::Record(playhead_record(me, machine, self.now)),
                // A playhead's record under its name, else the census of the state so named.
                (Target::State { name }, Some((_, machine))) => Local::Record(match self.records.borrow().get(name) {
                    Some(record) => record.clone(),
                    None => state_record(&self.census.borrow(), find(&machine.states, name).unwrap_or_default(), self.now),
                }),
                (target, _) => match (self.read)(target)? {
                    // A frame holding a functional is read at this instant, as any reader reads it.
                    Local::Frame(frame) if frame.as_functional().is_some() => match self.evaluator {
                        Some(ev) => Local::Frame(goofi_core::node::at(&**ev, &frame, self.now, (0.0, 1.0)).map_err(|e| e.0)?),
                        None => Local::Frame(frame),
                    },
                    local => local,
                },
            };
            locals.push((r.var.clone(), local));
        }
        if expr_rewrite::is_bare(&e.rewritten) {
            let (var, index) = goofi_core::node::mailbox::split_index(e.rewritten.trim())?;
            let local = locals.iter().find(|(v, _)| v == var).map(|(_, l)| l).ok_or("no local")?;
            return goofi_core::node::mailbox::pick(local, index);
        }
        let mut cells = me.map(|(head, _)| head.cells.borrow_mut());
        let state = match &mut cells {
            Some(cells) => &*cells.entry(text.to_string()).or_default(),
            None => &e.state,
        };
        match (self.evaluator, e.id) {
            (Some(ev), Some(id)) => ev.eval(id, &EvalCtx { locals: &locals, t: self.now, range: (0.0, 1.0), state: Some(state) }).map_err(|e| e.0),
            _ => Err("no expression evaluator available".to_string()),
        }
    }

    /// What the variables, node outputs and node params `text` reads hold now.
    fn inputs(&self, text: &str) -> Vec<Option<Data>> {
        let refs = self.compiled.get(text).into_iter().flat_map(|e| &e.refs).filter(|r| !matches!(r.target, Target::Playhead | Target::State { .. }));
        let held = |r: &VarRef| match (self.read)(&r.target) {
            Ok(Local::Frame(frame)) => Some(frame),
            Ok(Local::Value(param)) => control::data_of(&param),
            _ => None,
        };
        refs.map(held).collect()
    }

    /// What `text` reads now, for `me`; one that cannot be read is reported and reads none.
    fn reported(&self, text: &str, me: &Head, machine: &Machine) -> Option<Data> {
        self.eval(text, Some((me, machine))).map_err(|why| self.errors.borrow_mut().push(format!("`{text}`: {why}"))).ok()
    }

    /// The truth a condition holds now, for `me`; none where it cannot be read, which is reported.
    fn gate(&self, text: &str, me: &Head, machine: &Machine) -> Option<bool> {
        self.reported(text, me, machine).map(|frame| control::truth(&frame))
    }
}

/// `me` as an expression reads it: the playhead's name, state and arrival, then each attribute as
/// it stands at `now`, mid-motion or at rest.
fn playhead_record(head: &Head, machine: &Machine, now: f64) -> Vec<(String, Field)> {
    let own = [Data::text(name_of(&machine.playheads, &head.id)), Data::text(name_of(&machine.states, &head.state)), Data::number(head.arrived)];
    let mut fields: Vec<(String, Field)> = ME_FIELDS.iter().zip(own).map(|(f, v)| (f.to_string(), Field::Frame(v))).collect();
    fields.extend(head.attrs.iter().map(|(a, m)| (name_of(&machine.attributes, a).to_string(), Field::Frame(m.at(now)))));
    fields
}

/// `sm('name')` as an expression reads the state `id`: [`STATE_FIELDS`] over the census — who
/// rests there, and who arrived there or left it at this instant.
fn state_record(seen: &[Seen], id: &str, now: f64) -> Vec<(String, Field)> {
    let residents: Vec<&Seen> = seen.iter().filter(|s| s.resting && s.state == id).collect();
    let values = [
        Field::Frame(Data::number(residents.len() as f64)),
        Field::Names(residents.iter().map(|s| s.playhead.clone()).collect()),
        Field::Frame(Data::number(residents.iter().filter(|s| s.arrived == now).count() as f64)),
        Field::Frame(Data::number(seen.iter().filter(|s| s.left.as_ref().is_some_and(|(st, at)| st == id && *at == now)).count() as f64)),
    ];
    STATE_FIELDS.iter().zip(values).map(|(f, v)| (f.to_string(), v)).collect()
}

fn seed_state(seed: u64) -> u64 {
    seed ^ 0x9E37_79B9_7F4A_7C15 | 1
}

/// The next draw in 0..1, xorshift64*.
fn draw(rng: &mut u64) -> f64 {
    let mut x = *rng;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *rng = x;
    (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
}

/// Whether `t` leaves `state`.
fn leaves(t: &Transition, state: &str) -> bool {
    t.from == "*" || t.from == state
}

/// The head of the playhead `id`, born at the attribute defaults and placed in `state`.
fn born(machine: &Machine, id: &str, state: &str, ctx: &Ctx, rng: &mut u64) -> Head {
    let mut head = Head {
        id: id.to_string(),
        attrs: machine.attributes.iter().map(|(a, attr)| (a.clone(), Motion::still(attr.default.clone()))).collect(),
        ..Head::default()
    };
    place(&mut head, machine, state);
    arrive(&mut head, machine, state, ctx.now, ctx, rng);
    head
}

/// `values` land on the head at once, no easing, each on an attribute it carries.
fn assign<'a>(head: &mut Head, values: impl IntoIterator<Item = (&'a String, &'a Data)>) {
    for (a, v) in values {
        if head.attrs.contains_key(a) {
            head.attrs.insert(a.clone(), Motion::still(v.clone()));
        }
    }
}

/// `state`'s values land at once, no easing: what a birth, a jump and a reset do. A value with
/// an expression in its place is [`follow`]'s to land, which reads the head as it was.
fn place(head: &mut Head, machine: &Machine, state: &str) {
    head.reads.clear();
    if let Some(s) = machine.states.get(state) {
        assign(head, s.values.iter().filter(|(a, _)| !s.value_expressions.contains_key(*a)));
    }
}

/// What `s` sets on the head's attribute `a`: its value, or what the expression in its place gave.
fn set_by<'a>(head: &'a Head, s: &'a State, a: &str) -> Option<&'a Data> {
    match s.value_expressions.get(a) {
        Some(text) => head.reads.get(a).filter(|r| r.text == *text).and_then(|r| r.value.as_ref()),
        None => s.values.get(a),
    }
}

/// What a flight eases to for a state that sets `value`: nothing, where an envelope plays on it.
fn level(value: &Data, enveloped: bool) -> Data {
    enveloped.then_some(value).and_then(|v| scale(v, 0.0)).unwrap_or_else(|| value.clone())
}

/// Each attribute the head's state sets by an expression takes what that reads: as the head
/// lands, and again when a variable or a node it reads moved. Unreadable, it stays: at a landing
/// the value in the expression's place lands.
fn follow(head: &mut Head, machine: &Machine, ctx: &Ctx) {
    let Some(s) = machine.states.get(&head.state) else { return };
    for (a, text) in &s.value_expressions {
        let (Some(attr), Some(held)) = (machine.attributes.get(a), s.values.get(a)) else { continue };
        let inputs = ctx.inputs(text);
        if head.reads.get(a).is_some_and(|r| r.text == *text && r.inputs == inputs) {
            continue;
        }
        let last = head.reads.remove(a);
        let read = ctx.reported(text, head, machine).map(|read| attr.kind.read(&read, held));
        let value = read.or_else(|| last.is_none().then(|| held.clone()));
        let enveloped = s.envelopes.get(a);
        if let (Some(value), Some(m)) = (&value, head.attrs.get_mut(a)) {
            // In flight the leg eases to it; at rest it is the value, under the envelope as it plays.
            if head.flight.is_some() {
                m.rest = level(value, enveloped.is_some());
                if let Some(leg) = m.legs.last_mut() {
                    leg.to = m.rest.clone();
                }
            } else {
                *m = enveloped.and_then(|e| adsr(head.played, value, *e)).unwrap_or_else(|| Motion::still(value.clone()));
            }
        }
        let value = value.or_else(|| last.and_then(|r| r.value));
        head.reads.insert(a.clone(), Read { text: text.clone(), inputs, value });
    }
    fold(head, ctx.now);
}

/// Put `head` at rest in `state` at `at`: its envelopes play, its decisions and conditions arm.
fn arrive(head: &mut Head, machine: &Machine, state: &str, at: f64, ctx: &Ctx, rng: &mut u64) {
    head.state = state.to_string();
    head.flight = None;
    head.arrived = at;
    play(head, machine, state, at);
    follow(head, machine, ctx);
    arm(head, machine, ctx, rng, true);
}

/// Every envelope of `state` plays from `at` on the value it scales.
fn play(head: &mut Head, machine: &Machine, state: &str, at: f64) {
    head.played = at;
    head.struck = Some(state.to_string());
    let Some(s) = machine.states.get(state) else { return };
    for (a, e) in &s.envelopes {
        if let Some(m) = set_by(head, s, a).filter(|_| head.attrs.contains_key(a)).and_then(|v| adsr(at, v, *e)) {
            head.attrs.insert(a.clone(), m);
        }
    }
}

/// A jump: the head leaves where it rests, with that state's exit values where `exit` says so,
/// and arrives at once.
fn relocate(head: &mut Head, machine: &Machine, state: &str, ctx: &Ctx, rng: &mut u64, exit: bool) {
    if head.flight.is_none() {
        head.left = Some((head.state.clone(), ctx.now));
        if let (true, Some(s)) = (exit, machine.states.get(&head.state)) {
            assign(head, &s.exit_values);
        }
    }
    place(head, machine, state);
    arrive(head, machine, state, ctx.now, ctx, rng);
}

/// Arm what fires out of the head's state: its decisions from its arrival, and each condition's
/// truth as it stands, so the next instant it turns true is the one that fires it. With `fresh`,
/// everything is re-armed; without, a model edit keeps the decision's beat, moved to a changed
/// interval from the last one, and re-reads the conditions that changed.
fn arm(head: &mut Head, machine: &Machine, ctx: &Ctx, rng: &mut u64, fresh: bool) {
    if fresh {
        head.due = None;
        head.disarm();
    }
    let state = head.state.clone();
    let (interval, span) = interval_of(head, machine, ctx, rng, head.due);
    let from = if fresh { head.arrived } else { ctx.now };
    let beats = interval >= 0.0 && (interval > 0.0 || machine.outgoing(&state).next().is_some());
    head.due = match (beats, head.due) {
        (false, _) => None,
        (true, None) => Some(Due { at: from + interval, interval, span }),
        (true, Some(d)) if d.interval == interval => Some(Due { span, ..d }),
        (true, Some(d)) if d.at.is_infinite() => Some(Due { at: ctx.now + interval, interval, span }),
        (true, Some(d)) => Some(Due { at: (d.at - d.interval + interval).max(ctx.now), interval, span }),
    };
    head.gates.retain(|id, (text, _)| machine.transitions.get(id).is_some_and(|t| leaves(t, &state) && t.condition == *text));
    let unread: Vec<(String, String)> = machine
        .transitions
        .iter()
        .filter(|(id, t)| leaves(t, &state) && !t.condition.is_empty() && !head.gates.contains_key(*id))
        .map(|(id, t)| (id.clone(), t.condition.clone()))
        .collect();
    for (id, condition) in unread {
        let gate = ctx.gate(&condition, head, machine).unwrap_or(false);
        head.gates.insert(id, (condition, gate));
    }
}

/// The seconds between the beats of the head's state, and the span they were drawn from: its
/// interval expression read for the head now — a negative value is none — else its authored
/// interval: the seconds `held` was armed with while the span is the same, a new draw otherwise.
fn interval_of(head: &Head, machine: &Machine, ctx: &Ctx, rng: &mut u64, held: Option<Due>) -> (f64, Option<Span>) {
    let Some(s) = machine.states.get(&head.state) else { return (0.0, None) };
    let authored = |rng: &mut u64| match held.filter(|d| d.span == Some(s.interval)) {
        Some(d) => (d.interval, d.span),
        None => (s.interval.sample(rng), Some(s.interval)),
    };
    if s.interval_expression.is_empty() {
        return authored(rng);
    }
    match ctx.reported(&s.interval_expression, head, machine).map(|frame| control::number_of(&frame)) {
        Some(v) if v < 0.0 => (-1.0, None),
        Some(v) if v > 0.0 => (v.max(STEP), None),
        Some(v) if v == 0.0 => (v, None),
        _ => authored(rng),
    }
}

/// Bring a run up to a replaced model.
fn reconcile(machine: &Machine, run: &mut Run, ctx: &Ctx) {
    run.heads.retain(|ph, _| machine.playheads.contains_key(ph));
    ctx.census(machine, run);
    for (ph, p) in &machine.playheads {
        match run.heads.get_mut(ph) {
            None => {
                let head = born(machine, ph, &p.start, ctx, &mut run.rng);
                run.heads.insert(ph.clone(), head);
            }
            Some(head) => {
                head.attrs.retain(|a, _| machine.attributes.contains_key(a));
                for (a, attr) in &machine.attributes {
                    head.attrs.entry(a.clone()).or_insert_with(|| Motion::still(attr.default.clone()));
                }
                if machine.states.contains_key(&head.state) {
                    arm(head, machine, ctx, &mut run.rng, false);
                } else {
                    place(head, machine, &p.start);
                    arrive(head, machine, &p.start, ctx.now, ctx, &mut run.rng);
                }
            }
        }
    }
}

/// Take `t` out of the head's state at `ctx.now` — or out of its flight, which it redirects. Each
/// attribute the next state sets eases from where it stands now, mid-envelope or not, over the
/// transition's duration by its own curve: to the value, or to nothing where the state's envelope
/// plays on it from arrival. One the next state leaves out goes on untouched. Before the flight
/// the state's exit values land, then the transition's own; an internal one sets its own alone.
fn depart(head: &mut Head, machine: &Machine, id: &str, ctx: &Ctx, rng: &mut u64) {
    let t = &machine.transitions[id];
    fold(head, ctx.now);
    if t.internal {
        if head.flight.is_none() {
            assign(head, &t.values);
        }
        return;
    }
    let from = head.state.clone();
    if head.flight.is_none() {
        head.left = Some((from.clone(), ctx.now));
        if let Some(s) = machine.states.get(&from) {
            assign(head, &s.exit_values);
        }
    }
    assign(head, &t.values);
    head.reads.clear();
    let duration = t.duration.sample(rng);
    let entering = machine.states.get(&t.to);
    let attrs: Vec<String> = head.attrs.keys().cloned().collect();
    for a in attrs {
        let Some(target) = entering.and_then(|s| s.values.get(&a)) else { continue };
        // With no flight, an expression in the value's place reads the head as it stands.
        if duration <= 0.0 && entering.is_some_and(|s| s.value_expressions.contains_key(&a)) {
            continue;
        }
        let cur = head.attrs[&a].at(ctx.now);
        let level = level(target, entering.is_some_and(|s| s.envelopes.contains_key(&a)));
        let curve = machine.attributes.get(&a).map_or(Curve::default(), |attr| attr.curve.clone());
        head.attrs.insert(a, ramp(ctx.now, duration, &cur, &level, curve));
    }
    if duration <= 0.0 {
        return arrive(head, machine, &t.to, ctx.now, ctx, rng);
    }
    head.state = t.to.clone();
    head.due = None;
    head.disarm();
    head.flight = Some(Flight { from, transition: id.to_string(), start: ctx.now, end: ctx.now + duration });
    follow(head, machine, ctx);
}

/// Take the requests stamped by this instant, land the flights done by it, then let what fires
/// out of each rest state take its playhead, a bounded number of hops; a chain still going past
/// the bound is an error. The census is taken as the instant begins and as each hop does, so a
/// playhead's own move is what the others' conditions see next.
fn step(id: &str, machine: &Machine, run: &mut Run, ctx: &Ctx, requests: &[Request]) {
    ctx.census(machine, run);
    for r in requests {
        match r {
            Request::Fire { machine: m, playhead, transition } if m == id => {
                if let Some(head) = run.heads.get_mut(playhead) {
                    if machine.transitions.get(transition).is_some_and(|t| leaves(t, &head.state)) {
                        depart(head, machine, transition, ctx, &mut run.rng);
                    }
                }
            }
            Request::Jump { machine: m, playhead, state } if m == id => {
                if let (Some(head), true) = (run.heads.get_mut(playhead), machine.states.contains_key(state)) {
                    relocate(head, machine, state, ctx, &mut run.rng, true);
                }
            }
            Request::Reset { machine: m } if m.as_deref().is_none_or(|m| m == id) => {
                for (ph, head) in run.heads.iter_mut() {
                    head.cursor.clear();
                    relocate(head, machine, &machine.playheads[ph].start.clone(), ctx, &mut run.rng, false);
                }
            }
            _ => {}
        }
    }
    for head in run.heads.values_mut() {
        fold(head, ctx.now);
        if let Some(end) = head.flight.as_ref().map(|f| f.end).filter(|end| *end <= ctx.now) {
            let state = head.state.clone();
            arrive(head, machine, &state, end, ctx, &mut run.rng);
        }
        follow(head, machine, ctx);
    }
    // A level condition takes its transition once for a playhead at one instant.
    let mut held: HashSet<(String, String)> = HashSet::new();
    for hop in 0..=HOPS {
        ctx.census(machine, run);
        let mut takes: Vec<(String, String)> = Vec::new();
        for (ph, head) in run.heads.iter_mut() {
            if head.flight.is_some() {
                continue;
            }
            // A beat due now decides, and re-arms from its due; a condition turning at this
            // instant goes first, the first in the state's order among several. With no way out,
            // the beat plays the state again.
            let decided = match head.due.filter(|d| d.at <= ctx.now) {
                Some(d) => {
                    let (interval, span) = interval_of(head, machine, ctx, &mut run.rng, None);
                    head.due = match interval {
                        i if i > 0.0 => Some(Due { at: d.at + i, interval: i, span }),
                        i if i == 0.0 => Some(Due { at: f64::INFINITY, interval: i, span }),
                        _ => None,
                    };
                    if machine.outgoing(&head.state).next().is_none() {
                        let state = head.state.clone();
                        place(head, machine, &state);
                        play(head, machine, &state, ctx.now);
                        follow(head, machine, ctx);
                        None
                    } else {
                        decide(machine, head, ctx, &mut run.rng)
                    }
                }
                None => None,
            };
            let mut turned: Option<String> = None;
            let conditioned: Vec<String> = machine.outgoing(&head.state).filter(|id| !machine.transitions[*id].condition.is_empty()).cloned().collect();
            for id in conditioned {
                let t = &machine.transitions[&id];
                // One that cannot be read takes nothing and keeps the truth it was last read at.
                let Some(gate) = ctx.gate(&t.condition, head, machine) else { continue };
                let was = head.gates.get(&id).is_some_and(|(_, was)| *was);
                let fires = match t.edge {
                    Edge::Rising => gate && !was,
                    Edge::Falling => !gate && was,
                    Edge::Change => gate != was,
                    Edge::Level => gate && !held.contains(&(ph.clone(), id.clone())),
                };
                if fires {
                    turned.get_or_insert_with(|| id.clone());
                }
                head.gates.insert(id, (t.condition.clone(), gate));
            }
            if let Some(id) = turned.or(decided) {
                if machine.transitions[&id].edge == Edge::Level {
                    held.insert((ph.clone(), id.clone()));
                }
                takes.push((ph.clone(), id));
            }
        }
        if takes.is_empty() {
            break;
        }
        if hop == HOPS {
            ctx.errors.borrow_mut().push(format!("machine `{}`: {HOPS} instant moves at one instant and still going; the chain was cut", machine.name));
            break;
        }
        for (ph, id) in takes {
            if let Some(head) = run.heads.get_mut(&ph) {
                depart(head, machine, &id, ctx, &mut run.rng);
            }
        }
    }
}

/// The transition out of the head's state its decision takes, or none to wait.
fn decide(machine: &Machine, head: &mut Head, ctx: &Ctx, rng: &mut u64) -> Option<String> {
    let s = machine.states.get(&head.state)?;
    let outgoing: Vec<&String> = machine.outgoing(&head.state).collect();
    if outgoing.is_empty() {
        return None;
    }
    match s.mode {
        Decision::Sequence => {
            let next = head.cursor.entry(head.state.clone()).or_insert(0);
            let id = outgoing[*next % outgoing.len()].clone();
            *next = (*next + 1) % outgoing.len();
            Some(id)
        }
        Decision::Random => {
            let mut options: Vec<(String, f64)> = vec![(String::new(), s.noop)];
            options.extend(outgoing.iter().map(|id| ((*id).clone(), s.weights.get(*id).copied().unwrap_or(1.0))));
            pick(&options, rng).filter(|id| !id.is_empty())
        }
        Decision::Expression if s.expression.is_empty() => None,
        Decision::Expression => {
            let index = control::number_of(&ctx.reported(&s.expression, head, machine)?);
            if index < 0.0 || index.is_nan() {
                return None;
            }
            let id = outgoing.get(index as usize);
            if id.is_none() {
                ctx.errors.borrow_mut().push(format!("state `{}`: `{}` is {index}, past the last of {} transitions out", s.name, s.expression, outgoing.len()));
            }
            id.map(|id| (*id).clone())
        }
    }
}

/// One of `options`, drawn by weight.
fn pick(options: &[(String, f64)], rng: &mut u64) -> Option<String> {
    let total: f64 = options.iter().map(|(_, w)| w).sum();
    if total <= 0.0 {
        return None;
    }
    let mut r = draw(rng) * total;
    for (id, w) in options {
        if r < *w {
            return Some(id.clone());
        }
        r -= w;
    }
    options.last().map(|(id, _)| id.clone())
}
