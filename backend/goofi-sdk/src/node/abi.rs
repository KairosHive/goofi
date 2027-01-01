//! The C boundary a built host node crosses: one `extern "C"` call over codec
//! bytes, the shim that puts an author's [`Node`] behind it, and the two macros a node file and
//! its generated crate spell. Code and plain data cross, and the host's [`Carrier`]: through
//! it a frame is read where it lies. That holds while the program and the runtime library lay
//! a frame out alike: they are of one source, the program's build refuses a second compiler,
//! and the program opens a library only with its own layout number ([`goofi_core::LAYOUT`]).

use std::ffi::{c_char, c_void};
use std::panic::{catch_unwind, AssertUnwindSafe};

use goofi_codec::rpc::{Emitted, Request};
use goofi_codec::Out;
use goofi_core::{Carrier, Data};
use goofi_core::node::{ParamKey, Params};
use indexmap::IndexMap;

use crate::node::{Inputs, Manifest, Node, NodeCtx, Outputs};

pub use goofi_core::node::abi::{collect, Bytes, Segments, Write};

/// What a node may ask its runtime, as plain data.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Ctx {
    pub now: f64,
    /// A `&dyn Carrier` of the host, for the call: how the request's frames are read and the
    /// reply's are sent.
    pub carrier: *const c_void,
}

#[repr(C)]
pub struct VTable {
    pub create: unsafe extern "C" fn() -> *mut c_void,
    pub destroy: unsafe extern "C" fn(node: *mut c_void),
    /// The one entry: a request in, which says what it asks, and a reply out through the host's sink.
    pub call: unsafe extern "C" fn(node: *mut c_void, ctx: Ctx, request: Segments, sink: *mut c_void, write: Write),
}

/// The `goofi_describe` answer: the manifest as the probe schema — the one schema every
/// out-of-crate node answers.
pub fn describe_c(cell: &'static std::sync::OnceLock<std::ffi::CString>, engine: &str, m: &Manifest) -> *const c_char {
    goofi_core::node::abi::describe_once(cell, || goofi_core::node::describe(engine, m.tags, m.doc, m.inputs, m.outputs, m.params, m.producer))
}

/// The instance behind a `*mut c_void`: the author's node and what the shim keeps around it.
pub struct Instance {
    node: Box<dyn Node>,
    manifest: &'static Manifest,
    ctx: NodeCtx,
    /// The live params, seeded by the setup and moved one at a time: a run carries none.
    params: goofi_core::node::ParamGroups,
}

/// Box a fresh node for the host; a constructor that panics answers null, which the host
/// reports as the node's setup error rather than unwinding across the boundary.
pub fn instance(create: impl FnOnce() -> Box<dyn Node>, manifest: &'static Manifest) -> *mut c_void {
    match catch_unwind(AssertUnwindSafe(create)) {
        Ok(node) => Box::into_raw(Box::new(Instance { node, manifest, ctx: NodeCtx::default(), params: Default::default() })) as *mut c_void,
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `node` came from [`instance`] and is not used after this.
pub unsafe extern "C" fn destroy(node: *mut c_void) {
    if !node.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(node as *mut Instance))));
    }
}

/// What a request answers, encoded onto the host's sink only once the whole call succeeded.
enum Answer {
    Done,
    Process { outputs: IndexMap<&'static str, Option<Data>>, inputs: Vec<(&'static str, usize, Data)>, clears: Vec<String> },
    Options(Option<Vec<String>>),
}

/// The host's sink as a codec sink: each run the node writes lands in the host's own buffer.
struct Sink {
    sink: *mut c_void,
    write: Write,
}

impl<'a> Out<'a> for Sink {
    fn put(&mut self, bytes: &[u8]) {
        // SAFETY: the host handed `sink` and `write` for this call, and `bytes` is a live slice.
        unsafe { (self.write)(self.sink, Bytes::of(bytes)) }
    }
}

/// The one entry: decode the request, do what it asks, encode the answer — a refusal or a panic
/// is an error reply.
///
/// # Safety
/// `node` came from [`instance`]; `request` and `sink` are the host's for the call.
pub unsafe extern "C" fn call(node: *mut c_void, ctx: Ctx, request: Segments, sink: *mut c_void, write: Write) {
    let inst = &mut *(node as *mut Instance);
    inst.ctx.now = ctx.now;
    let request = request.as_slices();
    // SAFETY: the host's carrier, alive for the call.
    let carrier: &dyn Carrier = *(ctx.carrier as *const &dyn Carrier);
    let mut out = Sink { sink, write };
    // An encoder decides before its first byte, so a refused answer leaves the sink for the error.
    let encoded = match catch_unwind(AssertUnwindSafe(|| answer(inst, &request, carrier))) {
        Ok(Err(e)) => Err(e),
        Err(p) => Err(goofi_core::node::panic_message(p)),
        Ok(Ok(Answer::Done)) => goofi_codec::rpc::encode_response(&[], &[], &mut out, carrier).map_err(|e| e.to_string()),
        Ok(Ok(Answer::Process { outputs, inputs, clears })) => {
            // An output that IS an input crosses as that input's name: the host still holds it.
            let emitted: Vec<(&str, Emitted<'_>)> = outputs
                .iter()
                .filter_map(|(name, d)| d.as_ref().map(|d| (*name, d)))
                .map(|(name, d)| match inputs.iter().find(|(_, _, i)| i.same(d)) {
                    Some((slot, index, _)) => (name, Emitted::Input { slot, index: *index }),
                    None => (name, Emitted::Frame(d)),
                })
                .collect();
            goofi_codec::rpc::encode_response(&emitted, &clears, &mut out, carrier).map_err(|e| e.to_string())
        }
        Ok(Ok(Answer::Options(options))) => {
            goofi_codec::rpc::encode_options_response(&options).map(|bytes| out.put(&bytes)).map_err(|e| e.to_string())
        }
    };
    if let Err(e) = encoded {
        out.put(&goofi_codec::rpc::encode_error_response(&e));
    }
}

/// What one request asks of the node. The params cross once, on the setup, and then only as the
/// one that moved.
fn answer(inst: &mut Instance, request: &[&[u8]], carrier: &dyn Carrier) -> Result<Answer, String> {
    let request: std::sync::Arc<dyn goofi_core::Memory> = std::sync::Arc::new(request.concat());
    match goofi_codec::rpc::decode_request(&request, 0, carrier)? {
        Request::Setup { params } => {
            inst.params = params;
            inst.node.setup(&mut inst.ctx, &Params::new(&inst.params)).map_err(|e| e.0)?;
            Ok(Answer::Done)
        }
        Request::Process { slots } => {
            let mut singles: IndexMap<&'static str, Option<Data>> =
                inst.manifest.inputs.iter().filter(|s| !s.multi).map(|s| (s.name, None)).collect();
            let mut multis: crate::node::MultiFrames =
                inst.manifest.inputs.iter().filter(|s| s.multi).map(|s| (s.name, Vec::new())).collect();
            for (name, source, data) in slots {
                if let Some(frames) = multis.get_mut(name.as_str()) {
                    frames.push((source, data));
                } else if let Some(slot) = singles.get_mut(name.as_str()) {
                    *slot = Some(data);
                }
            }
            let mut outputs: IndexMap<&'static str, Option<Data>> =
                inst.manifest.outputs.iter().map(|o| (o.name, None)).collect();
            let inputs = Inputs::with_multi(&singles, &multis);
            let mut out = Outputs::new(&mut outputs);
            inst.ctx.take_cleared_inputs();
            inst.node.process(&inputs, &mut out, &mut inst.ctx, &Params::new(&inst.params)).map_err(|e| e.0)?;
            let inputs = singles
                .iter()
                .filter_map(|(slot, d)| d.clone().map(|d| (*slot, 0, d)))
                .chain(multis.iter().flat_map(|(slot, frames)| frames.iter().enumerate().map(|(i, (_, d))| (*slot, i, d.clone()))))
                .collect();
            Ok(Answer::Process { outputs, inputs, clears: inst.ctx.take_cleared_inputs() })
        }
        Request::Param { group, name, value } => {
            inst.params.entry(group.clone()).or_default().insert(name.clone(), value.clone());
            inst.node.on_param_changed(&ParamKey::new(group, name), &value).map_err(|e| e.0)?;
            Ok(Answer::Done)
        }
        Request::Refresh { group, name } => {
            Ok(Answer::Options(inst.node.on_param_refreshed(&ParamKey::new(group, name), &Params::new(&inst.params))))
        }
        Request::Pulse { group, name } => {
            inst.node.on_pulse(&ParamKey::new(group, name), &Params::new(&inst.params)).map_err(|e| e.0)?;
            Ok(Answer::Done)
        }
        // The drop destroys: a node in this process holds nothing a stop must release first.
        Request::Stop => Ok(Answer::Done),
    }
}

/// What a node file spells once: the type that implements [`Node`] and the manifest it declares.
#[macro_export]
macro_rules! __node_export {
    ($node:ty, $manifest:expr) => {
        #[doc(hidden)]
        pub fn __goofi_create() -> Box<dyn $crate::node::Node> {
            Box::new(<$node as Default>::default())
        }
        #[doc(hidden)]
        pub static __GOOFI_MANIFEST: &$crate::node::Manifest = &$manifest;
    };
}

/// What the generated wrapper spells around the node module: the two symbols goofi reads from the
/// node's library. `$engine` is the engine of the SDK the node file names.
#[macro_export]
macro_rules! __node_entries {
    ($node:ident, $engine:literal) => {
        static __GOOFI_DESCRIBED: ::std::sync::OnceLock<::std::ffi::CString> = ::std::sync::OnceLock::new();
        #[no_mangle]
        pub extern "C" fn goofi_describe() -> *const ::std::ffi::c_char {
            $crate::node::abi::describe_c(&__GOOFI_DESCRIBED, $engine, $node::__GOOFI_MANIFEST)
        }
        unsafe extern "C" fn __goofi_create_raw() -> *mut ::std::ffi::c_void {
            $crate::node::abi::instance($node::__goofi_create, $node::__GOOFI_MANIFEST)
        }
        static __GOOFI_VTABLE: $crate::node::abi::VTable = $crate::node::abi::VTable {
            create: __goofi_create_raw,
            destroy: $crate::node::abi::destroy,
            call: $crate::node::abi::call,
        };
        #[no_mangle]
        pub extern "C" fn goofi_host_node() -> *const $crate::node::abi::VTable {
            &__GOOFI_VTABLE
        }
    };
}
