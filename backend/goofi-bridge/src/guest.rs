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
    }
    relabel(&mut snap["history"]);
    snap["save_path"] = Value::Null;
    snap["harnesses"] = json!({ "instances": [], "agents": [], "config_error": null });
    snap["record"] = json!({ "running": false, "folder": null, "elapsed": null, "streams": [], "error": null });
    // The ops this guest may send, so its client sends nothing the door would refuse.
    let ops: Vec<&str> = crate::share::POLICY.iter().filter(|(op, _)| crate::share::admit_op(op, guest).is_ok()).map(|(op, _)| *op).collect();
    snap["guest"] = json!({ "id": guest.id, "role": guest.role.name(), "ops": ops });
}

/// Whether `caller` may move the clock or a machine's playheads: not a guest, while what speaks for
/// the host reads a variable, a machine, a track or the time, which they move under it.
pub fn may_steer(state: &AppState, caller: &crate::Caller) -> Result<(), String> {
    if caller.door.guest().is_none() {
        return Ok(());
    }
    let shared = crate::reach::steered(state, &state.graph.lock()).shared;
    match shared {
        true => Err("a guest cannot move the clock or a machine: it steers what speaks for the host (an agent, a model, the network)".into()),
        false => Ok(()),
    }
}

/// The history's labels as a guest reads them: a host's step may name what it hides, or hid since.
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
        Some("history") => {
            let mut e: Value = serde_json::from_str(text.as_str()).ok()?;
            relabel(&mut e["payload"]);
            Some(e.to_string().into())
        }
        Some(name @ ("state_update" | "node_stage" | "param_values" | "node_stats")) => {
            let Some(hidden) = state.share.hidden_uids().filter(|h| !h.is_empty()) else { return Some(text) };
            let mut e: Value = serde_json::from_str(text.as_str()).ok()?;
            match name {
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

/// Whether `name` is a variable of the host's machine.
pub fn host_variable(name: &str) -> bool {
    HOST_GROUPS.contains(&name.split('.').next().unwrap_or_default())
}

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
    /// The variables, machines and tracks, whole, while what speaks for the host reads them.
    shared: Option<Shared>,
    /// The variable groups the patch's expressions read.
    groups: HashSet<String>,
    /// How many variables the patch holds, and how large its machines and tracks are written.
    sizes: (usize, usize),
    /// Each expression that reads a hidden node, with its count ([`crate::hide::peeks`]).
    peeks: HashMap<String, usize>,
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
    sources: Vec<(String, String, goofi_graph::SourceState)>,
}

fn view(state: &AppState, g: &Graph, uid: Uid, steered: &crate::reach::Steered) -> NodeView {
    let reach = match crate::reach::reach_node(state, g, uid) {
        Reach::Pure | Reach::Instrument if steered.nodes.contains(&uid) => Reach::Steered,
        r => r,
    };
    NodeView {
        name: g.name(uid).map(str::to_string),
        ty: g.node_type(uid),
        reach,
        sources: g.param_sources(uid),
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
        let steered = crate::reach::steered(state, g);
        let nodes = g.all_uids().into_iter().map(|u| (u, view(state, g, u, &steered))).collect();
        let links = wires(g);
        let shared = steered.shared.then(|| shared(g));
        Baseline { guest, known, nodes, links, host_vars: host_vars(g), names: names(g), colours: colours(g), shared, groups: groups_read(g), sizes: sizes(g), peeks: crate::hide::peeks(g) }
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
        // A hidden node's values and params stay the host's: no guest's expression reads one,
        // whether the guest wrote it or copied the host's.
        for (text, n) in crate::hide::peeks(g) {
            if n > self.peeks.get(&text).copied().unwrap_or(0) {
                return refuse("read a node the host keeps from guests".into());
            }
        }
        let after: HashSet<Uid> = g.all_uids().into_iter().collect();
        let steered = crate::reach::steered(state, g);
        let views: HashMap<Uid, NodeView> = after.iter().map(|u| (*u, view(state, g, *u, &steered))).collect();
        // What the host keeps from guests stays as it is, and a refusal says nothing of it.
        const KEPT: &str = "change a node the host keeps from guests";
        for (uid, was) in &self.nodes {
            if was.hidden && views.get(uid) != Some(was) {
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
                return refuse(format!("remove `{}`: {}", was.name.as_deref().unwrap_or("?"), was.reach.why()));
            }
        }
        for uid in &after {
            let now = &views[uid];
            let Some(was) = self.nodes.get(uid) else {
                if now.hidden {
                    return refuse("hide a node: what guests are kept from is the host's to choose".into());
                }
                if now.reach != Reach::Pure {
                    return refuse(format!("add a `{}`: {}", now.ty.as_deref().unwrap_or("?"), now.reach.why()));
                }
                if !now.recorded.is_empty() {
                    return refuse("arm a recording: what the host records is the host's".into());
                }
                bindings(g, *uid, now, &[])?;
                pace(g, *uid, now, None)?;
                sides(g, *uid, now.values.as_ref(), None)?;
                ranges(g, *uid, now, None)?;
                continue;
            };
            if now.hidden != was.hidden {
                return refuse("hide or show a node: what guests are kept from is the host's to choose".into());
            }
            if now.recorded != was.recorded {
                return refuse(format!("arm or disarm `{}`: what the host records is the host's", name(now)));
            }
            if !(was.reach == Reach::Pure && now.reach == Reach::Pure) {
                let why = if now.reach == Reach::Pure { was.reach } else { now.reach };
                if now.ty != was.ty || now.name != was.name {
                    return refuse(format!("rename or retype `{}`: {}", name(was), why.why()));
                }
                if now.sources != was.sources {
                    return refuse(format!("bind or unbind a param of `{}`: {}", name(was), why.why()));
                }
                reachable_params(g, *uid, now, was.values.as_ref())?;
            }
            bindings(g, *uid, now, &was.sources)?;
            pace(g, *uid, now, Some(was))?;
            sides(g, *uid, now.values.as_ref(), was.values.as_ref())?;
            ranges(g, *uid, now, was.values.as_ref())?;
        }
        for wire in links.difference(&self.links) {
            if let Some(into) = views.get(&wire.2).filter(|v| !v.reach.inputs()) {
                return refuse(format!("wire into `{}`: {}", name(into), into.reach.why()));
            }
        }
        // A wire taken away from a node that reaches out is a change to what it sends.
        for wire in self.links.difference(&links) {
            if let Some(into) = self.nodes.get(&wire.2).filter(|v| !v.reach.inputs()) {
                return refuse(format!("unwire `{}`: {}", name(into), into.reach.why()));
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
        let (vars, shapes) = sizes(g);
        if vars > self.sizes.0 && (vars > VARIABLES_MAX || vars - self.sizes.0 > VARIABLES_PER_WRITE) {
            return refuse(format!("add {} variables at once, or past {VARIABLES_MAX} in all", vars - self.sizes.0));
        }
        if shapes > self.sizes.1 && shapes > SHAPES_MAX {
            return refuse(format!("grow the machines and tracks past {} KiB", SHAPES_MAX / 1024));
        }
        if host_vars(g) != self.host_vars {
            return refuse(format!("change the `{}` variables: they are the host's", HOST_GROUPS.join("`, `")));
        }
        // What speaks for the host reads the variables or a machine: a guest leaves them alone.
        if let Some(was) = &self.shared {
            if shared(g) != *was {
                return refuse("change a variable, a machine or a track: what speaks for the host (an agent, a model, the network) reads them".into());
            }
        }
        if steered.shared && self.shared.is_none() {
            return refuse("make what speaks for the host (an agent, a model, the network) read what a guest changes".into());
        }
        // A group a guest's expression starts reading is one of the patch's, never the host's
        // machine nor a MIDI device the read would open.
        let midi: HashSet<String> = state.midi.list().0.into_iter().map(|p| p.group).collect();
        for group in groups_read(g).difference(&self.groups) {
            if HOST_GROUPS.contains(&group.as_str()) || midi.contains(group) {
                return refuse(format!("read the `{group}` variables: they are the host's machine"));
            }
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
            // Which device, port, file or download it opens is the host's, whatever its type.
            if now.reach == Reach::Reaches && opens(param) {
                return Err(format!("a guest cannot set `{}.{group}.{param}`: which device, port, source or sample the host's machine opens is the host's", name(now)));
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
                    false => format!("a guest cannot set `{}.{group}.{param}`: {}, and only its knobs are a guest's", name(now), now.reach.why()),
                });
            }
        }
    }
    Ok(())
}

/// A param a guest binds or unbinds on a pure node is a continuous number or a switch outside
/// `common`: an expression's value is held to no range, and a count, a size, a choice or the
/// node's scheduling bound by one would be past what the guest door bounds.
fn bindings(g: &Graph, uid: Uid, now: &NodeView, was: &[(String, String, goofi_graph::SourceState)]) -> Result<(), String> {
    let typed = g.params(uid);
    for (group, param, source) in &now.sources {
        if was.iter().any(|(wg, wp, ws)| wg == group && wp == param && ws == source) || engine_default(&source.expression) {
            continue;
        }
        let bindable = group != "common"
            && matches!(typed.as_ref().and_then(|t| t.get(group)).and_then(|p| p.get(param)), Some(Param::Num { int: false, options, .. }) if options.is_empty())
            || matches!(typed.as_ref().and_then(|t| t.get(group)).and_then(|p| p.get(param)), Some(Param::Bool { .. })) && group != "common";
        if !bindable {
            return Err(format!("a guest cannot bind `{}.{group}.{param}`: a guest binds a continuous number or a switch, never a count, a size, a choice, a text or the node's scheduling", name(now)));
        }
    }
    // An unbound param is one whose source went away.
    for (group, param, _) in was {
        if !now.sources.iter().any(|(g2, p2, _)| g2 == group && p2 == param) && group == "common" {
            return Err(format!("a guest cannot unbind `{}.{group}.{param}`: a node's scheduling is the host's", name(now)));
        }
    }
    Ok(())
}

/// Whether `text` is an engine's default a node is born bound to, as `vars.signal.default_ufreq`
/// is a producer's rate: the host's setting every node reads, which no guest wrote.
fn engine_default(text: &str) -> bool {
    let Some(rest) = text.trim().strip_prefix("vars.") else { return false };
    let Some((group, name)) = rest.split_once('.') else { return false };
    ["signal", "graphics", "audio"].contains(&group) && name.strip_prefix("default_").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// The variables, machines and tracks, as one value a write's before and after compare.
fn shared(g: &Graph) -> Shared {
    let vars = g.variables().entries().map(|(n, v)| (n.to_string(), v.clone())).collect();
    let rest = json!({
        "groups": g.variable_group_records(),
        "machines": serde_json::to_value(g.machines()).unwrap_or(Value::Null),
        "tracks": serde_json::to_value(g.timeline()).unwrap_or(Value::Null),
    });
    (vars, rest)
}

/// The variables, and the machines and tracks as their records.
type Shared = (Vec<(String, goofi_core::variables::Variable)>, Value);

/// The variable groups every expression in the patch reads.
fn groups_read(g: &Graph) -> HashSet<String> {
    use goofi_graph::expr_rewrite::{rewrite, rewrite_machine, Target};
    let mut out = HashSet::new();
    for (site, text) in g.expression_texts() {
        if engine_default(&text) {
            continue;
        }
        let parsed = match site {
            ExprSite::Machine => rewrite_machine(&text),
            _ => rewrite(&text),
        };
        for r in parsed.map(|(_, refs)| refs).unwrap_or_default() {
            if let Target::Variable { key } = r.target {
                out.extend(goofi_core::variables::split_variable(&key).map(|(g, _)| g.to_string()));
            }
        }
    }
    out
}

/// The fastest a guest leaves a node that runs of itself: the top of `max_frequency`'s range.
const PACE_MAX_HZ: f64 = 100.0;

/// A node that runs of itself — a producer, or one set to trigger itself — runs at a rate a guest
/// leaves capped, as the runtime reads it (`RunPolicy`): `max_frequency` through `frequency_mode`,
/// 0 being no cap and a period of a microsecond a megahertz. A cap an expression gives counts
/// only as the engine's own default; any other is a guest's number no range holds.
fn pace(g: &Graph, uid: Uid, now: &NodeView, was: Option<&NodeView>) -> Result<(), String> {
    // A node with no `max_frequency` runs on its engine's clock (a frame, an audio block).
    let Some(common) = now.values.as_ref().and_then(|v| v.get("common")).filter(|c| c.contains_key("max_frequency")) else { return Ok(()) };
    const PACING: [&str; 3] = ["autotrigger", "max_frequency", "frequency_mode"];
    let source = |v: &NodeView| v.sources.iter().find(|(grp, p, _)| grp == "common" && p == "max_frequency").map(|(_, _, s)| s.clone());
    let moved = match was {
        None => true,
        Some(was) => {
            let before = was.values.as_ref().and_then(|v| v.get("common"));
            PACING.iter().any(|p| before.and_then(|c| c.get(*p)) != common.get(*p)) || source(was) != source(now)
        }
    };
    if !moved {
        return Ok(());
    }
    let producer = g.manifest(uid).is_some_and(|m| m.producer);
    let selfdriven = producer || common.get("autotrigger").is_some_and(|v| goofi_core::control::number_of(v) != 0.0);
    if !selfdriven {
        return Ok(());
    }
    let literal = || common.get("max_frequency").map(goofi_core::control::number_of);
    let raw = match source(now) {
        Some(src) if src.mode == goofi_graph::Mode::Expression => match engine_default(&src.expression) {
            true => g.variables().get(src.expression.trim().trim_start_matches("vars.")).map(goofi_core::control::number_of),
            false => None,
        },
        Some(_) => literal(),
        // No source: no evaluator seeded the engine's default. A producer's 0 is how it is born,
        // which reads the engine's rate wherever one runs; any other number is the one stored.
        None => match literal() {
            Some(x) if producer && x == 0.0 => g.variables().get("signal.default_ufreq").map(goofi_core::control::number_of),
            other => other,
        },
    };
    let period = common.get("frequency_mode").and_then(|m| m.as_str().ok()) == Some(goofi_runtime::FREQ_MODE_SECONDS_PER_UPDATE);
    let hz = raw.map(|r| if period && r > 0.0 { 1.0 / r } else { r });
    if !hz.is_some_and(|hz| hz > 0.0 && hz <= PACE_MAX_HZ) {
        return Err(format!("a guest cannot leave `{}` running of itself faster than {PACE_MAX_HZ} times a second, or with no `common.max_frequency`", name(now)));
    }
    Ok(())
}

/// Whether a param named so picks what the host's machine opens: a device, a port, a file, a
/// source to read from or a sample to fetch.
fn opens(param: &str) -> bool {
    let p = param.to_ascii_lowercase();
    ["device", "port", "source", "sample", "file", "path", "url", "host", "address", "camera", "backend", "model", "dataset", "stream", "server"].iter().any(|w| p.contains(w))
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

/// The most variables one guest write adds, and the most a patch holds once a guest adds any.
pub const VARIABLES_PER_WRITE: usize = 64;
pub const VARIABLES_MAX: usize = 1024;
/// The most a patch's machines and tracks are written as, once a guest grows them.
pub const SHAPES_MAX: usize = 256 * 1024;

/// How many variables the patch holds, and how many bytes its machines and tracks are written as.
fn sizes(g: &Graph) -> (usize, usize) {
    let shapes = serde_json::to_vec(&(g.machines(), g.timeline())).map_or(usize::MAX, |b| b.len());
    (g.variables().entries().count(), shapes)
}

/// The most nodes one guest write adds, and the most a patch holds once a guest has added any.
pub const NODES_PER_WRITE: usize = 64;
pub const NODES_MAX: usize = 1024;
