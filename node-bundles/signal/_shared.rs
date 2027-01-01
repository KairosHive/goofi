//! What the nodes of this bundle share. A node takes this file with
//! `#[path = "_shared.rs"] mod shared;`.

// Each node is a crate of its own and uses a part of this file.
#![allow(dead_code)]

use goofi_core::SlotType;
use goofi_sdk::signal::{Face, ParamDecl, ParamSpec, SlotDecl};
use rustfft::FftPlanner;

/// The one array input of a node: a frame on it starts a run, and the node does not run without
/// one. A node with a different slot names the difference: `SlotDecl { multi: true, ..INPUT }`.
pub const INPUT: SlotDecl = SlotDecl { name: "input", kind: SlotType::Array, trigger_process: true, multi: false, required: true };

/// The `axis` param of `group`, which `goofi_core::resolve_axis` reads: negative counts from the
/// last axis. `doc` says what the node does along the axis.
pub const fn axis(group: &'static str, default: &'static [f64], doc: &'static str) -> ParamDecl {
    let spec = ParamSpec::Num { default, min: -8.0, max: 7.0, int: true, options: &[-2, -1, 0, 1, 2], face: Face::Plain };
    ParamDecl { doc: Some(doc), ..ParamDecl::new(group, "axis", spec) }
}

/// The FFT planner of a node. `FftPlanner` has no default, and a node struct derives `Default`.
pub struct Planner(pub FftPlanner<f32>);

impl Default for Planner {
    fn default() -> Planner {
        Planner(FftPlanner::new())
    }
}
