//! NullArray — an array passed through whole. A fixed point to name: expressions reference it with
//! `nd()`, and the chain behind it can be rebuilt without touching the mappings.

use goofi_core::SlotType;
use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params, SlotDecl, Tag};

#[derive(Default)]
struct NullArray;

impl Node for NullArray {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {
        let d = inp.get("input").ok_or("`input` is required")?;
        out.set("out", d.clone());
        Ok(())
    }
}

static INPUTS: &[SlotDecl] =
    &[SlotDecl { name: "input", kind: SlotType::Array, trigger_process: true, multi: false, required: true }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Control],
    doc: "An array passed through whole, shape and metadata kept.\n\
          Name it and map params to it with `nd()`; the chain behind it can change freely.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: &[],
    producer: false,
};

goofi_sdk::signal::export!(NullArray, MANIFEST);
