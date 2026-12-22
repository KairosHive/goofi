//! A bound param's latest-wins mailboxes and the ONE rule for reading them — shared by every
//! engine that holds a binding on a thread of its own.

use crate::{Data, Param};
use indexmap::IndexMap;

use std::sync::Arc;

use crate::node::{BindingId, ExprState, Local};

/// One variable's cell. It holds a [`Local`] because that is what the evaluator's locals channel
/// takes: a `variables.*` term is a scalar, an `nd()` term a whole frame.
#[derive(Clone, Debug, Default)]
pub struct Mailbox {
    value: Option<Local>,
    /// Why the graph could not resolve this variable; an arrival clears it.
    unresolved: Option<String>,
}

impl Mailbox {
    pub fn put(&mut self, value: Local) {
        self.value = Some(value);
        self.unresolved = None;
    }
    pub fn value(&self) -> Option<&Local> {
        self.value.as_ref()
    }
    pub fn unresolved(&self) -> Option<&str> {
        self.unresolved.as_deref()
    }
}

/// One resolved variable as a node's thread receives it: a producer's service to subscribe, a
/// value delivered inline, or the reason the graph could not resolve it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Var {
    Stream { service: String },
    Value(Param),
    Missing(String),
}

/// Split an optional flat array index from a bare source.
pub fn split_index(source: &str) -> Result<(&str, Option<usize>), String> {
    let Some((base, tail)) = source.split_once('[') else {
        return Ok((source, None));
    };
    let index = tail.strip_suffix(']')
        .filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse::<usize>().ok())
        .ok_or_else(|| format!("invalid index in `{source}`"))?;
    Ok((base, Some(index)))
}

/// One arrival as the frame it is: the element `index` names, or the frame whole. The one rule a
/// bare source copies by, so a tap and a binding read a producer alike.
pub fn pick(local: &Local, index: Option<usize>) -> Result<Data, String> {
    let frame = match local {
        Local::Value(value) => crate::control::data_of(value).ok_or_else(|| format!("`{value:?}` holds nothing"))?,
        Local::Frame(frame) => frame.clone(),
        Local::Record(_) => return Err("a record is read by attribute, not bare".into()),
    };
    match (frame.value(), index) {
        (crate::Value::Texture(_), _) => Err("a bare source cannot read a TEXTURE output".into()),
        (crate::Value::Table(_), _) => Err("a bare source cannot read a TABLE output".into()),
        (crate::Value::Functional(_), Some(_)) => Err("a FUNCTIONAL has no element to index".into()),
        (crate::Value::Array(a), Some(at)) => {
            let x = a.values().nth(at).ok_or_else(|| format!("index {at} is outside frame {:?}", a.shape()))?;
            Ok(Data::number(f64::from(x)))
        }
        (crate::Value::Str(_), Some(_)) => Err("a STRING output has no element to index".into()),
        (_, None) => Ok(frame),
    }
}

/// A bound param's expression as a thread holds it: the rewritten source, the evaluator's handle
/// for it, and a mailbox per variable it names.
#[derive(Clone, Debug)]
pub struct Expression {
    pub source: String,
    /// `None` for a BARE source — one target, an optional index — which needs no evaluator.
    pub id: Option<BindingId>,
    pub vars: IndexMap<String, Mailbox>,
    /// What its stateful functions keep between evaluations; one cell per binding, kept across
    /// a re-send of the same text.
    pub state: Arc<ExprState>,
}

impl Expression {
    pub fn new(source: impl Into<String>, id: Option<BindingId>, vars: impl IntoIterator<Item = (String, Var)>) -> Expression {
        let vars = vars
            .into_iter()
            .map(|(name, v)| {
                let mailbox = match v {
                    // Awaiting its first arrival. Empty is not an error: the literal stands.
                    Var::Stream { .. } => Mailbox::default(),
                    // Resolved by the graph and delivered inline (a `variables.*` read).
                    Var::Value(value) => Mailbox { value: Some(Local::Value(value)), unresolved: None },
                    Var::Missing(reason) => Mailbox { value: None, unresolved: Some(reason) },
                };
                (name, mailbox)
            })
            .collect();
        Expression { source: source.into(), id, vars, state: Arc::new(ExprState::default()) }
    }

    /// Keep what a surviving variable already holds — for the variables `same` names, which is the
    /// caller's "still the same producer": a variable re-pointed at another stream starts empty,
    /// or a silent producer would stand in for the one it replaced. The same text keeps its state.
    pub fn carry(&mut self, previous: &Expression, same: impl Fn(&str) -> bool) {
        if previous.source == self.source {
            self.state = previous.state.clone();
        }
        for (name, mailbox) in &mut self.vars {
            if mailbox.value().is_some() || mailbox.unresolved().is_some() || !same(name) {
                continue;
            }
            if let Some(held) = previous.vars.get(name).and_then(Mailbox::value) {
                mailbox.put(held.clone());
            }
        }
    }

    /// Whether a value this reads is a function of the time, so the same arrival reads anew each time.
    pub fn holds_functional(&self) -> bool {
        self.vars.values().any(|m| matches!(m.value(), Some(Local::Frame(d)) if d.as_functional().is_some()))
    }

    /// Take every event this holds, so each reads at rest from here on; whether there was one.
    pub fn spend(&mut self) -> bool {
        let mut spent = false;
        for mailbox in self.vars.values_mut() {
            if let Some(Local::Frame(frame)) = mailbox.value.as_mut().filter(|held| matches!(held, Local::Frame(f) if f.is_event())) {
                *frame = frame.spent();
                spent = true;
            }
        }
        spent
    }

    /// Land a producer's frame in the variable named `var`.
    pub fn deliver(&mut self, var: &str, frame: Data) {
        if let Some(mailbox) = self.vars.get_mut(var) {
            mailbox.put(Local::Frame(frame));
        }
    }

    /// What the expression reads now: `Ok(None)` while a variable has not arrived (the literal
    /// stands), `Err` when one cannot be resolved. A bare source is its one arrival, picked in
    /// Rust; a computed one is every arrival, for the evaluator.
    pub fn inputs(&self) -> Result<Option<Inputs>, String> {
        if let Some(reason) = self.vars.values().find_map(Mailbox::unresolved) {
            return Err(reason.to_string());
        }
        if self.vars.values().any(|m| m.value().is_none()) {
            return Ok(None);
        }
        if self.id.is_some() {
            let locals = self.vars.iter().map(|(n, m)| (n.clone(), m.value().cloned().expect("arrived"))).collect();
            return Ok(Some(Inputs::Computed(locals)));
        }
        let (variable, index) = split_index(self.source.trim())?;
        let held = self.vars.get(variable).and_then(Mailbox::value).ok_or_else(|| format!("`{}` is not one target", self.source))?;
        pick(held, index).map(|frame| Some(Inputs::Bare(frame)))
    }
}

/// What an expression has to read: the frame a bare source is, or the locals a computed one takes.
pub enum Inputs {
    Bare(Data),
    Computed(Vec<(String, Local)>),
}
