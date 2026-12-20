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

/// Each expression text that reads a hidden node (by `nd()` or a param of one), with how many
/// times the patch holds it: what a guest's write may not add to, by writing or by copying.
pub fn peeks(g: &goofi_graph::Graph) -> std::collections::HashMap<String, usize> {
    use goofi_graph::expr_rewrite::{rewrite, rewrite_machine, Target};
    let mut out = std::collections::HashMap::new();
    if !g.any_hidden() {
        return out;
    }
    for (site, text) in g.expression_texts() {
        let parsed = match site {
            goofi_graph::ExprSite::Machine => rewrite_machine(&text),
            _ => rewrite(&text),
        };
        let refs = parsed.map(|(_, refs)| refs).unwrap_or_default();
        let peeks = refs.iter().any(|r| match &r.target {
            Target::Node { name, .. } | Target::NodeParam { name, .. } => g.resolve_ref(name).is_some_and(|u| g.hidden(u)),
            _ => false,
        });
        if peeks {
            *out.entry(text).or_default() += 1;
        }
    }
    out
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
    // The host's expressions on what is shown may name what is hidden. A node's record keeps a
    // param group by any name, so only its sources' own fields are read there.
    let names: HashSet<String> = hidden.iter().filter_map(|u| doc["nodes"][u]["name"].as_str()).filter(|n| !n.is_empty()).map(str::to_string).collect();
    if !names.is_empty() {
        for (root, value) in out.iter_mut() {
            match root.as_str() {
                "types" => {}
                "nodes" => mask_keys(value, &names, &["expression", "error"]),
                _ => mask_spoken(value, &names),
            }
        }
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

/// The fields that hold an expression or what its bind said: where the host's text may name a
/// node it hides. A guest's own text lives in no such field that reads one (`guest::Baseline`).
const SPOKEN: &[&str] = &["expression", "interval_expression", "value_expressions", "condition", "input", "error"];

/// What a hidden node is called where an expression names it.
pub const MASKED: &str = "(hidden)";

/// `text` with every `nd('…')` that names one of `names` naming [`MASKED`] instead.
pub fn mask(text: &str, names: &HashSet<String>) -> String {
    goofi_graph::expr_rewrite::rename_refs(text, |name, _| (names.contains(name).then(|| MASKED.to_string()), None)).unwrap_or_else(|| text.to_string())
}

/// Every [`SPOKEN`] field under `v` masked. Only those: masking a string a guest wrote would say
/// whether it named a hidden node.
pub fn mask_spoken(v: &mut Value, names: &HashSet<String>) {
    mask_keys(v, names, SPOKEN)
}

/// Every field under `v` keyed by one of `keys` masked: a text, or `value_expressions`' map of
/// texts. Nothing else: a param named `expression` holds a guest's literal, which stays as written.
fn mask_keys(v: &mut Value, names: &HashSet<String>, keys: &[&str]) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| mask_keys(x, names, keys)),
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                match x {
                    Value::String(s) if keys.contains(&k.as_str()) => *s = mask(s, names),
                    Value::Object(m) if k == "value_expressions" && keys.contains(&k.as_str()) => {
                        m.values_mut().filter_map(|e| match e {
                            Value::String(s) => Some(s),
                            _ => None,
                        }).for_each(|s| *s = mask(s, names));
                    }
                    _ => mask_keys(x, names, keys),
                }
            }
        }
        _ => {}
    }
}

/// The names of the nodes the host hides.
pub fn hidden_names(g: &goofi_graph::Graph) -> HashSet<String> {
    if !g.any_hidden() {
        return HashSet::new();
    }
    g.all_uids().into_iter().filter(|u| g.hidden(*u)).filter_map(|u| g.name(u).map(str::to_string)).filter(|n| !n.is_empty()).collect()
}

/// `text` with every home folder's owner put out of it: `/home/<who>`, `/Users/<who>`,
/// `C:\Users\<who>`. By shape, never by the host's own: matching the host's would answer a
/// guest who guessed it.
pub fn unhome(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'scan: while let Some(c) = rest.chars().next() {
        for prefix in ["/home/", "/Users/", "\\Users\\"] {
            if let Some(after) = rest.strip_prefix(prefix) {
                let end = after.find(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))).unwrap_or(after.len());
                out.push_str(prefix);
                out.push_str("(someone)");
                rest = &after[end..];
                continue 'scan;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// A reply to a guest, with the host's put out of it: a hidden node's name where the host's
/// expressions spell it, where the host's goofi lives, and whose home a path runs through.
pub fn redact(state: &AppState, result: Result<Value, String>) -> Result<Value, String> {
    let names = hidden_names(&state.graph());
    fn walk(v: &mut Value) {
        match v {
            Value::String(s) => *s = unhome(s),
            Value::Array(a) => a.iter_mut().for_each(walk),
            Value::Object(o) => {
                // The host's machine's own variables say where it runs, whoever asks.
                if o.get("name").and_then(Value::as_str).is_some_and(crate::guest::host_variable) {
                    if let Some(value) = o.get_mut("value").filter(|v| v.is_string()) {
                        *value = Value::String("(the host's)".into());
                    }
                }
                o.values_mut().for_each(walk)
            }
            _ => {}
        }
    }
    match result {
        Ok(mut v) => {
            if !names.is_empty() {
                mask_spoken(&mut v, &names);
            }
            walk(&mut v);
            Ok(v)
        }
        Err(e) => Err(unhome(&e)),
    }
}

/// Whether a guest may open a stream on `slot` of the variables: never on the host's machine's.
pub fn may_stream_variable(slot: &str) -> bool {
    !crate::guest::host_variable(slot)
}
