//! Calls — a bench probe (r5/W): 256 calls in each block to one function of the SDK
//! (`Port::chan`), which today's DLL has in itself and the objects call in goofi_rt: directly
//! when the image lies within the reach of a call, through a veneer when it does not.

use goofi_sdk::audio::goofi_core::SlotType;
use goofi_sdk::audio::{AudioNode, Block, Manifest, OutputDecl, SlotDecl, Tag, BLOCK};
use std::hint::black_box;

static INS: &[SlotDecl] = &[SlotDecl { name: "input", kind: SlotType::Audio, trigger_process: false, multi: false, required: false }];
static OUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Audio }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Control],
    doc: "A bench probe: 256 calls of `Port::chan` in each block; the output is the sum of the samples read, on every frame.",
    inputs: INS,
    outputs: OUTS,
    params: &[],
};

const CALLS: usize = 256;

#[derive(Default)]
struct Calls;

impl AudioNode for Calls {
    fn process(&mut self, b: &mut Block<'_>) {
        let input = &b.ins[0];
        let mut sum = 0.0f32;
        for k in 0..CALLS {
            sum += black_box(input).chan(black_box(0))[k % BLOCK];
        }
        b.outs[0].chan_mut(0).fill(sum);
    }
}

goofi_sdk::audio::export!(Calls, MANIFEST);
