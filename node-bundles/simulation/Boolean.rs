//! Boolean — Kauffman's random Boolean network. Every unit reads K others through a truth table
//! drawn once; `connections` is the knob the edge of chaos sits on, at about 2.

use goofi_core::{Coord, SlotType};
use goofi_sdk::signal::{Face, Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, ParamKey, Params, ParamSpec, Tag};
use goofi_sdk::signal::sim::{MODE, Clock, Rng};

#[path = "_model.rs"]
mod model;

#[derive(Default)]
struct Boolean {
    state: Vec<bool>,
    /// Which units each one reads, row-major `size * connections`.
    wired: Vec<u32>,
    /// One truth table per unit as a bitmask over its `2^connections` input combinations.
    table: Vec<u64>,
    fan: usize,
    rng: Rng,
    clock: Clock,
    stale: bool,
}

impl Boolean {
    fn reseed(&mut self, n: usize, fan: usize, p: &Params<'_>) {
        let mut rng = Rng::new(p.i64("sim", "seed").unwrap_or(-1));
        let bias = p.f64("boolean", "bias").unwrap_or(0.5).clamp(0.0, 1.0);
        self.wired = (0..n * fan).map(|_| (rng.unit() * n as f64) as u32 % n as u32).collect();
        self.table = (0..n)
            .map(|_| {
                let mut bits = 0u64;
                for row in 0..(1usize << fan) {
                    if rng.unit() < bias {
                        bits |= 1 << row;
                    }
                }
                bits
            })
            .collect();
        self.state = (0..n).map(|_| rng.unit() < 0.5).collect();
        self.fan = fan;
        self.rng = rng;
        self.clock = Clock::default();
        self.stale = false;
    }
}

impl Node for Boolean {
    fn process(&mut self, _inp: &Inputs<'_>, out: &mut Outputs<'_>, c: &mut NodeCtx, p: &Params<'_>) -> NodeResult {
        let n = p.i64("boolean", "size").unwrap_or(64).clamp(2, 4096) as usize;
        let fan = p.i64("boolean", "connections").unwrap_or(2).clamp(1, 6) as usize;
        if self.stale || self.state.len() != n || self.fan != fan {
            self.reseed(n, fan, p);
        }

        let noise = p.f64("boolean", "noise").unwrap_or(0.0).clamp(0.0, 1.0);

        let Some(run) = model::Run::due(&mut self.clock, c.now, p, 20.0) else { return Ok(()) };
        let mut states = vec![0f32; n * run.cols];
        let mut activity = vec![0f32; run.cols];
        let mut next = vec![false; n];
        for t in 0..run.steps {
            let mut changed = 0;
            for (i, slot) in next.iter_mut().enumerate() {
                let mut row = 0usize;
                for k in 0..fan {
                    if self.state[self.wired[i * fan + k] as usize] {
                        row |= 1 << k;
                    }
                }
                let mut on = self.table[i] >> row & 1 == 1;
                if noise > 0.0 && self.rng.unit() < noise {
                    on = !on;
                }
                if on != self.state[i] {
                    changed += 1;
                }
                *slot = on;
            }
            self.state.copy_from_slice(&next);
            if run.block {
                for (i, on) in self.state.iter().enumerate() {
                    states[i * run.cols + t] = *on as u8 as f32;
                }
                activity[t] = changed as f32 / n as f32;
            } else {
                activity[0] = changed as f32 / n as f32;
            }
        }
        if !run.block {
            for (i, on) in self.state.iter().enumerate() {
                states[i] = *on as u8 as f32;
            }
        }

        let names: Vec<Coord> = (0..n).map(|i| Coord::Str(format!("unit{i}").into())).collect();
        out.set("state", run.rows(&states, names)?);
        out.set("activity", run.series(&activity)?);
        Ok(())
    }

    fn on_param_changed(&mut self, key: &ParamKey, _v: &goofi_core::Param) -> NodeResult {
        // The wiring and the tables are drawn once; every knob but `noise` changes what was drawn.
        if matches!(key.name.as_str(), "seed" | "size" | "connections" | "bias") {
            self.stale = true;
        }
        Ok(())
    }

    fn on_pulse(&mut self, _key: &ParamKey, _p: &Params<'_>) -> NodeResult {
        self.stale = true;
        Ok(())
    }
}

static OUTPUTS: &[OutputDecl] = &[
    OutputDecl { name: "state", kind: SlotType::Array },
    OutputDecl { name: "activity", kind: SlotType::Array },
];

static PARAMS: &[ParamDecl] = &[
    ParamDecl {
        doc: Some("How many units."),
        ..ParamDecl::new("boolean", "size", ParamSpec::Num { default: &[64.0], min: 2.0, max: 4096.0, int: true, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("How many units each one reads. 1 freezes, 3 and up is chaos, and 2 is the edge between them."),
        ..ParamDecl::new("boolean", "connections", ParamSpec::Num { default: &[2.0], min: 1.0, max: 6.0, int: true, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("How often a drawn rule answers on. Away from 0.5 the network freezes even at high `connections`."),
        ..ParamDecl::new("boolean", "bias", ParamSpec::Num { default: &[0.5], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Chance a unit flips against its rule, which is what shakes a frozen network."),
        ..ParamDecl::new("boolean", "noise", ParamSpec::Num { default: &[0.0], min: 0.0, max: 0.5, int: false, options: &[], face: Face::Plain })
    },
    model::seed("Seeds the wiring, the rules and the starting state. Negative takes a fresh one from the clock."),
    ParamDecl { doc: Some("Draw the network again from the seed."), ..ParamDecl::new("sim", "reset", ParamSpec::Pulse) },
    MODE,
    model::sfreq("Updates per second of real time, and the sample rate of an emitted block.", &[20.0], 1000.0),
];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Generator, Tag::Simulation],
    doc: "A random Boolean network, frozen or chaotic on one knob.\n\
          Every unit reads a few others through a rule drawn once; `activity` says how much of the \
          network is still changing.",
    inputs: &[],
    outputs: OUTPUTS,
    params: PARAMS,
    producer: true,
};

goofi_sdk::signal::export!(Boolean, MANIFEST);
