//! What the model nodes of this bundle share: the declarations of `sim.seed` and `output.sfreq`,
//! and the shell of a stepped model, which is the steps that a frame owes and the layout of what
//! the frame emits. A node takes this file with `#[path = "_model.rs"] mod model;`.

// Each node is a crate of its own and uses a part of this file.
#![allow(dead_code)]

use goofi_core::{Axes, Axis, Coord, Data, Meta};
use goofi_sdk::signal::sim::{bytes, Clock};
use goofi_sdk::signal::{Face, ParamDecl, ParamSpec, Params};

/// The `sim.seed` param, which `Rng::new` reads: a negative seed takes the clock. `doc` says what
/// the node draws from it.
pub const fn seed(doc: &'static str) -> ParamDecl {
    let spec = ParamSpec::Num { default: &[-1.0], min: -1.0, max: 1_000_000.0, int: true, options: &[], face: Face::Plain };
    ParamDecl { doc: Some(doc), ..ParamDecl::new("sim", "seed", spec) }
}

/// The `output.sfreq` param: the steps for each second of real time, from 1 to `max`.
pub const fn sfreq(doc: &'static str, default: &'static [f64], max: f64) -> ParamDecl {
    let spec = ParamSpec::Num { default, min: 1.0, max, int: false, options: &[], face: Face::Plain };
    ParamDecl { doc: Some(doc), ..ParamDecl::new("output", "sfreq", spec) }
}

/// One frame of a stepped model. In `block` mode it emits one column for each step; in `value`
/// mode it emits one column, the state after the last step.
pub struct Run {
    pub steps: usize,
    pub cols: usize,
    pub block: bool,
    sfreq: f64,
}

impl Run {
    /// The frame that is due at `now`, paced by `output.sfreq`; `rate` is the node's default for
    /// that param. None for a block with no step, which emits nothing.
    pub fn due(clock: &mut Clock, now: f64, p: &Params<'_>, rate: f64) -> Option<Run> {
        let sfreq = p.f64("output", "sfreq").unwrap_or(rate).max(1.0);
        let block = p.str("output", "mode").unwrap_or("value") == "block";
        let steps = clock.due(now, sfreq);
        (!block || steps > 0).then_some(Run { steps, cols: if block { steps } else { 1 }, block, sfreq })
    }

    /// `values` as an output with one row for each of `names`; a row holds the frame's columns.
    pub fn rows(&self, values: &[f32], names: Vec<Coord>) -> Result<Data, String> {
        let shape = if self.block { vec![names.len(), self.cols] } else { vec![names.len()] };
        let meta = self.meta().with_channels(Axes::new().with(0, Axis::coords(names)));
        Data::array_f32(shape, bytes(values), meta)
    }

    /// `values` as an output with one number for each column.
    pub fn series(&self, values: &[f32]) -> Result<Data, String> {
        Data::array_f32(vec![self.cols], bytes(values), self.meta())
    }

    /// A block carries the step rate; a value has no time axis.
    fn meta(&self) -> Meta {
        Meta::new().with_sfreq(self.block.then_some(self.sfreq))
    }
}
