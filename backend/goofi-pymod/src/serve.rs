//! `goofi.serve()` — the child loop of a Python node (wheel only; `extension-module`): read the
//! node source from stdin and the exchange from the environment, run the node through
//! [`crate::exec`], and answer `[now][request]` calls over it.

use std::collections::HashSet;

use goofi_codec::rpc::{decode_request, encode_error_response, encode_options_response, encode_response, is_stop, split_call, Emitted, Request};
use goofi_core::SrcDtype;
use pyo3::prelude::*;

use crate::loader::{find_node_class, module_from_source};


/// The subprocess entry point (`import goofi; goofi.serve()`); returns only on a fatal error.
#[pyfunction]
pub fn serve(py: Python<'_>) -> PyResult<()> {
    // FIRST, before the user module is even compiled, so a child orphaned during a slow import
    // still stops instead of reaching the poll loop.
    goofi_supervisor::child::watch_parent()
        .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(format!("parent-liveness watcher: {e}")))?;

    let mut source = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut source)
        .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(format!("no node source on stdin: {e}")))?;

    // A node the graphics tick calls joins that engine here, before its module runs.
    py.import("goofi")?.getattr("gpu")?.call_method0("connect")?;

    let file = std::env::var(goofi_supervisor::child::NODE_FILE_ENV).ok();
    let module = module_from_source(py, "goofi_node_main", file.as_deref(), &source)?;
    let instance = find_node_class(py, &module)?.0.call0()?;
    let out_slots: Vec<String> = crate::introspect::out_slots(&instance.getattr("OUTPUTS")?)?.into_iter().map(|s| s.name).collect();
    let in_slots: Vec<(String, bool)> =
        crate::introspect::slots(&instance.getattr("INPUTS")?)?.into_iter().map(|s| (s.name, s.multi)).collect();
    let in_refs: Vec<(&str, bool)> = in_slots.iter().map(|(name, multi)| (name.as_str(), *multi)).collect();
    let out_refs: Vec<&str> = out_slots.iter().map(|s| s.as_str()).collect();

    run_loop(py, &instance, &in_refs, &out_refs).map_err(pyo3::exceptions::PyRuntimeError::new_err)
}

/// What a call raised, and where it is the refusal to write a read-only array or to make it
/// writable, in the words of numpy, of Python's buffers or of OpenCV, how a node writes an input.
fn hinted(raised: String) -> String {
    let numpy = raised.starts_with("ValueError") && (raised.contains("is read-only") || raised.contains("WRITEABLE flag"));
    if !numpy && !raised.contains("read-only memory") && !raised.contains("marked as readonly") {
        return raised;
    }
    format!("{}. An input's array is read-only: to write it, copy it first, as in `x = data.data.copy()`", raised.trim_end())
}

/// Open the child's end of the exchange and answer calls until the parent says stop.
fn run_loop(py: Python<'_>, instance: &Bound<'_, PyAny>, in_slots: &[(&str, bool)], out_slots: &[&str]) -> Result<(), String> {
    let mut served = goofi_transport::Served::open_from_env()?;
    // How an array crosses, and where a long one a node makes is written.
    let pool = served.pool().clone();
    let _ = crate::data::POOL.set(pool.clone());
    let response = |outputs: &[(&str, Emitted<'_>)], clears: &[String]| {
        let mut out = Vec::new();
        match encode_response(outputs, clears, &mut out, &*pool) {
            Ok(()) => out,
            Err(e) => encode_error_response(&e.to_string()),
        }
    };
    let mut warned: HashSet<SrcDtype> = HashSet::new();
    // The live params, seeded by the setup and moved one at a time: a tick carries none.
    let mut params = goofi_core::node::ParamGroups::new();
    // Decode one call → run the node → encode the response. A MALFORMED request is fatal; a node
    // raise is a per-call error response, which the parent surfaces without respawning the child.
    let mut handle = |now: f64, call: &std::sync::Arc<dyn goofi_core::Memory>, at: usize| -> PyResult<Vec<u8>> {
        let arrived = match decode_request(call, at, &*pool).map_err(pyo3::exceptions::PyValueError::new_err)? {
            // Setup is a call of its own, with the params it seeds; a raise is the engine's to retry.
            Request::Setup { params: seeded } => {
                params = seeded;
                return Ok(match crate::exec::run_setup(py, instance, &params, now) {
                    Ok(()) => response(&[], &[]),
                    Err(e) => encode_error_response(&e.to_string()),
                });
            }
            Request::Param { group, name, value } => {
                params.entry(group).or_default().insert(name, value);
                return Ok(response(&[], &[]));
            }
            Request::Process { slots } => slots,
            Request::Stop => {
                crate::exec::run_stop(instance);
                return Ok(response(&[], &[]));
            }
            Request::Refresh { group, name } => {
                let options = crate::exec::run_refresh(py, instance, &params, &group, &name);
                return Ok(encode_options_response(&options).unwrap_or_else(|e| encode_error_response(&e.to_string())));
            }
            Request::Pulse { group, name } => {
                return Ok(match crate::exec::run_pulse(py, instance, &params, &group, &name) {
                    None => response(&[], &[]),
                    Some(raised) => encode_error_response(&hinted(raised)),
                });
            }
        };
        // The wire carries only the frames that arrived, in the order the parent's `present` made them.
        let present: Vec<(&str, &str, &goofi_core::Data)> = arrived.iter().map(|(name, source, d)| (name.as_str(), source.as_str(), d)).collect();
        match crate::exec::run_process(py, instance, &params, (in_slots, out_slots), &present, &mut warned, now) {
            Ok(result) => {
                // An output that IS an input crosses as that input's name: the parent still holds it.
                let emitted = |d| match present.iter().position(|(.., input)| input.same(d)) {
                    Some(at) => Emitted::Input { slot: present[at].0, index: present[..at].iter().filter(|(slot, ..)| *slot == present[at].0).count() },
                    None => Emitted::Frame(d),
                };
                let slots: Vec<(&str, Emitted<'_>)> = result.outputs.iter().map(|(n, d)| (n.as_str(), emitted(d))).collect();
                Ok(response(&slots, &result.clear_inputs))
            }
            Err(e) => Ok(encode_error_response(&hinted(e.to_string()))),
        }
    };
    loop {
        // DETACHED: holding the GIL over the wait would starve a node's own Python threads, and
        // a receiver thread started in `setup()` is this tier's canonical shape.
        let (seq, call) = py.detach(|| served.wait())?;
        let (now, request) = split_call(call.bytes())?;
        // Every frame of the request is gone by the answer, but what the node kept or answered.
        let resp = handle(now, &call, call.bytes().len() - request.len()).map_err(|e| format!("node process: {e}"))?;
        served.answer(seq, &resp)?;
        if is_stop(&[request]) {
            return Ok(());
        }
    }
}
