//! Chain — the bench's control (r5/W): a chain of dependent multiply-adds, each waiting for the
//! one before, so its time is the chain's length times the latency of one step on any processor.
//! Compiled with the variable `GOOFI_BENCH_MORE` set, the chain is 5 % longer: objects of that
//! build must show a ratio of 1.05 against today's library on every machine. A row that shows
//! otherwise cannot see a 5 % loss, and no other row of that run counts.

use goofi_sdk::audio::goofi_core::SlotType;
use goofi_sdk::audio::{AudioNode, Block, Manifest, OutputDecl, SlotDecl, Tag};
use std::hint::black_box;

static INS: &[SlotDecl] = &[SlotDecl { name: "input", kind: SlotType::Audio, trigger_process: false, multi: false, required: false }];
static OUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Audio }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Control],
    doc: "The bench's control: a chain of 20000 dependent multiply-adds in each block (21000 when built with GOOFI_BENCH_MORE).",
    inputs: INS,
    outputs: OUTS,
    params: &[],
};

const STEPS: usize = match option_env!("GOOFI_BENCH_MORE") {
    Some(_) => 21_000,
    None => 20_000,
};

#[derive(Default)]
struct Chain;

impl AudioNode for Chain {
    fn process(&mut self, b: &mut Block<'_>) {
        let (a, c) = (black_box(0.999f32), black_box(1.0e-3f32));
        let mut x = b.ins[0].chan(0)[0];
        for _ in 0..STEPS {
            x = x * a + c;
        }
        b.outs[0].chan_mut(0).fill(x);
    }
}

goofi_sdk::audio::export!(Chain, MANIFEST);
