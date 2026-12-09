//! A node whose panic crosses a frame that has compact unwind information only: on macOS arm64,
//! without `--emit-dwarf-unwind=always`, `relay` keeps a frame record and saves no other
//! register, which Apple's compact encoding says in full, so the compiler writes no FDE for it.
//! The loader writes one from the encoding; without it the panic could not be caught.
use probe_sdk::Node;

#[inline(never)]
fn boom(x: f32) -> f32 {
    if x > 0.5 {
        panic!("boom through a compact-only frame");
    }
    x * 2.0
}

#[inline(never)]
fn relay(x: f32) -> f32 {
    boom(x) + 1.0
}

#[derive(Default)]
pub struct ProbeCompact;

impl Node for ProbeCompact {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        vec![relay(input.first().copied().unwrap_or(0.0))]
    }
}
