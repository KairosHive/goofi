//! What a share's guests are kept from. The host marks a node hidden (`node edit --hidden`); a
//! guest is then sent an opaque box in its place, at its position, and nothing of what it is: no
//! type, name, param, expression, wire, value, stage or error. A hidden sub-patch hides all it
//! holds, the box standing for the whole. Writes touching a hidden node are refused by the
//! guest's commit check (`reach::reach_node` answers `HostOnly`), and here are the reads.

use std::collections::HashSet;

use serde_json::{json, Map, Value};

use crate::doc::Op;
use crate::AppState;

/// The type a hidden node wears in a guest's document. No engine declares it.
pub const HIDDEN_TYPE: &str = "hidden";

/// The uids of the nodes `doc` keeps from guests: flagged, or inside a flagged sub-patch.
pub fn hidden_in(doc: &Value) -> HashSet<String> {
    let Some(nodes) = doc["nodes"].as_object() else { return HashSet::new() };
    let flagged = |uid: &str| nodes.get(uid).is_some_and(|r| r["hidden"] == Value::Bool(true));
    if !nodes.keys().any(|u| flagged(u)) {
        return HashSet::new();
    }
    nodes
        .keys()
        .filter(|uid| {
            let mut at = Some(uid.as_str());
            // Bounded by the count: a scope chain the patch never holds as a cycle ends anyway.
            for _ in 0..=nodes.len() {
                let Some(u) = at else { return false };
                if flagged(u) {
                    return true;
                }
                at = nodes.get(u).and_then(|r| r["scope"].as_str());
            }
            false
        })
        .cloned()
        .collect()
}

/// The document as a guest is sent it: each hidden node an opaque box where it sits, unless a
/// hidden sub-patch already stands for it; no wire that touches one; no declaration of a type
/// only hidden nodes use. With nothing hidden, it is the document itself.
pub fn view(doc: &Value, hidden: &HashSet<String>) -> Value {
    if hidden.is_empty() {
        return doc.clone();
    }
    let mut out = Map::new();
    for (root, value) in doc.as_object().into_iter().flatten() {
        let kept = match root.as_str() {
            "nodes" => Value::Object(nodes_view(value, hidden)),
            "links" => Value::Object(
                value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, l)| ![&l["node_out"], &l["node_in"]].iter().any(|u| u.as_str().is_some_and(|u| hidden.contains(u))))
                    .map(|(k, l)| (k.clone(), l.clone()))
                    .collect(),
            ),
            "types" => {
                let used = |shown: bool| -> HashSet<&str> {
                    doc["nodes"].as_object().into_iter().flatten().filter(|(u, _)| hidden.contains(*u) != shown).filter_map(|(_, r)| r["type"].as_str()).collect()
                };
                let (shown, kept_from) = (used(true), used(false));
                Value::Object(
                    value
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(ty, _)| shown.contains(ty.as_str()) || !kept_from.contains(ty.as_str()))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                )
            }
            _ => value.clone(),
        };
        out.insert(root.clone(), kept);
    }
    Value::Object(out)
}

fn nodes_view(nodes: &Value, hidden: &HashSet<String>) -> Map<String, Value> {
    let mut out = Map::new();
    for (uid, rec) in nodes.as_object().into_iter().flatten() {
        if !hidden.contains(uid) {
            out.insert(uid.clone(), rec.clone());
            continue;
        }
        let scope = rec["scope"].as_str();
        if scope.is_some_and(|s| hidden.contains(s)) {
            continue;
        }
        let mut stub = json!({ "type": HIDDEN_TYPE, "name": "", "pos": rec["pos"].clone() });
        if let Some(scope) = scope {
            stub["scope"] = json!(scope);
        }
        out.insert(uid.clone(), stub);
    }
    out
}

/// The guests' copy of the document, kept beside the host's while a share is open: what each
/// change sends them is the difference between two of its views.
pub struct GuestDoc {
    state: Value,
    version: u64,
    hidden: HashSet<String>,
}

impl GuestDoc {
    pub fn of(doc: &Value, version: u64) -> GuestDoc {
        let hidden = hidden_in(doc);
        GuestDoc { state: view(doc, &hidden), version, hidden }
    }

    pub fn state(&self) -> (u64, Value) {
        (self.version, self.state.clone())
    }

    pub fn hidden(&self) -> &HashSet<String> {
        &self.hidden
    }

    /// The host's document moved from `from` to `v` by `ops` and now reads `doc`: the ops that
    /// take the guests' copy along. While nothing is or was hidden they are the host's own.
    pub fn follow(&mut self, doc: &Value, v: u64, ops: &[Op]) -> Vec<Op> {
        let out = if self.hidden.is_empty() && !ops.iter().any(touches_hidden) {
            crate::doc::apply_ops(&mut self.state, ops);
            ops.to_vec()
        } else {
            self.hidden = hidden_in(doc);
            let next = view(doc, &self.hidden);
            let ops = crate::doc::diff(&self.state, &next);
            self.state = next;
            ops
        };
        self.version = v;
        out
    }
}

/// Whether an op can hide a node: it writes a record's `hidden`, or a record whole.
fn touches_hidden(op: &Op) -> bool {
    let Op::Put { path, value } = op else { return false };
    match path.as_slice() {
        [root] if root == "nodes" => value.as_object().into_iter().flatten().any(|(_, r)| r["hidden"] == Value::Bool(true)),
        [root, _] if root == "nodes" => value["hidden"] == Value::Bool(true),
        [root, _, field, ..] if root == "nodes" => field == "hidden",
        _ => false,
    }
}

/// The reads that name what a node is wired to, in text: a guest's while nothing is hidden.
const TEXT_READS: &[&str] = &["node state", "node snapshot", "nodes inspect"];

/// Whether a guest's read may run while the host hides part of the patch.
pub fn guard_read(state: &AppState, op: &str, payload: &Value) -> Result<(), String> {
    let g = state.graph();
    if !g.any_hidden() {
        return Ok(());
    }
    if TEXT_READS.contains(&op) {
        return Err(format!("`{op}` is refused: the host keeps part of this patch from guests, and this read names what it is wired to"));
    }
    if op == "nodes copy" {
        let named: Vec<goofi_graph::Uid> = payload["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str())
            .filter_map(|n| crate::ops::NodeRef(n.to_string()).resolve(&g).ok())
            .collect();
        let within = |u: goofi_graph::Uid| {
            let mut at = Some(u);
            for _ in 0..=named.len() + 64 {
                let Some(x) = at else { return false };
                if named.contains(&x) {
                    return true;
                }
                at = g.scope_of(x);
            }
            false
        };
        let copied: Vec<goofi_graph::Uid> = g.all_uids().into_iter().filter(|u| within(*u)).collect();
        let fed_by_hidden = g.links_view().iter().any(|l| copied.contains(&l.node_in) && g.hidden(l.node_out));
        if copied.iter().any(|u| g.hidden(*u)) || fed_by_hidden {
            return Err("`nodes copy` is refused: what it copies holds, or is fed by, a node the host keeps from guests".into());
        }
    }
    Ok(())
}

/// Whether a guest may open a stream on `node`, by uid or name: never on one the host keeps
/// from guests.
pub fn may_stream(state: &AppState, node: &str) -> bool {
    let g = state.graph();
    !g.any_hidden() || crate::ops::NodeRef(node.to_string()).resolve(&g).map_or(true, |u| !g.hidden(u))
}

/// The per-node runtime a guest is sent: none of a hidden node's.
pub fn scrub(event: &mut Value, hidden: &HashSet<String>) {
    let payload = &mut event["payload"];
    for map in ["nodes", "stats"] {
        if let Some(m) = payload.get_mut(map).and_then(Value::as_object_mut) {
            m.retain(|uid, _| !hidden.contains(uid));
        }
    }
}

/// Whether a per-node event is about a node a guest is kept from.
pub fn about_hidden(event: &Value, hidden: &HashSet<String>) -> bool {
    event["payload"]["node"].as_str().is_some_and(|u| hidden.contains(u))
}

/// A history label as a guest is shown it: a guest's step by name, the host's as the host's, for
/// a label may name a node the host keeps from guests.
pub fn label(label: Option<&str>, by_guest: bool) -> Option<String> {
    label.map(|l| if by_guest { l.to_string() } else { "the host's step".to_string() })
}

/// A reply to a guest, with what names the host's machine put out of it: the name of every node
/// the host keeps from guests, which an op's answer or refusal may name, and the host's own
/// folders, which a variable or an error may spell.
pub fn redact(state: &AppState, result: Result<Value, String>) -> Result<Value, String> {
    let mut words: Vec<(String, &str)> = Vec::new();
    {
        let g = state.graph();
        if g.any_hidden() {
            words.extend(g.all_uids().into_iter().filter(|u| g.hidden(*u)).filter_map(|u| g.name(u).map(str::to_string)).filter(|n| !n.is_empty()).map(|n| (n, "(hidden)")));
        }
        let home = g.variables().get("system.goofi_home").and_then(|v| v.as_str().ok().map(str::to_string));
        words.extend(home.map(|h| (h, "(the host's goofi folder)")));
    }
    if let Some(home) = std::env::var_os("HOME").map(|h| h.to_string_lossy().to_string()).filter(|h| h.len() > 1) {
        words.push((home, "(the host's home)"));
    }
    if words.is_empty() {
        return result;
    }
    // The longest first, so a word inside another is not left half-said.
    words.sort_by_key(|(w, _)| std::cmp::Reverse(w.len()));
    let scrub = |text: &str| words.iter().fold(text.to_string(), |t, (w, said)| t.replace(w.as_str(), said));
    fn walk(v: &mut Value, scrub: &dyn Fn(&str) -> String) {
        match v {
            Value::String(s) => *s = scrub(s),
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, scrub)),
            Value::Object(o) => o.values_mut().for_each(|x| walk(x, scrub)),
            _ => {}
        }
    }
    match result {
        Ok(mut v) => {
            walk(&mut v, &scrub);
            Ok(v)
        }
        Err(e) => Err(scrub(&e)),
    }
}

/// Whether a guest may open a stream on `slot` of the variables: never on the host's machine's.
pub fn may_stream_variable(slot: &str) -> bool {
    !crate::guest::host_variable(slot)
}
