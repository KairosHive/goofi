//! Copy — a bench probe (r5/W): `copy_from_slice` of `floats` floats between two buffers of the
//! node, 16 times in each block, `offset` floats into each buffer. Both buffers lie in one
//! allocation at a fixed distance, so the row measures the copy and not the allocator's
//! placement. The copy is one `memcpy` call for each time: the C runtime's, which the two forms
//! of a node take from different places (today's DLL: VCRUNTIME140.dll, or its own static copy;
//! the objects: goofi_rt's static copy).

use goofi_sdk::audio::goofi_core::SlotType;
use goofi_sdk::audio::{AudioNode, Block, Face, Manifest, OutputDecl, ParamDecl, ParamSpec, SlotDecl, Tag, BLOCK};
use std::hint::black_box;

goofi_sdk::audio::params! {
    FLOATS = ParamDecl {
        doc: Some("how many floats each copy moves"),
        ..ParamDecl::new("copy", "floats", ParamSpec::Num { default: &[256.0], min: 1.0, max: 4096.0, int: true, options: &[], face: Face::Plain })
    },
    OFFSET = ParamDecl {
        doc: Some("where each copy starts in both buffers, in floats: 2 puts it 8 bytes off a 16-byte line"),
        ..ParamDecl::new("copy", "offset", ParamSpec::Num { default: &[0.0], min: 0.0, max: 8.0, int: true, options: &[], face: Face::Plain })
    },
}

static INS: &[SlotDecl] = &[SlotDecl { name: "input", kind: SlotType::Audio, trigger_process: false, multi: false, required: false }];
static OUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Audio }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Control],
    doc: "A bench probe: 16 copies of `floats` floats in each block; the output is the input plus the last float copied.",
    inputs: INS,
    outputs: OUTS,
    params: PARAMS,
};

const ROOM: usize = 4096 + 8;
const COPIES: usize = 16;
/// Floats between the end of the source and the start of the destination: with it the two lie
/// 4.5 pages apart, so no copy meets a source and a destination at the same offset in a page.
const GAP: usize = 504;

/// One allocation holds both buffers, and the source starts on a 64-byte line: the two forms of
/// the node then copy between the same relative places, wherever the allocator put each.
struct Copy {
    room: Vec<f32>,
    start: usize,
}

impl Default for Copy {
    fn default() -> Copy {
        let mut room = vec![0.0; 16 + 2 * ROOM + GAP];
        let start = (64 - room.as_ptr() as usize % 64) % 64 / 4;
        for (i, x) in room[start..start + ROOM].iter_mut().enumerate() {
            *x = i as f32 * 0.25;
        }
        Copy { room, start }
    }
}

impl AudioNode for Copy {
    fn audio_params(&self, _declared: usize) -> usize {
        0
    }

    fn process(&mut self, b: &mut Block<'_>) {
        let n = (b.scalars[P::FLOATS] as usize).clamp(1, 4096);
        let off = (b.scalars[P::OFFSET] as usize).min(8);
        let (from, to) = self.room[self.start..].split_at_mut(ROOM + GAP);
        for _ in 0..COPIES {
            black_box(&mut *to);
            to[off..off + n].copy_from_slice(&from[off..off + n]);
        }
        let last = to[off + n - 1];
        let x = b.ins[0].chan(0);
        let y = b.outs[0].chan_mut(0);
        for i in 0..BLOCK {
            y[i] = x[i] + last;
        }
    }
}

goofi_sdk::audio::export!(Copy, MANIFEST);
