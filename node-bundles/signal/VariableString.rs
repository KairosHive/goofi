//! VariableString — a string variable's frame on a cable: a bridge from the variable layer into the
//! graph. The named variable's wire feeds `value` as a cable would, and each frame leaves whole.

use goofi_core::{Data, Meta, SlotType, Value};
use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, Params, SlotDecl, Tag};

#[derive(Default)]
struct VariableString;

impl Node for VariableString {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {
        match inp.get("value").map(Data::value) {
            // Re-stamped: the frame is this node's emission, not the variable's.
            Some(Value::Str(v)) => out.set("out", Data::string(v.clone(), Meta::new())),
            Some(Value::Array(_)) => return Err("the variable holds an array: `VariableArray` carries it".into()),
            _ => {}
        }
        Ok(())
    }
}

static PARAMS: &[ParamDecl] = &goofi_core::node::VARIABLE_FEED;

static INPUTS: &[SlotDecl] = &[SlotDecl { name: "value", kind: SlotType::String, trigger_process: true, multi: false, required: false }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::String }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Input, Tag::Text],
    doc: "A string variable's frame on a cable.\n\
          `group` and `element` pick the variable; every frame it holds leaves whole on `out`. A text control's \
          line reaches a node this way.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: false,
};

goofi_sdk::signal::export!(VariableString, MANIFEST);
