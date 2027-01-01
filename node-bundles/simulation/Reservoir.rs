//! Reservoir — an echo state network: a pool of neurons wired at random, driven by an input and
//! left to ring. `spectral_radius` is the one knob that sets how long it remembers.

use goofi_core::{Coord, SlotType};
use goofi_sdk::signal::{Face, Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, ParamKey, Params, ParamSpec, SlotDecl, Tag};
use goofi_sdk::signal::sim::{MODE, Clock, Rng, floats, newest, square};

#[path = "_model.rs"]
mod model;

fn activate(kind: &str, x: f64) -> f64 {
    match kind {
        "sigmoid" => 1.0 / (1.0 + (-x).exp()),
        "relu" => x.max(0.0),
        _ => x.tanh(),
    }
}

#[derive(Default)]
struct Reservoir {
    /// The pool's state, `size` long.
    x: Vec<f64>,
    /// Recurrent weights, row-major `size * size`, already rescaled to the spectral radius.
    w: Vec<f64>,
    /// Input weights, row-major `size * fan`, redrawn when the input's width changes.
    win: Vec<f64>,
    fan: usize,
    bias: Vec<f64>,
    rng: Rng,
    clock: Clock,
    stale: bool,
}

impl Reservoir {
    /// The largest absolute eigenvalue, by power iteration — enough digits to rescale by.
    fn radius(w: &[f64], n: usize) -> f64 {
        let mut v = vec![1.0 / (n as f64).sqrt(); n];
        let mut scale = 0.0;
        for _ in 0..40 {
            let mut next = vec![0.0; n];
            for (i, out) in next.iter_mut().enumerate() {
                *out = (0..n).map(|j| w[i * n + j] * v[j]).sum();
            }
            let norm = next.iter().map(|x| x * x).sum::<f64>().sqrt();
            if norm < 1e-12 {
                return 0.0;
            }
            for (dst, src) in v.iter_mut().zip(&next) {
                *dst = src / norm;
            }
            scale = norm;
        }
        scale
    }

    fn reseed(&mut self, n: usize, wired: Option<&[f64]>, p: &Params<'_>) {
        let mut rng = Rng::new(p.i64("sim", "seed").unwrap_or(-1));
        let density = p.f64("reservoir", "density").unwrap_or(0.1).clamp(0.0, 1.0);
        let mut w = match wired {
            Some(m) => m.to_vec(),
            None => (0..n * n).map(|_| if rng.unit() < density { rng.signed() } else { 0.0 }).collect(),
        };
        for (i, row) in w.chunks_exact_mut(n).enumerate() {
            row[i] = 0.0;
        }
        let radius = Self::radius(&w, n);
        let want = p.f64("reservoir", "spectral_radius").unwrap_or(0.95);
        if radius > 1e-12 {
            let scale = want / radius;
            for v in &mut w {
                *v *= scale;
            }
        }
        self.w = w;
        self.x = vec![0.0; n];
        self.bias = (0..n).map(|_| rng.signed()).collect();
        self.win = Vec::new();
        self.fan = 0;
        self.rng = rng;
        self.clock = Clock::default();
        self.stale = false;
    }
}

impl Node for Reservoir {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, c: &mut NodeCtx, p: &Params<'_>) -> NodeResult {
        let matrix = square(inp, "connectivity")?;
        let n = match &matrix {
            Some((side, _)) => *side,
            None => p.i64("reservoir", "size").unwrap_or(100).clamp(2, 1000) as usize,
        };
        if self.stale || self.x.len() != n {
            self.reseed(n, matrix.as_ref().map(|(_, m)| m.as_slice()), p);
        }

        let drive = inp.get("input").map(floats).transpose()?.map(|(shape, v)| newest(&shape, &v)).unwrap_or_default();
        if self.fan != drive.len() {
            self.fan = drive.len();
            self.win = (0..n * self.fan).map(|_| self.rng.signed()).collect();
        }

        let leak = p.f64("reservoir", "leak").unwrap_or(0.3).clamp(0.0, 1.0);
        let gain = p.f64("reservoir", "input_scale").unwrap_or(1.0);
        let bias = p.f64("reservoir", "bias").unwrap_or(0.1);
        let noise = p.f64("reservoir", "noise").unwrap_or(0.0).max(0.0);
        let kind = p.str("reservoir", "activation").unwrap_or("tanh");

        let Some(run) = model::Run::due(&mut self.clock, c.now, p, 60.0) else { return Ok(()) };
        let mut states = vec![0f32; n * run.cols];
        let mut next = vec![0.0; n];
        for t in 0..run.steps {
            for (i, slot) in next.iter_mut().enumerate() {
                let recurrent: f64 = self.w[i * n..(i + 1) * n].iter().zip(&self.x).map(|(w, x)| w * x).sum();
                let driven: f64 = self.win[i * self.fan..(i + 1) * self.fan].iter().zip(&drive).map(|(w, u)| w * u).sum();
                let sum = recurrent + gain * driven + bias * self.bias[i] + noise * self.rng.signed();
                *slot = (1.0 - leak) * self.x[i] + leak * activate(kind, sum);
            }
            self.x.copy_from_slice(&next);
            if run.block {
                for (i, x) in self.x.iter().enumerate() {
                    states[i * run.cols + t] = *x as f32;
                }
            }
        }
        if !run.block {
            for (i, x) in self.x.iter().enumerate() {
                states[i] = *x as f32;
            }
        }

        let names: Vec<Coord> = (0..n).map(|i| Coord::Str(format!("unit{i}").into())).collect();
        out.set("state", run.rows(&states, names)?);
        Ok(())
    }

    fn on_param_changed(&mut self, key: &ParamKey, _v: &goofi_core::Param) -> NodeResult {
        // The weights ARE the model: a new draw, a new radius or a new size is a different one.
        if matches!(key.name.as_str(), "seed" | "size" | "density" | "spectral_radius") {
            self.stale = true;
        }
        Ok(())
    }

    fn on_pulse(&mut self, _key: &ParamKey, _p: &Params<'_>) -> NodeResult {
        self.stale = true;
        Ok(())
    }
}

static INPUTS: &[SlotDecl] = &[
    SlotDecl { name: "input", kind: SlotType::Array, trigger_process: false, multi: false, required: false },
    SlotDecl { name: "connectivity", kind: SlotType::Array, trigger_process: false, multi: false, required: false },
];

static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "state", kind: SlotType::Array }];

static PARAMS: &[ParamDecl] = &[
    ParamDecl {
        doc: Some("How many units. A wired `connectivity` matrix decides instead. Cost grows with the square."),
        ..ParamDecl::new("reservoir", "size", ParamSpec::Num { default: &[100.0], min: 2.0, max: 1000.0, int: true, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("How long the pool remembers. Below 1 it forgets; near 1 is the edge of chaos; above 1 it runs away."),
        ..ParamDecl::new("reservoir", "spectral_radius", ParamSpec::Num { default: &[0.95], min: 0.0, max: 2.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("How much of each update is new. Lower makes the pool slower than its input."),
        ..ParamDecl::new("reservoir", "leak", ParamSpec::Num { default: &[0.3], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Fraction of the drawn connections that are not zero."),
        ..ParamDecl::new("reservoir", "density", ParamSpec::Num { default: &[0.1], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("How hard the wired input drives the pool."),
        ..ParamDecl::new("reservoir", "input_scale", ParamSpec::Num { default: &[1.0], min: 0.0, max: 20.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Scale of the per-unit constant offset, which keeps an undriven pool from settling flat."),
        ..ParamDecl::new("reservoir", "bias", ParamSpec::Num { default: &[0.1], min: 0.0, max: 5.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("The unit's nonlinearity."),
        ..ParamDecl::new("reservoir", "activation", ParamSpec::Str { default: "tanh", options: &["tanh", "sigmoid", "relu"], refresh: false })
    },
    ParamDecl {
        doc: Some("Noise added to every unit before the nonlinearity."),
        ..ParamDecl::new("reservoir", "noise", ParamSpec::Num { default: &[0.0], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    model::seed("Seeds the weights and the biases. Negative takes a fresh one from the clock."),
    ParamDecl { doc: Some("Draw the pool again from the seed."), ..ParamDecl::new("sim", "reset", ParamSpec::Pulse) },
    MODE,
    model::sfreq("Updates per second of real time, and the sample rate of an emitted block.", &[60.0], 10_000.0),
];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Generator, Tag::Simulation, Tag::Ml],
    doc: "A pool of randomly wired units that rings when driven.\n\
          The echo state network: the pool is never trained, only read — wire `Readout` to it to \
          turn what it remembers into a prediction.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: true,
};

goofi_sdk::signal::export!(Reservoir, MANIFEST);
