//! One runtime per node of a scheduled engine: a thread parked on the node's door that holds its
//! desired state, bindings, ports and reports. What a run does is the engine's, behind [`Executor`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use goofi_core::{Data, Param, SlotType};
use goofi_core::node::mailbox::Inputs;
use goofi_core::node::{
    BindingId, BindingView, DrainWaker, EvalCtx, EventId, ExprEvaluator, Expression, GraphView, NodeFault, NodeManifest,
    NodeStage, NodeView, ParamDecl, ParamGroups, ParamKey, Status, Uid, Var,
};
use goofi_supervisor::sync::Mutex;
use goofi_transport::{
    door_service, output_service, record_depth, record_service, take_where, Door, Doorbell, Halt, Hub, Payload,
    Publisher, Sender, ServiceName, Subscriber,
};
use indexmap::IndexMap;

mod common;
pub mod host;
pub mod hosted;
mod library;
pub mod loaded;
pub mod python;

pub use common::*;
pub use library::{Library, Python};
pub use host::{HostExecutor, NodeBuild};

/// The pace of the paced duties: an executor's tick, a binding with no stream re-evaluated.
pub const TICK: Duration = Duration::from_millis(10);

/// The scheduling namespace: a `common.*` param decides WHEN a node runs, so an arrival on it is
/// never a reason to run.
pub const COMMON: &str = "common";

/// How often a node reports its measured update rate. A rate is a MEASUREMENT rather than a
/// transition, and an uncapped producer would take one per emit.
const UFREQ_REPORT: Duration = Duration::from_millis(250);

/// What the engine wants a node's runtime to hold — the WHOLE of it, sent when it changes.
#[derive(Clone, PartialEq)]
pub struct Desired {
    /// The record value per param: what an unbound param reads, and the type a binding coerces to.
    pub consts: Vec<Param>,
    pub subs: Vec<Sub>,
    /// Per output: the doors it rings, by name, once something is published on it.
    pub targets: Vec<Vec<(String, EventId)>>,
    /// The output slots armed for recording, by name, each with its arming's serial.
    pub record: Vec<(String, u64)>,
    /// The params whose move asks for a run, by index: a signal node's, and empty elsewhere.
    pub wakes: Vec<usize>,
}

#[derive(Clone, PartialEq)]
pub enum Sub {
    /// One wire into an Array input: the producer service, the inbox its frames enter, its
    /// position among the inbox's wires, and the `node.slot` it comes from.
    Slot { inbox: usize, wire: usize, service: String, source: String },
    /// A binding this runtime evaluates: everything the engine's own plan does not carry. `elem`
    /// names ONE dimension of a vector param, which is all that binding writes.
    Bind { param: usize, elem: Option<usize>, key: ParamKey, source: String, id: Option<BindingId>, vars: Vec<(String, Var)> },
}

/// What an engine's own plan carries, so the runtime subscribes to the rest: the input kind whose
/// wires are plan edges, and the bindings that are, each asked with its own node's params.
pub struct Plane<'a> {
    pub kind: Option<SlotType>,
    pub planned: &'a dyn Fn(&[ParamDecl], &BindingView<'_>) -> bool,
}

/// Everything one node's runtime holds, read off the settled view: the constants per `decls`,
/// the wires and bindings it subscribes, the doors each output rings, and the armed slots.
pub fn desired_of(view: &GraphView<'_>, uid: Uid, nv: &NodeView<'_>, decls: &[ParamDecl], plane: &Plane<'_>) -> Desired {
    let carried = |s: &goofi_core::node::SlotDecl| plane.kind == Some(s.kind);
    let consts = decls.iter().map(|d| param_of(nv.params, d)).collect();
    // A feed param names a variable: that variable's wire enters the slot the role names.
    let feeds: Vec<(&str, String)> = goofi_core::node::feed_decls(nv.manifest)
        .filter_map(|(slot, group, d)| Some((slot, goofi_core::node::feed_name(nv.params, group, d)?)))
        .filter(|(_, name)| view.variables.contains(name))
        .collect();
    let mut subs = Vec::new();
    let mut inbox = 0;
    for s in nv.manifest.inputs {
        if carried(s) {
            continue;
        }
        let mut wire = 0;
        for (producer, out) in view.wires_into(uid, s.name) {
            if let Some(service) = goofi_transport::output_of(view, producer, out) {
                let source = match (s.multi, view.node(producer)) {
                    (true, Some(p)) => format!("{}.{out}", p.name),
                    _ => String::new(),
                };
                subs.push(Sub::Slot { inbox, wire, service, source });
            }
            wire += 1;
        }
        for (_, name) in feeds.iter().filter(|(slot, _)| *slot == s.name) {
            let service = goofi_transport::output_service(&goofi_transport::variables_base(view.instance), name);
            subs.push(Sub::Slot { inbox, wire, service, source: format!("vars.{name}") });
            wire += 1;
        }
        inbox += 1;
    }
    for (param, d) in decls.iter().enumerate() {
        // A param may carry a binding of its own AND one per element; each is subscribed alone.
        for b in nv.bindings.iter().filter(|b| b.live && !(plane.planned)(decls, b) && b.key.group == d.group) {
            let (base, elem) = goofi_core::node::element(&b.key.name);
            if base != d.name {
                continue;
            }
            let vars = b.vars.iter().map(|v| goofi_transport::var_of(view, v)).collect();
            subs.push(Sub::Bind { param, elem, key: b.key.clone(), source: b.rewritten.to_string(), id: b.id, vars });
        }
    }
    // A ring would wake a same-engine consumer for what its plan already carries; a consumer on
    // another engine subscribes to the wire whatever its slot's kind.
    let rides = |r: &goofi_core::node::Ringer<'_>| match r.via {
        goofi_core::node::Via::Slot(s) => view
            .node(r.consumer)
            .filter(|c| c.engine == nv.engine)
            .is_some_and(|c| c.manifest.inputs.iter().any(|i| i.name == s && carried(i))),
        goofi_core::node::Via::Binding(b) => view.node(r.consumer).is_some_and(|c| (plane.planned)(c.manifest.params, &b)),
    };
    let targets = nv
        .manifest
        .outputs
        .iter()
        .map(|o| goofi_transport::targets_of(view, uid, o.name, view.ringers(uid, o.name).into_iter().filter(|r| !rides(r))))
        .collect();
    let record = nv.recorded.iter().map(|o| (o.slot.clone(), o.serial)).collect();
    let wakes = (0..decls.len()).filter(|i| nv.wakes.iter().any(|k| k.group == decls[*i].group && k.name == decls[*i].name)).collect();
    Desired { consts, subs, targets, record, wakes }
}

/// What every runtime of one engine shares. An engine's own additions live beside it, in a
/// struct of its own that only its [`Executor`] sees.
pub type SharedEvaluator = Arc<Mutex<Option<Arc<dyn ExprEvaluator>>>>;

pub struct Shared {
    pub evaluator: SharedEvaluator,
    /// Each report with the birth number of the half that said it.
    reports: Mutex<Vec<(Uid, u64, Status)>>,
    pub waker: Arc<DrainWaker>,
    /// A runtime saw something only a settle can act on — a shape moved, a file opened.
    pub replan: AtomicBool,
}

impl Shared {
    pub fn new(waker: Arc<DrainWaker>) -> Shared {
        Shared { evaluator: Arc::new(Mutex::new(None)), reports: Mutex::new(Vec::new()), waker, replan: AtomicBool::new(false) }
    }

    fn report(&self, uid: Uid, born: u64, status: Status) {
        // Values and rates are read on the drain's own paces; the rest are transitions it hears now.
        let paced = matches!(status, Status::ParamValues { .. } | Status::Ufreq { .. } | Status::FrameShare { .. });
        self.reports.lock().push((uid, born, status));
        if !paced {
            self.waker.ring(0);
        }
    }

    /// Ask the engine for a settle, and wake the drain that runs one.
    pub fn ask_settle(&self) {
        self.replan.store(true, Ordering::Release);
        self.waker.ring(0);
    }

    /// Hand the engine's own `pending`, then what the halves said, to `apply`, and answer how many.
    /// ONE lock over the reports, so nothing lands between a read and a clear. Only the halves
    /// `current` still names count: a halted half can speak once more, after its uid was reborn,
    /// and that is the corpse's.
    pub fn drain(&self, pending: &mut Vec<(Uid, Status)>, current: &dyn Fn(Uid, u64) -> bool, apply: &mut dyn FnMut(Uid, Status)) {
        let mut all = std::mem::take(pending);
        all.extend(self.reports.lock().drain(..).filter(|(uid, born, _)| current(*uid, *born)).map(|(uid, _, status)| (uid, status)));
        for (uid, status) in all {
            apply(uid, status);
        }
    }
}

/// What a scheduled engine's nodes are faulted with, and the deltas a settle owes the graph. The
/// engine states the WHOLE current set each settle; this answers only what moved.
#[derive(Default)]
pub struct Faults(IndexMap<Uid, String>);

impl Faults {
    pub fn settle(&mut self, now: impl IntoIterator<Item = (Uid, String)>, since: f64) -> Vec<(Uid, Status)> {
        let now: IndexMap<Uid, String> = now.into_iter().collect();
        let mut out: Vec<(Uid, Status)> =
            self.0.keys().filter(|u| !now.contains_key(*u)).map(|u| (*u, Status::Fault { fault: None })).collect();
        for (uid, msg) in &now {
            if self.0.get(uid) != Some(msg) {
                let fault = Some(NodeFault::Process { msg: msg.clone(), since });
                out.push((*uid, Status::Fault { fault }));
            }
        }
        self.0 = now;
        out
    }

    pub fn forget(&mut self, uid: Uid) {
        self.0.shift_remove(&uid);
    }
}

/// A scheduled engine's order: Kahn's, feedback nodes first and then by uid, skipping `dropped`,
/// and the nodes in a loop with no feedback node, which the order then leaves out.
pub fn schedule(inbound: &HashMap<Uid, Vec<Uid>>, dropped: &HashSet<Uid>, feedback: impl Fn(Uid) -> bool) -> (Vec<Uid>, HashSet<Uid>) {
    let kahn = |dropped: &HashSet<Uid>| {
        let mut indegree: HashMap<Uid, usize> = HashMap::new();
        let mut successors: HashMap<Uid, Vec<Uid>> = HashMap::new();
        for (uid, from) in inbound.iter().filter(|(u, _)| !dropped.contains(u)) {
            let from: Vec<Uid> = from.iter().copied().filter(|p| !dropped.contains(p)).collect();
            indegree.insert(*uid, from.len());
            for p in from {
                successors.entry(p).or_default().push(*uid);
            }
        }
        let mut order: Vec<Uid> = Vec::with_capacity(indegree.len());
        let mut ready: Vec<Uid> = indegree.iter().filter(|(_, d)| **d == 0).map(|(u, _)| *u).collect();
        while !ready.is_empty() {
            ready.sort_by_key(|u| std::cmp::Reverse((!feedback(*u), u.0)));
            let u = ready.pop().expect("not empty");
            order.push(u);
            for s in successors.get(&u).into_iter().flatten() {
                let d = indegree.get_mut(s).expect("a successor is in the graph");
                *d -= 1;
                if *d == 0 {
                    ready.push(*s);
                }
            }
        }
        let stuck: Vec<Uid> = indegree.keys().filter(|u| !order.contains(u)).copied().collect();
        (order, stuck)
    };
    let (order, stuck) = kahn(dropped);
    // A node Kahn could not place is IN a loop when it reaches itself; the rest are only fed by one.
    let members: HashSet<Uid> = stuck.iter().copied().filter(|u| reaches_itself(*u, inbound, &stuck)).collect();
    let order = if members.is_empty() { order } else { kahn(&members.union(dropped).copied().collect()).0 };
    (order, members)
}

fn reaches_itself(start: Uid, inbound: &HashMap<Uid, Vec<Uid>>, within: &[Uid]) -> bool {
    let mut seen: HashSet<Uid> = HashSet::new();
    let mut stack: Vec<Uid> = inbound.get(&start).into_iter().flatten().copied().filter(|p| within.contains(p)).collect();
    while let Some(u) = stack.pop() {
        if u == start {
            return true;
        }
        if seen.insert(u) {
            stack.extend(inbound.get(&u).into_iter().flatten().copied().filter(|p| within.contains(p)));
        }
    }
    false
}

/// This run's settled state, as [`Executor::run`] reads it.
pub struct Cx<'a> {
    /// The record value per declared param.
    pub consts: &'a [Param],
    /// The live scalar per declared param, as a DSP thread reads it.
    pub params: &'a [AtomicU64],
    /// Per output: whether anyone subscribes to its data service right now.
    pub readers: &'a [bool],
    /// Per output: whether the recorder holds this slot armed.
    pub recorded: &'a [bool],
    /// The patch's run time at this run: the node's `now` and its `procstart` stamp.
    pub now: f64,
    /// The patch's clock: its run time, read again as a frame leaves, is the `procend` stamp, and
    /// its position is an expression's `t`.
    pub time: &'a goofi_supervisor::timing::Time,
    /// The node this run is, as its frames' `source` names it.
    pub uid: Uid,
}

/// What an executor puts on one output. Nothing is encoded to cross a wire: a frame goes out as
/// the `Arc` it is, and only a producer whose product IS bytes puts bytes on it.
pub enum Out<'a> {
    /// A frame for the wire alone.
    Wire(&'a Data),
    /// A GOOF frame already encoded, for the wire alone: the 8-bit texture tap.
    Bytes(bytes::Bytes),
    /// A frame for the wire and, while the slot is armed, its recording.
    Frame(&'a Data),
    /// A frame for the recording alone. The queue drops its oldest when the recorder falls
    /// behind, a gap in `Meta::index`, which is what the recorder counts drops by.
    Record(goofi_core::record::Frame),
}

/// What is wrong with the executor's node: its `setup` failed and nothing runs until a retry
/// succeeds, or a run did.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    Setup(String),
    Process(String),
}

/// What one call into an [`Executor`] changed. The errors are the WHOLE current set for the keys
/// the executor owns; the runtime files only what moved.
#[derive(Default)]
pub struct Ticked {
    pub errors: Vec<(ParamKey, Option<String>)>,
    /// Only a settle can finish what this call found.
    pub replan: bool,
    /// The node's measured update rate, when a run emitted.
    pub ufreq: Option<f64>,
    /// The fraction of its engine's frame period the node's run took, where the engine times it.
    pub frame_share: Option<f64>,
}

/// The engine's half of a node's runtime: what an arrival becomes, and what goes out.
pub trait Executor {
    /// A frame arrived on wire `wire` of Array input `inbox`; `true` asks for a settle.
    fn arrive(&mut self, inbox: usize, wire: usize, frame: &Data) -> bool;
    /// The wires into Array input `inbox` moved: the full set, as `(service, node.slot)`.
    fn rewire(&mut self, _inbox: usize, _wires: &[(ServiceName, String)]) {}
    /// The live values moved. A param never asks for a run by this: `process` runs on the
    /// executor's own cause, its clock, a slot's arrival or the `common.trigger` pulse.
    fn params_changed(&mut self, _values: &[Param]) -> Ticked {
        Ticked::default()
    }
    /// A computed binding on the whole of `param` evaluated to `frame`, read as a param beside;
    /// an engine that carries a frame per block takes it whole here. True asks for a re-plan.
    fn frame(&mut self, _param: usize, _frame: &Data) -> bool {
        false
    }
    /// What a bare binding on the whole of `param` holds before this run: a functional, which an
    /// engine with a clock of its own reads at its own instants, or not one.
    fn functional(&mut self, _param: usize, _code: Option<&Arc<[u8]>>) {}
    /// A pulse param was raised, by the op or by its source's rising edge: its cell reads 1 until
    /// the run that reads it takes it.
    fn pulse(&mut self, _param: usize) -> Ticked {
        Ticked::default()
    }
    /// The options behind a refreshable `Str` param, re-enumerated.
    fn refresh(&mut self, _param: usize) -> Option<Vec<String>> {
        None
    }
    /// When the next run is due, given when the last one was; `None` parks until something rings.
    fn next_wake(&self, last_run: Instant) -> Option<Instant> {
        Some(last_run + TICK)
    }
    /// The run: publish what each output holds, and say what changed.
    fn run(&mut self, cx: &Cx<'_>, publish: &mut dyn FnMut(usize, Out<'_>)) -> Ticked;
    /// The executor's standing fault, read after every call.
    fn fault(&self) -> Option<Fault> {
        None
    }
    fn stage(&self) -> NodeStage {
        NodeStage::Ready
    }
}

/// What the engine leaves for a runtime: its whole desired state, the refreshes asked, and the
/// pulses fired.
#[derive(Default)]
struct Mail {
    desired: Option<Desired>,
    refresh: Vec<ParamKey>,
    pulse: Vec<ParamKey>,
    flush: Vec<Flush>,
    /// The thread is gone, so nothing posted here is read again.
    closed: bool,
}

struct Flush {
    armed: Vec<String>,
    ack: std::sync::mpsc::SyncSender<Result<(), String>>,
}

/// The engine's end of one runtime.
pub struct Handle {
    /// Which half of its uid this is, so a report names the one that said it.
    born: u64,
    mail: Arc<Mutex<Mail>>,
    halt: Arc<Halt>,
    bell: Doorbell,
    /// What was last sent, so a settle that changes nothing says nothing.
    last: Mutex<Option<Desired>>,
}

impl Handle {
    pub fn born(&self) -> u64 {
        self.born
    }

    /// Acknowledge settled recording ports and one complete run. The caller waits outside the
    /// graph lock and never on the audio callback; a runtime that is gone drops the ack.
    pub fn flush(&self) -> std::sync::mpsc::Receiver<Result<(), String>> {
        let (ack, done) = std::sync::mpsc::sync_channel(1);
        let armed = self.last.lock().as_ref()
            .map(|d| d.record.iter().map(|(slot, _)| slot.clone()).collect()).unwrap_or_default();
        let mut mail = self.mail.lock();
        if !mail.closed {
            mail.flush.push(Flush { armed, ack });
        }
        drop(mail);
        self.bell.ring(0);
        done
    }

    fn send(&self, desired: Desired) {
        *self.last.lock() = Some(desired.clone());
        self.mail.lock().desired = Some(desired);
        self.bell.ring(0);
    }

    /// Send only what is new, and say whether it did.
    pub fn send_if_changed(&self, desired: Desired) -> bool {
        let fresh = self.last.lock().as_ref() != Some(&desired);
        if fresh {
            self.send(desired);
        }
        fresh
    }

    pub fn request(&self, request: goofi_core::node::Request) {
        let mut mail = self.mail.lock();
        match request.kind {
            goofi_core::node::RequestKind::Refresh => mail.refresh.push(request.key),
            goofi_core::node::RequestKind::Pulse => mail.pulse.push(request.key),
        }
        drop(mail);
        self.bell.ring(0);
    }

    pub fn stop(&self) {
        self.halt.stop();
        self.bell.ring(0);
    }
}

/// Stop every handle, then WAIT for each to release its shared memory, under one ceiling.
pub fn stop_all<'a>(handles: impl Iterator<Item = &'a Handle> + Clone) {
    handles.clone().for_each(Handle::stop);
    goofi_transport::wait_released(handles.map(|h| &*h.halt));
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Spawn {
    /// The engine this node belongs to; the thread wears it, and it is what cuts the recorder's
    /// segment.
    pub engine: &'static str,
    pub uid: Uid,
    pub base: String,
    pub manifest: &'static NodeManifest,
    /// The params as the engine counts them: the consts, the atomics and every binding index.
    pub decls: Vec<ParamDecl>,
    pub params: Arc<[AtomicU64]>,
    pub time: Arc<goofi_supervisor::timing::Time>,
}

/// Open the node's slots and door on the caller's thread and park the runtime on them. `make`
/// builds the executor ON that thread, so it may hold what cannot cross one.
pub fn spawn<E: Executor + 'static>(
    hub: &Arc<Hub>,
    spawn: Spawn,
    shared: Arc<Shared>,
    make: impl FnOnce() -> E + Send + 'static,
) -> Result<Handle, String> {
    static BORN: AtomicU64 = AtomicU64::new(0);
    let born = BORN.fetch_add(1, Ordering::Relaxed);
    let listener = hub.door(&door_service(&spawn.base));
    let bell = Doorbell::on(listener.clone());
    let outs = spawn
        .manifest
        .outputs
        .iter()
        .map(|out| Out_ { publisher: hub.publisher(&output_service(&spawn.base, out.name), false), bells: Vec::new(), record: None })
        .collect();
    let hub = hub.clone();
    // A node is born with its refreshable lists read once, as a ⟳ would read them.
    let refresh = spawn
        .decls
        .iter()
        .filter(|d| matches!(d.spec, goofi_core::node::ParamSpec::Str { refresh: true, .. }))
        .map(|d| ParamKey::new(d.group, d.name))
        .collect();
    let mail = Arc::new(Mutex::new(Mail { refresh, ..Mail::default() }));
    let halt = Arc::new(Halt::default());
    let (thread_mail, thread_halt) = (mail.clone(), halt.clone());
    goofi_supervisor::worker::spawn(format!("goofi-{}-{}", spawn.engine, spawn.manifest.type_name), move || {
        goofi_supervisor::log::set_source(goofi_supervisor::log::Source {
            component: spawn.engine.into(),
            node: Some(spawn.uid.to_hex()),
        });
        // The executor is BUILT in here too: a factory that panics must still release the
        // halt, or the exit waits its whole ceiling on a node that never started.
        let inner = thread_halt.clone();
        inner.wear();
        let posted = thread_mail.clone();
        let (said, uid, clock) = (shared.clone(), spawn.uid, spawn.time.clone());
        let run = AssertUnwindSafe(move || {
            let runtime = Runtime {
                uid: spawn.uid,
                born,
                engine: spawn.engine,
                base: spawn.base,
                manifest: spawn.manifest,
                decls: spawn.decls,
                time: spawn.time.clone(),
                params: spawn.params,
                consts: Vec::new(),
                values: Vec::new(),
                outs,
                retired: Vec::new(),
                slots: Vec::new(),
                binds: Vec::new(),
                wakes: Vec::new(),
                moved: Vec::new(),
                evaluated: IndexMap::new(),
                errors: IndexMap::new(),
                bad_inputs: IndexMap::new(),
                fault: None,
                stage: NodeStage::Setup,
                shared,
                mail: thread_mail,
                last_run: Instant::now(),
                last_measured: None,
                listener,
                exec: make(),
                hub,
            };
            runtime.run(&inner);
        });
        // The loop unwound, and the thread ends here: the fault is the last thing it says, or
        // the node reads as a healthy one that emits nothing.
        if let Err(payload) = std::panic::catch_unwind(run) {
            let msg = format!("the node's runtime stopped: {}", goofi_core::node::panic_message(payload));
            said.report(uid, born, Status::Fault { fault: Some(NodeFault::Process { msg, since: clock.now() }) });
        }
        *posted.lock() = Mail { closed: true, ..Mail::default() };
        thread_halt.release();
    })
    .map_err(|e| format!("could not start the node's runtime thread: {e}"))?;
    Ok(Handle { born, mail, halt, bell, last: Mutex::new(None) })
}

/// One output's door out: its slot, who to wake once something is on it, and — while the slot
/// is armed — the recorder's own queue.
struct Out_ {
    publisher: Publisher,
    bells: Vec<(String, Doorbell, EventId)>,
    /// The armed queue and the arming it serves; a new arming replaces it under a new name.
    record: Option<(u64, Sender)>,
}

struct SlotSub {
    inbox: usize,
    wire: usize,
    service: String,
    source: String,
    subscriber: Subscriber,
}

/// Per inbox, the wires it holds in order: what the executor is told.
fn wiring(slots: &[SlotSub]) -> BTreeMap<usize, Vec<(ServiceName, String)>> {
    let mut wiring: BTreeMap<usize, Vec<_>> = BTreeMap::new();
    for s in slots {
        wiring.entry(s.inbox).or_default().push((s.service.clone(), s.source.clone()));
    }
    wiring
}

struct Bind {
    param: usize,
    /// The one dimension this binding writes; `None` writes the whole param.
    elem: Option<usize>,
    key: ParamKey,
    expr: Expression,
    /// Per stream variable: its name, the service, and this runtime's subscriber on it.
    streams: Vec<(String, String, Subscriber)>,
}

impl Bind {
    /// Whether the run reads it: a computed expression, or a bare source holding a functional.
    fn timed(&self) -> bool {
        self.expr.id.is_some() || self.expr.holds_functional()
    }
}

struct Runtime<E: Executor> {
    uid: Uid,
    born: u64,
    engine: &'static str,
    base: String,
    manifest: &'static NodeManifest,
    decls: Vec<ParamDecl>,
    time: Arc<goofi_supervisor::timing::Time>,
    params: Arc<[AtomicU64]>,
    consts: Vec<Param>,
    /// The live value per param: the const, or what its binding last evaluated to.
    values: Vec<Param>,
    outs: Vec<Out_>,
    slots: Vec<SlotSub>,
    binds: Vec<Bind>,
    /// The params whose move, or whose pulse, asks the executor for a run.
    wakes: Vec<usize>,
    /// The params that moved since the last run: a mailbox holds the newest description alone,
    /// so the order of a move and of a flag is not the runtime's to know.
    moved: Vec<usize>,
    evaluated: IndexMap<ParamKey, Param>,
    errors: IndexMap<ParamKey, String>,
    /// Per Array inbox whose newest frame did not decode: why. Cleared by a frame that does.
    bad_inputs: IndexMap<usize, String>,
    /// The fault last reported: the executor's, else the first bad inbox, else the recording's.
    fault: Option<NodeFault>,
    stage: NodeStage,
    shared: Arc<Shared>,
    mail: Arc<Mutex<Mail>>,
    last_run: Instant,
    /// When the rate was last REPORTED, which is not when it was last measured.
    last_measured: Option<Instant>,
    listener: Arc<Door>,
    exec: E,
    /// Queues a newer arming replaced, each kept until the recorder has let go of it.
    retired: Vec<Sender>,
    /// Where every slot, door and queue this runtime reaches is found by name.
    hub: Arc<Hub>,
}

/// A payload as a frame: the `Data` it is, or the bytes it crossed as, decoded.
fn decode(payload: Payload) -> Result<Data, String> {
    match payload {
        Payload::Data(frame) => Ok(frame),
        Payload::Wire(bytes) => goofi_codec::decode(&bytes),
    }
}

impl<E: Executor> Runtime<E> {
    fn run(mut self, halt: &Halt) {
        while !halt.stopped() {
            self.park();
            if halt.stopped() {
                break;
            }
            let mail = std::mem::take(&mut *self.mail.lock());
            if let Some(d) = mail.desired {
                self.apply(d);
            }
            for key in mail.refresh {
                let options = self.index_of(&key).and_then(|i| self.exec.refresh(i));
                self.shared.report(self.uid, self.born, Status::RefreshOptions { key, options });
            }
            for key in &mail.pulse {
                if let Some(i) = self.index_of(key) {
                    self.raise(i);
                }
            }
            self.receive();
            self.retired.retain(|port| !port.spent());
            let now = Instant::now();
            let due = !mail.flush.is_empty() || self.exec.next_wake(self.last_run).is_some_and(|t| t <= now);
            if due {
                // Every expression of the time is read right before the run, at the run's time.
                let mut pass = Pass::default();
                for i in 0..self.binds.len() {
                    if self.binds[i].elem.is_none() {
                        let code = match self.binds[i].expr.inputs() {
                            // A pulse takes no ramp: its functional is a gate, read with the timed.
                            Ok(Some(Inputs::Bare(f))) if !matches!(self.target(i), Param::Pulse) => f.as_functional().map(Arc::from),
                            _ => None,
                        };
                        self.exec.functional(self.binds[i].param, code.as_ref());
                    }
                    if self.binds[i].timed() {
                        self.evaluate(i, &mut pass);
                    }
                }
                self.report(pass);
                self.sync();
                self.last_run = now;
                self.tick();
            }
            for Flush { armed, ack } in mail.flush {
                let missing: Vec<_> = armed.iter().filter(|name| {
                    !self.manifest.outputs.iter().zip(&self.outs).any(|(decl, out)| {
                        decl.name == name.as_str() && out.record.as_ref().is_some_and(|(_, p)| !p.retired())
                    })
                }).cloned().collect();
                let result = if missing.is_empty() { Ok(()) } else {
                    Err(format!("recording ports are not ready: {}", missing.join(", ")))
                };
                let _ = ack.try_send(result);
            }
            self.wear();
        }
    }

    /// Park until something rings or the executor's run is due. With no run due, park until a
    /// ring — the halt's included.
    fn park(&mut self) {
        match self.exec.next_wake(self.last_run) {
            None => {
                self.listener.wait();
            }
            Some(at) => {
                self.listener.wait_until(at);
            }
        }
    }

    fn apply(&mut self, d: Desired) {
        self.consts = d.consts;
        self.wakes = d.wakes;
        let (slots, binds): (Vec<Sub>, Vec<Sub>) = d.subs.into_iter().partition(|s| matches!(s, Sub::Slot { .. }));
        self.apply_slots(slots);
        self.apply_bells(d.targets);
        self.apply_binds(binds);
        self.apply_records(&d.record);
        // Every literal goes in first, then each binding writes what it owns over it: a whole
        // param, or one dimension of it, which leaves the literal in the dimensions nobody drives.
        // A pulse holds no literal: its cell is its reader's to lower.
        for (i, c) in self.consts.iter().enumerate().filter(|(_, c)| !matches!(c, Param::Pulse)) {
            store(&self.params, &self.decls, i, c);
        }
        let mut pass = Pass::default();
        for i in 0..self.binds.len() {
            self.evaluate(i, &mut pass);
        }
        self.report(pass);
        self.sync();
    }

    /// A surviving wire keeps its subscription; an inbox whose wire set moved is told the whole set.
    fn apply_slots(&mut self, subs: Vec<Sub>) {
        let before = wiring(&self.slots);
        let mut old = std::mem::take(&mut self.slots);
        for sub in subs {
            let Sub::Slot { inbox, wire, service, source } = sub else { continue };
            let subscriber = take_where(&mut old, |s| s.service == service).map(|s| s.subscriber).unwrap_or_else(|| self.hub.subscribe(&service));
            self.slots.push(SlotSub { inbox, wire, service, source, subscriber });
        }
        self.slots.sort_by_key(|s| (s.inbox, s.wire));
        let after = wiring(&self.slots);
        for inbox in before.keys().chain(after.keys()).collect::<std::collections::BTreeSet<_>>() {
            if before.get(inbox) != after.get(inbox) {
                self.exec.rewire(*inbox, after.get(inbox).map_or(&[], Vec::as_slice));
            }
        }
    }

    /// Replace the bindings, keeping the subscriptions and arrivals of one re-sent unchanged.
    fn apply_binds(&mut self, subs: Vec<Sub>) {
        let mut old = std::mem::take(&mut self.binds);
        for sub in subs {
            let Sub::Bind { param, elem, key, source, id, vars } = sub else { continue };
            let mut previous = take_where(&mut old, |b| b.key == key);
            let mut streams = Vec::new();
            let mut kept_names = Vec::new();
            let mut resolved = Vec::with_capacity(vars.len());
            for (var, v) in vars {
                let v = match v {
                    Var::Stream { service } => {
                        let kept = previous
                            .as_mut()
                            .and_then(|p| take_where(&mut p.streams, |(n, s, _)| *n == var && *s == service));
                        if kept.is_some() {
                            kept_names.push(var.clone());
                        }
                        // A fresh subscription on a held slot is handed its newest frame at the
                        // next receive, so nothing has to be asked of the producer.
                        let subscriber = kept.map(|(_, _, s)| s).unwrap_or_else(|| self.hub.subscribe(&service));
                        streams.push((var.clone(), service.clone(), subscriber));
                        Var::Stream { service }
                    }
                    other => other,
                };
                resolved.push((var, v));
            }
            let mut expr = Expression::new(source, id, resolved);
            if let Some(p) = &previous {
                expr.carry(&p.expr, |name| kept_names.iter().any(|n| n == name));
            }
            self.binds.push(Bind { param, elem, key, expr, streams });
        }
        let mut pass = Pass::default();
        for dropped in old {
            if dropped.elem.is_none() {
                self.exec.functional(dropped.param, None);
            }
            pass.values |= self.evaluated.shift_remove(&dropped.key).is_some();
            if self.errors.shift_remove(&dropped.key).is_some() {
                pass.errors.push((dropped.key, None));
            }
        }
        self.report(pass);
    }

    /// A bell just hung rings once: a frame published before it hung is on the wire unannounced.
    fn apply_bells(&mut self, targets: Vec<Vec<(String, EventId)>>) {
        for (out, targets) in self.outs.iter_mut().zip(targets) {
            let mut old = std::mem::take(&mut out.bells);
            for (door, id) in targets {
                match take_where(&mut old, |(d, _, _)| *d == door) {
                    Some((_, bell, _)) => out.bells.push((door, bell, id)),
                    None => {
                        let bell = Doorbell::on(self.hub.door(&door));
                        bell.ring(id);
                        out.bells.push((door, bell, id));
                    }
                }
            }
        }
    }

    /// The recorder's queue on every armed output: opened by the arming, released by the
    /// recorder's read, so delivered frames stay.
    fn apply_records(&mut self, armed: &[(String, u64)]) {
        let depth = record_depth(self.engine);
        for (out, decl) in self.outs.iter_mut().zip(self.manifest.outputs) {
            let wanted = armed.iter().find(|(slot, _)| slot == decl.name).map(|(_, serial)| *serial);
            match (out.record.as_mut(), wanted) {
                (Some((held, port)), Some(serial)) if *held == serial => {
                    port.armed();
                    continue;
                }
                // A new arming is a new service: the old port keeps the name the recorder may
                // already have let go of, and is dropped once nobody reads it.
                (Some(_), Some(_)) => {
                    let (_, mut port) = out.record.take().expect("matched above");
                    port.retire();
                    self.retired.push(port);
                }
                (Some((_, port)), None) => {
                    port.retire();
                    if port.spent() {
                        out.record = None;
                    }
                    continue;
                }
                (None, None) => continue,
                (None, Some(_)) => {}
            }
            let serial = wanted.expect("armed above");
            out.record = Some((serial, self.hub.sender(&record_service(&self.base, decl.name, serial), depth)));
        }
    }

    fn index_of(&self, key: &ParamKey) -> Option<usize> {
        self.decls.iter().position(|d| d.group == key.group && d.name == key.name)
    }

    /// Record or clear a param's error, keeping only what CHANGED: the graph files the delta
    /// against the instance.
    fn record_error(&mut self, key: ParamKey, error: Option<String>, pass: &mut Pass) {
        let changed = match &error {
            Some(e) => self.errors.insert(key.clone(), e.clone()).as_ref() != Some(e),
            None => self.errors.shift_remove(&key).is_some(),
        };
        if changed {
            pass.errors.push((key, error));
        }
    }

    /// What a pass of evaluations changed, said ONCE — a batch yields at most one decision, and
    /// evaluating a node's every binding is one batch.
    fn report(&self, pass: Pass) {
        if pass.values {
            let evaluated = self.evaluated.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            self.shared.report(self.uid, self.born, Status::ParamValues { evaluated });
        }
        if !pass.errors.is_empty() {
            self.shared.report(self.uid, self.born, Status::BindingErrors { errors: pass.errors });
        }
    }

    /// File what a call into the executor changed.
    fn absorb(&mut self, ticked: Ticked) {
        let mut pass = Pass::default();
        for (key, error) in ticked.errors {
            self.record_error(key, error, &mut pass);
        }
        self.report(pass);
        if ticked.replan {
            self.shared.ask_settle();
        }
        let measured = [ticked.ufreq.map(|hz| Status::Ufreq { hz }), ticked.frame_share.map(|share| Status::FrameShare { share })];
        let now = Instant::now();
        if measured.iter().any(Option::is_some) && self.last_measured.is_none_or(|t| now - t >= UFREQ_REPORT) {
            self.last_measured = Some(now);
            for status in measured.into_iter().flatten() {
                self.shared.report(self.uid, self.born, status);
            }
        }
    }

    /// The live values, and the executor told when they moved.
    fn sync(&mut self) {
        let values: Vec<Param> = self.consts.iter().enumerate().map(|(i, value)| {
            // A pulse's source is a gate, never its value.
            let whole = self.binds.iter().find(|b| b.param == i && b.elem.is_none() && !matches!(value, Param::Pulse)).and_then(|b| self.evaluated.get(&b.key));
            let held = whole.unwrap_or(value).clone();
            // An element binding leaves its value in the cells, so a driven vector reads off them.
            if self.binds.iter().any(|b| b.param == i && b.elem.is_some()) {
                goofi_core::control::read(&goofi_core::Data::numbers(dims(&self.params, &self.decls, i)), &held)
            } else {
                held
            }
        }).collect();
        if values != self.values {
            self.moved.extend((0..values.len()).filter(|&i| self.values.get(i).is_some_and(|was| *was != values[i])));
            self.values = values;
            let ticked = self.exec.params_changed(&self.values);
            self.absorb(ticked);
        }
        // A param told to run the node holds a value the last run did not read.
        if self.wakes.iter().any(|i| self.moved.contains(i)) {
            self.ask_run();
        }
    }

    /// Ask the executor for one run, as the `common.trigger` pulse does.
    fn ask_run(&mut self) {
        if let Some(i) = self.decls.iter().position(|d| d.group == COMMON && d.name == common::TRIGGER) {
            let ticked = self.exec.pulse(i);
            self.absorb(ticked);
        }
    }

    /// The newest frame on every wire into the executor — a slot holds one, latest wins — and
    /// every binding a frame reached is evaluated once.
    fn receive(&mut self) {
        let mut moved = false;
        let (exec, bad) = (&mut self.exec, &mut self.bad_inputs);
        for s in &mut self.slots {
            let Some(payload) = s.subscriber.receive() else { continue };
            match decode(payload) {
                Ok(frame) => {
                    bad.shift_remove(&s.inbox);
                    moved |= exec.arrive(s.inbox, s.wire, &frame);
                }
                Err(why) => {
                    bad.insert(s.inbox, why);
                }
            }
        }
        if moved {
            self.shared.ask_settle();
        }
        let mut touched = Vec::new();
        let mut events = Vec::new();
        let mut undecodable = Vec::new();
        for (i, b) in self.binds.iter_mut().enumerate() {
            let gate = matches!(self.consts[b.param], Param::Pulse);
            // A writer publishes an event last: the sweep that takes one is made once more, so
            // the gate reads the event beside what was written with it.
            let mut event = true;
            while std::mem::take(&mut event) {
                for (var, _, subscriber) in &mut b.streams {
                    match subscriber.receive().map(decode) {
                        Some(Ok(frame)) => {
                            // An event is a gate's to read once, with its rest behind it. A value
                            // takes it at rest, and so does a gate that holds nothing of the
                            // stream yet: its first frame is of before it came.
                            let heard = gate && frame.is_event() && b.expr.vars.get(var).is_some_and(|held| held.value().is_some());
                            if heard {
                                events.push((i, var.clone(), frame.rest()));
                                event = true;
                            }
                            b.expr.deliver(var, if heard { frame } else { frame.rest() });
                            touched.push(i);
                        }
                        Some(Err(why)) => undecodable.push((b.key.clone(), format!("`{var}` does not decode: {why}"))),
                        None => {}
                    }
                }
            }
        }
        touched.dedup();
        // A bare source moves on arrival, and so does a gate or the source of a param that runs
        // the node; any other computed one is read before the next run.
        let mut pass = Pass::default();
        for i in touched {
            let param = self.binds[i].param;
            if self.binds[i].expr.id.is_none() || matches!(self.consts[param], Param::Pulse) || self.wakes.contains(&param) {
                self.evaluate(i, &mut pass);
            }
        }
        // The gate falls behind each event it read, so the next one is a rise again.
        for (i, var, rest) in events {
            self.binds[i].expr.deliver(&var, rest);
            self.evaluate(i, &mut pass);
        }
        for (key, why) in undecodable {
            self.record_error(key, Some(why), &mut pass);
        }
        self.report(pass);
        if moved || !self.binds.is_empty() {
            self.sync();
        }
    }

    /// Report the stage and the fault the node wears, when either moved. The fault is the
    /// executor's, else the first bad inbox.
    fn wear(&mut self) {
        let stage = self.exec.stage();
        if stage != self.stage {
            self.stage = stage;
            self.shared.report(self.uid, self.born, Status::Stage { stage });
        }
        let since = self.time.now();
        let fault = match self.exec.fault() {
            Some(Fault::Setup(msg)) => Some(NodeFault::Setup { msg, since }),
            Some(Fault::Process(msg)) => Some(NodeFault::Process { msg, since }),
            None => self
                .bad_inputs
                .first()
                .map(|(inbox, why)| NodeFault::Process { msg: format!("input {inbox} does not decode: {why}"), since }),
        };
        let same = match (&self.fault, &fault) {
            (Some(a), Some(b)) => std::mem::discriminant(a) == std::mem::discriminant(b) && a.msg() == b.msg(),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.fault = fault;
            self.shared.report(self.uid, self.born, Status::Fault { fault: self.fault.clone() });
        }
    }

    /// The run: the executor says what goes out on each output, onto the wire and its recording.
    fn tick(&mut self) {
        self.moved.clear();
        let readers: Vec<bool> = self.outs.iter().map(|o| o.publisher.readers() > 0).collect();
        let recorded: Vec<bool> = self.outs.iter().map(|o| o.record.as_ref().is_some_and(|(_, r)| !r.retired())).collect();
        let cx = Cx {
            consts: &self.consts,
            params: &self.params,
            readers: &readers,
            recorded: &recorded,
            now: self.time.now(),
            time: &self.time,
            uid: self.uid,
        };
        let outs = &mut self.outs;
        // A retired port is dropped HERE rather than at the disarm, so the release follows the
        // recorder's own reading and never outruns it.
        for out in outs.iter_mut() {
            if out.record.as_ref().is_some_and(|(_, p)| p.spent()) {
                out.record = None;
            }
        }
        let ticked = self.exec.run(&cx, &mut |i, out| {
            let Some(port) = outs.get(i) else { return };
            let (wire, record) = match out {
                Out::Wire(frame) => (Some(Payload::Data(frame.clone())), None),
                Out::Bytes(bytes) => (Some(Payload::Wire(bytes)), None),
                Out::Frame(frame) => (Some(Payload::Data(frame.clone())), Some(goofi_core::record::Frame::Data(frame.clone()))),
                Out::Record(frame) => (None, Some(frame)),
            };
            // The frame first, then every bell: a consumer woken first finds nothing and parks.
            if let Some(payload) = wire {
                port.publisher.publish(payload);
                for (_, bell, id) in &port.bells {
                    bell.ring(*id);
                }
            }
            if let (Some(frame), Some((_, rec))) = (record, port.record.as_ref()) {
                rec.send(frame);
            }
        });
        self.absorb(ticked);
    }

    /// Raise a pulse param, and tell the executor: the cell reads 1 until its one reader takes it.
    fn raise(&mut self, i: usize) {
        self.params[i].store(1.0f64.to_bits(), Ordering::Relaxed);
        let ticked = self.exec.pulse(i);
        self.absorb(ticked);
        if self.wakes.contains(&i) {
            self.ask_run();
        }
    }

    /// The param a binding is read into: an element binding reads as that one dimension, a scalar
    /// of the param's kind.
    fn target(&self, i: usize) -> Param {
        let b = &self.binds[i];
        match b.elem {
            Some(k) => self.consts[b.param].dim(k),
            None => self.consts[b.param].clone(),
        }
    }

    /// Read one binding now: a bare source as its frame, a computed one through the evaluator at
    /// this instant, and a source with nothing arrived leaves the literal standing.
    fn evaluate(&mut self, i: usize, pass: &mut Pass) {
        let target = self.target(i);
        let range = match &target {
            Param::Num { vmin, vmax, .. } => (*vmin, *vmax),
            _ => (0.0, 1.0),
        };
        let outcome = match self.binds[i].expr.inputs() {
            Err(e) => Err(e),
            Ok(None) => Ok(None),
            Ok(Some(Inputs::Bare(frame))) if frame.as_functional().is_none() => Ok(Some(goofi_core::control::read(&frame, &target))),
            Ok(Some(inputs)) => {
                let b = &self.binds[i];
                let evaluated = match (self.shared.evaluator.lock().clone(), inputs) {
                    (None, _) => Err("no expression evaluator available".to_string()),
                    (Some(ev), Inputs::Bare(frame)) => goofi_core::node::at(&*ev, &frame, self.time.position(), range).map_err(|e| e.0),
                    (Some(ev), Inputs::Computed(locals)) => {
                        ev.eval(b.expr.id.expect("computed"), &EvalCtx { locals: &locals, t: self.time.position(), range, state: Some(&b.expr.state) }).map_err(|e| e.0)
                    }
                };
                // A gate's level is the runtime's alone: the engine hears its rise as a pulse.
                let (param, whole) = (b.param, b.elem.is_none() && !matches!(target, Param::Pulse));
                evaluated.map(|frame| {
                    if whole && self.exec.frame(param, &frame) {
                        self.shared.ask_settle();
                    }
                    Some(goofi_core::control::read(&frame, &target))
                })
            }
        };
        self.land(i, outcome, pass);
    }

    /// One binding's value into its atomic — the literal when nothing has arrived or it cannot be
    /// evaluated — and the report of what changed.
    fn land(&mut self, i: usize, outcome: Result<Option<Param>, String>, pass: &mut Pass) {
        let b = &self.binds[i];
        let param = b.param;
        let elem = b.elem;
        let target = &self.target(i);
        let (value, error) = match outcome {
            Ok(Some(v)) if !scalar(&v).is_finite() => (None, Some(format!("evaluated to {}", scalar(&v)))),
            Ok(v) => (v, None),
            Err(e) => (None, Some(e)),
        };
        let key = b.key.clone();
        // A source on a pulse is a gate: the RISE is the request. A gate that cannot be read is
        // low, and one with nothing arrived keeps the edge memory.
        if matches!(target, Param::Pulse) {
            if let Some(level) = value.or(error.is_some().then_some(Param::Bool { value: false })) {
                let was_high = self.evaluated.insert(key.clone(), level.clone()).and_then(|p| p.as_bool()).unwrap_or(false);
                if !was_high && level.as_bool() == Some(true) {
                    self.raise(param);
                }
            }
            self.record_error(key, error, pass);
            return;
        }
        let held = value.as_ref().unwrap_or(target);
        match elem {
            Some(k) => store_dim(&self.params, &self.decls, param, k, scalar(held)),
            None => {
                // A whole write spares the dimensions an element binding of its own drives.
                let owned: Vec<usize> = self.binds.iter().filter(|o| o.param == param).filter_map(|o| o.elem).collect();
                let mut merged = held.clone();
                if !owned.is_empty() {
                    let mut dims = dims(&self.params, &self.decls, param);
                    for (k, v) in held.as_vec().unwrap_or_default().iter().enumerate() {
                        if !owned.contains(&k) && k < dims.len() {
                            dims[k] = *v;
                        }
                    }
                    merged = goofi_core::control::read(&goofi_core::Data::numbers(dims), held);
                }
                store(&self.params, &self.decls, param, &merged);
            }
        }
        pass.values |= match value {
            Some(v) => self.evaluated.insert(key.clone(), v.clone()).as_ref() != Some(&v),
            None => self.evaluated.shift_remove(&key).is_some(),
        };
        self.record_error(key, error, pass);
    }
}

/// What one pass of binding evaluations changed. The values ride as the WHOLE sparse map, which
/// the graph's copy is replaced with, so a value it is no longer told does not stay.
#[derive(Default)]
struct Pass {
    values: bool,
    errors: Vec<(ParamKey, Option<String>)>,
}

/// A param's scalar as an engine reads it: a number as itself, a bool as 0/1, an option as its
/// index, free text as 0, and a pulse — which holds no value — as 0.
pub fn scalar(p: &Param) -> f64 {
    p.as_f64().unwrap_or_else(|| match p {
        Param::Str { value, options: Some(options), .. } => {
            options.iter().position(|o| o == value).map_or(0.0, |i| i as f64)
        }
        _ => 0.0,
    })
}

/// The record's value for one declared param, the declared default where the record has none.
pub fn param_of(params: &ParamGroups, d: &ParamDecl) -> Param {
    goofi_core::node::param(params, d.group, d.name).cloned().unwrap_or_else(|| d.spec.to_param())
}

pub fn scalar_of(params: &ParamGroups, d: &ParamDecl) -> f64 {
    scalar(&param_of(params, d))
}

/// How many dimensions a declared param has.
pub fn dims_of(d: &ParamDecl) -> usize {
    match d.spec {
        goofi_core::node::ParamSpec::Num { default, .. } => default.len().max(1),
        _ => 1,
    }
}

/// A node's param cells: one per param, then every dimension past the first of each vector in
/// order — so a param's index is its cell, and a vector's tail is where [`tail_of`] says.
pub fn cells_of(params: &ParamGroups, decls: &[ParamDecl]) -> Vec<AtomicU64> {
    let mut cells: Vec<AtomicU64> = decls.iter().map(|d| AtomicU64::new(scalar_of(params, d).to_bits())).collect();
    for d in decls {
        let p = param_of(params, d);
        let value = p.as_vec().unwrap_or(&[]);
        cells.extend((1..dims_of(d)).map(|k| AtomicU64::new(value.get(k).copied().unwrap_or(0.0).to_bits())));
    }
    cells
}

/// The cell of param `i`'s second dimension; the rest follow it. The tails sit at the END of the
/// cells, so a reader holding only a prefix of the decls — an engine's own params without the
/// universal ones behind them, which are scalars — finds them all the same.
pub fn tail_of(cells: usize, decls: &[ParamDecl], i: usize) -> usize {
    let tails: usize = decls.iter().map(|d| dims_of(d) - 1).sum();
    cells - tails + decls[..i].iter().map(|d| dims_of(d) - 1).sum::<usize>()
}

/// Every dimension of param `i` as the cells hold it.
pub fn dims(cells: &[AtomicU64], decls: &[ParamDecl], i: usize) -> Vec<f64> {
    let tail = tail_of(cells.len(), decls, i);
    let at = |cell: usize| cells.get(cell).map_or(0.0, |a| f64::from_bits(a.load(Ordering::Relaxed)));
    std::iter::once(at(i)).chain((1..dims_of(&decls[i])).map(|k| at(tail + k - 1))).collect()
}

/// Param `i` into its cells, every dimension.
pub fn store(cells: &[AtomicU64], decls: &[ParamDecl], i: usize, p: &Param) {
    cells[i].store(scalar(p).to_bits(), Ordering::Relaxed);
    let tail = tail_of(cells.len(), decls, i);
    let value = p.as_vec().unwrap_or(&[]);
    for k in 1..dims_of(&decls[i]) {
        cells[tail + k - 1].store(value.get(k).copied().unwrap_or(0.0).to_bits(), Ordering::Relaxed);
    }
}

/// One dimension of param `i` into its cell, the rest left as they are.
pub fn store_dim(cells: &[AtomicU64], decls: &[ParamDecl], i: usize, k: usize, v: f64) {
    if k >= dims_of(&decls[i]) {
        return;
    }
    let cell = if k == 0 { i } else { tail_of(cells.len(), decls, i) + k - 1 };
    if let Some(c) = cells.get(cell) {
        c.store(v.to_bits(), Ordering::Relaxed);
    }
}

/// A `Str` param's text; any other kind has none, and nor has a param whose first desired state
/// has not arrived yet, since a runtime ticks before its consts arrive.
pub fn text(consts: &[Param], param: usize) -> String {
    match consts.get(param) {
        Some(Param::Str { value, .. }) => value.clone(),
        _ => String::new(),
    }
}

pub fn flag(consts: &[Param], param: usize) -> bool {
    consts.get(param).and_then(|p| p.as_bool()).unwrap_or(false)
}
