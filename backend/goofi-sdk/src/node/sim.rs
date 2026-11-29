//! What model nodes share: a seeded generator, a step clock and the f32 frame pair.

use goofi_core::Data;

use super::{Inputs, ParamDecl, ParamSpec};

/// xorshift64*, which needs no dependency and is far beyond what a model asks of it.
pub struct Rng(u64);

impl Default for Rng {
    fn default() -> Rng {
        Rng::new(0)
    }
}

impl Rng {
    /// A generator from `seed`. A negative seed takes the wall clock.
    pub fn new(seed: i64) -> Rng {
        let base = if seed < 0 {
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x2545_f491, |d| d.as_nanos() as u64)
        } else {
            seed as u64
        };
        Rng(base.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    /// The next value in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The next value in `[-1, 1)`.
    pub fn signed(&mut self) -> f64 {
        self.unit() * 2.0 - 1.0
    }

    /// The next standard normal value, from two of `unit`.
    pub fn normal(&mut self) -> f64 {
        let u = self.unit().max(1e-12);
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
}

/// The `output.mode` param every model node declares.
pub const MODE: ParamDecl = ParamDecl {
    doc: Some("`value` emits the state now; `block` emits every step since the last frame, one sample per step."),
    ..ParamDecl::new("output", "mode", ParamSpec::Str { default: "value", options: &["value", "block"], refresh: false })
};

/// The steps a frame owes, counted from the start so the model cannot drift, and capped at a
/// second's worth so a stalled frame does not become a freeze.
#[derive(Default)]
pub struct Clock {
    start: Option<f64>,
    done: u64,
}

impl Clock {
    pub fn due(&mut self, now: f64, sfreq: f64) -> usize {
        let start = *self.start.get_or_insert(now);
        let total = (sfreq * (now - start)).round().max(0.0) as u64;
        let n = total.saturating_sub(self.done).min(sfreq.ceil() as u64);
        self.done = total;
        n as usize
    }
}

/// One input frame as its shape and its values.
pub fn floats(d: &Data) -> Result<(Vec<usize>, Vec<f64>), String> {
    let a = d.as_array()?;
    Ok((a.shape().to_vec(), a.values().map(f64::from).collect()))
}

/// The `name` input as a square matrix: its side and its values. Any other shape is an error.
pub fn square(inp: &Inputs<'_>, name: &str) -> Result<Option<(usize, Vec<f64>)>, String> {
    let Some((shape, v)) = inp.get(name).map(floats).transpose()? else { return Ok(None) };
    if shape.len() != 2 || shape[0] != shape[1] {
        return Err(format!("{name} needs a square matrix, got {shape:?}"));
    }
    Ok(Some((shape[0], v)))
}

/// The frame as it stands NOW: the last column of the last axis, so a block reads as its newest
/// sample and a vector reads as itself.
pub fn newest(shape: &[usize], v: &[f64]) -> Vec<f64> {
    match shape.len() {
        0 | 1 => v.to_vec(),
        _ => {
            let t = (*shape.last().expect("a shape with a last axis")).max(1);
            (0..v.len() / t).map(|i| v[i * t + t - 1]).collect()
        }
    }
}

/// Samples as the bytes an array frame holds.
pub fn bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}
