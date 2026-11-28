//! Oscillator — the nonlinear oscillators, which carry an amplitude where `Kuramoto` carries only
//! a phase. A limit cycle, an excitable cell, a double well, and the bifurcation between them.

use goofi_core::{Axes, Axis, Coord, Data, Meta, SlotType};
use goofi_sdk::signal::{Face, Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, ParamKey, Params, ParamSpec, SlotDecl, Tag};
use goofi_sdk::signal::sim::{Clock, Rng, bytes};

/// The newest value of a wired frame, which is what an external forcing reads as.
fn newest(d: &Data) -> Result<f64, String> {
    let a = d.as_array()?;
    let last = a.as_bytes().chunks_exact(4).next_back().ok_or("the drive frame is empty")?;
    Ok(f32::from_le_bytes(last.try_into().expect("four bytes")) as f64)
}

/// Where each model starts, so a reset lands somewhere the trajectory can leave.
fn start(model: &str) -> [f64; 2] {
    match model {
        "fitzhugh" => [-1.2, -0.6],
        "stuartlandau" => [0.1, 0.0],
        "pendulum" => [0.3, 0.0],
        _ => [0.1, 0.0],
    }
}

/// The derivative in the model's own time, before `frequency` scales it.
fn flow(model: &str, s: [f64; 2], nonlinearity: f64, damping: f64, force: f64) -> [f64; 2] {
    let (x, y) = (s[0], s[1]);
    match model {
        "duffing" => [y, -damping * y + x - nonlinearity * x * x * x + force],
        "fitzhugh" => [x - x * x * x / 3.0 - y + force, nonlinearity * 0.1 * (x + 0.7 - 0.8 * y)],
        "stuartlandau" => {
            let r2 = x * x + y * y;
            [(nonlinearity - r2) * x - y + force, (nonlinearity - r2) * y + x]
        }
        "pendulum" => [y, -damping * y - x.sin() + force],
        _ => [y, nonlinearity * (1.0 - x * x) * y - x + force],
    }
}

#[derive(Default)]
struct Oscillator {
    state: [f64; 2],
    /// Model seconds since the start, which the periodic forcing is read off.
    t: f64,
    running: String,
    rng: Rng,
    clock: Clock,
    stale: bool,
}

impl Node for Oscillator {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, c: &mut NodeCtx, p: &Params<'_>) -> NodeResult {
        let model = p.str("oscillator", "model").unwrap_or("vanderpol").to_string();
        if self.stale || self.running != model {
            self.state = start(&model);
            self.state[0] += 1e-3 * Rng::new(p.i64("sim", "seed").unwrap_or(-1)).signed();
            self.rng = Rng::new(p.i64("sim", "seed").unwrap_or(-1));
            self.t = 0.0;
            self.running = model.clone();
            self.clock = Clock::default();
            self.stale = false;
        }

        let hz = p.f64("oscillator", "frequency").unwrap_or(1.0).max(0.0);
        let nonlinearity = p.f64("oscillator", "nonlinearity").unwrap_or(1.0);
        let damping = p.f64("oscillator", "damping").unwrap_or(0.2);
        let amplitude = p.f64("oscillator", "drive").unwrap_or(0.0);
        let drive_hz = p.f64("oscillator", "drive_frequency").unwrap_or(1.0);
        let noise = p.f64("oscillator", "noise").unwrap_or(0.0).max(0.0);
        let external = inp.get("drive").map(newest).transpose()?.unwrap_or(0.0);
        let dt = p.f64("sim", "dt").unwrap_or(0.005).max(1e-6);
        let sfreq = p.f64("output", "sfreq").unwrap_or(500.0).max(1.0);
        let block = p.str("output", "mode").unwrap_or("value") == "block";

        let steps = self.clock.due(c.now, sfreq);
        if block && steps == 0 {
            return Ok(());
        }
        let cols = if block { steps } else { 1 };
        let mut values = vec![0f32; 2 * cols];
        let omega = std::f64::consts::TAU * hz;
        let kick = (2.0 * noise * dt).sqrt();
        for t in 0..steps {
            let force = external + amplitude * (std::f64::consts::TAU * drive_hz * self.t).cos();
            let d = flow(&model, self.state, nonlinearity, damping, force);
            self.state[0] += dt * omega * d[0] + kick * self.rng.signed();
            self.state[1] += dt * omega * d[1] + kick * self.rng.signed();
            self.t += dt;
            if !self.state.iter().all(|v| v.is_finite()) {
                self.stale = true;
                return Err(format!("{model} ran away — lower `sim.dt` or `oscillator.frequency`").into());
            }
            if block {
                values[t] = self.state[0] as f32;
                values[cols + t] = self.state[1] as f32;
            }
        }
        if !block {
            values[0] = self.state[0] as f32;
            values[1] = self.state[1] as f32;
        }

        let names = vec![Coord::Str("x".into()), Coord::Str("y".into())];
        let shape = if block { vec![2, cols] } else { vec![2] };
        let meta = Meta::new().with_sfreq(block.then_some(sfreq)).with_channels(Axes::new().with(0, Axis::coords(names)));
        out.set("out", Data::array_f32(shape, bytes(&values), meta).map_err(|e| e.to_string())?);
        Ok(())
    }

    fn on_param_changed(&mut self, key: &ParamKey, _v: &goofi_core::Param) -> NodeResult {
        if key.name == "seed" {
            self.stale = true;
        }
        Ok(())
    }

    fn on_pulse(&mut self, _key: &ParamKey, _p: &Params<'_>) -> NodeResult {
        self.stale = true;
        Ok(())
    }
}

static INPUTS: &[SlotDecl] =
    &[SlotDecl { name: "drive", kind: SlotType::Array, trigger_process: false, multi: false, required: false }];

static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];

static PARAMS: &[ParamDecl] = &[
    ParamDecl {
        doc: Some(
            "`vanderpol` is a relaxation cycle, `fitzhugh` an excitable neuron, `stuartlandau` the \
             Hopf normal form, `duffing` a double well, `pendulum` the driven damped pendulum.",
        ),
        ..ParamDecl::new("oscillator", "model", ParamSpec::Str { default: "vanderpol", options: &["vanderpol", "duffing", "fitzhugh", "stuartlandau", "pendulum"], refresh: false, })
    },
    ParamDecl {
        doc: Some("Roughly how many cycles a second. It scales the whole model's time, not one term."),
        ..ParamDecl::new("oscillator", "frequency", ParamSpec::Num { default: &[1.0], min: 0.0, max: 200.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some(
            "The model's own shape knob: `vanderpol` reads it as mu, `duffing` as the cubic term, \
             `fitzhugh` as how slow the recovery is, `stuartlandau` as lambda — negative for a \
             fixed point, positive for a cycle, and the bifurcation at zero.",
        ),
        ..ParamDecl::new("oscillator", "nonlinearity", ParamSpec::Num { default: &[1.0], min: -2.0, max: 5.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Friction. `duffing` and `pendulum` read it; the others set their own."),
        ..ParamDecl::new("oscillator", "damping", ParamSpec::Num { default: &[0.2], min: 0.0, max: 5.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Amplitude of a periodic forcing, added to whatever the `drive` input carries."),
        ..ParamDecl::new("oscillator", "drive", ParamSpec::Num { default: &[0.0], min: 0.0, max: 10.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Frequency of that forcing, relative to the oscillator's own."),
        ..ParamDecl::new("oscillator", "drive_frequency", ParamSpec::Num { default: &[1.0], min: 0.0, max: 20.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Jitter on both state variables, which is what makes an excitable model fire on its own."),
        ..ParamDecl::new("oscillator", "noise", ParamSpec::Num { default: &[0.0], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Model seconds per step. Too large and the integration leaves the cycle."),
        ..ParamDecl::new("sim", "dt", ParamSpec::Num { default: &[0.005], min: 1.0e-6, max: 0.1, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Nudges the start and seeds the noise. Negative takes a fresh one from the clock."),
        ..ParamDecl::new("sim", "seed", ParamSpec::Num { default: &[-1.0], min: -1.0, max: 1_000_000.0, int: true, options: &[], face: Face::Plain })
    },
    ParamDecl { doc: Some("Start over from the seed."), ..ParamDecl::new("sim", "reset", ParamSpec::Pulse) },
    ParamDecl {
        doc: Some("`value` emits the state now; `block` emits every step since the last frame, which is a signal."),
        ..ParamDecl::new("output", "mode", ParamSpec::Str { default: "value", options: &["value", "block"], refresh: false })
    },
    ParamDecl {
        doc: Some("Steps per second of real time, and the sample rate of an emitted block."),
        ..ParamDecl::new("output", "sfreq", ParamSpec::Num { default: &[500.0], min: 1.0, max: 20_000.0, int: false, options: &[], face: Face::Plain })
    },
];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Generator, Tag::Simulation],
    doc: "Nonlinear oscillators with an amplitude of their own.\n\
          Five models on one set of knobs — a limit cycle, an excitable neuron, a normal form, a \
          double well and a driven pendulum.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: true,
};

goofi_sdk::signal::export!(Oscillator, MANIFEST);
