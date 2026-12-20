//! What a guest is shown and what a guest may change. The op table in [`crate::share`] answers
//! WHICH ops a guest may call; this module answers what the patch looks like through the guest
//! door, and whether what a guest's write did to the patch may stand.

use std::collections::{HashMap, HashSet};

use goofi_core::node::Uid;
use goofi_core::Param;
use goofi_graph::{Graph, ExprSite};
use serde_json::{json, Value};

use crate::reach::Reach;
use crate::share::Guest;
use crate::{AppState, EventText};

/// The session frame as a guest receives it: the patch, never the host's machine. The save path,
/// the agent harnesses and the recording folder are the host's.
pub(crate) fn redact_hello(state: &AppState, snap: &mut Value, guest: Guest) {
    // What the host keeps from guests runs, and none of it is said.
    if let Some(hidden) = state.share.hidden_uids().filter(|h| !h.is_empty()) {
        for map in ["runtime", "param_values", "node_stats"] {
            if let Some(m) = snap.get_mut(map).and_then(Value::as_object_mut) {
                m.retain(|uid, _| !hidden.contains(uid));
            }
        }
        relabel(&mut snap["history"]);
    }
    snap["save_path"] = Value::Null;
    snap["harnesses"] = json!({ "instances": [], "agents": [], "config_error": null });
    snap["record"] = json!({ "running": false, "folder": null, "elapsed": null, "streams": [], "error": null });
    // The ops this guest may send, so its client sends nothing the door would refuse.
    let ops: Vec<&str> = crate::share::POLICY.iter().filter(|(op, _)| crate::share::admit_op(op, guest).is_ok()).map(|(op, _)| *op).collect();
    snap["guest"] = json!({ "id": guest.id, "role": guest.role.name(), "ops": ops });
}

/// The history's labels as a guest reads them while the host hides part of the patch.
fn relabel(history: &mut Value) {
    for (i, side) in ["undo", "redo"].into_iter().enumerate() {
        let by_guest = history["guests"][i] == Value::Bool(true);
        let shown = crate::hide::label(history[side].as_str(), by_guest);
        history[side] = json!(shown);
    }
}

/// The events a guest is sent as they are: the patch and what it does. Everything else is the
/// host's machine — its log, its files, its agents, its recordings — and is never sent.
const PASSED: &[&str] = &[
    "doc_state",
    "doc_patch",
    "unsaved_changes",
    "node_types",
    "state_update",
    "param_values",
    "node_stats",
    "node_stage",
    "history",
];

/// The name an event's text carries: the serializer writes the tag first.
fn event_name(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("{\"event\":\"")?;
    rest.split_once('"').map(|(name, _)| name)
}

/// One broadcast event as a guest's socket sends it, or `None` where the guest is sent nothing.
pub(crate) fn event_for(state: &AppState, guest: Guest, text: EventText) -> Option<EventText> {
    match event_name(text.as_str()) {
        // A guest follows its own copy of the document, every hidden node a box.
        Some("doc_patch") => None,
        Some("guest_doc_patch") => Some(text.as_str().replacen("guest_doc_patch", "doc_patch", 1).into()),
        Some(name @ ("state_update" | "node_stage" | "param_values" | "node_stats" | "history")) => {
            let Some(hidden) = state.share.hidden_uids().filter(|h| !h.is_empty()) else { return Some(text) };
            let mut e: Value = serde_json::from_str(text.as_str()).ok()?;
            match name {
                "history" => relabel(&mut e["payload"]),
                "param_values" | "node_stats" => crate::hide::scrub(&mut e, &hidden),
                _ if crate::hide::about_hidden(&e, &hidden) => return None,
                _ => return Some(text),
            }
            Some(e.to_string().into())
        }
        Some(name) if PASSED.contains(&name) => Some(text),
        // The host opened another patch: the guest gets the new session frame, redacted.
        Some("graph_replaced") => {
            let mut snap = {
                let g = state.graph();
                crate::schemas::snapshot(&g, state, false, false, None, Value::Null)
            };
            redact_hello(state, &mut snap, guest);
            Some(crate::Event::GraphReplaced(snap).text().into())
        }
        _ => None,
    }
}

/// The largest picture a guest may ask a node to render, on either side: past it one stage can
/// hold the host's GPU.
pub const MAX_SIDE: f64 = 2048.0;

/// The variable groups that are the host's: the machine's own settings, what a recording writes
/// and where, and every engine's defaults, which reach every node at once.
const HOST_GROUPS: &[&str] = &["system", "record", "signal", "graphics", "audio"];

/// What a guest's write is held to, read off the patch as the write begins: the expression
/// shapes the host has written, and what every node a guest may not rewrite holds.
pub struct Baseline {
    guest: Guest,
    /// Every expression's skeleton the patch holds, or has held since the share began.
    known: HashSet<String>,
    nodes: HashMap<Uid, NodeView>,
    links: HashSet<Wire>,
    host_vars: Vec<(String, goofi_core::variables::Variable)>,
    names: HashSet<String>,
    colours: HashSet<String>,
}

/// One node as a guest's write may not move it.
#[derive(PartialEq)]
struct NodeView {
    name: Option<String>,
    ty: Option<String>,
    reach: crate::reach::Reach,
    values: Option<goofi_graph::doc::Values>,
    recorded: Vec<goofi_core::record::RecordedOutput>,
    hidden: bool,
    pos: Option<[f64; 2]>,
}

fn view(state: &AppState, g: &Graph, uid: Uid) -> NodeView {
    NodeView {
        name: g.name(uid).map(str::to_string),
        ty: g.node_type(uid),
        reach: crate::reach::reach_node(state, g, uid),
        values: g.values(uid),
        recorded: g.recorded(uid).map(<[_]>::to_vec).unwrap_or_default(),
        hidden: g.hidden(uid),
        pos: g.pos(uid),
    }
}

fn host_vars(g: &Graph) -> Vec<(String, goofi_core::variables::Variable)> {
    let held = g.variables();
    let mut out: Vec<_> = held
        .entries()
        .filter(|(name, _)| HOST_GROUPS.contains(&name.split('.').next().unwrap_or_default()))
        .map(|(n, v)| (n.to_string(), v.clone()))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn skeletons(g: &Graph) -> Vec<(ExprSite, String, String)> {
    g.expression_texts().into_iter().map(|(site, text)| (site, site.skeleton(&text), text)).collect()
}

/// The shapes of every expression the patch holds.
pub fn shapes(g: &Graph) -> HashSet<String> {
    skeletons(g).into_iter().map(|(_, k, _)| k).collect()
}

impl Baseline {
    /// The patch as a guest's write finds it. What the host wrote since the share began joins
    /// what the share remembers, so a guest may undo its own removal of the host's text.
    pub fn take(state: &AppState, g: &Graph, guest: Guest) -> Baseline {
        let mut known = shapes(g);
        state.share.remember(&mut known);
        let nodes = g.all_uids().into_iter().map(|u| (u, view(state, g, u))).collect();
        let links = wires(g);
        Baseline { guest, known, nodes, links, host_vars: host_vars(g), names: names(g), colours: colours(g) }
    }

    /// Whether what the write left may stand. The first thing refused is named; the write is
    /// then dropped whole, which puts the patch back.
    pub fn admit(&self, state: &AppState, g: &Graph) -> Result<(), String> {
        let refuse = |why: String| Err(format!("a guest cannot {why}"));
        // An expression runs Python on the host: a guest writes no new one. A rename rewrites the
        // names a text reads, never its shape; a bare reference copies a frame and runs nothing.
        for (_, skeleton, text) in skeletons(g) {
            if !self.known.contains(&skeleton) && !goofi_graph::expr_rewrite::is_bare(&skeleton) {
                return refuse(format!("write an expression (`{}`): only the host writes code into this patch", clip(&text)));
            }
        }
        let after: HashSet<Uid> = g.all_uids().into_iter().collect();
        // What the host keeps from guests stays as it is, and a refusal says nothing of it.
        const KEPT: &str = "change a node the host keeps from guests";
        for (uid, was) in &self.nodes {
            if was.hidden && (!after.contains(uid) || view(state, g, *uid) != *was) {
                return refuse(KEPT.into());
            }
        }
        let touches = |w: &Wire| g.hidden(w.0) || g.hidden(w.2) || self.nodes.get(&w.0).is_some_and(|v| v.hidden) || self.nodes.get(&w.2).is_some_and(|v| v.hidden);
        let links = wires(g);
        if links.symmetric_difference(&self.links).any(touches) {
            return refuse("wire to or from a node the host keeps from guests".into());
        }
        for (uid, was) in &self.nodes {
            if !after.contains(uid) && was.reach != Reach::Pure {
                return refuse(format!("remove `{}`: it reaches the host's machine", was.name.as_deref().unwrap_or("?")));
            }
        }
        for uid in &after {
            let now = view(state, g, *uid);
            let Some(was) = self.nodes.get(uid) else {
                if now.hidden {
                    return refuse("hide a node: what guests are kept from is the host's to choose".into());
                }
                if now.reach != Reach::Pure {
                    return refuse(format!("add a `{}`: it reaches the host's machine", now.ty.as_deref().unwrap_or("?")));
                }
                if !now.recorded.is_empty() {
                    return refuse("arm a recording: what the host records is the host's".into());
                }
                sides(g, *uid, now.values.as_ref(), None)?;
                ranges(g, *uid, &now, None)?;
                continue;
            };
            if now.hidden != was.hidden {
                return refuse("hide or show a node: what guests are kept from is the host's to choose".into());
            }
            if now.recorded != was.recorded {
                return refuse(format!("arm or disarm `{}`: what the host records is the host's", name(&now)));
            }
            if !(was.reach == Reach::Pure && now.reach == Reach::Pure) {
                if now.ty != was.ty || now.name != was.name {
                    return refuse(format!("rename or retype `{}`: it reaches the host's machine", name(was)));
                }
                reachable_params(g, *uid, &now, was.values.as_ref())?;
            }
            sides(g, *uid, now.values.as_ref(), was.values.as_ref())?;
            ranges(g, *uid, &now, was.values.as_ref())?;
        }
        for wire in links.difference(&self.links) {
            if !crate::reach::reach_node(state, g, wire.2).inputs() {
                return refuse(format!("wire into `{}`: it reaches the host's machine", g.name(wire.2).unwrap_or("?")));
            }
        }
        // A wire taken away from a node that reaches out is a change to what it sends.
        for wire in self.links.difference(&links) {
            if let Some(into) = self.nodes.get(&wire.2).filter(|v| !v.reach.inputs()) {
                return refuse(format!("unwire `{}`: it reaches the host's machine", name(into)));
            }
        }
        let added = after.iter().filter(|u| !self.nodes.contains_key(u)).count();
        if added > NODES_PER_WRITE || (added > 0 && after.len() > NODES_MAX) {
            return refuse(format!("add {added} nodes at once, or past {NODES_MAX} in all"));
        }
        for written in names(g).difference(&self.names) {
            if !inert(written) {
                return refuse(format!("write the name `{}`: a guest's names are at most {NAME_MAX} letters, digits, `_`, `-`, `.` and spaces", clip(written)));
            }
        }
        for painted in colours(g).difference(&self.colours) {
            if !colour(painted) {
                return refuse(format!("paint `{}`: a colour is `#` and hex digits, or a colour's name", clip(painted)));
            }
        }
        if host_vars(g) != self.host_vars {
            return refuse(format!("change the `{}` variables: they are the host's", HOST_GROUPS.join("`, `")));
        }
        let _ = self.guest;
        Ok(())
    }
}

fn name(v: &NodeView) -> &str {
    v.name.as_deref().unwrap_or("?")
}

/// A wire: from a node's slot into another's.
type Wire = (Uid, &'static str, Uid, &'static str);

fn wires(g: &Graph) -> HashSet<Wire> {
    g.links_view().into_iter().map(|l| (l.node_out, l.slot_out, l.node_in, l.slot_in)).collect()
}

/// On a node that reaches out, a guest turns a knob: a number or a switch inside its range, or one
/// of a choice's own options. A free string — a path, an address, a command — is the host's.
fn reachable_params(g: &Graph, uid: Uid, now: &NodeView, was: Option<&goofi_graph::doc::Values>) -> Result<(), String> {
    let (Some(values), Some(typed)) = (now.values.as_ref(), g.params(uid)) else { return Ok(()) };
    let host_only = !now.reach.knobs();
    for (group, params) in values {
        for (param, value) in params {
            if was.and_then(|w| w.get(group)?.get(param)) == Some(value) {
                continue;
            }
            let allowed = !host_only && match typed.get(group).and_then(|p| p.get(param)) {
                Some(Param::Num { .. } | Param::Bool { .. }) => true,
                Some(Param::Str { options: Some(_), .. }) => true,
                // `common` is scheduling: numbers and switches, bounded below.
                None => group == "common",
                _ => false,
            };
            if !allowed {
                return Err(match host_only {
                    true => format!("a guest cannot set `{}.{group}.{param}`: what it sends leaves the host's machine, and it is the host's alone", name(now)),
                    false => format!("a guest cannot set `{}.{group}.{param}`: on a node that reaches the host's machine, only its knobs are a guest's", name(now)),
                });
            }
        }
    }
    Ok(())
}

/// Every value a guest set on `uid` stays in what it declares (see [`in_range`]).
fn ranges(g: &Graph, uid: Uid, now: &NodeView, was: Option<&goofi_graph::doc::Values>) -> Result<(), String> {
    let (Some(values), Some(typed)) = (now.values.as_ref(), g.params(uid)) else { return Ok(()) };
    for (group, params) in values {
        for (param, value) in params {
            if was.and_then(|w| w.get(group)?.get(param)) == Some(value) {
                continue;
            }
            in_range(name(now), group, param, value, typed.get(group).and_then(|p| p.get(param)))?;
        }
    }
    Ok(())
}

/// A rendered side a guest sets stays under [`MAX_SIDE`].
fn sides(_: &Graph, _: Uid, now: Option<&goofi_graph::doc::Values>, was: Option<&goofi_graph::doc::Values>) -> Result<(), String> {
    let Some(common) = now.and_then(|v| v.get("common")) else { return Ok(()) };
    for side in ["width", "height"] {
        let Some(value) = common.get(side) else { continue };
        if was.and_then(|w| w.get("common")?.get(side)) == Some(value) {
            continue;
        }
        if goofi_core::control::number_of(value) > MAX_SIDE {
            return Err(format!("a guest cannot render wider or taller than {MAX_SIDE} pixels"));
        }
    }
    Ok(())
}

/// A text as an error names it: short, on one line.
fn clip(text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 60 { format!("{}…", one.chars().take(60).collect::<String>()) } else { one }
}

/// The longest name a guest writes, and the alphabet of one: a name is read by the host, in its
/// window and by its agent, and stays a name.
pub const NAME_MAX: usize = 64;

/// Whether `name` is one a guest may write: letters, digits, `_`, `-`, `.`, a space.
pub fn inert(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-. ".contains(&b))
}

/// What a guest's request says about itself: the undo label and group are names, and the context
/// a view the guest's own client restores, kept small.
pub fn tidy_caller(op: &str, caller: &crate::Caller) -> Result<(), String> {
    for text in [&caller.label, &caller.group].into_iter().flatten() {
        if !inert(text) {
            return Err(format!("`{op}` is refused: a guest's label is at most {NAME_MAX} letters, digits, `_`, `-`, `.` and spaces"));
        }
    }
    if caller.context.to_string().len() > 1024 {
        return Err(format!("`{op}` is refused: a guest's context is at most 1 KiB"));
    }
    Ok(())
}

/// Every name the patch holds that someone wrote: nodes, variables, machines and what is in
/// them, tracks.
fn names(g: &Graph) -> HashSet<String> {
    let mut out: HashSet<String> = g.all_uids().into_iter().filter_map(|u| g.name(u).map(str::to_string)).collect();
    out.extend(g.variables().entries().map(|(n, _)| n.to_string()));
    for (key, m) in g.machines() {
        out.insert(key.clone());
        out.insert(m.name.clone());
        out.extend(m.states.keys().cloned());
        out.extend(m.attributes.keys().cloned());
        out.extend(m.playheads.keys().cloned());
    }
    out.extend(g.timeline().values().map(|t| t.name.clone()));
    out
}

/// Every playhead's colour, as the canvas paints it.
fn colours(g: &Graph) -> HashSet<String> {
    g.machines().values().flat_map(|m| m.playheads.values().map(|p| p.color.clone())).collect()
}

/// A colour the canvas paints and nothing else: `#rgb` to `#rrggbbaa`, a CSS colour's name, or
/// none, which the canvas paints from its palette (a machine's first playhead is born so).
fn colour(text: &str) -> bool {
    match text.strip_prefix('#') {
        Some(hex) => matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => text.len() <= 24 && text.bytes().all(|b| b.is_ascii_alphabetic()),
    }
}

/// A value a guest set stays inside what its param declares: a number in its range or among its
/// options, a choice among its options. The host may go past a range; a guest may not.
fn in_range(node: &str, group: &str, param: &str, value: &goofi_core::Data, typed: Option<&Param>) -> Result<(), String> {
    match typed {
        Some(Param::Num { vmin, vmax, options, .. }) => {
            let mut numbers = goofi_core::control::numbers(value);
            let fits = |x: f64| match options.is_empty() {
                true => x.is_finite() && x >= vmin.min(*vmax) && x <= vmax.max(*vmin),
                false => options.iter().any(|o| *o as f64 == x),
            };
            if numbers.all(fits) {
                Ok(())
            } else {
                Err(format!("a guest cannot set `{node}.{group}.{param}` outside {vmin}..{vmax}"))
            }
        }
        Some(Param::Str { options: Some(options), .. }) => match value.as_str() {
            Ok(v) if options.iter().any(|o| o == v) => Ok(()),
            _ => Err(format!("a guest cannot set `{node}.{group}.{param}` to anything but one of its options")),
        },
        _ => Ok(()),
    }
}

/// The most nodes one guest write adds, and the most a patch holds once a guest has added any.
pub const NODES_PER_WRITE: usize = 64;
pub const NODES_MAX: usize = 1024;
