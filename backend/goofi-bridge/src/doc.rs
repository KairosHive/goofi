//! `GraphDoc` — goofi's control-plane document, and the deltas that keep a browser replica equal
//! to it: path operations, each a `put` of one value at a path or a `del` of the path.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One step of a delta. A path descends the document's maps, `[root, key, …]`, to the value it
/// moves: a `put` lands a value there, a `del` removes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    Put { path: Vec<String>, value: Value },
    Del { path: Vec<String> },
}

/// The ops that take `before` to `after` under `path`, as deep as the maps go: a map whose kept keys
/// stay in order is descended, so a moved literal rides alone; any other value is re-sent whole.
/// The ops that take a whole document `before` to `after`.
pub fn diff(before: &Value, after: &Value) -> Vec<Op> {
    let mut ops = Vec::new();
    diff_into(&mut ops, Vec::new(), before, after);
    ops
}

fn diff_into(ops: &mut Vec<Op>, path: Vec<String>, before: &Value, after: &Value) {
    let at = |key: &str| path.iter().cloned().chain([key.to_string()]).collect::<Vec<_>>();
    match (before.as_object(), after.as_object()) {
        // Per-key ops keep old keys in place and append new ones; any other order goes whole.
        (Some(b), Some(a)) if keeps_order(b, a) => {
            for (key, v) in a {
                match b.get(key) {
                    Some(bv) if bv == v => {}
                    Some(bv) => diff_into(ops, at(key), bv, v),
                    None => ops.push(Op::Put { path: at(key), value: v.clone() }),
                }
            }
            for key in b.keys().filter(|k| !a.contains_key(*k)) {
                ops.push(Op::Del { path: at(key) });
            }
        }
        // Two maps whose keys moved are equal to `Map`, which holds no order: a reorder goes whole.
        (Some(_), Some(_)) => ops.push(Op::Put { path, value: after.clone() }),
        _ if before == after => {}
        _ => ops.push(Op::Put { path, value: after.clone() }),
    }
}

/// Whether per-key ops on `before` leave its keys in `after`'s order.
fn keeps_order(before: &Map<String, Value>, after: &Map<String, Value>) -> bool {
    let kept = before.keys().filter(|k| after.contains_key(*k));
    let added = after.keys().filter(|k| !before.contains_key(*k));
    kept.chain(added).eq(after.keys())
}

/// Apply ops in place. A `put` makes the maps on its way; a `del` of what is absent is nothing.
pub fn apply_ops(target: &mut Value, ops: &[Op]) {
    for op in ops {
        match op {
            Op::Put { path, value } => {
                let mut cur = &mut *target;
                for seg in path {
                    if !cur.is_object() {
                        *cur = Value::Object(Map::new());
                    }
                    cur = cur.as_object_mut().expect("just made it an object").entry(seg.clone()).or_insert(Value::Null);
                }
                *cur = value.clone();
            }
            Op::Del { path } => {
                let Some((last, parents)) = path.split_last() else {
                    *target = Value::Object(Map::new());
                    continue;
                };
                let mut cur = Some(&mut *target);
                for seg in parents {
                    cur = cur.and_then(|c| c.get_mut(seg));
                }
                if let Some(m) = cur.and_then(Value::as_object_mut) {
                    m.shift_remove(last);
                }
            }
        }
    }
}

/// The control-plane document, and the version every change advances.
pub struct GraphDoc {
    state: Value,
    version: u64,
}

impl GraphDoc {
    /// Born with the keyed roots alone: a type's declaration and a node's record are each put
    /// under its own key, and every other root arrives whole with the first projection.
    pub fn new() -> GraphDoc {
        GraphDoc { state: serde_json::json!({ "types": {}, "nodes": {} }), version: 0 }
    }

    /// The types the document declares: the ones the patch used when it was last projected.
    pub fn types(&self) -> impl Iterator<Item = &str> {
        self.state["types"].as_object().into_iter().flat_map(|m| m.keys().map(String::as_str))
    }

    pub fn to_json(&self) -> Value {
        self.state.clone()
    }

    /// The document as it stands, unclone.
    pub fn state(&self) -> &Value {
        &self.state
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// Take the document to what the graph projected since the last time, answering the ops that
    /// get a replica there, or `None` when nothing changed; the version advances only on a real
    /// change. A changed record is diffed against the one held, so a moved literal rides alone.
    pub fn apply_projection(&mut self, projection: goofi_graph::Projection) -> Option<Vec<Op>> {
        let mut ops = Vec::new();
        // A type before the node that uses it: a replica reads the declaration as the node lands.
        for (root, records) in [("types", &projection.types), ("nodes", &projection.nodes)] {
            for (key, record) in records {
                let path = vec![root.to_string(), key.clone()];
                let held = self.state.get(root).and_then(|n| n.get(key));
                match (held, record) {
                    (Some(before), Some(after)) => diff_into(&mut ops, path, before, after),
                    (None, Some(after)) => ops.push(Op::Put { path, value: after.clone() }),
                    (Some(_), None) => ops.push(Op::Del { path }),
                    (None, None) => {}
                }
            }
        }
        for (root, after) in &projection.roots {
            let path = vec![root.to_string()];
            match self.state.get(*root) {
                Some(before) => diff_into(&mut ops, path, before, after),
                None => ops.push(Op::Put { path, value: after.clone() }),
            }
        }
        if ops.is_empty() {
            return None;
        }
        apply_ops(&mut self.state, &ops);
        self.version += 1;
        Some(ops)
    }
}

impl Default for GraphDoc {
    fn default() -> GraphDoc {
        GraphDoc::new()
    }
}
