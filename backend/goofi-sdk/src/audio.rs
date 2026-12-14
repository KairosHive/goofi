//! The audio node's author contract: the `AudioNode` trait, the block it is handed, and the
//! conventions every signal in the engine follows — shared by the engine that runs a node and
//! the file that authors one, so the two halves cannot drift.

pub use goofi_core;
pub use goofi_core::node::{ExprDecl, ExprMode, Face, OutputDecl, ParamDecl, ParamSpec, Role, Show, SlotDecl, Tag};

pub mod abi;
pub mod timing;

#[doc(inline)]
pub use crate::{__audio_entries as entries, __audio_export as export, __audio_params as params};

/// Every block is exactly this many frames; the engine carries any surplus to the next callback.
pub const BLOCK: usize = 64;
/// Per-channel state that follows a port's width. `fit(n)` answers `n` lanes, allocating only
/// when the width moves: the one allocation a node makes on the audio thread, at a change.
#[derive(Debug, Default, Clone)]
pub struct Lanes<T>(Vec<T>);

impl<T: Default> Lanes<T> {
    /// The lanes at width `n`; a lane past a width the port shrank to starts over when it returns.
    pub fn fit(&mut self, n: usize) -> &mut [T] {
        self.0.resize_with(n, T::default);
        &mut self.0
    }

    /// Every lane starts over.
    pub fn reset(&mut self) {
        self.0.clear();
    }
}

impl<T> std::ops::Deref for Lanes<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<T> std::ops::DerefMut for Lanes<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}
/// The most inputs, outputs or AUDIO-RATE params a node may declare: a block's ports are stack
/// arrays on both sides of the boundary, so this is stack per callback rather than a free number.
/// A control-rate param is a float in `Block::scalars` instead, and is not bounded by this.
pub const MAX_PORTS: usize = 64;

/// What a node file declares: a `NodeManifest` less the type name, which is the FILE's. The
/// signal-only slot flags are ignored; `multi: true` on an input sums its wires at the jack.
pub struct Manifest {
    pub tags: &'static [Tag],
    /// What the type IS. The FIRST LINE is the nutshell a catalog shows and all most readers
    /// see; whatever follows it is the detail `library get` answers.
    pub doc: &'static str,
    pub inputs: &'static [SlotDecl],
    pub outputs: &'static [OutputDecl],
    pub params: &'static [ParamDecl],
}

/// The params a node declares, as ONE list that is both the manifest's slice and the indices a
/// node reads them by: `params! { CUTOFF = ParamDecl::new(…), GAIN = ParamDecl::new(…) }` yields
/// `PARAMS` and `P::CUTOFF == 0`, `P::GAIN == 1`.
#[macro_export]
macro_rules! __audio_params {
    ($($name:ident = $decl:expr),* $(,)?) => {
        pub static PARAMS: &[$crate::audio::ParamDecl] = &[$($decl),*];
        pub mod P {
            $crate::audio::params!(@index 0usize; $($name)*);
        }
    };
    (@index $i:expr; $name:ident $($rest:ident)*) => {
        pub const $name: usize = $i;
        $crate::audio::params!(@index $i + 1usize; $($rest)*);
    };
    (@index $i:expr;) => {};
}

/// One input or param for one block: planar channels of `BLOCK` frames each. A param's region
/// holds its one source, settled for this block.
pub struct Port<'a> {
    channels: u16,
    wired: bool,
    data: &'a [f32],
}

impl<'a> Port<'a> {
    /// `data` holds `channels` planar blocks; `wired` is false for the shared silence an unwired
    /// input reads.
    pub fn new(data: &'a [f32], channels: u16, wired: bool) -> Port<'a> {
        debug_assert_eq!(data.len(), channels as usize * BLOCK);
        Port { channels, wired, data }
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// `false` when nothing is wired: the data is silence and `channels` is 1.
    pub fn wired(&self) -> bool {
        self.wired
    }

    /// Channel `c` of a port that may be narrower than the block it feeds: a one-channel port is
    /// on every channel, a channel past a wider port's count is silence.
    pub fn chan(&self, c: usize) -> &[f32; BLOCK] {
        let c = if self.channels == 1 { 0 } else { c };
        if c >= self.channels as usize {
            return &SILENT;
        }
        self.data[c * BLOCK..(c + 1) * BLOCK].try_into().expect("a channel is BLOCK frames")
    }
}

static SILENT: [f32; BLOCK] = [0.0; BLOCK];

/// One output for one block, with the channel count `channels()` answered for this plan.
pub struct PortMut<'a> {
    channels: u16,
    data: &'a mut [f32],
}

impl<'a> PortMut<'a> {
    pub fn new(data: &'a mut [f32], channels: u16) -> PortMut<'a> {
        debug_assert_eq!(data.len(), channels as usize * BLOCK);
        PortMut { channels, data }
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn chan_mut(&mut self, c: usize) -> &mut [f32; BLOCK] {
        (&mut self.data[c * BLOCK..(c + 1) * BLOCK]).try_into().expect("a channel is BLOCK frames")
    }
}

/// One block: every declared input and output, in declaration order — wires already summed and
/// coerced. `params` carries a port for each AUDIO-RATE param; `scalars` carries this block's
/// value for EVERY declared param, so a control-rate one costs no port and no ceiling.
pub struct Block<'a> {
    pub ins: &'a [Port<'a>],
    pub outs: &'a mut [PortMut<'a>],
    pub params: &'a [Port<'a>],
    pub scalars: &'a [f32],
}

impl Block<'_> {
    /// Input 0 copied whole to output 0.
    pub fn pass(&mut self) {
        for c in 0..self.outs[0].channels() as usize {
            self.outs[0].chan_mut(c).copy_from_slice(self.ins[0].chan(c));
        }
    }
}

/// The DSP half of an audio node. It moves to the audio thread inside the plan and owns
/// arithmetic only: no allocation, no lock, no syscall in `process`.
pub trait AudioNode: Send {
    /// Per-output channel counts for these per-input counts — ports first, then referenced
    /// params, in declaration order — and the settled scalar params. Pure; evaluated at plan
    /// compile, on the control thread. The default is `max(ins).max(1)` for each of the `outs`.
    fn channels(&self, ins: &[u16], _params: &[f64], outs: usize) -> Vec<u16> {
        vec![ins.iter().copied().max().unwrap_or(1).max(1); outs]
    }
    /// How many LEADING params this node reads per sample, out of the `declared` it has. The rest
    /// are control rate: they reach `process` through `Block::scalars`, cost no port, and so are
    /// not bounded by `MAX_PORTS`. The default keeps every param audio rate.
    fn audio_params(&self, declared: usize) -> usize {
        declared
    }
    /// Once on the control thread before the first block, again only when the rate changes.
    /// Allocate here, for `BLOCK` frames; per-channel state is a `Lanes` fitted in `process`.
    fn prepare(&mut self, _rate: f64) {}
    /// One block, on the audio thread.
    fn process(&mut self, b: &mut Block<'_>);
    /// `true` for a type whose outputs come from the PREVIOUS block's inputs — the one way a
    /// loop closes. The sort ignores its in-edges; it runs first each block on last block's
    /// regions.
    fn feedback(&self) -> bool {
        false
    }
    /// State beyond the params, as opaque bytes. A param value is never in it, and a node that
    /// returns nothing leaves nothing behind.
    fn save(&self) -> Vec<u8> {
        Vec::new()
    }
    fn load(&mut self, _bytes: &[u8]) {}
}

/// The conventions, stated once: a bipolar signal lives in `[-1, 1]` and `1` is full scale; a
/// unipolar one in `[0, 1]`; a gate is HIGH above zero; pitch is volts per octave, zero at C4,
/// so transposition is an addition.
pub const C4_HZ: f32 = goofi_core::scale::C4_HZ as f32;

/// Whether a gate is HIGH, by goofi's one rule for it — the same one `control::truth` reads.
pub fn high(v: f32) -> bool {
    v > 0.0
}

pub fn hz_of(pitch: f32) -> f32 {
    C4_HZ * 2f32.powf(pitch)
}

/// A trapezoidal state-variable filter: its two integrator states.
#[derive(Debug, Default, Clone, Copy)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// The step coefficients for `hz` at damping `k` (`1 / q`).
    pub fn tune(hz: f32, k: f32, rate: f32) -> [f32; 3] {
        // Nyquist is the ceiling `tan` needs: at it the warp is infinite.
        let g = (std::f32::consts::PI * hz.clamp(1.0, 0.45 * rate) / rate).tan();
        let a1 = 1.0 / (1.0 + g * (g + k));
        [a1, g * a1, g * g * a1]
    }

    /// One sample through: the band and the low output.
    pub fn step(&mut self, [a1, a2, a3]: [f32; 3], x: f32) -> (f32, f32) {
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        (v1, v2)
    }
}

/// The one band layout a bank that measures (`BandFollow`) and a bank that applies (`BandFilter`)
/// both read, so their channels line up.
pub mod band {
    use super::{Face, ParamDecl, ParamSpec, Port};

    pub const PITCH: ParamDecl = ParamDecl {
        doc: Some("in `harmonic`, what the bands stand on, in volts per octave; an audio reference is one voice per channel"),
        ..ParamDecl::new("band", "pitch", ParamSpec::Num { default: &[0.0], min: -6.0, max: 6.5, int: false, options: &[], face: Face::Plain })
    };
    pub const GATE: ParamDecl = ParamDecl {
        doc: Some("in `harmonic`, what one voice's partials are worth — a released note keeps its pitch, so this is what lets it go; `MidiIn.gate` drops it at once and an `Env` fades it"),
        ..ParamDecl::new("band", "gate", ParamSpec::Num { default: &[1.0], min: 0.0, max: 1.0, int: false, options: &[], face: Face::Plain })
    };
    pub const LOW: ParamDecl = ParamDecl {
        doc: Some("in `spread`, the lowest band's centre in volts per octave, 0 at C4 — the same units as `Osc.pitch`"),
        ..ParamDecl::new("band", "low", ParamSpec::Num { default: &[-1.5], min: -6.0, max: 6.5, int: false, options: &[], face: Face::Plain })
    };
    pub const HIGH: ParamDecl = ParamDecl {
        doc: Some("in `spread`, the highest band's centre; the rest sit evenly between, so a band is a fixed interval"),
        ..ParamDecl::new("band", "high", ParamSpec::Num { default: &[4.25], min: -6.0, max: 6.5, int: false, options: &[], face: Face::Plain })
    };
    pub const Q: ParamDecl = ParamDecl {
        doc: Some("how narrow one band is; near 4 the default sixteen meet without a gap"),
        ..ParamDecl::new("band", "q", ParamSpec::Num { default: &[4.0], min: 0.5, max: 20.0, int: false, options: &[], face: Face::Plain })
    };
    pub const LAYOUT: ParamDecl = ParamDecl {
        doc: Some("where the bands sit: `spread` evenly from `low` to `high`, or `harmonic` on the partials of `pitch`"),
        ..ParamDecl::new("band", "layout", ParamSpec::Str { default: "spread", options: &["spread", "harmonic"], refresh: false })
    };

    /// Band `b` of `bands`: its centre in volts, and what it is worth. `spread` sets the centres
    /// evenly from `low` to `high`. In `harmonic` the bands take the voices of `pitch` in turn, so
    /// each voice gets every `voices`th band as its next partial, worth that voice's `gate`.
    pub fn centre(b: usize, bands: usize, harmonic: bool, low: f32, high: f32, pitch: &Port, gate: &Port) -> (f32, f32) {
        if harmonic {
            let voices = (pitch.channels() as usize).max(1);
            let voice = b % voices;
            return (pitch.chan(voice)[0] + ((b / voices + 1) as f32).log2(), gate.chan(voice)[0]);
        }
        match bands > 1 {
            true => (low + (high - low) * b as f32 / (bands - 1) as f32, 1.0),
            false => (low, 1.0),
        }
    }
}


/// What the crossings into the audio plane share: the range a picture's numbers are named by,
/// and how a signal frame is played — one vocabulary, so two crossings cannot mean different
/// things by one word.
pub mod cross {
    /// The `mode` options, in the order [`ranged`] reads their index.
    pub const RANGES: &[&str] = &["direct", "bipolar", "unipolar"];

    /// The options of a `mode` that sets how the engine PLAYS the frames a node takes in: each
    /// looped until the next, or each value a sine at that many Hz. A waveform reads the params
    /// beside it: a bool `mix` plays the rows as one channel, `low..high` are the values that are
    /// full scale, `speed` is frame samples per audio sample, made between by a `resample` of
    /// [`RESAMPLE`], a bool `morph` glides from the frame before over the time between arrivals,
    /// and `smoothing` audio samples on each side of the loop point blend across it, a gaussian
    /// `sigma` of them wide.
    pub const PLAYBACK: &[&str] = &["waveform", "oscillator"];

    /// The options of a waveform's `resample`, in the order the engine reads their index.
    pub const RESAMPLE: &[&str] = &["linear", "nearest", "cubic"];

    /// `v` on the plane it is crossing into: itself, or its place in `lo..hi` as a full-scale
    /// bipolar or unipolar signal. `min`..`max` is a declaration, so what falls outside it is
    /// held at the end it left by.
    pub fn ranged(mode: u8, v: f32, lo: f32, hi: f32) -> f32 {
        if mode == 0 {
            return v;
        }
        // A range of no width has no place in it; the low end is the whole of it.
        let t = if hi > lo { ((v - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 0.0 };
        match mode {
            1 => t * 2.0 - 1.0,
            _ => t,
        }
    }
}

/// A rising-edge detector over a gate: `true` on the sample the gate goes HIGH.
#[derive(Default)]
pub struct Edge {
    high: bool,
}

impl Edge {
    pub fn rising(&mut self, v: f32) -> bool {
        let high = high(v);
        let rose = high && !self.high;
        self.high = high;
        rose
    }
}
