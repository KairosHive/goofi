//! CardiacFeatures — beat-to-beat features of a live ECG and a live finger PPG, and the heart's
//! answer to each probe.
//!
//! Both inputs are fresh chunks, `[channels, samples]` or `[samples]`, straight from the source
//! (`LslIn`, `CardiacSignal`), never a buffer: the filters keep their state from chunk to chunk.
//! `ecg` and `ppg` name the channel by label or position, so one two-channel stream can feed both
//! inputs. Each sample is dated by its coordinate on the time axis when the source gives one, as
//! `LslIn` does; the pulse arrival time needs the two streams on one clock, which two LSL streams are.
//!
//! The ECG goes through a causal 5–18 Hz band-pass, is squared and averaged over 80 ms, and an R
//! wave is a peak of that envelope above an adaptive threshold, 250 ms past the last, refined to the
//! raw trace. The PPG goes through a causal 0.5–8 Hz band-pass; each pulse is a peak with its foot
//! (the minimum before it) and its point of steepest rise.
//!
//! `features`, once a heartbeat (a PPG pulse, or an R wave when no pulse came for 3 s):
//! `hr` beats a minute, the median of the last 5 clean intervals; `rmssd` the root mean square of
//! successive interval differences over `window` seconds, in ms, which follows vagal tone; `ppg_amp`
//! the pulse's peak above its foot, which rises with vasodilation and falls within seconds of a
//! sympathetic burst; `pat` the R wave to the steepest PPG rise, in ms, which lengthens as the
//! sympathetic drive falls; `ibi` the last clean interval, in ms.
//!
//! `response`, 7.5 s after each rise of `probe` (a Clock's `count` or `pulse`): `decel`, the mean
//! heart rate over the 3 s before the probe minus its mean 1–5 s after, the cardiac orienting
//! response, positive when the person takes the probe in and near zero when drowsy, negative for a
//! defensive reaction; `ppg_change`, the pulse amplitude 2–7 s after relative to the 4 s before,
//! minus one, below zero for a vasoconstriction. One response is as noisy as the breath; average
//! several.
//!
//! `ecgClean` and `ppgClean` are the filtered chunks, for a scope.

use std::collections::VecDeque;

use goofi_core::{Axes, Axis, Coord, Data, Meta, SlotType};
use goofi_sdk::signal::sim::bytes;
use goofi_sdk::signal::{Face, Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, ParamDecl, ParamKey, ParamSpec, Params, SlotDecl, Tag};

const FEATURES: [&str; 5] = ["hr", "rmssd", "ppg_amp", "pat", "ibi"];
const RESPONSE: [&str; 2] = ["decel", "ppg_change"];
/// Seconds of each signal kept to look for peaks in.
const KEEP: f64 = 4.0;
/// Seconds after a probe its response is complete.
const ANSWERED: f64 = 7.5;

/// One second-order section, normalized so `a0 == 1`, in direct form II transposed.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    /// An RBJ Butterworth section (Q = 1/√2) at `f0` Hz, low-pass or high-pass.
    fn new(high: bool, f0: f64, sfreq: f64) -> Biquad {
        let w0 = std::f64::consts::TAU * f0.clamp(sfreq * 1e-6, sfreq * 0.49) / sfreq;
        let (cos, alpha) = (w0.cos(), w0.sin() / std::f64::consts::SQRT_2);
        let b = if high { [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0] } else { [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0] };
        let a0 = 1.0 + alpha;
        Biquad { b: b.map(|v| v / a0), a: [-2.0 * cos / a0, (1.0 - alpha) / a0], z: [0.0; 2] }
    }

    /// Set the state a steady `level` leaves, so the first sample is not a step out of silence.
    fn rest(&mut self, level: f64) -> f64 {
        let den = 1.0 + self.a[0] + self.a[1];
        let gain = if den.abs() < 1e-12 { 0.0 } else { self.b.iter().sum::<f64>() / den };
        let z1 = (self.b[2] - self.a[1] * gain) * level;
        self.z = [(self.b[1] - self.a[0] * gain) * level + z1, z1];
        gain * level
    }

    fn step(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// One signal: its band-pass, the last `KEEP` seconds of it, and its own clock if the source has none.
struct Stream {
    sfreq: f64,
    band: [Biquad; 2],
    primed: bool,
    raw: VecDeque<f64>,
    filt: VecDeque<f64>,
    t: VecDeque<f64>,
    last_t: f64,
    /// The time of the next sample, for a source that gives none.
    own: Option<f64>,
    /// Index into the history up to which peaks were looked for.
    scanned: usize,
    /// Stream time minus patch time, for the chunks that arrived last: the largest is the least late.
    lead: VecDeque<f64>,
}

impl Stream {
    fn new(sfreq: f64, low: f64, high: f64) -> Stream {
        Stream {
            sfreq,
            band: [Biquad::new(true, low, sfreq), Biquad::new(false, high, sfreq)],
            primed: false,
            raw: VecDeque::new(),
            filt: VecDeque::new(),
            t: VecDeque::new(),
            last_t: f64::NEG_INFINITY,
            own: None,
            scanned: 0,
            lead: VecDeque::new(),
        }
    }

    /// Filter the samples not seen before and keep them; answer the filtered ones.
    fn push(&mut self, x: &[f64], times: Option<Vec<f64>>, now: f64) -> Vec<f64> {
        let times = times.unwrap_or_else(|| {
            let start = *self.own.get_or_insert(now - x.len() as f64 / self.sfreq);
            let t: Vec<f64> = (0..x.len()).map(|k| start + k as f64 / self.sfreq).collect();
            self.own = Some(start + x.len() as f64 / self.sfreq);
            t
        });
        let mut y = Vec::with_capacity(x.len());
        for (&v, &t) in x.iter().zip(&times) {
            if t <= self.last_t {
                continue;
            }
            if !self.primed {
                let level = self.band[0].rest(v);
                self.band[1].rest(level);
                self.primed = true;
            }
            let high = self.band[0].step(v);
            let f = self.band[1].step(high);
            self.raw.push_back(v);
            self.filt.push_back(f);
            self.t.push_back(t);
            self.last_t = t;
            y.push(f);
        }
        if !y.is_empty() {
            self.lead.push_back(self.last_t - now);
            if self.lead.len() > 64 {
                self.lead.pop_front();
            }
        }
        let keep = (KEEP * self.sfreq) as usize;
        let drop = self.t.len().saturating_sub(keep);
        for q in [&mut self.raw, &mut self.filt, &mut self.t] {
            q.drain(..drop);
        }
        self.scanned = self.scanned.saturating_sub(drop);
        y
    }

    /// Patch time `now` on this stream's clock.
    fn on_clock(&self, now: f64) -> Option<f64> {
        self.lead.iter().copied().reduce(f64::max).map(|lead| now + lead)
    }
}

/// Indices `i >= start`, at least `after` samples from the end, where `x[i]` is above `thr` and tops
/// `x[i - before ..= i + after]`; and the index scanned up to.
fn peaks(x: &VecDeque<f64>, start: usize, before: usize, after: usize, thr: f64) -> (Vec<usize>, usize) {
    let mut found = Vec::new();
    let end = x.len().saturating_sub(after);
    let mut i = start;
    while i < end {
        if x[i] > thr && (i.saturating_sub(before)..=i + after).all(|j| x[j] <= x[i]) {
            found.push(i);
            i += after;
        } else {
            i += 1;
        }
    }
    (found, start.max(end))
}

fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n == 0 {
        f64::NAN
    } else if n % 2 == 1 {
        s[n / 2]
    } else {
        0.5 * (s[n / 2 - 1] + s[n / 2])
    }
}

/// The time-weighted mean heart rate over `[a, b]` from R-wave times, clean intervals only.
fn mean_rate(r: &[f64], a: f64, b: f64) -> f64 {
    let (mut total, mut weight) = (0.0, 0.0);
    for w in r.windows(2) {
        let (lo, hi, ibi) = (w[0].max(a), w[1].min(b), w[1] - w[0]);
        if hi > lo && ibi > 0.3 && ibi < 2.0 {
            total += (hi - lo) * 60.0 / ibi;
            weight += hi - lo;
        }
    }
    if weight > 0.5 * (b - a) { total / weight } else { f64::NAN }
}

/// One channel of a chunk: its samples, the time of each when the source gives it, and its rate.
struct Chunk {
    x: Vec<f64>,
    times: Option<Vec<f64>>,
    sfreq: f64,
}

/// One channel of a chunk, by label or position.
fn pick(d: &Data, which: &str) -> Result<Chunk, String> {
    let a = d.as_array()?;
    let shape = a.shape();
    let (rows, n) = match shape {
        [n] => (1, *n),
        [c, n] => (*c, *n),
        _ => return Err(format!("expected [channels, samples] or [samples], got {shape:?}")),
    };
    let axes = d.meta().channels();
    let coords = |dim: usize| axes.get(dim).and_then(|x| x.coords.clone());
    let row = match (shape.len(), coords(0)) {
        (1, _) => 0,
        (_, labels) => {
            let named = labels.as_ref().and_then(|l| l.iter().position(|c| matches!(c, Coord::Str(s) if &**s == which)));
            match named.or_else(|| which.parse::<usize>().ok()) {
                Some(r) if r < rows => r,
                _ => return Err(format!("no channel `{which}` among {} channels", rows)),
            }
        }
    };
    let sfreq = d.meta().sfreq().ok_or("the stream carries no sample rate")?;
    let x: Vec<f64> = a.values().skip(row * n).take(n).map(f64::from).collect();
    let times = coords(shape.len() - 1).filter(|c| c.len() == n).and_then(|c| {
        c.iter().map(|v| if let Coord::Num(t) = v { Some(*t) } else { None }).collect::<Option<Vec<f64>>>()
    });
    Ok(Chunk { x, times, sfreq })
}

fn f32s(values: &[f64]) -> Vec<u8> {
    bytes(&values.iter().map(|v| *v as f32).collect::<Vec<f32>>())
}

fn frame(values: &[f64], labels: &[&str]) -> Result<Data, String> {
    let buf = f32s(values);
    let names: Vec<Coord> = labels.iter().map(|l| Coord::Str((*l).into())).collect();
    Data::array_f32(vec![values.len()], buf, Meta::new().with_channels(Axes::new().with(0, Axis::coords(names))))
}

fn trace(values: &[f64], sfreq: f64) -> Result<Data, String> {
    let buf = f32s(values);
    Data::array_f32(vec![values.len()], buf, Meta::new().with_sfreq(Some(sfreq)))
}

#[derive(Default)]
struct CardiacFeatures {
    ecg: Option<Stream>,
    ppg: Option<Stream>,
    /// The ECG's integrated energy, aligned with its history, and the running sum behind it.
    env: VecDeque<f64>,
    window: VecDeque<f64>,
    sum: f64,
    r_times: Vec<f64>,
    r_heights: Vec<f64>,
    /// Clean intervals, (time of the beat that ends it, seconds).
    ibis: Vec<(f64, f64)>,
    p_heights: Vec<f64>,
    pulses: Vec<(f64, f64)>,
    last_pulse: f64,
    ppg_amp: f64,
    pat: f64,
    pending: Vec<f64>,
    last_probe: Option<f32>,
}

impl CardiacFeatures {
    fn on_ecg(&mut self, d: &Data, p: &Params<'_>, now: f64) -> Result<(Vec<f64>, bool), String> {
        let Chunk { mut x, times, sfreq } = pick(d, p.str("cardiac", "ecg").unwrap_or("ECG"))?;
        if p.bool("cardiac", "invert_ecg").unwrap_or(false) {
            x.iter_mut().for_each(|v| *v = -*v);
        }
        if self.ecg.as_ref().is_none_or(|s| s.sfreq != sfreq) {
            self.ecg = Some(Stream::new(sfreq, 5.0, 18.0));
            self.env.clear();
            self.window = VecDeque::from(vec![0.0; ((0.08 * sfreq) as usize).max(1)]);
            self.sum = 0.0;
        }
        let s = self.ecg.as_mut().expect("made above");
        let y = s.push(&x, times, now);
        for v in &y {
            let e = v * v;
            self.sum += e - self.window.pop_front().unwrap_or(0.0);
            self.window.push_back(e);
            self.env.push_back(self.sum / self.window.len() as f64);
        }
        let excess = self.env.len().saturating_sub(s.filt.len());
        self.env.drain(..excess);
        let thr = if !self.r_heights.is_empty() {
            0.35 * median(&self.r_heights[self.r_heights.len().saturating_sub(8)..])
        } else if self.env.len() as f64 > 2.0 * sfreq {
            0.35 * self.env.iter().rev().take((2.0 * sfreq) as usize).copied().fold(f64::MIN, f64::max)
        } else {
            return Ok((y, false));
        };
        let (found, scanned) = peaks(&self.env, s.scanned, (0.25 * sfreq) as usize, (0.2 * sfreq) as usize, thr);
        s.scanned = scanned;
        let mut beat = false;
        for i in found {
            // The R wave comes before the peak of its integrated energy: find it on the raw trace.
            let (lo, hi) = (i.saturating_sub((0.15 * sfreq) as usize), (i + (0.02 * sfreq) as usize).min(s.raw.len()));
            let seg: Vec<f64> = s.raw.range(lo..hi).copied().collect();
            let base = median(&seg);
            let j = lo + seg.iter().enumerate().max_by(|a, b| (a.1 - base).total_cmp(&(b.1 - base))).map_or(0, |m| m.0);
            let rt = s.t[j];
            if self.r_times.last().is_some_and(|last| rt - last < 0.25) {
                continue;
            }
            self.r_heights.push(self.env[i]);
            if let Some(last) = self.r_times.last() {
                let ibi = rt - last;
                let recent: Vec<f64> = self.ibis.iter().rev().take(8).map(|b| b.1).collect();
                let typical = median(&recent);
                if ibi > 0.3 && ibi < 2.0 && (recent.len() < 3 || (ibi - typical).abs() < 0.3 * typical) {
                    self.ibis.push((rt, ibi));
                }
            }
            self.r_times.push(rt);
            beat = true;
        }
        let drop = self.r_heights.len().saturating_sub(16);
        self.r_heights.drain(..drop);
        let drop = self.r_times.len().saturating_sub(64);
        self.r_times.drain(..drop);
        Ok((y, beat))
    }

    fn on_ppg(&mut self, d: &Data, p: &Params<'_>, now: f64) -> Result<(Vec<f64>, bool), String> {
        let Chunk { mut x, times, sfreq } = pick(d, p.str("cardiac", "ppg").unwrap_or("PPG"))?;
        if p.bool("cardiac", "invert_ppg").unwrap_or(false) {
            x.iter_mut().for_each(|v| *v = -*v);
        }
        if self.ppg.as_ref().is_none_or(|s| s.sfreq != sfreq) {
            self.ppg = Some(Stream::new(sfreq, 0.5, 8.0));
        }
        let s = self.ppg.as_mut().expect("made above");
        let y = s.push(&x, times, now);
        let thr = if !self.p_heights.is_empty() {
            0.3 * median(&self.p_heights[self.p_heights.len().saturating_sub(8)..])
        } else if s.filt.len() as f64 > 2.0 * sfreq {
            0.3 * s.filt.iter().rev().take((2.0 * sfreq) as usize).copied().fold(f64::MIN, f64::max)
        } else {
            return Ok((y, false));
        };
        let (found, scanned) = peaks(&s.filt, s.scanned, (0.3 * sfreq) as usize, (0.15 * sfreq) as usize, thr);
        s.scanned = scanned;
        let mut pulse = false;
        for i in found {
            if s.t[i] - self.last_pulse < 0.3 {
                continue;
            }
            let lo = i.saturating_sub((0.45 * sfreq) as usize);
            if i - lo < 3 {
                continue;
            }
            let foot = (lo..i).min_by(|a, b| s.filt[*a].total_cmp(&s.filt[*b])).unwrap_or(lo);
            if i - foot < 2 {
                continue;
            }
            let k = (foot..i).max_by(|a, b| (s.filt[a + 1] - s.filt[*a]).total_cmp(&(s.filt[b + 1] - s.filt[*b]))).unwrap_or(foot);
            // The steepest point, between the two samples around the steepest step.
            let rise = 0.5 * (s.t[k] + s.t[k + 1]);
            self.ppg_amp = s.filt[i] - s.filt[foot];
            self.p_heights.push(s.filt[i]);
            self.pulses.push((s.t[i], self.ppg_amp));
            self.last_pulse = s.t[i];
            if let Some(r) = self.r_times.iter().rev().find(|r| rise - **r > 0.08 && rise - **r < 0.5) {
                self.pat = 1000.0 * (rise - r);
            }
            pulse = true;
        }
        let drop = self.p_heights.len().saturating_sub(16);
        self.p_heights.drain(..drop);
        let drop = self.pulses.len().saturating_sub(64);
        self.pulses.drain(..drop);
        Ok((y, pulse))
    }

    fn features(&mut self, window: f64) -> Option<[f64; 5]> {
        let &(now, last) = self.ibis.last()?;
        let recent: Vec<f64> = self.ibis.iter().rev().take(5).map(|b| b.1).collect();
        let hr = 60.0 / median(&recent);
        let span: Vec<(f64, f64)> = self.ibis.iter().copied().filter(|b| b.0 > now - window).collect();
        // Successive differences only between intervals that follow each other.
        let diffs: Vec<f64> = span.windows(2).filter(|w| w[1].0 - w[0].0 < 1.5 * w[1].1).map(|w| w[1].1 - w[0].1).collect();
        let rmssd = if diffs.len() >= 3 { 1000.0 * (diffs.iter().map(|d| d * d).sum::<f64>() / diffs.len() as f64).sqrt() } else { f64::NAN };
        self.ibis.retain(|b| b.0 > now - 130.0);
        Some([hr, rmssd, self.ppg_amp, self.pat, 1000.0 * last])
    }

    /// The response to the latest probe whose window has passed on every stream there is.
    fn respond(&mut self) -> Option<[f64; 2]> {
        let ecg = self.ecg.as_ref()?;
        let now = self.ppg.as_ref().map_or(ecg.last_t, |p| p.last_t.min(ecg.last_t));
        let onset = self.pending.iter().copied().filter(|t| now > t + ANSWERED).reduce(f64::max)?;
        self.pending.retain(|t| now <= t + ANSWERED);
        let decel = mean_rate(&self.r_times, onset - 3.0, onset) - mean_rate(&self.r_times, onset + 1.0, onset + 5.0);
        let mean = |a: f64, b: f64| {
            let v: Vec<f64> = self.pulses.iter().filter(|p| p.0 >= a && p.0 < b).map(|p| p.1).collect();
            if v.is_empty() { f64::NAN } else { v.iter().sum::<f64>() / v.len() as f64 }
        };
        let (before, after) = (mean(onset - 4.0, onset), mean(onset + 2.0, onset + 7.0));
        let change = if before > 0.0 && after.is_finite() { after / before - 1.0 } else { 0.0 };
        decel.is_finite().then_some([decel, change])
    }
}

impl Node for CardiacFeatures {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, c: &mut NodeCtx, p: &Params<'_>) -> NodeResult {
        let mut emit = false;
        if let Some(d) = inp.get("ecg") {
            let (y, beat) = self.on_ecg(d, p, c.now)?;
            c.clear_input("ecg");
            if !y.is_empty() {
                out.set("ecgClean", trace(&y, self.ecg.as_ref().map_or(0.0, |s| s.sfreq))?);
            }
            // The ECG alone paces the features while no pulse arrives.
            emit |= beat && self.r_times.last().is_some_and(|r| r - self.last_pulse > 3.0);
        }
        if let Some(d) = inp.get("ppg") {
            let (y, pulse) = self.on_ppg(d, p, c.now)?;
            c.clear_input("ppg");
            if !y.is_empty() {
                out.set("ppgClean", trace(&y, self.ppg.as_ref().map_or(0.0, |s| s.sfreq))?);
            }
            emit |= pulse;
        }
        if let Some(d) = inp.get("probe") {
            let v = d.as_array()?.values().last().unwrap_or(0.0);
            if self.last_probe.is_some_and(|last| v > last) {
                if let Some(onset) = self.ecg.as_ref().and_then(|s| s.on_clock(c.now)) {
                    self.pending.push(onset);
                }
            }
            self.last_probe = Some(v);
            c.clear_input("probe");
        }
        if emit {
            let window = p.f64("cardiac", "window").unwrap_or(30.0);
            if let Some(f) = self.features(window).filter(|f| f[0].is_finite()) {
                out.set("features", frame(&f, &FEATURES)?);
            }
        }
        if let Some(r) = self.respond() {
            out.set("response", frame(&r, &RESPONSE)?);
        }
        Ok(())
    }

    fn on_pulse(&mut self, _key: &ParamKey, _p: &Params<'_>) -> NodeResult {
        *self = CardiacFeatures::default();
        Ok(())
    }
}

static PARAMS: &[ParamDecl] = &[
    ParamDecl {
        doc: Some("The ECG channel on `ecg`: its label, or its position."),
        ..ParamDecl::new("cardiac", "ecg", ParamSpec::Str { default: "ECG", options: &[], refresh: false })
    },
    ParamDecl {
        doc: Some("The PPG channel on `ppg`: its label, or its position."),
        ..ParamDecl::new("cardiac", "ppg", ParamSpec::Str { default: "PPG", options: &[], refresh: false })
    },
    ParamDecl {
        doc: Some("Turn the ECG over, for a lead where the R wave points down."),
        section: 1,
        ..ParamDecl::new("cardiac", "invert_ecg", ParamSpec::Bool { default: false })
    },
    ParamDecl {
        doc: Some("Turn the PPG over, for a sensor that reads absorbance downward."),
        section: 1,
        ..ParamDecl::new("cardiac", "invert_ppg", ParamSpec::Bool { default: false })
    },
    ParamDecl {
        doc: Some("Seconds of beats RMSSD is taken over."),
        section: 2,
        ..ParamDecl::new("cardiac", "window", ParamSpec::Num { default: &[30.0], min: 10.0, max: 300.0, int: false, options: &[], face: Face::Plain })
    },
    ParamDecl { doc: Some("Forget every beat and filter state, and start again from the next chunk."), section: 2, ..ParamDecl::new("cardiac", "reset", ParamSpec::Pulse) },
];
static INPUTS: &[SlotDecl] = &[
    SlotDecl { name: "ecg", kind: SlotType::Array, trigger_process: true, multi: false, required: false },
    SlotDecl { name: "ppg", kind: SlotType::Array, trigger_process: true, multi: false, required: false },
    SlotDecl { name: "probe", kind: SlotType::Array, trigger_process: false, multi: false, required: false },
];
static OUTPUTS: &[OutputDecl] = &[
    OutputDecl { name: "features", kind: SlotType::Array },
    OutputDecl { name: "response", kind: SlotType::Array },
    OutputDecl { name: "ecgClean", kind: SlotType::Array },
    OutputDecl { name: "ppgClean", kind: SlotType::Array },
];

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Analysis, Tag::Cardio],
    doc: "Heart rate, HRV, pulse amplitude and pulse arrival time from a live ECG and PPG, beat by beat.\n\
          With probes on `probe`, the heart's orienting response to each: it slows when the person takes the probe in.",
    inputs: INPUTS,
    outputs: OUTPUTS,
    params: PARAMS,
    producer: false,
};

goofi_sdk::signal::export!(CardiacFeatures, MANIFEST);
