//! Null — audio passed through whole. A fixed point to name: expressions reference it with
//! `nd()`, and the chain behind it can be rebuilt without touching the mappings.

use goofi_sdk::audio::goofi_core::SlotType;
use goofi_sdk::audio::{AudioNode, Block, Manifest, OutputDecl, SlotDecl, Tag};

static INS: &[SlotDecl] =
    &[SlotDecl { name: "input", kind: SlotType::Audio, trigger_process: false, multi: false, required: false }];
static OUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Audio }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Control],
    doc: "Audio passed through whole, every channel kept.\n\
          Name it and map params to it with `nd()`; the chain behind it can change freely.",
    inputs: INS,
    outputs: OUTS,
    params: &[],
};

#[derive(Default)]
struct Null;

impl AudioNode for Null {

    fn process(&mut self, b: &mut Block<'_>) {
        b.pass();
    }
}

goofi_sdk::audio::export!(Null, MANIFEST);
