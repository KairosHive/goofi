//! The host executor: a node behind `goofi_sdk::node::Node`, run when its inputs or its own
//! schedule ask and held to its rate cap. Its params are the runtime's values, its faults are the
//! node's own, and what it emits is a frame the runtime puts on the wire.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use goofi_core::{Data, MetaValue, Param};
use goofi_sdk::node::{Inputs, Node, NodeCtx, NodeError, NodeResult, Outputs};
use goofi_core::node::{NodeManifest, NodeStage, ParamDecl, ParamGroups, ParamKey, ParamSpec, Params};
use indexmap::IndexMap;

use crate::{Cx, Executor, Fault, Out, RunPolicy, Ticked, COMMON};

/// How long a node waits between retries of a failed initialization — a free-running producer
/// would otherwise retry tens of times a second. Only a WAKE is paced: a param edit is a user asking.
const SETUP_RETRY: Duration = Duration::from_secs(1);

/// The smoothing factor of the `ufreq` EMA: how much the newest interval moves the estimate.
const UFREQ_EMA_ALPHA: f64 = 0.2;

/// How a node's instance is BUILT, deferred so the building happens on the node's own thread. A
/// Python node's construction executes its module, and `Graph::create_node` holds the graph mutex.
pub type NodeBuild = Box<dyn FnOnce(&ParamGroups) -> Box<dyn Node> + Send>;

fn guard<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(goofi_core::node::panic_message)
}

fn fold_panic(panicked: String) -> NodeResult {
    Err(NodeError(panicked))
}

/// One wire's cell on a `multi` slot: its service, its `node.slot` source, and its newest frame.
type MultiCells = Vec<(String, String, Option<Data>)>;

pub struct HostExecutor {
    manifest: &'static NodeManifest,
    decls: Vec<ParamDecl>,
    /// `None` when the build failed; the fault says why, and nothing runs.
    node: Option<Box<dyn Node>>,
    /// The live value per declared param, as the runtime last gave them.
    values: Vec<Param>,
    /// The same values as the node reads them, with the options a refresh re-enumerated. A pulse
    /// reads false, and true in the one `process` that takes its raised cell.
    effective: ParamGroups,
    policy: RunPolicy,
    /// Something asked this node to run and it has not run since.
    trigger_pending: bool,
    last_run: Option<Instant>,
    /// Latest-wins input cells, one per declared single input slot.
    inputs: IndexMap<&'static str, Option<Data>>,
    /// Per-WIRE latest-wins cells for each `multi` input slot, in the order the runtime last gave
    /// — which IS `Inputs::get_multi`'s connection order.
    multi_wires: IndexMap<&'static str, MultiCells>,
    ctx: NodeCtx,
    /// The node's emit counter for `meta["index"]` — engine-owned, the node never sees it.
    emits: u64,
    meter: goofi_supervisor::timing::RateMeter,
    initialized: bool,
    /// Until when a setup that failed is not tried again on a wake.
    retry: Option<goofi_supervisor::timing::Deadline>,
    fault: Option<Fault>,
}

impl HostExecutor {
    /// Build the node, seed its params and run `setup()`, on the thread that will run it.
    pub fn new(
        manifest: &'static NodeManifest,
        decls: Vec<ParamDecl>,
        build: NodeBuild,
        params: &ParamGroups,
    ) -> HostExecutor {
        let values: Vec<Param> = decls.iter().map(|d| crate::param_of(params, d)).collect();
        let mut effective = ParamGroups::new();
        for (d, v) in decls.iter().zip(&values) {
            let read = if matches!(d.spec, ParamSpec::Pulse) { Param::Bool { value: false } } else { v.clone() };
            effective.entry(d.group.to_string()).or_default().insert(d.name.to_string(), read);
        }
        let (node, fault) = match guard(|| build(&effective)) {
            Ok(node) => (Some(node), None),
            Err(msg) => (None, Some(Fault::Process(msg))),
        };
        let mut exec = HostExecutor {
            manifest,
            decls,
            node,
            values,
            policy: RunPolicy::from_params(&effective),
            effective,
            trigger_pending: false,
            last_run: None,
            inputs: manifest.inputs.iter().filter(|s| !s.multi).map(|s| (s.name, None)).collect(),
            multi_wires: manifest.inputs.iter().filter(|s| s.multi).map(|s| (s.name, Vec::new())).collect(),
            ctx: NodeCtx::default(),
            emits: 0,
            meter: goofi_supervisor::timing::RateMeter::default(),
            initialized: false,
            retry: None,
            fault,
        };
        exec.initialize();
        exec
    }

    /// The initialization gate: a node whose `setup()` failed is UNINITIALIZED, so nothing runs
    /// against it, and any interaction retries the initialization first. Answers whether it is up.
    fn ensure_initialized(&mut self) -> bool {
        if !self.initialized {
            self.initialize();
        }
        self.initialized
    }

    /// The same gate on a WAKE, which is not a user asking but one of however many the pacer
    /// admits — so the retry is paced, and every attempt restarts the window.
    fn ensure_initialized_paced(&mut self) -> bool {
        if self.initialized {
            return true;
        }
        if self.retry.is_some_and(|until| !until.passed()) {
            return false;
        }
        self.ensure_initialized()
    }

    /// The param replay and `setup()` together, which are one unit — a retry re-runs both. A
    /// panic in either is the node's boot error, never an unwind through the caller's lock.
    fn initialize(&mut self) {
        let Some(node) = self.node.as_mut() else { return };
        self.retry = Some(goofi_supervisor::timing::Deadline::within(SETUP_RETRY));
        let mut last_error = None;
        for (group, entries) in &self.effective {
            if group == COMMON {
                continue;
            }
            for (name, value) in entries {
                // A pulse is a request, so there is no value to replay and nothing it ever changed.
                if self.decls.iter().any(|d| d.group == group && d.name == name && matches!(d.spec, ParamSpec::Pulse)) {
                    continue;
                }
                let key = ParamKey::new(group.as_str(), name.as_str());
                if let Err(e) = guard(|| node.on_param_changed(&key, value)).unwrap_or_else(fold_panic) {
                    last_error.get_or_insert(e.0);
                }
            }
        }
        let started = guard(|| node.setup(&mut self.ctx, &Params::new(&self.effective))).unwrap_or_else(fold_panic);
        if let Err(e) = started {
            last_error.get_or_insert(e.0);
        }
        match last_error {
            None => {
                self.initialized = true;
                self.fault = None;
            }
            Some(msg) => self.fault = Some(Fault::Setup(msg)),
        }
    }

    /// Run the param hook, recording a rejection or a panic as that param's error — a node is
    /// third-party code and its hooks run where a panic would otherwise escape the loop.
    fn on_param_changed(&mut self, key: &ParamKey, value: &Param, ticked: &mut Ticked) {
        let Some(node) = self.node.as_mut() else { return };
        let result = guard(|| node.on_param_changed(key, value)).unwrap_or_else(fold_panic);
        ticked.errors.push((key.clone(), result.err().map(|e| e.0)));
    }

    /// A `required` input slot holding no frame, or `None`. A slot wired to a producer that has
    /// emitted nothing reads the same as an unwired one.
    fn missing_required(&self) -> Option<&'static str> {
        self.manifest.inputs.iter().filter(|s| s.required).find_map(|slot| {
            let absent = if slot.multi {
                self.multi_wires.get(slot.name).is_none_or(|c| !c.iter().any(|(_, _, f)| f.is_some()))
            } else {
                self.inputs.get(slot.name).and_then(Option::as_ref).is_none()
            };
            absent.then_some(slot.name)
        })
    }

    /// The present frames on each `multi` slot, in wire order — absent wires dropped, so a node
    /// sees only the frames that actually arrived.
    fn materialize_multis(&self) -> goofi_sdk::node::MultiFrames {
        self.multi_wires
            .iter()
            .map(|(slot, cells)| {
                (*slot, cells.iter().filter_map(|(_, source, f)| f.clone().map(|d| (source.clone(), d))).collect())
            })
            .collect()
    }

    /// The frames this run was made from, as [`goofi_core::META_SOURCE`] says them: per input
    /// slot, each frame held there, named by its node, output, index and the run that made it.
    /// `Null` for a run that held none.
    fn source(&self) -> MetaValue {
        let singles = self.inputs.iter().map(|(slot, cell)| (*slot, cell.iter().collect::<Vec<_>>()));
        let multis = self.multi_wires.iter().map(|(slot, cells)| (*slot, cells.iter().filter_map(|(_, _, f)| f.as_ref()).collect()));
        let mut inputs = BTreeMap::new();
        for (slot, frames) in singles.chain(multis) {
            let held: Vec<MetaValue> = frames.into_iter().filter_map(|f| origin(f.meta())).collect();
            if !held.is_empty() {
                inputs.insert(slot.to_string(), MetaValue::List(held));
            }
        }
        if inputs.is_empty() { MetaValue::Null } else { MetaValue::Map(inputs) }
    }

    /// Every pulse param as this run reads it: with `take`, true where its cell was raised, which
    /// lowers the cell; without, false again.
    fn pulses(&mut self, cells: &[std::sync::atomic::AtomicU64], take: bool) {
        for (i, d) in self.decls.iter().enumerate().filter(|(_, d)| matches!(d.spec, ParamSpec::Pulse)) {
            let value = take && cells.get(i).is_some_and(|c| c.swap(0, std::sync::atomic::Ordering::Relaxed) != 0);
            if let Some(read) = self.effective.get_mut(d.group).and_then(|g| g.get_mut(d.name)) {
                *read = Param::Bool { value };
            }
        }
    }

    fn process(&mut self, cx: &Cx<'_>, publish: &mut dyn FnMut(usize, Out<'_>)) -> Option<f64> {
        if let Some(slot) = self.missing_required() {
            self.fault = Some(Fault::Process(format!("required input slot `{slot}` has no data")));
            return None;
        }
        self.pulses(cx.params, true);
        let ufreq = self.process_taken(cx, publish);
        self.pulses(cx.params, false);
        // An event an input held is taken by the run that read it, as a pulse is.
        let multi = self.multi_wires.values_mut().flat_map(|cells| cells.iter_mut().map(|cell| &mut cell.2));
        for cell in self.inputs.values_mut().chain(multi) {
            if let Some(frame) = cell.as_mut().filter(|frame| frame.is_event()) {
                *frame = frame.spent();
            }
        }
        ufreq
    }

    fn process_taken(&mut self, cx: &Cx<'_>, publish: &mut dyn FnMut(usize, Out<'_>)) -> Option<f64> {
        self.ctx.take_cleared_inputs();
        self.ctx.now = cx.now;
        let multis = self.materialize_multis();
        let mut outputs = self.manifest.output_buffer();
        let node = self.node.as_mut()?;
        let result = {
            let inputs = Inputs::with_multi(&self.inputs, &multis);
            let params = Params::new(&self.effective);
            let mut out = Outputs::new(&mut outputs);
            guard(|| node.process(&inputs, &mut out, &mut self.ctx, &params)).unwrap_or_else(fold_panic)
        };
        let clears = self.ctx.take_cleared_inputs();
        let result = result.and_then(|()| {
            for slot in self.manifest.outputs {
                let Some(Some(frame)) = outputs.get(slot.name) else { continue };
                match (slot.kind, frame.value()) {
                    (goofi_core::SlotType::Texture, goofi_core::Value::Texture(texture)) => texture.validate()?,
                    (goofi_core::SlotType::Texture, _) => return Err(NodeError(format!("output `{}` is a TEXTURE: return a texture", slot.name))),
                    (_, goofi_core::Value::Texture(_)) => return Err(NodeError(format!("output `{}` is not a TEXTURE, and was given a texture", slot.name))),
                    _ => {}
                }
            }
            if let Some(name) = clears.iter().find(|name| !self.manifest.inputs.iter().any(|slot| slot.name == *name)) {
                return Err(NodeError(format!("no input slot `{name}`")));
            }
            for name in clears {
                if let Some(cell) = self.inputs.get_mut(name.as_str()) {
                    *cell = None;
                }
                if let Some(cells) = self.multi_wires.get_mut(name.as_str()) {
                    for (_, _, cell) in cells {
                        *cell = None;
                    }
                }
            }
            Ok(())
        });
        match result {
            Ok(()) => {
                self.fault = None;
                // Nothing emitted: no meta to stamp, and the meter moves only on a productive emit.
                if outputs.values().all(Option::is_none) {
                    return None;
                }
                // The engine's own meta goes on before anything leaves the node — there is no
                // second stamping site. The clock is read once the run is over: its `procend`.
                // A gap in `index` means a frame was LOST; `ufreq` is the node's own EMA of the
                // inter-emit interval, inverted, `None` until the second emit, and never inherited.
                let run = goofi_core::Run { procstart: cx.now, procend: cx.time.now(), index: self.emits, ufreq: self.meter.note(cx.now, UFREQ_EMA_ALPHA) };
                self.emits += 1;
                let (node, source) = (cx.uid.to_hex(), self.source());
                for (i, (slot, frame)) in outputs.iter().enumerate() {
                    if let Some(frame) = frame {
                        publish(i, Out::Frame(&frame.with_stamps(&run, &node, slot, source.clone())));
                    }
                }
                run.ufreq
            }
            Err(e) => {
                self.fault = Some(Fault::Process(e.0));
                None
            }
        }
    }
}

impl Executor for HostExecutor {
    fn arrive(&mut self, inbox: usize, wire: usize, frame: &Data) -> bool {
        let Some(decl) = self.manifest.inputs.get(inbox) else { return false };
        if decl.multi {
            // A wire index the last set does not name is dropped rather than appended: appending
            // would put the frame where `Inputs::get_multi` reads another producer.
            match self.multi_wires.get_mut(decl.name).and_then(|cells| cells.get_mut(wire)) {
                Some(cell) => cell.2 = Some(frame.clone()),
                None => return false,
            }
        } else {
            self.inputs.insert(decl.name, Some(frame.clone()));
        }
        if decl.trigger_process {
            self.trigger_pending = true;
        }
        false
    }

    /// A surviving wire keeps its frame, and a wire that left takes its frame with it. A single
    /// slot is told only when its wires moved, and it does not know which wire its frame came
    /// from: it holds no frame after that, or a node keeps running on a producer it left.
    fn rewire(&mut self, inbox: usize, wires: &[(String, String)]) {
        let Some(decl) = self.manifest.inputs.get(inbox) else { return };
        if let Some(cells) = self.multi_wires.get_mut(decl.name) {
            let mut previous = std::mem::take(cells);
            *cells = wires
                .iter()
                .map(|(service, source)| {
                    let held = previous.iter_mut().find(|(name, _, _)| name == service).and_then(|(_, _, frame)| frame.take());
                    (service.clone(), source.clone(), held)
                })
                .collect();
        } else {
            self.inputs.insert(decl.name, None);
        }
    }

    /// A moved `common.*` value re-paces; any other reaches the node's hook — through the retry's
    /// replay on an uninitialized node, which hears nothing else.
    fn params_changed(&mut self, values: &[Param]) -> Ticked {
        let mut ticked = Ticked::default();
        let mut moved = Vec::new();
        let mut repace = false;
        for (i, (d, value)) in self.decls.iter().zip(values).enumerate() {
            if self.values.get(i) == Some(value) {
                continue;
            }
            self.effective.entry(d.group.to_string()).or_default().insert(d.name.to_string(), value.clone());
            if d.group == COMMON {
                repace = true;
            } else {
                moved.push((ParamKey::new(d.group, d.name), value.clone()));
            }
        }
        self.values = values.to_vec();
        if repace {
            self.policy = RunPolicy::from_params(&self.effective);
        }
        if moved.is_empty() {
            return ticked;
        }
        // A param write is an INTERACTION, and an interaction retries the initialization first.
        // `initialize` replays the whole record, so a retry that succeeded has delivered the edit.
        let was = self.initialized;
        if self.ensure_initialized() && was {
            for (key, value) in &moved {
                self.on_param_changed(key, value, &mut ticked);
            }
        }
        ticked
    }

    /// The hook hears a pulse now; `process` reads it true at its next run, which the pulse asks
    /// for where the param runs the node.
    fn pulse(&mut self, param: usize) -> Ticked {
        let mut ticked = Ticked::default();
        let Some(d) = self.decls.get(param) else { return ticked };
        let key = ParamKey::new(d.group, d.name);
        if d.group == COMMON && d.name == crate::common::TRIGGER {
            self.trigger_pending = true;
            return ticked;
        }
        if self.ensure_initialized() {
            let params = Params::new(&self.effective);
            let node = self.node.as_mut().expect("initialized");
            let fired = guard(|| node.on_pulse(&key, &params)).unwrap_or_else(fold_panic);
            ticked.errors.push((key, fired.err().map(|e| e.0)));
        }
        ticked
    }

    /// Re-enumerate a refreshable `Str` param's options: the node's own copy moves too, so its
    /// next build reads fresh. An interaction retries the initialization first, so a picker whose
    /// node failed `setup()` rescans as soon as that node comes up.
    fn refresh(&mut self, param: usize) -> Option<Vec<String>> {
        let d = *self.decls.get(param)?;
        let key = ParamKey::new(d.group, d.name);
        if !self.ensure_initialized() {
            return None;
        }
        let params = Params::new(&self.effective);
        let node = self.node.as_mut()?;
        let options = guard(|| node.on_param_refreshed(&key, &params)).unwrap_or(None)?;
        if let Some(Param::Str { options: slot, .. }) = self.effective.get_mut(d.group).and_then(|g| g.get_mut(d.name)) {
            *slot = Some(options.clone());
        }
        Some(options)
    }

    /// An autotriggering node always wants to run; any other when something triggered it; both
    /// are held to the rate cap, read fresh so a cap edited mid-park takes effect on the spot.
    /// `last_run` is in the past, so answering it is "due now".
    fn next_wake(&self, last_run: Instant) -> Option<Instant> {
        if !(self.policy.autotrigger || self.trigger_pending) {
            return None;
        }
        let (Some(last), Some(period)) = (self.last_run, self.policy.period()) else { return Some(last_run) };
        // A period no wait can count, as a cap next to nothing gives, is no wake of its own: a
        // ring or a new cap is the next one.
        Duration::try_from_secs_f64(period).ok().and_then(|period| last.checked_add(period))
    }

    fn run(&mut self, cx: &Cx<'_>, publish: &mut dyn FnMut(usize, Out<'_>)) -> Ticked {
        // The frame that asked for this run has been seen; holding it would fire the node twice
        // the moment it recovers. Consumed whether or not the run itself gets as far as `process`.
        self.trigger_pending = false;
        self.last_run = Some(Instant::now());
        let mut ticked = Ticked::default();
        if self.ensure_initialized_paced() {
            ticked.ufreq = self.process(cx, publish);
        }
        ticked
    }

    fn fault(&self) -> Option<Fault> {
        self.fault.clone()
    }

    fn stage(&self) -> NodeStage {
        if self.initialized { NodeStage::Ready } else { NodeStage::Setup }
    }
}

/// An input frame as a `source` entry names it, off its own stamps: the node and output it came
/// from, its index, and when its run began and it left; nothing for a frame no engine stamped.
fn origin(meta: &goofi_core::Meta) -> Option<MetaValue> {
    let (index, procstart, procend) = (meta.index()?, meta.procstart()?, meta.procend()?);
    let (node, slot) = meta.origin()?;
    Some(MetaValue::Map(BTreeMap::from([
        ("node".to_string(), MetaValue::Str(node.to_string())),
        ("slot".to_string(), MetaValue::Str(slot.to_string())),
        ("index".to_string(), MetaValue::Uint(index)),
        ("procstart".to_string(), MetaValue::Float(procstart)),
        ("procend".to_string(), MetaValue::Float(procend)),
    ])))
}
