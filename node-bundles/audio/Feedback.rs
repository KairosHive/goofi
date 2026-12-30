use goofi_sdk::audio::goofi_core::SlotType;
use goofi_sdk::audio::{AudioNode, Block, Manifest, OutputDecl, SlotDecl, Tag};

static INS: &[SlotDecl] =
    &[SlotDecl { name: "input", kind: SlotType::Audio, trigger_process: false, multi: false, required: false }];
static OUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Audio }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Transform],
    doc: "Its input one block late — the one way a loop closes.\n\
          It runs first each block, reading what its producer left in the last one.",
    inputs: INS,
    outputs: OUTS,
    params: &[],
};

#[derive(Default)]
struct Feedback;

impl AudioNode for Feedback {

    fn process(&mut self, b: &mut Block<'_>) {
        b.pass();
    }

    fn feedback(&self) -> bool {
        true
    }
}

goofi_sdk::audio::export!(Feedback, MANIFEST);
