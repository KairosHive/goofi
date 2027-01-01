//! One node, several nodes, and the wires between them.

use serde_json::{json, Value};

use super::{op, Any, EffectOp, Endpoint, NodeRef, ParamAddr, ReadOp, WriteOp};
use crate::{inspect, named, schemas, vocab, AppState, Caller, Txn};
use goofi_graph::{Graph, Uid};

op!(State, "node state", 1, StateArgs {
    pub node: NodeRef,
    pub slot: Option<String>,
    pub params: Option<bool>,
    pub error: Option<bool>,
},
    "Read one node: its params (values, ranges, expression bindings), each output slot's name and kind and whether the node is emitting on it, and its error. `slot` narrows to one output; `--no-params` and `--no-error` drop a section. The FRAMES are not here: `node snapshot` reads one raw, and `/data/<node>/<slot>` streams them exactly as a viewer sees them.",
    "{text: string}");

op!(Snapshot, "node snapshot", 1, SnapshotArgs {
    pub output: Endpoint,
    pub raw: Option<bool>,
},
    "The output's latest frame, once — the analysis read, addressed `node/slot`. A facade or a boundary port resolves to the stream behind it, exactly as a viewer's does. It reads the cache the slot's reducer already keeps, so it never wakes the node and never touches the viewers' shared stream. An ARRAY answers its shape and its range, which is what tells silence from signal; `--raw` answers the numbers themselves as base64 NPY. STRING and TABLE answer plain JSON, a table's ARRAY members reading the same way. A slot asked about before anything was cached answers `{frame: null}` with the reason — asking is also what opens the slot's feed, so ask again after the node's next emit.",
    "{meta, shape, range: {min, max, mean}} for ARRAY, or {meta, npy_b64} under `--raw`; {meta, value} for STRING/TABLE; {frame: null, reason} before the first cached frame");

op!(Add, "node add", 1, AddArgs {
    #[serde(rename = "type")]
    pub ty: String,
    pub pos: Option<[f64; 2]>,
    pub name: Option<String>,
    pub inst_id: Option<NodeRef>,
    pub member_uid: Option<NodeRef>,
    pub param: Option<Vec<Value>>,
},
    "Create a node of `type`. `inst_id` births it inside that sub-patch; absent = root. `pos` is flow px on the 24 px grid the canvas draws; leave it out and the manager packs the node right of the one added before it, in its row, so a chain of adds runs left to right and nothing overlaps — `nodes arrange` then lays the whole scope out by dataflow. `name` is a letter then letters or digits and not a Python keyword — one that is taken or illegal is refused, never silently swapped — and an omitted one is minted. Each `--param` is one birth param, self-addressed: `{\"name\": \"group/param\", …}` carrying `node param edit`'s fields — inside a JSON flag under bash, spell nested strings with ESCAPED double quotes (`\"nd(\\\"other\\\").out.sfreq\"`); a single-quoted `nd('x')` inside a single-quoted shell token loses its quotes silently. `member_uid` asks for a CHOSEN uid, so a caller rebuilding a graph it already knows — or wiring a batch it is still building — keeps its uid-keyed bindings; naming one the patch already holds answers with that node rather than a second one.\n\n\
                   The boundary types ({boundary_types}) create a PORT of the sub-patch named by `inst_id`, which is required for them. A port is a node in every way an op can see — it is named, moved, wired and removed by the same ops — but it never runs, so it takes no params. To COPY a node rather than build one, read it with `nodes copy` and put it back with `nodes paste`.",
    "{name, uid, input_slots, output_slots, params} — the node as born, so it can be wired and tuned without a follow-up read. `name` is what every op and nd() address it by; the uid is for a caller keying its own records.");

op!(Edit, "node edit", 1, EditArgs {
    pub node: NodeRef,
    pub name: Option<String>,
    pub pos: Option<[f64; 2]>,
    pub viewer: Option<Vec<Value>>,
},
    "Edit a node's own record: rename it, move it, set viewers — any of them, in one step and one undo. An omitted field is left alone. Params are `node param edit`'s. A sub-patch boundary port takes every field: its name is in the one namespace nd() reads, so a collision is refused exactly as a leaf's is, and its `value` slot takes a viewer exactly as a leaf's output does.\n\n\
                   A `name` is a letter then letters or digits, and not a Python keyword, for every kind of node. An expression reads a name as an ATTRIBUTE — a sub-patch's slot in `nd('chain').out.drain` — so one that cannot be read there breaks every source naming it, and the rewrite that follows the NEXT rename can no longer find what it broke.\n\n\
                   Each `--viewer` is one slot's inline view, `{\"slot\": \"out\", \"kind\": …, \"settings\": …}`, merged slot by slot so only the slots named move; `{\"slot\": \"out\", \"clear\": true}` removes that slot's stored view. `kind` is one of: {viewer_kinds}.",
    "{ok: true, name} — the node's name as it now stands");

op!(ParamEdit, "node param edit", 2, ParamEditArgs {
    pub node: NodeRef,
    pub param: ParamAddr,
    pub value: Option<Any>,
    pub expression: Option<String>,
    pub mode: Option<String>,
},
    "Set ONE param, addressed `group/param` — or ONE element of a vector param, `group/param[2]`, whose literal is that dimension and whose source drives that dimension alone, over whatever the whole param's source gives the others. A vector's `value` is a list, as JSON or as bare numbers `1 0 0 1`; one number fills every element. A vector's `expression` given as a Python LIST of its length, `[t, 0, 0, 1]`, is one expression per element, each on its own; any other expression drives the whole param and gives a list. `value` is coerced to the param's declared type — a fraction into an int rounds, a text that reads as no number is refused; the declared min/max are the editor's range, NOT a clamp. A param has ONE active source, named by `mode`: `constant` (the value) or `expression` (Python over nd(), variables and me). A BARE expression — one target, an optional index: `nd('level')`, `nd('osc').out.sig`, `nd('midi').out.cc[74]`, `variables.desk.gain` — never enters Python: the engine copies that frame or element as it comes, at the producer's rate, and on the audio plane reads an audio output at audio rate. Anything around the target is evaluated on the node's own thread right before each run, at the run's time. Giving an `expression` implies its mode, so binding one is a single flag; the text is RETAINED across a mode switch, an empty text clears it, and a mode given alone edits what is already there. A `value` on a driven param switches it to `constant`. A param edit never runs a node: a signal node runs on `common.autotrigger`, on a frame at a triggering input, or on the `common.trigger` pulse.",
    "{value, error} — the value as STORED, with its bind error: a compile failure or an unknown producer.");

op!(ParamRequest, "node param request", 2, ParamRequestArgs {
    pub node: NodeRef,
    pub param: ParamAddr,
    pub request: String,
},
    "One request to a node's own thread, addressed `group/param`: `refresh` asks a refreshable string param (a device or stream picker) to re-enumerate its options — read them back with `node state`; a node is born with each such list read once, and a refresh of an audio device picker tries a device that failed its open once more; `pulse` fires a pulse param once: a reset, a trigger, a clear. A request holds no value, so it is never an edit of the document, and this reply only says it was dispatched.",
    "{ok: true} — the request was dispatched to the node's own thread");

op!(Remove, "node remove", 1, RemoveArgs {
    pub node: NodeRef,
},
    "Delete whatever `node` names — a leaf, a boundary port or a whole sub-patch. A sub-patch takes everything inside it, to any depth: nested sub-patches, their members and their ports. A port of an enclosing sub-patch that exposed the deleted node STAYS, unwired — a port is a node, and it outlives what was behind it exactly as an unconnected node outlives the cable it lost. Idempotent: a uid naming no node succeeds having deleted nothing, and says so.",
    "{removed: bool} — false when it named nothing");

op!(Baseline, "node baseline", 1, BaselineArgs {
    pub node: NodeRef,
},
    "Take the touched filter's zero point to be what this node holds NOW — what the inspector's Clear button does. A param reads as touched when its value or its expression differs from that zero, and with no zero recorded the zero is the type's own declared default. A plugin's declared default is its FACTORY default, so loading a preset moves hundreds of params at once and the filter that exists to show the few in play fills with everything the preset moved; this is how that is reset to the few that follow. It edits no param and breaks no binding: an expression keeps driving exactly as it did, and the Expression filter still finds it. Undoable.",
    "{ok: true, cleared: int} — how many params the new zero point covers");

op!(Restart, "node restart", 1, RestartArgs {
    pub node: NodeRef,
},
    "Respawn a node in place, keeping its uid, name, params, links and scope. Recovery, not an edit — `setup()` runs again.",
    "{ok: true}");

op!(Editor, "node editor", 1, EditorArgs {
    pub node: NodeRef,
    pub show: Option<bool>,
},
    "Open a node's own editor window — a plugin's GUI — on the machine goofi runs on, never in the page; `--no-show` closes it. Only a type whose palette row says `editor: true` has one, and a machine with no display has none.",
    "{changed: bool} — false when the editor was already open, or already closed");

op!(NodesInspect, "nodes inspect", 1, NodesInspectArgs {
    pub scope: Option<NodeRef>,
},
    "Read one scope as a mermaid flowchart — nodes, sub-patches, boundary ports and wires. A node's mermaid id is its NAME, which is what every other op takes. No arg = the root scope. Scope-wide and nothing more: what is broken is the whole patch's business, so `session status` answers that.",
    "{text: string}");

op!(NodesCopy, "nodes copy", 1, NodesCopyArgs {
    pub nodes: Vec<NodeRef>,
},
    "Read `nodes` and everything they hold — a sub-patch's members, their ports and the nested sub-patches below them, to any depth — as a fragment. `links` holds the cables with BOTH ends in the fragment; `inputs` holds the cables that feed it from a node outside. The shape is the `.gfi`'s own beside `inputs` and `origin`, so a fragment is a patch's worth of nodes in the format a patch is written in, and `nodes paste` is what puts one back.",
    "{doc: {nodes, links, inputs, origin}} — the fragment: node records keyed by uid, links keyed by `out.slot>in.slot`, each outside cable as a link with its source's `name`, and the patch it was read from");

op!(NodesPaste, "nodes paste", 0, NodesPasteArgs {
    pub doc: Value,
    pub pos: Option<[f64; 2]>,
    pub inst_id: Option<NodeRef>,
},
    "Add a `nodes copy` fragment on FRESH uids and fresh names, so it lands beside whatever it was copied from rather than colliding with it. `pos` shifts the whole fragment by that offset; `inst_id` puts its roots inside that sub-patch, absent = root. A record naming a scope that is IN the fragment keeps the shape it was copied with. Every input keeps its cable: a source in the fragment is its copy, a source outside is the original node. An outside cable is dropped in another patch, or where the target sub-patch cannot reach its source. A boundary port copied without its sub-patch lands as a port of `inst_id`, and is dropped at the root, where there is no sub-patch for it to be a port of. One command, so it is one undo step.",
    "{rename: {old_uid: new_uid}, warnings: string[]} — every record's uid in the fragment mapped to the one it was created at, and what the paste dropped");

op!(NodesGroup, "nodes group", 1, NodesGroupArgs {
    pub nodes: Vec<NodeRef>,
    pub pos: Option<[f64; 2]>,
},
    "Collapse nodes into a new sub-patch, returning it. `nodes` must share one scope, and one of them may itself be a sub-patch. Every stream that ends up CROSSING the new boundary gets a port to carry it, so nothing is disconnected and nothing stops running: one port per member output, whatever it feeds outside, and one per wire coming in, so a multi input keeps every wire and its wire order. A boundary port among `nodes` stays a port of the sub-patch it is in. `pos` places the sub-patch; absent, it takes the middle of its members.",
    "{name, inst_id} — the sub-patch as born; `name` is what every op takes, `inst_id` the uid behind it");

op!(NodesArrange, "nodes arrange", 0, NodesArrangeArgs {
    pub inst_id: Option<NodeRef>,
},
    "Lay out every node of one scope by dataflow: each group of linked nodes on its own, the groups stacked top to bottom in the order of their first node, so two flows never share rows. In a group, a column per depth, left to right. In a column a node sits on the row where its lead cable runs level, port to port: the cable from the nearest column into its topmost wired input. Nodes that want one place stack downward, so what one node feeds stacks in the order of its outputs. Only links join a group; a param expression does not. All on the canvas's 24 px grid with clear cells between. `inst_id` names the sub-patch; absent = root. The ◇ button on the canvas is this op. One undo step.",
    "{moved: n} — how many nodes changed place");

op!(NodesUngroup, "nodes ungroup", 1, NodesUngroupArgs {
    pub subpatch: NodeRef,
},
    "Dissolve a sub-patch, returning its members to the parent scope. Its ports go with it, and the two halves of every wire they carried are one wire again, in the place it held in its input's wire order; a wire that ran straight through, from an IN port to an OUT port, is joined across both. A panel that showed the sub-patch or one of its ports shows nothing.",
    "{ok: true}");

op!(LinkAdd, "link add", 2, LinkAddArgs {
    pub from: Endpoint,
    pub to: Endpoint,
    pub at: Option<u32>,
    pub convert: Option<bool>,
    pub pos: Option<[f64; 2]>,
},
    "Wire `from` (an output, as `node/slot`) to `to` (an input). Refuses a dtype mismatch, naming both ends; refuses an end that names no node — so a reply means the wire is really there. An input takes one wire, and a second one replaces the first; a MULTI input takes many, and hands its node their frames in WIRE ORDER, the order they were connected in. `at` places the wire in that order, counted from 0 — naming a wire that is already there moves it to `at`, and without `at` such a wire is left where it is.\n\n\
                   A bare wire joins two slots of one dtype. `--convert` lets a wire between two PLANES through: ARRAY, AUDIO and TEXTURE each have a seam node on the other two engines (`audio:SignalIn`, `graphics:AudioIn`, …), and the manager adds that node at `pos`, or between the two ends, and wires through it.\n\n\
                   A link never crosses a sub-patch boundary, and the two acts that look like it are ordinary links in different scopes. From the OUTSIDE you wire a node to the sub-patch's facade, naming a port by its name or uid as the slot; the wire is stored against the PORT, whether or not anything is behind it yet. From the INSIDE you wire a port to a member, both of them in that sub-patch. A port carries one slot, `value`, on both of its sides, and one wire on its fed side.",
    "{from, to, dtype, at, converter?} — the wire as made, both ends named, with a facade endpoint resolved to the PORT it named; `at` is its place in the input's wire order; `converter` names the seam node a `--convert` added.");

op!(LinkMove, "link move", 2, LinkMoveArgs {
    pub from: Endpoint,
    pub to: Endpoint,
    pub new_from: Option<Endpoint>,
    pub new_to: Option<Endpoint>,
    pub convert: Option<bool>,
    pub pos: Option<[f64; 2]>,
},
    "Move the wire `from` → `to` onto another output (`new_from`), another input (`new_to`), or both, as one act. A wire that keeps its input keeps its place in that input's wire order, so putting a node into a wire, or swapping its source, does not reorder a multi input; on a new input it is last, and an input that takes one wire gives up the one it held. `--convert` and `pos` are `link add`'s. Refuses a wire that is not there.",
    "{from, to, at, converter?} — the wire as it now stands");

op!(LinkRemove, "link remove", 2, LinkRemoveArgs {
    pub from: Endpoint,
    pub to: Endpoint,
},
    "Remove one wire, addressed by both of its endpoints — a boundary port's inner wire included. Idempotent, like `node remove`.",
    "{removed: bool} — false when there was no such wire");

impl ReadOp for State {
    fn run(tx: &mut Txn, a: StateArgs) -> Result<Value, String> {
        let uid = a.node.resolve(&tx.g)?;
        let text = inspect::node(&tx.g, uid, a.slot.as_deref(), a.params.unwrap_or(true), a.error.unwrap_or(true))?;
        Ok(json!({ "text": text }))
    }
}

impl ReadOp for Snapshot {
    fn run(tx: &mut Txn, a: SnapshotArgs) -> Result<Value, String> {
        // The address resolves exactly as a viewer's does: a facade or a port names the stream
        // BEHIND it, and one with nothing behind it yet is the unwired state, never an error.
        let key = match a.output.0.strip_prefix("variables/") {
            // The patch's own producer: a variable by name, held whole.
            Some(name) => match tx.g.variables().contains(name) {
                true => Some((goofi_graph::Uid::VARIABLES, name.to_string())),
                false => return Err(format!("no variable `{name}`")),
            },
            None => {
                let (uid, slot) = a.output.resolve(&tx.g, "output")?;
                if !tx.g.exists(uid) {
                    return Err(format!("no node {}", named(&tx.g, uid)));
                }
                let slot = vocab::resolve_slot(&tx.g, uid, &slot)?;
                crate::stream_behind(&tx.g, uid, &slot)
            }
        };
        let Some(key) = key else {
            return Ok(json!({
                "frame": null,
                "reason": "nothing is behind this port yet — wire its inside, then ask again",
            }));
        };
        match tx.state.reducers.latest(key) {
            Some(d) => Ok(frame_json(&d, a.raw.unwrap_or(false))),
            None => Ok(json!({
                "frame": null,
                "reason": "nothing cached for this slot yet — its feed is now open, so ask again \
                           after the node's next emit",
            })),
        }
    }
}

/// A frame as the snapshot answers it: an ARRAY as its shape and range unless `raw` asks for the
/// numbers, STRING as its text, TABLE recursing.
fn frame_json(d: &goofi_core::Data, raw: bool) -> Value {
    let meta = goofi_core::meta_json(d.meta());
    match d.value() {
        goofi_core::Value::Array(s) if raw => {
            use base64::Engine;
            let npy = base64::engine::general_purpose::STANDARD
                .encode(goofi_record::npy::bytes(s.shape(), s.as_bytes()));
            json!({ "meta": meta, "npy_b64": npy })
        }
        goofi_core::Value::Array(s) => json!({ "meta": meta, "shape": s.shape(), "range": range_json(s) }),
        goofi_core::Value::Str(s) => json!({ "meta": meta, "value": &**s }),
        goofi_core::Value::Texture(t) => json!({ "meta": meta, "texture_size": t.size() }),
        goofi_core::Value::Functional(code) => json!({ "meta": meta, "functional_bytes": code.len() }),
        goofi_core::Value::Table(t) => json!({ "meta": meta,
            "value": Value::Object(t.iter().map(|(k, v)| (k.clone(), frame_json(v, raw))).collect()) }),
    }
}

/// What an array holds, in three numbers — enough to tell silence from signal without the frame.
fn range_json(s: &goofi_core::ArrayStore) -> Value {
    let (min, max, sum, n) = s.values().map(f64::from).fold((f64::INFINITY, f64::NEG_INFINITY, 0.0, 0u64), |(lo, hi, sum, n), v| {
        (lo.min(v), hi.max(v), sum + v, n + 1)
    });
    match n {
        0 => Value::Null,
        n => json!({ "min": min, "max": max, "mean": sum / n as f64 }),
    }
}

impl WriteOp for Add {
    fn run(tx: &mut Txn, a: AddArgs) -> Result<Value, String> {
        // A CHOSEN uid and name, so a caller reconstructing a known graph keeps its uid-keyed
        // bindings. Not the undo path, which is manager-owned.
        let restore = a.member_uid.and_then(|m| Uid::from_hex(&m.0));
        let name = a.name.filter(|n| !n.is_empty());
        if let Some(n) = &name {
            tx.g.check_name(n, None)?;
        }
        // Never silently rooted on a bad `inst_id`: the canvas draws only the entered scope, so a
        // rooted node would be invisible exactly where the user placed it.
        let scope = a.inst_id.map(|s| s.resolve(&tx.g)).transpose()?;
        let uid = tx.g.create_node(&a.ty, restore, name.as_deref().unwrap_or(""), None, scope)?;
        // No place named: the manager packs the node as born, so its footprint is read. One
        // transaction, so the add and the move are one history entry.
        let pos = a.pos.unwrap_or_else(|| goofi_graph::canvas::place_node(&tx.g, scope, uid));
        tx.g.set_node_pos(uid, pos)?;
        // Applied UNDER THE GRAPH LOCK, so the node is born configured before the resync mirrors it
        // into the doc.
        if let Some(entries) = a.param {
            let bag = param_entries_bag(&entries)?;
            tx.g.apply_params(uid, &bag)?;
        }
        // The REPLY answers a caller with no doc replica. Read off the GRAPH, not a manifest: a
        // facade and a port have none.
        let slots = |v: Vec<(String, String, goofi_core::SlotType)>| {
            Value::Object(v.into_iter().map(|(k, _, t)| (k, json!(t.name()))).collect())
        };
        Ok(json!({
            "name": named(&tx.g, uid),
            "uid": uid.to_hex(),
            "input_slots": slots(tx.g.slots(uid, goofi_graph::subpatch::Dir::In)),
            "output_slots": slots(tx.g.slots(uid, goofi_graph::subpatch::Dir::Out)),
            "params": tx.g.params(uid).map(|p| schemas::param_value_map(&p)).unwrap_or_else(|| json!({})),
        }))
    }

    fn label(a: &AddArgs, _: &Value) -> String {
        format!("Add {}", goofi_core::node::split_type_id(&a.ty).1)
    }
}

/// `--param` entries `{name: "group/param", …fields}`, folded into the `{group: {param: fields}}`
/// bag the engine path reads.
fn param_entries_bag(list: &[Value]) -> Result<Value, String> {
    let mut bag = serde_json::Map::new();
    for e in list {
        let mut o = e.as_object().cloned().ok_or(r#"a param entry is {"name": "group/param", …}"#)?;
        let addr = match o.remove("name") {
            Some(Value::String(s)) => s,
            _ => return Err(r#"a param entry names its param: {"name": "group/param", …}"#.into()),
        };
        let (group, name) = addr.split_once('/').ok_or_else(|| format!("`{addr}` is not `group/param`"))?;
        let taken = bag
            .entry(group.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .unwrap()
            .insert(name.to_string(), Value::Object(o));
        if taken.is_some() {
            return Err(format!("`{addr}` is named twice"));
        }
    }
    Ok(Value::Object(bag))
}

impl WriteOp for Edit {
    fn run(tx: &mut Txn, a: EditArgs) -> Result<Value, String> {
        let uid = a.node.resolve(&tx.g)?;
        // Viewer entries MERGE slot by slot into the whole blob the record holds. Only the PATCH
        // is checked: a stale slot already stored is inert.
        let viewers = match &a.viewer {
            Some(entries) => {
                let patch = viewer_entries_patch(entries)?;
                vocab::check_viewers(&tx.g, uid, &patch)?;
                let mut whole = tx.g.viewers(uid).cloned().ok_or("no such node")?;
                merge_into(&mut whole, &Value::Object(patch));
                Some(whole)
            }
            None => None,
        };
        if a.name.is_none() && a.pos.is_none() && viewers.is_none() {
            return Err("give a name, pos or viewer".into());
        }
        tx.key(format!("node {}", uid.0));
        if let Some(name) = &a.name {
            // The runtime `error` is doc-invisible, so echo every referrer a rename rewrote.
            for r in tx.g.rename_node(uid, name)? {
                tx.echo(r);
            }
        }
        if let Some(pos) = a.pos {
            tx.g.set_node_pos(uid, pos)?;
        }
        if let Some(v) = viewers {
            tx.g.set_node_viewers(uid, v)?;
        }
        Ok(json!({ "ok": true, "name": named(&tx.g, uid) }))
    }

    fn label(a: &EditArgs, o: &Value) -> String {
        let name = o["name"].as_str().unwrap_or(&a.node.0);
        match (&a.name, &a.pos) {
            (Some(_), _) => format!("Rename to {name}"),
            (None, Some(_)) => format!("Move {name}"),
            _ => format!("Set view on {name}"),
        }
    }
}

/// Merge `patch` into `target`: an object merges into an object, `null` removes a key, anything
/// else replaces — how a viewer edit folds into the blob a node wears.
fn merge_into(target: &mut Value, patch: &Value) {
    let Value::Object(p) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(serde_json::Map::new());
    }
    let t = target.as_object_mut().expect("just made it an object");
    for (k, pv) in p {
        if pv.is_null() {
            t.shift_remove(k);
        } else {
            merge_into(t.entry(k.clone()).or_insert(Value::Null), pv);
        }
    }
}

/// `--viewer` entries `{slot, …view}` — or `{slot, clear: true}` — as the merge patch the stored
/// blob takes, where clearing is the patch's `null`.
fn viewer_entries_patch(list: &[Value]) -> Result<serde_json::Map<String, Value>, String> {
    let mut patch = serde_json::Map::new();
    for e in list {
        let mut o = e
            .as_object()
            .cloned()
            .ok_or(r#"a viewer entry is {"slot", …} or {"slot", "clear": true}"#)?;
        let slot = match o.remove("slot") {
            Some(Value::String(s)) => s,
            _ => return Err("a viewer entry names its slot".into()),
        };
        let taken = match o.remove("clear") {
            Some(Value::Bool(true)) => patch.insert(slot.clone(), Value::Null),
            None => patch.insert(slot.clone(), Value::Object(o)),
            _ => return Err("`clear` is only ever true — omit it to set".into()),
        };
        if taken.is_some() {
            return Err(format!("slot `{slot}` is named twice"));
        }
    }
    Ok(patch)
}

impl WriteOp for ParamEdit {
    fn run(tx: &mut Txn, a: ParamEditArgs) -> Result<Value, String> {
        let uid = a.node.resolve(&tx.g)?;
        let (group, name) = a.param.split()?;
        let given = [
            ("value", a.value.map(|v| v.0)),
            ("expression", a.expression.map(Value::String)),
            ("mode", a.mode.map(Value::String)),
        ];
        let entry: serde_json::Map<String, Value> = given.into_iter().filter_map(|(key, v)| Some((key.to_string(), v?))).collect();
        // A value rides the doc patch and its error the live plane; a source edit changes the
        // descriptor, which only the echo carries.
        let describes = entry.keys().any(|k| k != "value");
        if entry.is_empty() {
            return Err("nothing to change".into());
        }
        let bag = json!({ &group: { &name: entry } });
        tx.key(format!("param {} {group}/{name}", uid.0));
        tx.g.apply_params(uid, &bag)?;
        if describes {
            tx.echo(uid);
        }
        Ok(json!({
            "value": tx.g.params(uid)
                .and_then(|p| goofi_core::node::param_dim(&p, &group, &name))
                .map(|p| goofi_graph::param_value_json(&p)),
            "error": tx.g.param_source(uid, &group, &name).and_then(|s| s.error),
        }))
    }

    fn label(a: &ParamEditArgs, _: &Value) -> String {
        let param = a.param.0.rsplit('/').next().unwrap_or(&a.param.0);
        match &a.expression {
            Some(_) => format!("Set {param} source"),
            None => format!("Set {param}"),
        }
    }
}

impl EffectOp for ParamRequest {
    /// NOT a command: a request holds no state, so there is nothing to undo. A refresh's options
    /// do not ride the reply: `node state` reports them once the hook has run.
    fn run(state: &AppState, a: ParamRequestArgs, _: &Caller) -> Result<Value, String> {
        let kind: goofi_core::node::RequestKind = serde_json::from_value(json!(a.request))
            .map_err(|_| "`request` is `refresh` or `pulse`".to_string())?;
        {
            let mut g = state.graph.lock();
            let uid = a.node.resolve(&g)?;
            let (group, name) = a.param.split()?;
            g.request(uid, &group, &name, kind)?;
        }
        if kind == goofi_core::node::RequestKind::Refresh {
            crate::resync_and_broadcast(state);
        }
        Ok(json!({ "ok": true }))
    }
}

impl WriteOp for Remove {
    const LABEL: &str = "Delete {=name}";
    fn run(tx: &mut Txn, a: RemoveArgs) -> Result<Value, String> {
        let uid = a.node.resolve(&tx.g)?;
        // A uid naming nothing succeeds; the reply says which of the two happened.
        let name = named(&tx.g, uid);
        let existed = tx.g.remove_entry(uid);
        Ok(json!({ "removed": existed, "name": name }))
    }
}

impl WriteOp for Baseline {
    const LABEL: &str = "Clear non-default on {=name}";
    fn run(tx: &mut Txn, a: BaselineArgs) -> Result<Value, String> {
        let uid = a.node.resolve(&tx.g)?;
        let baseline = tx.g.touched_baseline(uid);
        tx.g.set_node_baseline(uid, baseline)?;
        let cleared = tx.g.baseline(uid).and_then(|b| b.as_object()).map_or(0, serde_json::Map::len);
        Ok(json!({ "ok": true, "cleared": cleared, "name": named(&tx.g, uid) }))
    }
}

impl EffectOp for Restart {
    /// Recovery, not an edit: no transaction, no history entry.
    fn run(state: &AppState, a: RestartArgs, _: &Caller) -> Result<Value, String> {
        {
            let mut g = state.graph.lock();
            let uid = a.node.resolve(&g)?;
            g.restart_node(uid)?;
            // Pushed at once, so the red border lifts on the click rather than on the sweep.
            state.events.send(crate::node_stage(&g, uid));
        }
        crate::resync_and_broadcast(state);
        Ok(json!({ "ok": true }))
    }
}

impl EffectOp for Editor {
    /// Neither an edit nor recovery: a window on the machine goofi runs on, opened or closed.
    fn run(state: &AppState, a: EditorArgs, _: &Caller) -> Result<Value, String> {
        let action = {
            let mut g = state.graph.lock();
            let uid = a.node.resolve(&g)?;
            g.node_editor(uid, a.show.unwrap_or(true))?
        };
        Ok(json!({ "changed": action()? }))
    }
}

impl ReadOp for NodesInspect {
    fn run(tx: &mut Txn, a: NodesInspectArgs) -> Result<Value, String> {
        let scope = a.scope.map(|s| s.resolve(&tx.g)).transpose()?;
        Ok(json!({ "text": inspect::patch(&tx.g, scope)? }))
    }
}

impl ReadOp for NodesCopy {
    fn run(tx: &mut Txn, a: NodesCopyArgs) -> Result<Value, String> {
        let uids = NodeRef::resolve_all(&a.nodes, &tx.g)?;
        Ok(json!({ "doc": tx.g.copy(&tx.g.subtree_of(&uids)) }))
    }
}

impl WriteOp for NodesPaste {
    const LABEL: &str = "Paste nodes";
    fn run(tx: &mut Txn, a: NodesPasteArgs) -> Result<Value, String> {
        let scope = a.inst_id.map(|s| s.resolve(&tx.g)).transpose()?;
        let mut fragment: goofi_graph::doc::Fragment = serde_json::from_value(a.doc).map_err(|e| format!("doc: {e}"))?;
        let mut warnings;
        (fragment.doc, warnings) = tx.g.admit(fragment.doc, scope)?;
        let rename = tx.g.import_fragment(&fragment.doc, scope, a.pos.unwrap_or([0.0, 0.0]))?;
        warnings.extend(tx.g.link_inputs(&fragment, &rename));
        Ok(json!({ "rename": rename, "warnings": warnings }))
    }
}

impl WriteOp for NodesGroup {
    const LABEL: &str = "Group nodes";
    fn run(tx: &mut Txn, a: NodesGroupArgs) -> Result<Value, String> {
        let uids = NodeRef::resolve_all(&a.nodes, &tx.g)?;
        let pos = a.pos.unwrap_or_else(|| goofi_graph::canvas::middle(&tx.g, &uids));
        let inst = tx.g.group_nodes(&uids, pos)?;
        Ok(json!({ "name": named(&tx.g, inst), "inst_id": inst.to_hex() }))
    }
}

impl WriteOp for NodesArrange {
    const LABEL: &str = "Arrange";
    fn run(tx: &mut Txn, a: NodesArrangeArgs) -> Result<Value, String> {
        let scope = a.inst_id.map(|s| s.resolve(&tx.g)).transpose()?;
        let moves: Vec<(goofi_graph::Uid, [f64; 2])> = goofi_graph::canvas::arrange_scope(&tx.g, scope)
            .into_iter()
            .filter(|(uid, pos)| tx.g.pos(*uid) != Some(*pos))
            .collect();
        for (uid, pos) in &moves {
            tx.g.set_node_pos(*uid, *pos)?;
        }
        Ok(json!({ "moved": moves.len() }))
    }
}

impl WriteOp for NodesUngroup {
    const LABEL: &str = "Ungroup";
    fn run(tx: &mut Txn, a: NodesUngroupArgs) -> Result<Value, String> {
        let inst = a.subpatch.resolve(&tx.g)?;
        tx.g.expand_instance(inst)?;
        Ok(json!({ "ok": true }))
    }
}

/// A link endpoint, resolved: a facade address folded onto the port it names, by name or by uid.
/// Refuses one that names nothing a wire can end at — the check a caller-initiated wire gets and a
/// REPLAY does not, since a replay must converge rather than wedge the stack.
fn wirable_endpoint(g: &Graph, end: &Endpoint, which: &str) -> Result<(Uid, String), String> {
    let (uid, slot) = end.resolve(g, which)?;
    let (node, slot) = g.normalise(uid, &slot);
    if g.wirable(node) {
        return Ok((node, slot));
    }
    // A FACADE is a node that exists and simply has no port by that name — saying it names nothing
    // sends a caller looking for the wrong mistake.
    if g.is_facade(uid) {
        let ports: Vec<String> = g.ports_of(uid).into_iter().map(|p| named(g, p)).collect();
        return Err(format!("`{which}`: sub-patch `{}` has no port `{slot}` — it has: {}", named(g, uid), ports.join(", ")));
    }
    Err(format!("`{which}` names no node in this patch: {}", uid.to_hex()))
}

/// A wire as its op answers it: both ends named, its place in the input's order, its converter.
fn wire_reply(g: &Graph, (a, so): (Uid, &str), (b, si): (Uid, &str), via: Option<Uid>) -> Value {
    let mut reply = json!({
        "from": format!("{}/{so}", named(g, a)),
        "to": format!("{}/{si}", named(g, b)),
    });
    // With a converter the wire that reaches `to` leaves the converter, so its place is read there.
    let at = g.wires_into(b, si).iter().position(|l| match via {
        Some(via) => l.node_out == via,
        None => l.node_out == a && l.slot_out == so,
    });
    reply["at"] = json!(at);
    if let Some(via) = via {
        reply["converter"] = json!({ "uid": via.to_hex(), "name": named(g, via) });
    }
    reply
}

impl WriteOp for LinkAdd {
    const LABEL: &str = "Connect";
    fn run(tx: &mut Txn, a: LinkAddArgs) -> Result<Value, String> {
        let (a_uid, so) = wirable_endpoint(&tx.g, &a.from, "from")?;
        let (b_uid, si) = wirable_endpoint(&tx.g, &a.to, "to")?;
        let convert = a.convert.unwrap_or(false).then_some(a.pos);
        let via = tx.g.wire((a_uid, &so), (b_uid, &si), a.at.map(|n| n as usize), convert)?;
        // The agreed dtype gates the next link to this output.
        let dtype = vocab::output_slots(&tx.g, a_uid)
            .into_iter()
            .find(|(key, _, _)| *key == so)
            .map(|(_, _, dtype)| dtype);
        let mut reply = wire_reply(&tx.g, (a_uid, &so), (b_uid, &si), via);
        reply["dtype"] = json!(dtype);
        Ok(reply)
    }
}

impl WriteOp for LinkMove {
    const LABEL: &str = "Move cable";
    fn run(tx: &mut Txn, a: LinkMoveArgs) -> Result<Value, String> {
        let (a_uid, so) = wirable_endpoint(&tx.g, &a.from, "from")?;
        let (b_uid, si) = wirable_endpoint(&tx.g, &a.to, "to")?;
        if a.new_from.is_none() && a.new_to.is_none() {
            return Err("`link move` needs `new_from`, `new_to`, or both".into());
        }
        let (c_uid, co) = a.new_from.map(|e| wirable_endpoint(&tx.g, &e, "new_from")).transpose()?.unwrap_or((a_uid, so.clone()));
        let (d_uid, di) = a.new_to.map(|e| wirable_endpoint(&tx.g, &e, "new_to")).transpose()?.unwrap_or((b_uid, si.clone()));
        let convert = a.convert.unwrap_or(false).then_some(a.pos);
        let via = tx.g.move_link((a_uid, &so, b_uid, &si), (c_uid, &co), (d_uid, &di), convert)?;
        Ok(wire_reply(&tx.g, (c_uid, &co), (d_uid, &di), via))
    }
}

impl WriteOp for LinkRemove {
    const LABEL: &str = "Disconnect";
    fn run(tx: &mut Txn, a: LinkRemoveArgs) -> Result<Value, String> {
        // No wirable check: an end that names nothing has no wire, which is the answer.
        let (a_uid, so) = a.from.resolve(&tx.g, "from")?;
        let (b_uid, si) = a.to.resolve(&tx.g, "to")?;
        // Idempotent for the same reason `node remove` is, and answered the same way.
        let existed = tx.g.has_link(a_uid, &so, b_uid, &si);
        if existed {
            tx.g.remove_link(a_uid, &so, b_uid, &si)?;
        }
        Ok(json!({ "removed": existed }))
    }
}
