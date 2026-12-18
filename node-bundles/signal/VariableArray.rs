//! VariableArray — an array variable's frame on a cable: a bridge from the variable layer into the
//! graph. The named variable's wire feeds `value` as a cable would, and each frame leaves whole.

use goofi_core::{Data, Meta, SlotType, Value};
use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, Params, SlotDecl, Tag};

#[derive(Default)]
struct VariableArray;

impl Node for VariableArray {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {
        match inp.get("value").map(Data::value) {
            // Re-stamped: the frame is this node's emission, not the variable's.
            Some(Value::Array(v)) => out.set("out", Data::array(v.clone(), Meta::new())),
            Some(Value::Str(_)) => return Err("the variable holds a string: `VariableString` carries it".into()),
            _ => {}
        }
        Ok(())
    }
}

static PARAMS: &[ParamDecl] = &goofi_core::node::VARIABLE_FEED;

static INPUTS: &[SlotDecl] = &[SlotDecl { name: "value", kind: SlotType::Array, trigger_process: true, multi: false, required: false }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Input],
    doc: "An array variable's frame on a cable.\n\
          `group` and `element` pick the variable; every frame it holds leaves whole on `out`. A MIDI device's \
          `notes` or a pad's sheet reaches a node this way.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: false,
};

goofi_sdk::signal::export!(VariableArray, MANIFEST);
