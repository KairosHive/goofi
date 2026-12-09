//! TlsCount — a probe of the object-loader bench, not a shipped node: the cost of one access to a
//! node's OWN `thread_local!`. Each process call does `ACCESSES` read-modify-writes of a counter,
//! each through a function that is never inlined, and answers the last value. `mode = plain` does
//! the same to a plain static, the floor that every TLS model is read against.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use goofi_core::{Data, Meta, SlotType};
use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, Params, ParamSpec, SlotDecl, Tag};

/// Accesses in one call: about 2 to 4 ms, so the call's own cost is under 0.1 % of it.
const ACCESSES: usize = 1_000_000;

thread_local! {
    static COUNT: Cell<u64> = const { Cell::new(0) };
}
static PLAIN: AtomicU64 = AtomicU64::new(0);

#[inline(never)]
fn tls() -> u64 {
    COUNT.with(|c| {
        let v = c.get().wrapping_add(1);
        c.set(v);
        v
    })
}

#[inline(never)]
fn plain() -> u64 {
    let v = PLAIN.load(Ordering::Relaxed).wrapping_add(1);
    PLAIN.store(v, Ordering::Relaxed);
    v
}

#[derive(Default)]
struct TlsCount;

impl Node for TlsCount {
    fn process(&mut self, _inp: &Inputs<'_>, out: &mut Outputs<'_>, _c: &mut NodeCtx, p: &Params<'_>) -> NodeResult {
        let mut last = 0;
        if p.str("count", "mode") == Some("plain") {
            for _ in 0..ACCESSES {
                last = plain();
            }
        } else {
            for _ in 0..ACCESSES {
                last = tls();
            }
        }
        out.set("out", Data::array_f32(vec![1], (last as f32).to_le_bytes().to_vec(), Meta::new())?);
        Ok(())
    }
}

static PARAMS: &[ParamDecl] = &[ParamDecl {
    doc: Some("`tls`: the node's own thread-local counter. `plain`: a plain static, the floor."),
    ..ParamDecl::new("count", "mode", ParamSpec::Str { default: "tls", options: &["tls", "plain"], refresh: false })
}];
static INPUTS: &[SlotDecl] = &[SlotDecl { name: "input", kind: SlotType::Array, trigger_process: true, multi: false, required: false }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Control],
    doc: "The cost of one access to a node's own thread-local counter (a bench probe).",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: false,
};

goofi_sdk::signal::export!(TlsCount, MANIFEST);
