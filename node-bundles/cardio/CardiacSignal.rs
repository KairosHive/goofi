//! CardiacSignal — a synthetic ECG and finger PPG pair, paced like a live device, to build and
//! check a cardiac patch without a sensor.
//!
//! The simulated person has three states. `release` is how far they have let go: it slows the heart,
//! deepens the respiratory sinus arrhythmia, widens the finger pulse and lengthens the pulse arrival
//! time. `grasps` are moments of catching on something, each a sympathetic burst that speeds the
//! heart, constricts the finger vessels and shortens the pulse arrival time, then fades.
//! `engagement` is presence against drowsiness: drowsiness slows the heart and the breath and lowers
//! the sympathetic drive, so on tone alone it looks like relaxation; what tells the two apart is the
//! answer to a probe. Each rise of the `probe` input (a Clock's `count` or `pulse`) is a probe: an
//! engaged person orients, the heart slowing by up to 4 beats a minute 1–5 s after it; a tense one
//! also reacts with a small sympathetic burst.
//!
//! `out` is `[2, samples]`, `ECG` and `PPG`, with the sample rate, and each sample's time on the
//! patch clock as its coordinate on the time axis, as `LslIn` gives each sample its LSL time.

use goofi_core::{Axes, Axis, Coord, Data, Meta, SlotType};
use goofi_sdk::signal::sim::{bytes, Rng};
use goofi_sdk::signal::{
    ExprDecl, ExprMode, Face, Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, ParamKey, ParamSpec,
    Params, SlotDecl, Tag,
};

/// The ECG beat as five gaussians, P, Q, R, S and T: offset from the R wave (s), amplitude, width (s).
const WAVES: [(f64, f64, f64); 5] = [(-0.20, 0.12, 0.025), (-0.03, -0.12, 0.010), (0.0, 1.0, 0.011), (0.03, -0.22, 0.011), (0.26, 0.30, 0.045)];
/// The sympathetic drive's peak in a grasp.
const GRASP: f64 = 1.6;

/// A beat as the sensors see it: when the R wave falls, how wide the finger pulse is, and how long
/// the pulse takes to arrive there.
struct Beat {
    r: f64,
    amplitude: f64,
    arrival: f64,
}

/// The person's state, read from the params once a run.
struct Person {
    release: f64,
    engagement: f64,
    grasps: f64,
    rate: f64,
    breath: f64,
}

#[derive(Default)]
struct CardiacSignal {
    rng: Option<Rng>,
    seeded: i64,
    /// The patch time of sample zero, and how many samples have left.
    start: Option<f64>,
    emitted: u64,
    breath_phase: f64,
    breath_rate: f64,
    /// Sympathetic bursts as (onset, peak), and probes, on the patch clock.
    bursts: Vec<(f64, f64)>,
    probes: Vec<f64>,
    last_probe: Option<f32>,
    beats: Vec<Beat>,
    next_beat: f64,
}

impl CardiacSignal {
    fn sympathetic(&self, who: &Person, t: f64) -> f64 {
        let tonic = 0.6 * (1.0 - who.release) - 0.15 * (1.0 - who.engagement);
        let bursts: f64 = self
            .bursts
            .iter()
            .map(|&(t0, peak)| (t - t0, peak))
            .filter(|(d, _)| *d > 0.0)
            .map(|(d, peak)| (1.0 - (-d / 1.5).exp()) * (-d / 9.0).exp() * peak)
            .sum();
        tonic + bursts
    }

    /// The heart's deceleration in beats a minute, from the probes: it peaks 2 s after each.
    fn orienting(&self, who: &Person, t: f64) -> f64 {
        let depth = 4.0 * who.engagement;
        self.probes
            .iter()
            .map(|t0| (t - t0) / 2.0)
            .filter(|d| *d > 0.0)
            .map(|d| depth * d * d * (2.0 * (1.0 - d)).exp())
            .sum()
    }

    /// Lay out the beats up to a second past `until`, so a pulse that started is drawn whole.
    fn schedule(&mut self, who: &Person, rng: &mut Rng, now: f64, until: f64) {
        while self.next_beat < until + 1.0 {
            let t = self.next_beat;
            let s = self.sympathetic(who, t);
            let rate = who.rate - 8.0 * who.release - 4.0 * (1.0 - who.engagement) + 9.0 * (s - 0.6 * (1.0 - who.release))
                - self.orienting(who, t);
            let vagal = 0.025 + 0.06 * who.release;
            let phase = self.breath_phase + std::f64::consts::TAU * self.breath_rate * (t - now);
            let interval = 60.0 / rate.max(30.0) * (1.0 - vagal * phase.sin()) * (1.0 + 0.012 * rng.normal());
            self.beats.push(Beat {
                r: t,
                amplitude: (-1.1 * s).exp() * (1.0 + 0.03 * rng.normal()),
                arrival: 0.250 - 0.040 * s + 0.004 * rng.normal(),
            });
            self.next_beat = t + interval;
        }
        self.beats.retain(|b| b.r > now - 2.0);
        self.bursts.retain(|b| b.0 > now - 60.0);
        self.probes.retain(|p| *p > now - 20.0);
    }
}

/// The ECG at `d` seconds from an R wave.
fn ecg(d: f64) -> f64 {
    WAVES.iter().map(|&(at, a, w)| a * (-0.5 * ((d - at) / w).powi(2)).exp()).sum()
}

/// The finger pulse at `x` seconds from its foot, for a pulse of unit amplitude.
fn pulse(x: f64) -> f64 {
    let rise = 1.0 / (1.0 + (-(x - 0.09) / 0.025).exp());
    let runoff = (-(x - 0.15).max(0.0) / 0.28).exp();
    let dicrotic = if x > 0.2 { 0.18 * (-0.5 * ((x - 0.36) / 0.05).powi(2)).exp() } else { 0.0 };
    rise * runoff + dicrotic
}

impl Node for CardiacSignal {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, c: &mut NodeCtx, p: &Params<'_>) -> NodeResult {
        let who = Person {
            release: p.f64("person", "release").unwrap_or(0.3).clamp(0.0, 1.0),
            engagement: p.f64("person", "engagement").unwrap_or(0.7).clamp(0.0, 1.0),
            grasps: p.f64("person", "grasps").unwrap_or(2.0).max(0.0),
            rate: p.f64("person", "rate").unwrap_or(72.0).clamp(30.0, 200.0),
            breath: p.f64("person", "breath").unwrap_or(13.0).clamp(1.0, 60.0),
        };
        let sfreq = p.f64("output", "sfreq").unwrap_or(250.0).clamp(50.0, 2000.0);
        let noise = p.f64("output", "noise").unwrap_or(0.02).max(0.0);
        let seed = p.i64("output", "seed").unwrap_or(1);
        if self.rng.is_none() || self.seeded != seed {
            self.rng = Some(Rng::new(seed));
            self.seeded = seed;
        }
        let start = *self.start.get_or_insert_with(|| {
            self.next_beat = c.now + 0.5;
            self.breath_rate = who.breath / 60.0;
            c.now
        });

        if let Some(d) = inp.get("probe") {
            let v = d.as_array()?.values().last().unwrap_or(0.0);
            if self.last_probe.is_some_and(|last| v > last) {
                self.probes.push(c.now);
                // A person who has not let go reacts to it, a little.
                self.bursts.push((c.now + 0.3, 0.7 * (1.0 - who.release)));
            }
            self.last_probe = Some(v);
            c.clear_input("probe");
        }

        let mut total = (sfreq * (c.now - start)).round().max(0.0) as u64;
        // After a stall, skip ahead, so the stamps stay on the patch clock.
        if total > self.emitted + sfreq as u64 {
            self.emitted = total - (sfreq / 30.0).ceil() as u64;
        }
        total = total.max(self.emitted);
        let n = (total - self.emitted) as usize;
        if n == 0 {
            return Ok(());
        }
        let t0 = start + self.emitted as f64 / sfreq;
        let dt = 1.0 / sfreq;
        let mut rng = self.rng.take().expect("seeded above");
        if who.grasps > 0.0 && rng.unit() < 1.0 - (-who.grasps / 60.0 * n as f64 * dt).exp() {
            self.bursts.push((t0 + 0.5, GRASP));
        }
        self.schedule(&who, &mut rng, t0, t0 + n as f64 * dt);

        let mut trace = vec![0.0f64; 2 * n];
        for k in 0..n {
            let t = t0 + k as f64 * dt;
            let phase = self.breath_phase + std::f64::consts::TAU * self.breath_rate * (k + 1) as f64 * dt;
            let (mut e, mut g) = (0.06 * phase.sin(), 0.15 * (phase - 0.6).sin());
            for b in &self.beats {
                let d = t - b.r;
                if d > -0.4 && d < 0.6 {
                    e += ecg(d);
                }
                let x = d - b.arrival;
                if x > -0.05 && x < 0.9 {
                    g += b.amplitude * pulse(x);
                }
            }
            trace[k] = e + noise * rng.normal();
            trace[n + k] = g + noise * rng.normal();
        }
        self.breath_phase = (self.breath_phase + std::f64::consts::TAU * self.breath_rate * n as f64 * dt) % std::f64::consts::TAU;
        // Breathing wanders around its rate, and drowsiness slows it.
        let target = who.breath / 60.0 * (1.0 - 0.25 * (1.0 - who.engagement));
        self.breath_rate += 0.02 * (target - self.breath_rate) + 0.004 * rng.normal() * n as f64 * dt;
        self.breath_rate = self.breath_rate.clamp(0.5 * target, 1.5 * target);
        self.rng = Some(rng);
        self.emitted = total;

        let buf = bytes(&trace.iter().map(|v| *v as f32).collect::<Vec<f32>>());
        let times: Vec<Coord> = (0..n).map(|k| Coord::Num(t0 + k as f64 * dt)).collect();
        let labels: Vec<Coord> = vec![Coord::Str("ECG".into()), Coord::Str("PPG".into())];
        let meta = Meta::new().with_sfreq(Some(sfreq)).with_channels(Axes::new().with(0, Axis::coords(labels)).with(1, Axis::coords(times)));
        out.set("out", Data::array_f32(vec![2, n], buf, meta)?);
        Ok(())
    }

    fn on_param_changed(&mut self, key: &ParamKey, _v: &goofi_core::Param) -> NodeResult {
        if key.group == "output" && key.name == "sfreq" {
            self.start = None;
            self.emitted = 0;
            self.beats.clear();
        }
        Ok(())
    }
}

static PARAMS: &[ParamDecl] = &[
    ParamDecl {
        doc: Some("How far the person has let go: 0 tense, 1 released. Release slows the heart, widens the finger pulse and lengthens its arrival."),
        ..ParamDecl::new("person", "release", ParamSpec::Num { default: &[0.3], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("How present the person is: 0 drowsy, 1 receptive. Engagement sets how strongly the heart slows after a probe."),
        ..ParamDecl::new("person", "engagement", ParamSpec::Num { default: &[0.7], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Moments of catching on something, per minute: each a sympathetic burst that fades over about 15 s."),
        ..ParamDecl::new("person", "grasps", ParamSpec::Num { default: &[2.0], min: 0.0, max: 10.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Heart rate of the tense, engaged person, in beats a minute. Release and drowsiness lower it."),
        section: 1,
        ..ParamDecl::new("person", "rate", ParamSpec::Num { default: &[72.0], min: 40.0, max: 110.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Breaths a minute, with a natural wander. Drowsiness slows it by up to a quarter."),
        section: 1,
        ..ParamDecl::new("person", "breath", ParamSpec::Num { default: &[13.0], min: 4.0, max: 25.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Samples a second on each channel."),
        ..ParamDecl::new("output", "sfreq", ParamSpec::Num { default: &[250.0], min: 50.0, max: 2000.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Sensor noise, relative to the R wave and to the pulse."),
        ..ParamDecl::new("output", "noise", ParamSpec::Num { default: &[0.02], min: 0.0, max: 0.3, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl {
        doc: Some("Fixes the beats, the breathing and the grasps, so a patch replays the same person."),
        ..ParamDecl::new("output", "seed", ParamSpec::Num { default: &[1.0], min: 0.0, max: i32::MAX as f64, int: true, options: &[], face: Face::Plain })
    },
    // A generator emits at the patch's default rate, as Noise does.
    ParamDecl {
        expression: Some(ExprDecl { source: "vars.signal.default_ufreq", mode: ExprMode::On }),
        doc: Some("How many frames a second to emit. Bound to the patch's `default_ufreq` variable."),
        ..ParamDecl::new("common", "max_frequency", ParamSpec::Num { default: &[30.0], min: 0.0, max: 1000.0, int: false, options: &[], face: Face::Plain })
    },
];
static INPUTS: &[SlotDecl] = &[SlotDecl { name: "probe", kind: SlotType::Array, trigger_process: false, multi: false, required: false }];
static OUTPUTS: &[OutputDecl] = &[OutputDecl { name: "out", kind: SlotType::Array }];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Generator, Tag::Cardio],
    doc: "A synthetic ECG and finger PPG of a person who lets go or grasps, stays present or drowses.\n\
          Each rise of `probe` is a probe the simulated heart answers: it slows when the person is engaged.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: true,
};

goofi_sdk::signal::export!(CardiacSignal, MANIFEST);
