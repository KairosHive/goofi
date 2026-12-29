//! The host half of the boundary: whatever answers a call in codec bytes — a vtable in this
//! process, or a child that holds one — behind the same [`Node`] the engine runs everything as.

use std::ffi::c_void;

use goofi_codec::rpc::{self, Output, ProcessOutput, Response};
use goofi_core::Data;
use goofi_core::node::{NodeManifest, ParamKey, ParamSpec, Params};

use goofi_sdk::node::abi::{collect, Bytes, Ctx, Segments, VTable};
use goofi_sdk::node::{Inputs, Node, NodeCtx, NodeError, NodeResult, Outputs};

/// One loaded node type: its vtable.
pub struct Loaded {
    vtable: &'static VTable,
}

impl Loaded {
    /// # Safety
    /// `library` was built by [`goofi_sdk::node::cdylib!`] at this SDK's version — its `goofi_version`
    /// was read and matched before this is called.
    pub unsafe fn open(library: &'static libloading::Library) -> Result<Loaded, String> {
        Ok(Loaded { vtable: goofi_build::vtable::<VTable>(library, c"goofi_host_node")? })
    }

    /// A fresh instance of the type `manifest` declares.
    pub fn instantiate(&self, manifest: &'static NodeManifest) -> Box<dyn Node> {
        Box::new(CodecNode::new(self.raw(), in_slots(manifest), pulses(manifest)))
    }

    /// A fresh instance, request bytes in and reply bytes out — what a hosted child forwards
    /// across its exchange.
    pub fn raw(&self) -> Raw {
        Raw { node: unsafe { (self.vtable.create)() }, vtable: self.vtable }
    }
}

/// One instance behind the vtable, spoken to in codec bytes.
pub struct Raw {
    node: *mut c_void,
    vtable: &'static VTable,
}

// The instance is used from the one thread that runs it, as every node is.
unsafe impl Send for Raw {}

/// Whoever answers a request in codec bytes: the vtable itself, or a child that holds it. The
/// one child RPC: every implementation takes `now` and the request's runs.
pub trait Call: Send {
    fn call(&mut self, now: f64, request: &[&[u8]]) -> Result<Vec<u8>, String>;
    /// Whether the answerer holds no params yet — a child not running — so the next call must be
    /// a setup carrying the whole map. False for the vtable, which lives as long as the node.
    fn needs_seed(&mut self) -> bool {
        false
    }
}

impl Call for Raw {
    fn call(&mut self, now: f64, request: &[&[u8]]) -> Result<Vec<u8>, String> {
        if self.node.is_null() {
            return Err("the node's constructor panicked".into());
        }
        let runs: Vec<Bytes> = request.iter().map(|r| Bytes::of(r)).collect();
        let mut reply: Vec<u8> = Vec::new();
        // SAFETY: the entry is the node's own, `request` and the sink live for the call.
        unsafe { (self.vtable.call)(self.node, Ctx { now }, Segments::of(&runs), &mut reply as *mut Vec<u8> as *mut c_void, collect) };
        Ok(reply)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        unsafe { (self.vtable.destroy)(self.node) }
    }
}

/// Each declared input slot with whether it is `multi`: what a call's present frames are named by.
pub fn in_slots(manifest: &NodeManifest) -> Vec<(&'static str, bool)> {
    manifest.inputs.iter().map(|s| (s.name, s.multi)).collect()
}

/// Each pulse param a node reads, by group and name: what a call names the raised ones by. The
/// declared ones, and the `common.trigger` every signal node holds.
pub fn pulses(manifest: &NodeManifest) -> Vec<(&'static str, &'static str)> {
    let declared = manifest.params.iter().filter(|d| matches!(d.spec, ParamSpec::Pulse)).map(|d| (d.group, d.name));
    declared.chain([(crate::COMMON, crate::common::TRIGGER)]).collect()
}

/// A node behind a [`Call`]: the `Node` the engine runs, marshalled in codec bytes. Its drop
/// sends `Stop`, so a child releases what it holds before it goes.
pub struct CodecNode<C: Call> {
    call: C,
    in_slots: Vec<(&'static str, bool)>,
    /// The declared pulse params: each crosses with the `process` call that reads it true.
    pulses: Vec<(&'static str, &'static str)>,
    /// Whether the answerer's setup succeeded; a refused one is asked again before the next run.
    seeded: bool,
}

impl<C: Call> CodecNode<C> {
    pub fn new(call: C, in_slots: Vec<(&'static str, bool)>, pulses: Vec<(&'static str, &'static str)>) -> CodecNode<C> {
        CodecNode { call, in_slots, pulses, seeded: false }
    }

    fn call(&mut self, now: f64, request: &[&[u8]]) -> Result<Response, String> {
        rpc::decode_response(self.call.call(now, request)?)
    }

    /// A child that is not running knows no params: it is seeded with the whole map before it is
    /// asked anything else, which also re-seeds one that replaced a failed child.
    fn seed(&mut self, now: f64, p: &Params<'_>) -> Result<(), NodeError> {
        if self.seeded && !self.call.needs_seed() {
            return Ok(());
        }
        self.setup_with(now, p)
    }

    fn setup_with(&mut self, now: f64, p: &Params<'_>) -> NodeResult {
        let request = goofi_codec::rpc::encode_setup_request(p.groups()).map_err(|e| NodeError(e.to_string()))?;
        let done = Self::done(self.call(now, &[&request]));
        self.seeded = done.is_ok();
        done
    }

    fn done(answer: Result<Response, String>) -> NodeResult {
        match answer {
            Ok(Response::Process(_)) => Ok(()),
            Ok(Response::NodeError(msg)) => Err(NodeError(msg)),
            Ok(Response::Options(_)) => Err(NodeError("the node answered options where none were asked".into())),
            Err(e) => Err(NodeError(e)),
        }
    }
}

impl<C: Call> Drop for CodecNode<C> {
    fn drop(&mut self) {
        let _ = self.call.call(0.0, &[rpc::STOP]);
    }
}

impl<C: Call> Node for CodecNode<C> {
    fn setup(&mut self, ctx: &mut NodeCtx, p: &Params<'_>) -> NodeResult {
        self.setup_with(ctx.now, p)
    }

    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, ctx: &mut NodeCtx, p: &Params<'_>) -> NodeResult {
        self.seed(ctx.now, p)?;
        let present = present(self.in_slots.iter().copied(), inp);
        let raised: Vec<_> = self.pulses.iter().copied().filter(|(group, name)| p.bool(group, name) == Some(true)).collect();
        let request = goofi_codec::rpc::encode_request(&present, &raised).map_err(|e| NodeError(e.to_string()))?;
        match self.call(ctx.now, &request.iter().map(|r| &**r).collect::<Vec<_>>()) {
            Ok(Response::Process(result)) => apply(result, inp, out, ctx),
            other => Self::done(other),
        }
    }

    /// One moved param. A child not running hears it with the whole map, at its next seed.
    fn on_param_changed(&mut self, key: &ParamKey, v: &goofi_core::Param) -> NodeResult {
        if !self.seeded || self.call.needs_seed() {
            return Ok(());
        }
        let request = goofi_codec::rpc::encode_param_request(&key.group, &key.name, v).map_err(|e| NodeError(e.to_string()))?;
        Self::done(self.call(0.0, &[&request]))
    }

    fn on_param_refreshed(&mut self, key: &ParamKey, p: &Params<'_>) -> Option<Vec<String>> {
        self.seed(0.0, p).ok()?;
        let request = goofi_codec::rpc::encode_refresh_request(&key.group, &key.name).ok()?;
        match self.call(0.0, &[&request]) {
            Ok(Response::Options(options)) => options,
            _ => None,
        }
    }

    fn on_pulse(&mut self, key: &ParamKey, p: &Params<'_>) -> NodeResult {
        self.seed(0.0, p)?;
        let request = goofi_codec::rpc::encode_pulse_request(&key.group, &key.name).map_err(|e| NodeError(e.to_string()))?;
        Self::done(self.call(0.0, &[&request]))
    }
}

/// Every present frame, a `multi` slot's under its one name repeated, each with its source; a
/// single slot's has none. `slots` is each declared input with whether it is `multi`.
pub fn present<'a>(slots: impl Iterator<Item = (&'a str, bool)>, inp: &'a Inputs<'_>) -> Vec<(&'a str, &'a str, &'a Data)> {
    let mut present = Vec::new();
    for (name, multi) in slots {
        if multi {
            present.extend(inp.get_multi(name).iter().map(|(source, d)| (name, source.as_str(), d)));
        } else if let Some(d) = inp.get(name) {
            present.push((name, "", d));
        }
    }
    present
}

/// Land a call's outputs and clears: an output that names an input is that input's own frame.
pub fn apply(result: ProcessOutput, inp: &Inputs<'_>, out: &mut Outputs<'_>, ctx: &mut NodeCtx) -> NodeResult {
    for slot in result.clear_inputs {
        ctx.clear_input(&slot);
    }
    for (slot, output) in result.outputs {
        let data = match output {
            Output::Frame(data) => data,
            Output::Input { slot: input, index } => inp
                .at(&input, index)
                .cloned()
                .ok_or_else(|| NodeError(format!("output `{slot}` names input `{input}`, which holds no frame")))?,
        };
        out.set(&slot, data);
    }
    Ok(())
}
