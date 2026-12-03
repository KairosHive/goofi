//! The engine seam: the trait an engine registers behind, and the settled view its settle reads.
//! The graph looks down at this and nothing engine-specific; an engine looks down at this and the
//! transport, and never at the graph.

use crate::record::RecordedOutput;
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::Param;
use indexmap::IndexMap;

use crate::node::{
    BindingId, ExprEvaluator, Isolation, IsolationCell, NodeManifest, ParamDecl, ParamGroups,
    ParamKey, Status, Uid,
};

/// A doorbell id: `0` is a control message, `1..=64` the index of an input slot in
/// `manifest.inputs` (the slots past 63 share 64), `65..=128` an expression channel.
pub type EventId = u8;

/// One resolved expression variable, graph-side: the model's spelling, which a view exposes and
/// an engine projects onto its own wire vocabulary.
#[derive(Clone, Debug, PartialEq)]
pub enum BoundVar {
    /// A producer's output slot, and the doorbell id it rings this consumer with.
    Stream { var: String, producer: Uid, slot: &'static str, event_id: EventId },
    /// A `variables.*` read, resolved and shipped inline — a variables edit re-sends the binding.
    Value { var: String, value: Param },
    /// The graph could not resolve it: an unknown node, a slot that does not exist, an ambiguous
    /// bare `nd()` on a multi-output producer, a variable that is not defined.
    Missing { var: String, reason: String },
}

impl BoundVar {
    /// The producer wire a stream variable subscribes, `None` for the other kinds.
    pub fn wire(&self) -> Option<(Uid, &'static str)> {
        match self {
            BoundVar::Stream { producer, slot, .. } => Some((*producer, slot)),
            _ => None,
        }
    }
}

/// Wakes the status drain the moment any engine has something to hand over — the alternative to a
/// poll-to-discover. Every node report notifies; the worker parks on it between paced duties.
#[derive(Default)]
pub struct DrainWaker(goofi_supervisor::timing::Event);

impl DrainWaker {
    pub fn notify(&self) {
        self.0.ring(0);
    }

    /// Park until a notify or `timeout`, and consume the wake either way.
    pub fn wait_timeout(&self, timeout: Duration) {
        self.0.wait_until(std::time::Instant::now() + timeout);
    }

    /// Park until a notify or `deadline`.
    pub fn wait_until(&self, deadline: std::time::Instant) {
        self.0.wait_until(deadline);
    }

    /// Park until no notify has come for `quiet`, or `cap` passes.
    pub fn wait_quiet(&self, quiet: Duration, cap: goofi_supervisor::timing::Deadline) {
        self.0.wait_quiet(quiet, cap);
    }
}

/// One port-resolved leaf-to-leaf edge, in link order — which IS a multi input's wire order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Edge {
    pub producer: (Uid, &'static str),
    pub consumer: (Uid, &'static str),
}

/// A file's size and mtime — what a rescan diffs. `None` when it could not be stat'd, which
/// compares equal to itself and so reads as "unchanged".
pub type Stamp = (u64, std::time::SystemTime);

/// One node file as the library read it, whatever its language: what an engine registers from.
pub struct NodeFile {
    pub path: std::path::PathBuf,
    /// The type the file names, unqualified.
    pub type_name: String,
    pub stamp: Option<Stamp>,
    /// The engine the node declares. A file that could not be read is its folder's, where the
    /// folder names an engine, and the signal engine's elsewhere.
    pub engine: String,
    /// What the file declares, or why it could not be read.
    pub read: Result<Read, String>,
}

/// A node file's declaration, in the one schema every language answers, and what runs it.
#[derive(Clone)]
pub struct Read {
    pub intro: Arc<crate::probe::Introspection>,
    pub body: Body,
}

/// What runs a node, by the language of its file.
#[derive(Clone)]
pub enum Body {
    /// A `.wgsl` file's whole text.
    Shader { source: String },
    /// A `.py` file's text, and the interpreter of the child that runs it out of process. Its
    /// declaration's `gil_safe` says whether it may run in this process instead.
    Python { source: String, interpreter: String },
    /// An `.rs` file's built library. `host` is the executable whose child runs a library built
    /// after boot, and none for a library this process opened.
    Rust { artifact: std::path::PathBuf, host: Option<std::path::PathBuf> },
}

impl Body {
    pub fn language(&self) -> &'static str {
        match self {
            Body::Shader { .. } => "WGSL",
            Body::Python { .. } => "Python",
            Body::Rust { .. } => "Rust",
        }
    }
}

/// One node file's outcome from a scan of its folder.
pub struct ScannedType {
    pub type_name: String,
    pub stamp: Option<Stamp>,
    pub outcome: Scanned,
}

pub enum Scanned {
    /// Registered; `replaced` says an earlier file already held the name, and this one now does.
    Registered { isolation: Isolation, replaced: bool },
    /// Not loadable; the palette lists the type greyed with this reason.
    Unavailable(String),
}

/// One binding as settle ships it: the derived state an engine reads, never the authored record.
#[derive(Clone, Copy)]
pub struct BindingView<'a> {
    pub key: &'a ParamKey,
    pub rewritten: &'a str,
    pub vars: &'a [BoundVar],
    pub id: Option<BindingId>,
    /// Whether the graph ships it — a disabled or unbindable binding leaves the literal standing.
    pub live: bool,
}

/// One running node as the settled view carries it.
pub struct NodeView<'a> {
    pub engine: &'static str,
    pub name: &'a str,
    pub generation: u64,
    pub manifest: &'static NodeManifest,
    pub params: &'a ParamGroups,
    pub bindings: Vec<BindingView<'a>>,
    /// The output slots armed for recording.
    pub recorded: &'a [RecordedOutput],
    /// The output slots a reducer watches: each rings the slot's view door once its frame is out.
    pub watched: &'a [&'static str],
}

/// Where the settled view reads a node: the graph's own records, one lookup per question.
pub trait Nodes {
    fn node(&self, uid: Uid) -> Option<NodeView<'_>>;
}

/// The settled wires, indexed by node at both ends: built when a wire moved, held between settles.
#[derive(Default)]
pub struct Wires {
    edges: Vec<Edge>,
    into: HashMap<Uid, Vec<Edge>>,
    out_of: HashMap<Uid, Vec<Edge>>,
}

impl Wires {
    pub fn new(edges: Vec<Edge>) -> Wires {
        let mut into: HashMap<Uid, Vec<Edge>> = HashMap::new();
        let mut out_of: HashMap<Uid, Vec<Edge>> = HashMap::new();
        for e in &edges {
            into.entry(e.consumer.0).or_default().push(*e);
            out_of.entry(e.producer.0).or_default().push(*e);
        }
        Wires { edges, into, out_of }
    }

    /// Every wire, in link order.
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// The wires into a consumer, in wire order.
    pub fn entering(&self, uid: Uid) -> &[Edge] {
        self.into.get(&uid).map_or(&[], Vec::as_slice)
    }

    /// The wires out of a producer, in wire order.
    pub fn leaving(&self, uid: Uid) -> &[Edge] {
        self.out_of.get(&uid).map_or(&[], Vec::as_slice)
    }
}

/// One live stream binding reading a producer output: the consumer, the index of the binding on
/// it, and the doorbell id it is rung with.
pub type Reader = (Uid, usize, EventId);

/// The settled graph, as every engine reads it after a batch: the WHOLE graph, indexed by node
/// at both ends of every wire and every stream binding, so a node's question costs its degree.
pub struct GraphView<'a> {
    pub instance: &'a str,
    pub edges: &'a [Edge],
    pub variables: &'a crate::variables::VariableStore,
    nodes: &'a dyn Nodes,
    wires: &'a Wires,
    /// Per producer output, every live stream binding reading it: the consumer, the index of the
    /// binding on it, and the doorbell id.
    readers: HashMap<(Uid, &'static str), Vec<Reader>>,
    /// The producer outputs the machines read through `nd()`.
    machine_reads: HashSet<(Uid, &'static str)>,
}

impl<'a> GraphView<'a> {
    pub fn new(
        instance: &'a str,
        wires: &'a Wires,
        nodes: &'a dyn Nodes,
        variables: &'a crate::variables::VariableStore,
        reading: impl IntoIterator<Item = ((Uid, &'static str), Reader)>,
        machine_reads: &[(Uid, &'static str)],
    ) -> GraphView<'a> {
        let mut readers: HashMap<(Uid, &'static str), Vec<Reader>> = HashMap::new();
        for (output, reader) in reading {
            readers.entry(output).or_default().push(reader);
        }
        GraphView { instance, edges: wires.edges(), variables, nodes, wires, readers, machine_reads: machine_reads.iter().copied().collect() }
    }

    /// One running node as the settled patch holds it; `None` for a uid that is no leaf.
    pub fn node(&self, uid: Uid) -> Option<NodeView<'a>> {
        self.nodes.node(uid)
    }

    /// Whether a machine's expression reads `(producer, slot)`: the machines' door is rung for it.
    pub fn read_by_machines(&self, producer: Uid, slot: &str) -> bool {
        self.machine_reads.contains(&(producer, slot))
    }

    /// A consumer input slot's desired producers, in wire order.
    pub fn wires_into<'s>(
        &'s self,
        uid: Uid,
        slot: &'s str,
    ) -> impl Iterator<Item = (Uid, &'static str)> + 's {
        self.wires.entering(uid).iter().filter(move |e| e.consumer.1 == slot).map(|e| e.producer)
    }
}

/// One value a node reported of its own: what the document is asked to hold.
pub struct Edit {
    pub uid: Uid,
    pub key: ParamKey,
    pub value: Param,
    pub origin: Origin,
}

/// What moved a value a node reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A hand in the node's own window: authored, through the param op, with its undo step.
    Authored,
    /// The node itself, as a preset does: the patch changed, with no step to undo.
    Changed,
    /// The node's saved state, restored: the document shows it, and the patch is as it was.
    Restored,
}

/// What [`Engine::editor`] hands back: the open or close itself, run once the graph lock is
/// released, because a plugin's window takes its time to come up and every other op would wait.
pub type EditorAction = Box<dyn FnOnce() -> Result<bool, String> + Send>;

/// One node class an engine advertises: the shared manifest plus the display tier. The engine a
/// type belongs to is WHICH library advertises it — no tag field exists anywhere.
#[derive(Clone, Copy)]
pub struct LibraryEntry {
    pub manifest: &'static NodeManifest,
    /// The display tier's live cell — a Python type's runtime demotion reads through it.
    pub isolation: &'static IsolationCell,
}

/// What a node is asked to do once, on its own thread, and stores nothing of. The `node param
/// request` op is this, word for word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub kind: RequestKind,
    pub key: ParamKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestKind {
    /// Re-enumerate a refreshable `Str` param's options; they come back as a `RefreshOptions` status.
    Refresh,
    /// Fire a pulse param.
    Pulse,
}

/// An engine: the runtime authority for its nodes' instances, health, transport and library. The
/// graph applies every op to the MODEL and propagates through these in-memory doors.
pub trait Engine: Send {
    /// The id a registration is keyed by, and the palette's provenance for this library.
    fn id(&self) -> &'static str;
    /// Whether this engine's drain marked work only a settle can finish — a Ready it collected,
    /// an ack that completed a phase. What makes the memo rule honest.
    fn dirty(&self) -> bool;
    /// The input kind whose wires between two of this engine's nodes its own plan carries: no
    /// reader of the producer's frames. `None` where every wire is a subscription.
    fn carried(&self) -> Option<crate::SlotType> {
        None
    }
    /// Every node class this engine can build, advertised on request.
    fn library(&self) -> Vec<LibraryEntry>;
    /// Register one node file that declares this engine, a later file taking a name an earlier
    /// one held. The one place an engine says which languages it runs and what it asks of a
    /// declaration.
    fn register(&mut self, _file: &NodeFile, _read: &Read) -> Scanned {
        Scanned::Unavailable(format!("the {} engine runs no node file", self.id()))
    }
    /// Whether `type_name` is a node built into this engine: a file of that name is no node file.
    fn built_in(&self, _type_name: &str) -> bool {
        false
    }
    /// What this engine finds in `dir` that is no node file: a plugin bundle.
    fn scan(&mut self, _dir: &Path) -> Vec<ScannedType> {
        Vec::new()
    }
    /// Types the engine finds on its own account — the platform's plugin folders — scanned
    /// after every root, so a name a root holds is known when these register.
    fn scan_own(&mut self) -> Vec<ScannedType> {
        Vec::new()
    }

    /// Forget a type a scan registered; whether this engine held it.
    fn remove_type(&mut self, _type_name: &str) -> bool {
        false
    }
    /// The open patch's workspace: where a node's opaque state is kept between two births.
    fn set_workspace(&mut self, _dir: &Path) {}
    /// Write every live node's opaque state where the next birth at its uid will find it.
    fn persist(&mut self) {}
    /// The universal params this engine adds to every one of its nodes — declarations, so the
    /// palette's tooltips and the default-expression seeding read one door. Empty by default.
    fn universal_decls(&self, _manifest: &'static NodeManifest) -> Vec<ParamDecl> {
        Vec::new()
    }
    /// The declared defaults, then each universal group rebuilt LAST in this engine's order. By
    /// MANIFEST, so a type the library no longer answers for still works.
    fn normalize_params(&self, manifest: &'static NodeManifest) -> ParamGroups {
        let mut params = manifest.default_params();
        for (group, defaults) in crate::node::params_from_decls(&self.universal_decls(manifest)) {
            let mut held = params.shift_remove(&group).unwrap_or_default();
            let mut page: IndexMap<String, Param> =
                defaults.into_iter().map(|(name, default)| { let value = held.shift_remove(&name).unwrap_or(default); (name, value) }).collect();
            page.extend(held);
            params.insert(group, page);
        }
        if let Some(common) = params.shift_remove("common") {
            params.insert("common".to_string(), common);
        }
        params
    }
    /// Birth at `uid`, with the graph-minted generation. `Some` carries a boot error: the node
    /// then exists holding its place and saying why it is not running.
    fn insert(
        &mut self,
        uid: Uid,
        type_name: &str,
        generation: u64,
        params: &ParamGroups,
    ) -> Option<String>;
    fn remove(&mut self, uid: Uid);
    /// Deliver a settled batch: `changed` names every node of any engine whose desired state may
    /// have moved — its record, a wire at either end, a neighbour reborn, a binding or a watch —
    /// plus whatever the engine's own drain marked pending. The ONLY place an engine composes
    /// messages — drain collects, settle decides.
    fn settle(&mut self, view: &GraphView<'_>, changed: &[Uid]);
    /// Hand over every queued health report. A pull: the caller owns the pace.
    fn drain(&mut self, apply: &mut dyn FnMut(Uid, Status));
    /// The facts this engine ALONE decides, such as a rate or a driver, for the graph to write into
    /// `system.*`. Every name must be an ephemeral variable, which no patch carries.
    fn published(&self) -> Vec<(&'static str, crate::Data)> {
        Vec::new()
    }
    /// One imperative to a node's own thread — what settled state cannot express. The answer, if
    /// any, arrives through the drain.
    fn request(&mut self, uid: Uid, request: Request);
    /// Whether a node of this type has an editor window of its own — on the machine goofi runs
    /// on, so a platform with no window host answers false.
    fn has_editor(&self, _type_name: &str) -> bool {
        false
    }
    /// Show or hide `uid`'s editor: the action, answering whether it changed anything.
    fn editor(&mut self, uid: Uid, _show: bool) -> Result<EditorAction, String> {
        Err(format!("{uid} has no editor"))
    }
    /// Every value an editor wrote since the last call. A pull, like the drain: the worker owns
    /// the pace, and puts each through the param op off the lock.
    fn take_edits(&mut self) -> Vec<Edit> {
        Vec::new()
    }
    /// What a slot's viewers want of its frames, or `None` for the frame itself. A producer that
    /// can make exactly that spends nothing downstream; one that cannot ignores this.
    fn view_demand(&mut self, _uid: Uid, _slot: &str, _want: Option<crate::view::ViewWant>) {}
    /// The graph's expression evaluator, shared with every engine that evaluates `nd()` bindings
    /// on its own thread. No-op for an engine that never does.
    fn set_evaluator(&mut self, _evaluator: Arc<dyn ExprEvaluator>) {}
    /// The composition root's door to an engine's CONCRETE surface — a runtime type registry, a
    /// device enumeration. Everything generic stays on this trait.
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn shutdown(&mut self);
}

/// One doorbell an output slot rings: the consumer, the id it is rung with, and the subscription
/// the ring is for — a declared input slot, or a binding.
pub struct Ringer<'a> {
    pub consumer: Uid,
    pub event_id: EventId,
    pub via: Via<'a>,
}

pub enum Via<'a> {
    Slot(&'static str),
    Binding(BindingView<'a>),
}

impl GraphView<'_> {
    /// Every doorbell `(producer, slot)` rings: wired slots by manifest position, `nd()` channels
    /// by event id, slots past the budget sharing the last. One order per settled state.
    pub fn ringers(&self, producer: Uid, slot: &str) -> Vec<Ringer<'_>> {
        let wired = self.wires.leaving(producer).iter().filter(|e| e.producer.1 == slot).filter_map(|e| {
            let node = self.node(e.consumer.0)?;
            let at = node.manifest.inputs.iter().position(|s| s.name == e.consumer.1)?;
            Some(Ringer { consumer: e.consumer.0, event_id: (at + 1).min(64) as EventId, via: Via::Slot(e.consumer.1) })
        });
        let bound = self.readers.get(&(producer, slot)).into_iter().flatten().filter_map(|(uid, i, event_id)| {
            Some(Ringer { consumer: *uid, event_id: *event_id, via: Via::Binding(*self.node(*uid)?.bindings.get(*i)?) })
        });
        let mut ringers: Vec<Ringer<'_>> = wired.chain(bound).collect();
        ringers.sort_by_key(|r| (r.consumer.0, r.event_id));
        ringers
    }
}
