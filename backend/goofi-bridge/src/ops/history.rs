//! The vocabulary and the history: the registry read as data, completion, undo, redo, and the
//! batch that runs several steps as one.

use serde_json::{json, Value};

use super::{op, EffectOp, Handler, NoArgs, ReadOp};
use crate::{AppState, Caller, Txn};
use goofi_graph::{Flip, Graph, History};

op!(OpList, "op list", 0, OpListArgs {
    pub doc: Option<bool>,
},
    "Every op this server speaks: its name, its arguments (`!` marks a required one) and its kind — a `write` is undoable and may ride in a batch, an `effect` runs alone. Every argument is reachable as `--name value`, which is all a caller needs to write one. What an op DOES is `<op> --help`; `--doc` answers the whole vocabulary explained, which is the manual and costs like one.",
    "{ops: [{op, args, kind}]}, each row also carrying {positional, doc, result, schema} under `--doc`");

op!(OpVocabulary, "op vocabulary", 0, NoArgs,
    "The words the ops and a patch are written in, and what this goofi is: its version and protocol, the data types and what each feeds, the panel types, the viewer kinds, the sub-patch boundary types, the node tags, the control widgets, what an expression can call, and the example patches goofi ships. With `op list --doc` and `library list --full` it is everything a reference of goofi is written from.",
    "{version, protocol_version, data_types: [{name, feeds, engine_local}], panel_types: [{id, title, icon, accepts_node, doc}], default_panel_type, viewer_kinds: [{id, dtype, draws, accepts, doc}], boundary_types: [{type, dir, dtype}], boundary_slot, scope_type, tags, control_kinds: [{id, draws}], expression: {builtins: [{name, kind, scope, signature, doc, args}], math, math_constants}, examples: [{slug, label, blurb}]}");

op!(OpComplete, "op complete", 1, OpCompleteArgs {
    pub line: Option<String>,
},
    "What can come NEXT on a partial command line — the shell completion read. Each candidate is a word with a one-line doc: a group or op word mid-phrase, a flag once the op is named, or a value for a flag with a known vocabulary (a panel type, a live node's name). The line's last word, when partial, filters the candidates.",
    "{text: string} — one candidate per line, `word<TAB>doc`");

op!(Undo, "undo", 0, NoArgs,
    "Undo the last write, whoever made it: one history for every browser tab, shell and agent, so what you take back is what the patch last did.",
    "{changed: bool, context, undo: string | null, redo: string | null} — `context` is what the actor sent with the step; `undo`/`redo` are the labels now on top");

op!(Redo, "redo", 0, NoArgs,
    "Redo the last undone write.",
    "{changed: bool, context, undo: string | null, redo: string | null}");

op!(Compound, "compound", 0, CompoundArgs {
    pub ops: Value,
},
    "Run several steps in order as ONE undo step and one settled decision: viewers see no intermediate document, and the unsaved dot moves once. `ops` is a list of `{op, payload}`; a step is a read or an undoable write, and an effect is refused — it runs as its own call. A refused step takes back the ones that already landed, so the call either happens whole or not at all.\n\n\
               A read step sees the earlier steps' writes on the GRAPH — but the document settles only when the batch does, so `session state` and `session status` inside a batch answer the document the batch found. Read them after it, not inside it.",
    "the steps' own replies, as a bare JSON list in order");

/// The most steps one guest's batch holds: each step runs before the batch is checked.
pub const GUEST_STEPS: usize = 64;

impl ReadOp for OpList {
    fn run(tx: &mut Txn, a: OpListArgs) -> Result<Value, String> {
        let doc = a.doc.unwrap_or(false);
        let ops: Vec<Value> = tx.state
            .ops()
            .iter()
            .map(|o| {
                let mut row = json!({ "op": o.name, "args": o.args(), "kind": o.handler.name() });
                if doc {
                    row["positional"] = json!(o.positional);
                    row["doc"] = json!(o.doc());
                    row["result"] = json!(o.result);
                    row["schema"] = o.schema();
                }
                row
            })
            .collect();
        Ok(json!({ "ops": ops }))
    }
}

impl ReadOp for OpVocabulary {
    fn run(_tx: &mut Txn, _: NoArgs) -> Result<Value, String> {
        let mut words = crate::vocab::catalog();
        words["version"] = json!(env!("CARGO_PKG_VERSION"));
        words["protocol_version"] = json!(crate::schemas::PROTOCOL_VERSION);
        words["examples"] = crate::schemas::example_list();
        Ok(words)
    }
}

impl ReadOp for OpComplete {
    fn run(tx: &mut Txn, a: OpCompleteArgs) -> Result<Value, String> {
        let live = if tx.caller.door.guest().is_some() { crate::phrase::Live::Guest(tx.state) } else { crate::phrase::Live::Host(tx.state) };
        let rows: Vec<String> = crate::phrase::complete(&tx.state.ops(), Some(live), a.line.as_deref().unwrap_or_default())
            .into_iter()
            .map(|(word, doc)| format!("{word}\t{doc}"))
            .collect();
        Ok(json!({ "text": rows.join("\n") }))
    }
}

impl EffectOp for Undo {
    fn run(state: &AppState, _: NoArgs, caller: &Caller) -> Result<Value, String> {
        flip(state, caller, true)
    }
}

impl EffectOp for Redo {
    fn run(state: &AppState, _: NoArgs, caller: &Caller) -> Result<Value, String> {
        flip(state, caller, false)
    }
}

/// A flip's reply and tail. Only a flip that CHANGED something raises the dot: an empty stack
/// is not an edit. The reply carries the flipped entry's context and the labels now on top, and
/// every client hears the labels.
fn flip(state: &AppState, caller: &Caller, back: bool) -> Result<Value, String> {
    let mut tx = Txn::begin(state, caller, false, false);
    // One history, shared: a guest takes back or puts back its own step, never another's.
    if caller.door.guest().is_some() {
        if let Some(whose) = tx.history.next_actor(back).filter(|a| *a != caller.actor) {
            let what = if back { "undo" } else { "redo" };
            let whose = if whose.starts_with("guest-") { "another guest's" } else { "the host's" };
            return Err(format!("a guest cannot {what} {whose} step: the next one on the shared history is theirs"));
        }
    }
    let f: fn(&mut History, &mut Graph, &str) -> Flip = if back { History::undo } else { History::redo };
    let flip = f(&mut tx.history, &mut tx.g, &caller.actor);
    let (mut undo, mut redo) = tx.history.labels();
    if caller.door.guest().is_some() {
        // A guest reads the host's steps as the host's, as its history event says them.
        let (u, r) = tx.history.authors();
        let by_guest = |a: Option<&str>| a.is_some_and(|a| a.starts_with("guest-"));
        undo = crate::hide::label(undo.as_deref(), by_guest(u));
        redo = crate::hide::label(redo.as_deref(), by_guest(r));
    }
    let result = json!({ "changed": flip.changed, "context": flip.context, "undo": undo, "redo": redo });
    if flip.changed {
        tx.touch();
        tx.emit(crate::history_event(&tx.history));
    }
    tx.commit();
    Ok(result)
}

impl EffectOp for Compound {
    /// The handlers run directly, so no step re-mirrors or dirties on its own: the batch does
    /// each exactly once when it settles.
    fn run(state: &AppState, a: CompoundArgs, caller: &Caller) -> Result<Value, String> {
        let steps = a.ops.as_array().ok_or("`ops` is a list of {op, payload}")?;
        // Every row is resolved BEFORE anything lands: a Read rides for its result, a Write can be
        // taken back, and an Effect owns consequences a rollback cannot reach — refused whole.
        if caller.door.guest().is_some() && steps.len() > GUEST_STEPS {
            return Err(format!("a guest's batch is at most {GUEST_STEPS} steps"));
        }
        let mut resolved = Vec::with_capacity(steps.len());
        for (i, step) in steps.iter().enumerate() {
            let name = step.get("op").and_then(|v| v.as_str()).unwrap_or_default();
            let op = state.find_op(name).ok_or_else(|| format!("step {i}: unknown op `{name}`"))?;
            // A guest's batch is asked, step by step, what each op alone is asked.
            if let Some(g) = caller.door.guest() {
                crate::share::admit_op(name, g).map_err(|e| format!("step {i}: {e}"))?;
                let payload = step.get("payload").cloned().unwrap_or(serde_json::Value::Null);
                crate::hide::guard_read(state, name, &payload).map_err(|e| format!("step {i}: {e}"))?;
            }
            if state.plugins.has_hooks(name) {
                return Err(format!("`{name}` uses a plugin and must run alone"));
            }
            let (Handler::Read(f) | Handler::Write(f)) = op.handler else {
                return Err(format!(
                    "step {i} `{name}` is not a step — a read or an undoable write \
                     rides a batch; an effect runs as the only command"
                ));
            };
            resolved.push((op, f, step.get("payload").cloned().unwrap_or_else(|| json!({}))));
        }
        // One transaction for every step: the graph is held throughout, so nothing is delivered or
        // projected between two steps, and a refused step drops it, which takes the others back.
        let mut tx = Txn::begin(state, caller, false, true);
        let mut results = Vec::with_capacity(resolved.len());
        for (i, (op, f, arg)) in resolved.iter().enumerate() {
            match f(&mut tx, arg) {
                Ok(r) => results.push(r),
                Err(e) => return Err(format!("step {i} `{}` was refused: {e}", op.name)),
            }
        }
        tx.admit()?;
        tx.commit();
        // The steps' own replies, in order — a BARE list, the shape every batch door answers.
        Ok(Value::Array(results))
    }
}
