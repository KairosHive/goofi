//! Variable — a variable's frame crossing into the audio plane. The named variable's wire feeds
//! `value` as a cable would; the crossing plays each frame as a waveform, a `[1]` value as a level.

use goofi_sdk::audio::goofi_core::node::VARIABLE_FEED;
use goofi_sdk::audio::goofi_core::SlotType;
use goofi_sdk::audio::{AudioNode, Block, Manifest, OutputDecl, SlotDecl, Tag};

goofi_sdk::audio::params! {
    GROUP = VARIABLE_FEED[0],
    ELEMENT = VARIABLE_FEED[1],
}

static INS: &[SlotDecl] =
    &[SlotDecl { name: "value", kind: SlotType::Array, trigger_process: false, multi: false, required: false }];
static OUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Audio }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Input],
    doc: "A variable's frame on the audio plane.\n\
          `group` and `element` pick the variable; its frames enter as `SignalIn` plays a waveform, the value as \
          it stands: a `[1]` value is a level, a `[C, T]` frame is C channels of T samples looped \
          until the next.",
    inputs: INS,
    outputs: OUTS,
    params: PARAMS,
};

#[derive(Default)]
struct Variable;

impl AudioNode for Variable {

    /// The engine plays the frames; what reaches here is already sound.
    fn process(&mut self, b: &mut Block<'_>) {
        b.pass();
    }
}

goofi_sdk::audio::export!(Variable, MANIFEST);
