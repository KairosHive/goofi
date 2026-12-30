//! The plan: what the audio thread runs each block, compiled on the control thread from the
//! settled view — an order, the arena's regions, and where every port and param reads.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

use goofi_sdk::audio::BLOCK;
use goofi_core::SlotType;
use goofi_runtime::{param_of, scalar_of};
use goofi_core::node::{BindingView, GraphView, NodeManifest, NodeView, ParamDecl, ParamSpec, Uid};

use crate::Instance;

/// An offset into the arena, in floats; a region is `channels * BLOCK` of them.
pub type Region = usize;

/// The widest a port may be: a bound on what a garbled width can ask of the arena and the rings,
/// not a design limit. A port this wide is 256 KB of arena and some 400 MB of rings.
pub const CEILING: u16 = 1024;

/// The silence every unwired input reads: one channel at the arena's start.
pub const SILENCE: Region = 0;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Silence,
    Region { at: Region, channels: u16 },
    /// A multi input: its wires summed into a scratch region, each read through `Port::chan`'s
    /// one rule for a narrower part.
    Sum { at: Region, channels: u16, parts: Vec<(Region, u16)> },
    /// A scalar-sourced param: its own one-channel region, glided to where its atomic moves. A
    /// `step` kind — a pulse, a bool, an int — lands on the block's last sample instead. A `pulse`
    /// is taken as it is read: raised, its scalar is 1 for this one block.
    Scalar { at: Region, param: usize, step: bool, pulse: bool },
    /// A computed param: the worker's last `[C, BLOCK]` result, copied in as it lands and held;
    /// a shorter result glides to its value, or steps as a scalar would.
    Block { at: Region, channels: u16, param: usize, step: bool },
    /// An Array input: filled from the node's inbox each block, one sample per sample entered.
    Inbox { at: Region, channels: u16, inbox: usize },
}

impl Source {
    /// Where the source is read and how wide it is; silence is read from nowhere.
    pub fn region(&self) -> Option<(Region, u16)> {
        match self {
            Source::Silence => None,
            Source::Scalar { at, .. } => Some((*at, 1)),
            Source::Region { at, channels } | Source::Sum { at, channels, .. } | Source::Inbox { at, channels, .. } | Source::Block { at, channels, .. } => Some((*at, *channels)),
        }
    }
}

/// Whether a kind lands at once: only a continuous number is heard as a glide; a pulse, a bool,
/// an int and a string are edges.
fn steps(spec: &ParamSpec) -> bool {
    !matches!(spec, ParamSpec::Num { int: false, .. })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    pub idx: usize,
    /// The occupant of `idx` this was compiled for; a later one waits for its own plan.
    pub serial: u64,
    pub ins: Vec<Source>,
    pub params: Vec<Source>,
    pub outs: Vec<(Region, u16)>,
    /// How many of `params` become ports; the rest reach the node as scalars only.
    pub audio_params: usize,
    /// This stage's one scalar per param: `params.len()` floats, not a block each.
    pub scalars_at: Region,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// In levels: a stage reads only what the levels before its own wrote, so the stages of one
    /// level may run at once.
    pub stages: Vec<Stage>,
    /// Where each level ends in `stages`.
    pub levels: Vec<usize>,
    pub arena_len: usize,
    /// What the device hears: every agreeing `AudioOut`'s input times its gain, summed here.
    pub output: (Region, u16),
    /// Per `AudioOut`: input, gain, and the device channels it lands on; `None` is the whole device.
    pub sinks: Vec<(Source, Source, Option<Vec<u16>>)>,
}

impl Default for Plan {
    fn default() -> Plan {
        Plan { stages: Vec::new(), levels: Vec::new(), arena_len: BLOCK, output: (SILENCE, 1), sinks: Vec::new() }
    }
}

impl Plan {
    pub fn reads_inbox(&self, idx: usize, inbox: usize) -> bool {
        self.stages
            .iter()
            .any(|s| s.idx == idx && s.ins.iter().any(|i| matches!(i, Source::Inbox { inbox: n, .. } if *n == inbox)))
    }
}

/// Whether a feed param of the node names, for `slot`, a variable the patch holds.
fn fed(view: &GraphView<'_>, nv: &NodeView<'_>, slot: &str) -> bool {
    goofi_core::node::feed_decls(nv.manifest)
        .any(|(fed, group, d)| fed == slot && goofi_core::node::feed_name(nv.params, group, d).is_some_and(|n| view.variables.contains(&n)))
}

/// The inbox an Array input reads — its index among the node's Array inputs — and `None` for an
/// audio one.
pub(crate) fn inbox_of(manifest: &NodeManifest, input: usize) -> Option<usize> {
    let array = |s: &goofi_core::node::SlotDecl| s.kind != SlotType::Audio;
    array(&manifest.inputs[input]).then(|| manifest.inputs[..input].iter().filter(|s| array(s)).count())
}

fn alloc(channels: u16, len: &mut usize) -> Region {
    let at = *len;
    *len += channels as usize * BLOCK;
    at
}

/// One jack's source: silence, its one producer's region, or a sum — which one part also takes
/// when it is this node's own output, so a self-loop never reads and writes one region at once.
fn source_of(parts: Vec<(Region, u16)>, own: &[Region], len: &mut usize) -> Source {
    match parts.as_slice() {
        [] => Source::Silence,
        [(at, channels)] if !own.contains(at) => Source::Region { at: *at, channels: *channels },
        _ => {
            let channels = parts.iter().map(|p| p.1).max().unwrap_or(1);
            Source::Sum { at: alloc(channels, len), channels, parts }
        }
    }
}

/// Whether a binding is a plan edge: a bare reference to a live audio output — a same-engine
/// stream, so the control half never sees it. A pulse of `params` has none: its source is a gate
/// the runtime reads, and the rise raises the scalar.
pub(crate) fn is_edge<V>(b: &BindingView<'_>, params: &[ParamDecl], live: &HashMap<Uid, V>) -> bool {
    let pulse = params.iter().any(|d| d.group == b.key.group && d.name == b.key.name && matches!(d.spec, ParamSpec::Pulse));
    !pulse && b.live && b.id.is_none() && b.vars.len() == 1 && b.vars[0].wire().is_some_and(|(p, _)| live.contains_key(&p))
}

/// Kahn over port edges and same-engine references; a `feedback()` node reads the previous block.
/// A `silent` `AudioOut` does not sum, and what a loop or a `disabled` node fed reads silence.
pub fn compile(
    view: &GraphView<'_>,
    all: &HashMap<Uid, Instance>,
    silent: &[Uid],
    disabled: &HashSet<Uid>,
) -> (Plan, Vec<(Uid, String)>) {
    let live: HashMap<Uid, &Instance> = all.iter().filter(|(u, _)| !disabled.contains(u)).map(|(u, i)| (*u, i)).collect();
    let live = &live;
    let mut wires: HashMap<(Uid, &str), Vec<(Uid, &'static str)>> = HashMap::new();
    for e in view.edges {
        if live.contains_key(&e.consumer.0) && live.contains_key(&e.producer.0) {
            wires.entry(e.consumer).or_default().push(e.producer);
        }
    }
    // An edge is decided over EVERY instance, as the control half decides it: a reference onto
    // a disabled producer stays an edge, one with no region behind it.
    let mut refs: HashMap<(Uid, usize), (Uid, &'static str)> = HashMap::new();
    // A computed param reads the worker's block, a region of its own.
    let mut computed: HashSet<(Uid, usize)> = HashSet::new();
    for (uid, inst) in live {
        let Some(nv) = view.node(*uid) else { continue };
        for (i, d) in inst.manifest.params.iter().enumerate() {
            let bound = nv.bindings.iter().find(|b| b.key.group == d.group && b.key.name == d.name);
            if let Some(b) = bound.filter(|b| is_edge(b, inst.manifest.params, all)) {
                refs.insert((*uid, i), b.vars[0].wire().expect("an edge"));
            } else if bound.is_some_and(|b| b.live && b.id.is_some()) && !matches!(d.spec, ParamSpec::Pulse) {
                computed.insert((*uid, i));
            }
        }
    }
    let block_width = |uid: Uid, i: usize| computed.contains(&(uid, i)).then(|| live[&uid].param_chans[i].load(Ordering::Relaxed).clamp(1, CEILING));
    let feeds = |consumer: Uid| -> Vec<Uid> {
        let inst = &live[&consumer];
        let mut from: Vec<Uid> = inst
            .manifest
            .inputs
            .iter()
            .filter(|s| s.kind == SlotType::Audio)
            .flat_map(|s| wires.get(&(consumer, s.name)).into_iter().flatten().map(|p| p.0))
            .collect();
        from.extend(
            (0..inst.manifest.params.len())
                .filter_map(|i| refs.get(&(consumer, i)).map(|p| p.0))
                .filter(|p| live.contains_key(p)),
        );
        from
    };
    let inbound: HashMap<Uid, Vec<Uid>> = live
        .iter()
        .map(|(uid, inst)| (*uid, if inst.twin.feedback() { Vec::new() } else { feeds(*uid) }))
        .collect();
    let (order, members) = goofi_runtime::schedule(&inbound, &HashSet::new(), |u| live[&u].twin.feedback());
    let mut faults: Vec<(Uid, String)> =
        members.iter().map(|u| (*u, "in a loop with no feedback node, so it does not run".to_string())).collect();
    let level = levels(&order, &inbound, |u| if live[&u].twin.feedback() { feeds(u) } else { Vec::new() });

    let mut plan = Plan::default();
    let parts_of = |uid: Uid, slot: &str, outs_of: &HashMap<(Uid, &'static str), (Region, u16)>| -> Vec<(Region, u16)> {
        wires.get(&(uid, slot)).into_iter().flatten().filter_map(|p| outs_of.get(p).copied()).collect()
    };
    // Pass one lays out every output, so a feedback node's loop in-edge finds its producer's
    // region in pass two; a producer not yet laid out counts as one channel.
    let mut outs_of: HashMap<(Uid, &'static str), (Region, u16)> = HashMap::new();
    for uid in &order {
        let inst = &live[uid];
        let nv = view.node(*uid).expect("a live node is in the settled view");
        let mut counts: Vec<u16> = inst
            .manifest
            .inputs
            .iter()
            .enumerate()
            .map(|(i, s)| match inbox_of(inst.manifest, i) {
                Some(inbox) => inst.chans[inbox].load(Ordering::Relaxed),
                None => parts_of(*uid, s.name, &outs_of).iter().map(|p| p.1).max().unwrap_or(1),
            })
            .collect();
        counts.extend((0..inst.manifest.params.len()).filter_map(|i| {
            refs.get(&(*uid, i)).map(|p| outs_of.get(p).map_or(1, |o| o.1)).or_else(|| block_width(*uid, i))
        }));
        let scalars: Vec<f64> = inst.manifest.params.iter().map(|d| scalar_of(nv.params, d)).collect();
        let wanted = inst.twin.channels(&counts, &scalars, inst.manifest.outputs.len());
        for (i, o) in inst.manifest.outputs.iter().enumerate() {
            let channels = wanted.get(i).copied().unwrap_or(1).clamp(1, CEILING);
            outs_of.insert((*uid, o.name), (alloc(channels, &mut plan.arena_len), channels));
        }
    }
    for uid in &order {
        let inst = &live[uid];
        let nv = view.node(*uid).expect("a live node is in the settled view");
        let outs: Vec<(Region, u16)> = inst.manifest.outputs.iter().map(|o| outs_of[&(*uid, o.name)]).collect();
        let own: Vec<Region> = outs.iter().map(|o| o.0).collect();
        let ins: Vec<Source> = inst
            .manifest
            .inputs
            .iter()
            .enumerate()
            .map(|(i, s)| match inbox_of(inst.manifest, i) {
                // Fed by a cable, or by the variable a feed param names; else silence.
                Some(_) if view.wires_into(*uid, s.name).next().is_none() && !fed(view, &nv, s.name) => Source::Silence,
                Some(inbox) => {
                    let channels = inst.chans[inbox].load(Ordering::Relaxed);
                    Source::Inbox { at: alloc(channels, &mut plan.arena_len), channels, inbox }
                }
                None => source_of(parts_of(*uid, s.name, &outs_of), &own, &mut plan.arena_len),
            })
            .collect();
        let params: Vec<Source> = (0..inst.manifest.params.len())
            .map(|i| match refs.get(&(*uid, i)).map(|p| outs_of.get(p)) {
                Some(Some(part)) => source_of(vec![*part], &own, &mut plan.arena_len),
                Some(None) => Source::Silence,
                None => match (block_width(*uid, i), steps(&inst.manifest.params[i].spec)) {
                    (Some(channels), step) => Source::Block { at: alloc(channels, &mut plan.arena_len), channels, param: i, step },
                    (None, step) => Source::Scalar { at: alloc(1, &mut plan.arena_len), param: i, step, pulse: matches!(inst.manifest.params[i].spec, ParamSpec::Pulse) },
                },
            })
            .collect();
        if inst.manifest.type_name == crate::nodes::audio_out::TYPE && !silent.contains(uid) {
            // A selection that does not parse plays NOTHING, never the whole device, and the
            // fault carries the parser's message.
            let spec = param_of(view.node(*uid).expect("a live node is in the settled view").params, &inst.manifest.params[crate::nodes::audio_out::P::CHANNELS]);
            match crate::chanmap::parse(spec.as_str().unwrap_or_default()) {
                Ok(sel) => plan.sinks.push((
                    ins[0].clone(),
                    params[crate::nodes::audio_out::P::GAIN].clone(),
                    sel,
                )),
                Err(why) => faults.push((*uid, why)),
            }
        }
        let audio_params = inst.twin.audio_params(params.len()).min(params.len());
        let scalars_at = plan.arena_len;
        plan.arena_len += params.len();
        plan.stages.push(Stage { idx: inst.idx, serial: inst.serial, ins, params, outs, audio_params, scalars_at });
    }
    // Stable, so a level keeps the order it had: a later level is always further down the order.
    let mut leveled: Vec<(usize, Stage)> = order.iter().map(|u| level[u]).zip(std::mem::take(&mut plan.stages)).collect();
    leveled.sort_by_key(|(l, _)| *l);
    for (k, (l, stage)) in leveled.iter().enumerate() {
        if leveled.get(k + 1).is_none_or(|(next, _)| next != l) {
            plan.levels.push(k + 1);
        }
        plan.stages.push(stage.clone());
    }
    // The device opens as wide as the furthest channel any sink reaches: its own width, or one
    // past the highest channel its selection names.
    let width = plan
        .sinks
        .iter()
        .map(|(input, _, sel)| {
            let own = input.region().map_or(1, |(_, channels)| channels);
            sel.as_deref().map_or(own, crate::chanmap::needed_width)
        })
        .max()
        .unwrap_or(1)
        .min(CEILING);
    plan.output = (alloc(width, &mut plan.arena_len), width);
    (plan, faults)
}

/// Each node's level: one past the deepest producer it reads this block. A feedback node reads
/// its producers' previous block, so it keeps the side of each producer that `order` gave it.
fn levels(order: &[Uid], inbound: &HashMap<Uid, Vec<Uid>>, looped: impl Fn(Uid) -> Vec<Uid>) -> HashMap<Uid, usize> {
    let pos: HashMap<Uid, usize> = order.iter().enumerate().map(|(i, u)| (*u, i)).collect();
    let mut after: HashMap<Uid, Vec<Uid>> = HashMap::new();
    for f in order {
        for p in looped(*f).into_iter().filter(|p| pos.contains_key(p)) {
            match pos[&p] < pos[f] {
                true => after.entry(*f).or_default().push(p),
                false => after.entry(p).or_default().push(*f),
            }
        }
    }
    let mut level: HashMap<Uid, usize> = HashMap::new();
    for u in order {
        let deps = inbound.get(u).into_iter().flatten().chain(after.get(u).into_iter().flatten());
        let l = deps.filter_map(|p| level.get(p)).map(|l| l + 1).max().unwrap_or(0);
        level.insert(*u, l);
    }
    level
}
