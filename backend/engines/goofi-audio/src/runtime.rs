//! What the audio thread owns, and one block of it. Nothing here allocates, locks or blocks:
//! every message is a pointer move, every port is a view into the arena the plan laid out.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use goofi_supervisor::sync::Mutex;
use std::time::{Duration, Instant};

use goofi_sdk::audio::{cross, AudioNode, Block, Port, PortMut, BLOCK, MAX_PORTS};
use goofi_core::node::{NodeManifest, ParamSpec, Strikes, Uid, HOLD};

use crate::plan::{Plan, Source, Stage, SILENCE};

/// Blocks of wall time one block's `process` is given. A node near ONE block is heavy, not broken:
/// a plugin measured at 1.3-2.0ms against a 1.33ms block crossed the line on 127 of 57330 blocks
/// and cost no underrun at all, so a budget with no margin faults on the scheduler's noise.
pub const BUDGET: u32 = 4;

/// Publish one complete frame, or drop it if the ring is full: the header and the samples land
/// in one reserved chunk, so no partial frame is ever visible.
fn publish(ring: &mut rtrb::Producer<f32>, header: &[f32], samples: &[f32]) {
    let Ok(mut chunk) = ring.write_chunk(header.len() + samples.len()) else { return };
    let (first, second) = chunk.as_mut_slices();
    let mut values = header.iter().chain(samples).copied();
    for slot in first.iter_mut().chain(second.iter_mut()) {
        *slot = values.next().unwrap_or(0.0);
    }
    chunk.commit_all();
}

pub struct Slot {
    pub uid: Uid,
    pub type_name: &'static str,
    /// Which occupant of the index this is — what a stage compiled for another one checks.
    pub serial: u64,
    pub node: Box<dyn AudioNode>,
    /// The scalar per param, `f64` bits, written by the node's control half.
    pub params: Arc<[AtomicU64]>,
    /// Per param, the ramp a functional binding is rendered by, in place of the scalar.
    pub ramps: Arc<[Ramps]>,
    /// One per Array input, in declaration order.
    pub inboxes: Vec<Frames>,
    /// The computed params' results, a chunk each: `param`, `channels`, `len`, then the samples.
    pub blocks: rtrb::Consumer<f32>,
    /// One per output: what the control half publishes to whoever subscribes.
    pub taps: Vec<rtrb::Producer<f32>>,
    /// One per output: every block, whole, for the recorder.
    pub recs: Vec<rtrb::Producer<f32>>,
    /// One per output: whether it is armed, as the last settle found it.
    pub armed: Arc<[AtomicBool]>,
    /// The failed `process` calls in a row: a panic, a value that is not a number, a block over
    /// its budget. Limited, the node runs once a `HOLD` of the audio clock and is silent between.
    pub strikes: Strikes,
    /// The block of the last `process`.
    pub ran: u64,
    /// What the watchdog takes one `process` to cost in place of the wall time it took, when stated.
    pub cost: Option<Duration>,
    /// What every `process` so far cost, read off the control thread for `session status`.
    pub spent: Arc<Spent>,
    /// What this block's run changed, for the audio thread to send once the level is done: the
    /// fault and whether it limits the node, or `None` for the run that ended one.
    pub news: Option<Option<(Fault, bool)>>,
    /// Whether the engine holds a fault of this node.
    pub told: bool,
}

impl Slot {
    /// Prepare the node, and each inbox's crossing, for `rate`.
    pub fn prepare(&mut self, rate: f64) {
        self.node.prepare(rate);
        self.inboxes.iter_mut().for_each(|inbox| inbox.rate = rate);
    }
}

/// A node's render cost, summed and maxed over its blocks: the audio thread adds, the status reads.
#[derive(Default)]
pub struct Spent {
    pub blocks: AtomicU64,
    pub nanos: AtomicU64,
    pub max_nanos: AtomicU64,
}

impl Spent {
    pub fn add(&self, took: Duration) {
        let ns = took.as_nanos() as u64;
        self.blocks.fetch_add(1, Ordering::Relaxed);
        self.nanos.fetch_add(ns, Ordering::Relaxed);
        self.max_nanos.fetch_max(ns, Ordering::Relaxed);
    }
}

/// How many block boundaries a ramp carries: 16 blocks is 21 ms at 48 kHz, past the control
/// half's tick, so a late tick holds the last point rather than tearing.
pub const POINTS: usize = 17;

/// One param's breakpoints: the value at the start of each of `POINTS` blocks from `first`. The
/// callback ramps linearly across a block between two and holds the last past them.
struct Points {
    first: AtomicU64,
    values: [AtomicU32; POINTS],
}

/// A param's ramp, double-buffered: the control half writes the back page and flips; the callback
/// reads the front, which the writer leaves alone until its next tick.
pub struct Ramps {
    active: AtomicBool,
    front: AtomicUsize,
    pages: [Points; 2],
}

impl Default for Ramps {
    fn default() -> Ramps {
        let page = || Points { first: AtomicU64::new(0), values: std::array::from_fn(|_| AtomicU32::new(0)) };
        Ramps { active: AtomicBool::new(false), front: AtomicUsize::new(0), pages: [page(), page()] }
    }
}

impl Ramps {
    /// The points from block `first` on, then the ramp is live.
    pub fn set(&self, first: u64, values: &[f32; POINTS]) {
        let back = 1 - self.front.load(Ordering::Acquire);
        let page = &self.pages[back];
        page.first.store(first, Ordering::Relaxed);
        for (cell, v) in page.values.iter().zip(values) {
            cell.store(v.to_bits(), Ordering::Relaxed);
        }
        self.front.store(back, Ordering::Release);
        self.active.store(true, Ordering::Release);
    }

    pub fn clear(&self) {
        self.active.store(false, Ordering::Release);
    }

    /// Block `n` into `region` from the points: false when no ramp is live, so the scalar fills.
    pub fn fill(&self, n: u64, region: &mut [f32]) -> bool {
        if !self.active.load(Ordering::Acquire) {
            return false;
        }
        let page = &self.pages[self.front.load(Ordering::Acquire)];
        let at = |i: usize| f32::from_bits(page.values[i.min(POINTS - 1)].load(Ordering::Relaxed));
        let i = n.saturating_sub(page.first.load(Ordering::Relaxed)) as usize;
        let (from, to) = if n < page.first.load(Ordering::Relaxed) || i + 1 >= POINTS { (at(i), at(i)) } else { (at(i), at(i + 1)) };
        for (k, x) in region.iter_mut().enumerate() {
            *x = from + (to - from) * k as f32 / BLOCK as f32;
        }
        true
    }
}

/// The audio thread's end of a device's or a file's feed: chunks of interleaved samples, each
/// headed by its channel count and length, read one sample per sample, the last one held.
pub struct Inbox {
    ring: rtrb::Consumer<f32>,
    chans: usize,
    left: usize,
    /// One held sample per channel; it grows when a wider chunk arrives, once per width.
    last: Vec<f32>,
    /// Whether a pile-up is latency to drop. A live source has no past to keep; a file does, and
    /// dropping there would skip through it.
    catch_up: bool,
}

/// Chunks a block may leave queued behind the one in hand. What a stalled clock let pile up is
/// dropped past this, so a period rendered late is latency dropped, never latency kept.
const QUEUED: usize = 2;

impl Inbox {
    pub fn new(ring: rtrb::Consumer<f32>, catch_up: bool) -> Inbox {
        Inbox { ring, chans: 0, left: 0, last: Vec::new(), catch_up }
    }

    /// Skip to the last `QUEUED` chunks when more than that wait behind the one in hand.
    fn catch_up(&mut self) {
        if keep_newest(&mut self.ring, self.left * self.chans, QUEUED) {
            self.left = 0;
        }
    }

    /// One block: per channel the next sample entered, or the last one held.
    pub fn fill(&mut self, out: &mut PortMut<'_>) {
        if self.catch_up {
            self.catch_up();
        }
        let channels = out.channels();
        for i in 0..BLOCK {
            if self.left == 0 {
                if let Ok(head) = self.ring.read_chunk(2) {
                    let mut head = head.into_iter();
                    self.chans = head.next().unwrap_or(0.0) as usize;
                    self.left = head.next().unwrap_or(0.0) as usize;
                    if self.chans > self.last.len() {
                        self.last.resize(self.chans, 0.0);
                    }
                }
            }
            if self.left > 0 {
                match self.ring.read_chunk(self.chans) {
                    Ok(sample) => {
                        for (c, v) in sample.into_iter().enumerate() {
                            self.last[c] = v;
                        }
                        self.left -= 1;
                    }
                    Err(_) => self.left = 0,
                }
            }
            for c in 0..channels as usize {
                out.chan_mut(c)[i] = match (self.chans, c) {
                    (1, _) => self.last[0],
                    (n, c) if c < n => self.last[c],
                    _ => 0.0,
                };
            }
        }
    }
}

/// A param's own region and its channel count: what a glide reads across blocks and plans.
fn param_region(src: &Source) -> Option<(usize, usize)> {
    match src {
        Source::Scalar { .. } | Source::Block { .. } => src.region().map(|(at, channels)| (at, channels as usize)),
        _ => None,
    }
}

/// A param region's next block toward `to`: from the sample the last block ended on, linearly to
/// `to` at this block's end, so a move is never a step at a block edge. A `step` kind lands on that
/// same last sample, so a gate rises where the pitch beside it has arrived.
fn glide(region: &mut [f32], to: f32, step: bool) {
    let from = region[BLOCK - 1];
    if from == to {
        region.fill(to);
    } else if step {
        region[..BLOCK - 1].fill(from);
        region[BLOCK - 1] = to;
    } else {
        for (k, x) in region.iter_mut().enumerate() {
            *x = from + (to - from) * (k + 1) as f32 / BLOCK as f32;
        }
    }
}

/// Every computed result that landed since the last block, each into its param's region: a block
/// is copied, a shorter result is glided to its last sample, a narrower one repeats its last
/// channel. A param with no result this block keeps the region as it was — the hold.
/// # Safety
/// As [`run_stage`]: the stage's block regions are its own.
unsafe fn take_blocks(ring: &mut rtrb::Consumer<f32>, stage: &Stage, arena: Arena) {
    while let Ok(head) = ring.read_chunk(3) {
        let (a, b) = head.as_slices();
        let at = |i: usize| if i < a.len() { a[i] } else { b[i - a.len()] };
        let (param, chans, len) = (at(0) as usize, at(1) as usize, at(2) as usize);
        head.commit_all();
        let Ok(body) = ring.read_chunk(chans * len) else { break };
        let region = stage.params.iter().find_map(|s| match s {
            Source::Block { at, channels, param: p, step } if *p == param => Some((*at, *channels as usize, *step)),
            _ => None,
        });
        if let (Some((at, channels, step)), true) = (region, chans * len > 0) {
            let (a, b) = body.as_slices();
            let sample = |i: usize| if i < a.len() { a[i] } else { b[i - a.len()] };
            let region = carve(arena, &[(at, channels * BLOCK)]).take(0);
            for c in 0..channels {
                let from = c.min(chans - 1) * len;
                let lane = &mut region[c * BLOCK..(c + 1) * BLOCK];
                if len >= BLOCK {
                    for (i, x) in lane.iter_mut().enumerate() {
                        *x = sample(from + i);
                    }
                } else {
                    glide(lane, sample(from + len - 1), step);
                }
            }
        }
        body.commit_all();
    }
}

/// Drop all but the newest `keep` (at most `QUEUED`) chunks queued `from` samples on; answers
/// whether any went.
fn keep_newest(ring: &mut rtrb::Consumer<f32>, from: usize, keep: usize) -> bool {
    let Ok(readable) = ring.read_chunk(ring.slots()) else { return false };
    let (a, b) = readable.as_slices();
    let at = |i: usize| if i < a.len() { a[i] } else { b[i - a.len()] };
    let len = a.len() + b.len();
    let (mut count, mut recent) = (0, [0; QUEUED]);
    let mut i = from;
    while i + 2 <= len {
        recent[count % keep] = i;
        count += 1;
        i += 2 + at(i) as usize * at(i + 1) as usize;
    }
    if count > keep {
        readable.commit(recent[count % keep]);
    }
    count > keep
}

/// Where a node's `mode` of [`cross::PLAYBACK`] and the params beside it sit in its params.
#[derive(Clone, Copy, Default)]
pub struct Playback {
    mode: Option<usize>,
    mix: Option<usize>,
    low: Option<usize>,
    high: Option<usize>,
    pitch: Option<usize>,
    speed: Option<usize>,
    resample: Option<usize>,
    morph: Option<usize>,
    smoothing: Option<usize>,
    sigma: Option<usize>,
}

/// How the samples between a frame's own are made: the nearest one, a line, or a Catmull-Rom
/// cubic through four, in the order of [`cross::RESAMPLE`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Resample {
    Linear,
    Nearest,
    Cubic,
}

/// How a frame enters the crossing: as pitches for sines, in Hz or in volts per octave, or as a
/// waveform with its rows mixed to one channel or not, `range` the values that are full scale,
/// read `step` frame samples per audio sample.
#[derive(Clone, Copy)]
pub enum Entry {
    Pitches { volts: bool },
    Waveform { mix: bool, range: Option<(f32, f32)>, step: f64, resample: Resample },
}

/// How the loop in hand plays: glided from the frame before it, and blended across its seam.
#[derive(Clone, Copy)]
struct Shape {
    morph: bool,
    smoothing: usize,
    sigma: f32,
}

impl Playback {
    pub fn of(manifest: &NodeManifest) -> Playback {
        let params = &manifest.params;
        let mode = params.iter().position(|d| matches!(d.spec, ParamSpec::Str { options, .. } if options == cross::PLAYBACK));
        let beside = |name: &str| mode.and_then(|m| params.iter().position(|d| d.group == params[m].group && d.name == name));
        Playback {
            mode,
            mix: beside("mix"),
            low: beside("low"),
            high: beside("high"),
            pitch: beside("pitch"),
            speed: beside("speed"),
            resample: beside("resample"),
            morph: beside("morph"),
            smoothing: beside("smoothing"),
            sigma: beside("sigma"),
        }
    }

    pub fn mode(&self) -> Option<usize> {
        self.mode
    }

    fn read(params: &[AtomicU64], at: Option<usize>, or: f64) -> f64 {
        at.map_or(or, |i| f64::from_bits(params[i].load(Ordering::Relaxed)))
    }

    pub fn oscillator(&self, params: &[AtomicU64]) -> bool {
        Self::read(params, self.mode, 0.0) >= 0.5
    }

    pub fn entry(&self, params: &[AtomicU64]) -> Entry {
        if self.oscillator(params) {
            return Entry::Pitches { volts: Self::read(params, self.pitch, 0.0) >= 0.5 };
        }
        let range = (Self::read(params, self.low, -1.0) as f32, Self::read(params, self.high, 1.0) as f32);
        let speed = Self::read(params, self.speed, 1.0);
        let resample = match Self::read(params, self.resample, 0.0).round() as i64 {
            1 => Resample::Nearest,
            2 => Resample::Cubic,
            _ => Resample::Linear,
        };
        Entry::Waveform {
            mix: Self::read(params, self.mix, 0.0) >= 0.5,
            range: Some(range),
            step: if speed.is_finite() && speed > 0.0 { speed } else { 1.0 },
            resample,
        }
    }

    fn shape(&self, params: &[AtomicU64]) -> Shape {
        Shape {
            morph: Self::read(params, self.morph, 0.0) >= 0.5,
            smoothing: Self::read(params, self.smoothing, 0.0).max(0.0) as usize,
            sigma: Self::read(params, self.sigma, 1.0).max(f64::MIN_POSITIVE) as f32,
        }
    }
}

/// One frame in hand: interleaved samples, `len` per channel, and where the loop reads next.
struct Voice {
    buf: Vec<f32>,
    chans: usize,
    len: usize,
    pos: usize,
}

impl Voice {
    /// Room for the largest chunk the ring holds, so a take never allocates.
    fn new(capacity: usize) -> Voice {
        Voice { buf: Vec::with_capacity(capacity), chans: 0, len: 0, pos: 0 }
    }

    /// Channel `c` at sample `i`; one channel serves every channel, a missing one is silence.
    fn at(&self, c: usize, i: usize) -> f32 {
        match (self.chans, c) {
            (0, _) => 0.0,
            (1, _) => self.buf[i],
            (n, c) if c < n => self.buf[i * n + c],
            _ => 0.0,
        }
    }

    fn advance(&mut self) {
        if self.len > 0 {
            self.pos = (self.pos + 1) % self.len;
        }
    }

    /// The next whole chunk off `ring` in place of this one; the control half commits each at once.
    fn take(&mut self, ring: &mut rtrb::Consumer<f32>) -> bool {
        let Ok(head) = ring.read_chunk(2) else { return false };
        let (a, b) = head.as_slices();
        let at = |i: usize| if i < a.len() { a[i] } else { b[i - a.len()] };
        let (chans, len) = (at(0) as usize, at(1) as usize);
        head.commit_all();
        let Ok(body) = ring.read_chunk(chans * len) else { return false };
        let (a, b) = body.as_slices();
        self.buf.clear();
        self.buf.extend_from_slice(a);
        self.buf.extend_from_slice(b);
        body.commit_all();
        (self.chans, self.len, self.pos) = (chans, len, 0);
        len > 0
    }
}

/// The audio thread's end of an Array input. Each frame is entered whole and played until the
/// next: looped as a waveform, or as one sine per value, summed on one channel.
pub struct Frames {
    ring: rtrb::Consumer<f32>,
    playback: Playback,
    pub rate: f64,
    now: Voice,
    next: Voice,
    /// What played when `now` arrived, which a morph glides away from; empty when none runs.
    prev: Voice,
    spare: Voice,
    /// Audio samples since `now` arrived, and between its arrival and the one before.
    since: usize,
    interval: usize,
    oscillating: bool,
    /// Per sine, one for every value a frame can hold: its phasor.
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Frames {
    /// Sized by the ring: the largest frame it can carry is what a voice or a bank of sines holds.
    pub fn new(ring: rtrb::Consumer<f32>, playback: Playback, rate: f64) -> Frames {
        let capacity = ring.buffer().capacity();
        Frames {
            ring,
            playback,
            rate,
            now: Voice::new(capacity),
            next: Voice::new(capacity),
            prev: Voice::new(capacity),
            spare: Voice::new(capacity),
            since: 0,
            interval: 0,
            oscillating: false,
            re: Vec::with_capacity(capacity),
            im: Vec::with_capacity(capacity),
        }
    }

    /// Take `fresh`'s ring, and its buffers where they hold more than these: what they hold moves
    /// into them within their capacity, so nothing allocates and the frame in hand plays on.
    pub fn refit(&mut self, fresh: &mut Frames) {
        std::mem::swap(&mut self.ring, &mut fresh.ring);
        let held = [&mut self.now.buf, &mut self.next.buf, &mut self.prev.buf, &mut self.spare.buf, &mut self.re, &mut self.im];
        let room = [&mut fresh.now.buf, &mut fresh.next.buf, &mut fresh.prev.buf, &mut fresh.spare.buf, &mut fresh.re, &mut fresh.im];
        for (held, room) in held.into_iter().zip(room).filter(|(h, r)| r.capacity() > h.capacity()) {
            room.clear();
            room.extend_from_slice(held);
            std::mem::swap(held, room);
        }
    }

    /// The ring's capacity, and the least a voice or a bank of sines holds.
    pub fn room(&self) -> (usize, usize) {
        let held = [&self.now.buf, &self.next.buf, &self.prev.buf, &self.spare.buf, &self.re, &self.im].map(|v| v.capacity());
        (self.ring.buffer().capacity(), held.into_iter().min().unwrap_or(0))
    }

    /// Empty the ring and forget the frame in hand — what the previous producer left.
    pub fn flush(&mut self) {
        if let Ok(chunk) = self.ring.read_chunk(self.ring.slots()) {
            chunk.commit_all();
        }
        self.forget();
    }

    fn forget(&mut self) {
        (self.now.len, self.now.chans, self.now.pos) = (0, 0, 0);
        (self.prev.len, self.interval) = (0, 0);
    }

    pub fn fill(&mut self, out: &mut PortMut<'_>, params: &[AtomicU64]) {
        let oscillator = self.playback.oscillator(params);
        if oscillator != self.oscillating {
            // What the other mode entered means nothing to this one.
            self.oscillating = oscillator;
            self.forget();
        }
        match oscillator {
            true => self.oscillate(out),
            false => self.loop_frames(out, self.playback.shape(params)),
        }
    }

    /// How far the morph has come from `prev` to `now`: the share of one arrival interval.
    fn progress(&self) -> f32 {
        match self.prev.len > 0 && self.interval > 0 {
            true => (self.since as f32 / self.interval as f32).min(1.0),
            false => 1.0,
        }
    }

    /// Channel `c` of the morph at sample `i` of `now`; `prev` is read at the same place in its loop.
    fn morphed(&self, c: usize, i: usize, a: f32) -> f32 {
        let v = self.now.at(c, i);
        match a < 1.0 {
            true => v * a + self.prev.at(c, i * self.prev.len / self.now.len) * (1.0 - a),
            false => v,
        }
    }

    /// A new frame takes over at the loop's end, so frames on time play back to back. With
    /// `morph` it takes over as it arrives and is glided into from what played, over the time
    /// between the last two arrivals. Then the loop's two ends meet across its seam.
    fn loop_frames(&mut self, out: &mut PortMut<'_>, shape: Shape) {
        keep_newest(&mut self.ring, 0, if shape.morph { 1 } else { QUEUED });
        if !shape.morph {
            self.prev.len = 0;
        }
        let channels = out.channels() as usize;
        for i in 0..BLOCK {
            if (self.now.pos == 0 || shape.morph) && self.next.take(&mut self.ring) {
                self.arrive(shape.morph);
            }
            let (len, at) = (self.now.len, self.now.pos);
            let a = self.progress();
            // The seam: at the loop point both ends are their mean, and the far end's share falls
            // off as a gaussian over `smoothing` samples on either side, `sigma` wide in those.
            let d = if len > 0 { at.min(len - 1 - at) } else { 0 };
            let n = shape.smoothing.min(len / 2);
            let x = d as f32 / (n as f32 * shape.sigma);
            let k = if d < n { 0.5 * (-0.5 * x * x).exp() } else { 0.0 };
            for c in 0..channels {
                out.chan_mut(c)[i] = match (len, k > 0.0) {
                    (0, _) => 0.0,
                    (_, false) => self.morphed(c, at, a),
                    (_, true) => self.morphed(c, at, a) * (1.0 - k) + self.morphed(c, len - 1 - at, a) * k,
                };
            }
            self.now.advance();
            self.since = self.since.saturating_add(1);
            if self.prev.len > 0 && a >= 1.0 {
                self.prev.len = 0;
            }
        }
    }

    /// `next` becomes the frame in hand. A morph keeps what was heard as it arrived, the glide in
    /// progress included, and carries the loop's place over as the same share of the new length.
    fn arrive(&mut self, morph: bool) {
        let glide = morph && self.now.len > 0 && self.next.chans == self.now.chans;
        if glide {
            let a = self.progress();
            let (chans, len) = (self.now.chans, self.now.len);
            self.spare.buf.clear();
            for i in 0..len {
                for c in 0..chans {
                    self.spare.buf.push(self.morphed(c, i, a));
                }
            }
            (self.spare.chans, self.spare.len) = (chans, len);
            std::mem::swap(&mut self.prev, &mut self.spare);
            self.next.pos = self.now.pos * self.next.len / len;
            self.interval = self.since;
        } else {
            (self.prev.len, self.interval) = (0, 0);
        }
        self.since = 0;
        std::mem::swap(&mut self.now, &mut self.next);
    }

    /// One sine per column of the newest frame, `[n]` pitches in Hz or `[2, n]` pitches over
    /// phases in radians, their mean on every channel. A sine runs on across frames, its phase an
    /// offset on top. Each is a phasor turned once a sample, so a frame of thousands costs a few
    /// multiplies per sine.
    fn oscillate(&mut self, out: &mut PortMut<'_>) {
        keep_newest(&mut self.ring, 0, 1);
        if self.next.take(&mut self.ring) {
            std::mem::swap(&mut self.now, &mut self.next);
        }
        let (width, n) = (self.now.chans, self.now.len);
        let row = |v: usize| (self.now.buf[v], if width == 2 { self.now.buf[n + v] } else { 0.0 });
        // Within the capacity reserved at birth, so nothing here allocates.
        let was = self.re.len().min(n);
        self.re.truncate(was);
        self.im.truncate(was);
        self.re.resize(n, 1.0);
        self.im.resize(n, 0.0);
        let turn = std::f64::consts::TAU / self.rate;
        let mut mix = [0.0f32; BLOCK];
        for v in 0..n {
            let (hz, phase) = row(v);
            let (s, c) = (turn * f64::from(hz)).sin_cos();
            let (s, c) = (s as f32, c as f32);
            let (ps, pc) = phase.sin_cos();
            let (mut x, mut y) = (self.re[v], self.im[v]);
            for m in &mut mix {
                *m += y * pc + x * ps;
                (x, y) = (x * c - y * s, x * s + y * c);
            }
            // Back onto the unit circle, which rounding walks it off.
            let norm = x.hypot(y).max(f32::MIN_POSITIVE);
            (self.re[v], self.im[v]) = (x / norm, y / norm);
        }
        let scale = if n > 0 { 1.0 / n as f32 } else { 0.0 };
        for c in 0..out.channels() as usize {
            for (y, m) in out.chan_mut(c).iter_mut().zip(&mix) {
                *y = m * scale;
            }
        }
    }
}

/// The header a recording ring's block wears: its width, its NUMBER in two exact halves, and the
/// tie its number is read against. A block that never reaches the ring takes its number with it,
/// which is what makes a lost one a gap the recorder counts rather than a silence.
pub const REC_HEADER: usize = 4;

/// One tie between the rendered block count and the patch clock, and what a block is worth after
/// it. Made only where the runtime lock is HELD, so no block can be rendered between the two reads.
#[derive(Clone, Copy)]
struct Tie {
    at: u64,
    time: f64,
    rate: f64,
}

/// Ties kept, so a block still in a ring when the device moved is read against the tie it was
/// rendered under. Eight is more device changes than a one-second ring can outlive.
const TIES: usize = 8;

/// The block count, and the ties that turn a number into an instant. The count is the CLOCK: no
/// clock is read on the audio thread, and none is read where a block is drained.
pub struct Anchor {
    /// Blocks rendered since the engine began.
    pub blocks: AtomicU64,
    /// What the audio thread stamps into every block; a new tie is a new epoch.
    epoch: AtomicU64,
    ties: Mutex<Vec<(u64, Tie)>>,
    time: Arc<goofi_supervisor::timing::Time>,
}

impl Anchor {
    pub fn new(time: Arc<goofi_supervisor::timing::Time>) -> Anchor {
        let tie = Tie { at: 0, time: time.now(), rate: crate::RATE };
        Anchor {
            blocks: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            ties: Mutex::new(vec![(0, tie)]),
            time,
        }
    }

    /// Tie the clock to the block that will be rendered NEXT. The caller holds the runtime lock, so
    /// no block is rendered between reading the count and reading the clock.
    pub fn tie(&self, time: f64, rate: f64) {
        let tie = Tie { at: self.blocks.load(Ordering::Relaxed), time, rate };
        let epoch = self.epoch.load(Ordering::Relaxed) + 1;
        let mut ties = self.ties.lock();
        ties.push((epoch, tie));
        if ties.len() > TIES {
            ties.remove(0);
        }
        drop(ties);
        self.epoch.store(epoch, Ordering::Release);
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    /// Patch seconds at engine block `n`, read against the tie `epoch` names — the one the block
    /// was rendered under, never whichever is newest. An epoch older than what is held falls to the
    /// oldest, which is a block that outlived eight device changes in a one-second ring.
    pub fn seconds(&self, n: u64, epoch: u64) -> f64 {
        let ties = self.ties.lock();
        let tie = ties.iter().find(|(e, _)| *e == epoch).or_else(|| ties.first()).map(|(_, t)| *t);
        let Some(tie) = tie else { return 0.0 };
        tie.time + (n as f64 - tie.at as f64) * BLOCK as f64 / tie.rate
    }

    /// How far this timeline stands ahead of patch time right now. The tie is taken ONCE, so the
    /// device's rate error walks the two apart; the manifest carries this so an analyst can
    /// correct it, rather than a re-tie that would put a seam in the exact block spacing.
    pub fn drift(&self) -> f64 {
        let n = self.blocks.load(Ordering::Relaxed);
        self.seconds(n, self.epoch()) - self.time.now()
    }
}

/// A block's number, split so both halves are exact in an `f32`: 48 bits, which is more blocks than
/// a machine renders in a lifetime.
const HALF: u64 = 1 << 24;

pub fn number_out(n: u64) -> (f32, f32) {
    ((n % HALF) as f32, (n / HALF) as f32)
}

pub fn number_in(lo: f32, hi: f32) -> u64 {
    hi as u64 * HALF + lo as u64
}

pub enum Msg {
    Insert { idx: usize, slot: Slot },
    Remove(usize),
    /// Wider rings for a slot, minted for the widths the next plan carries; the control half
    /// takes the other ends from the shared swap.
    Rings { idx: usize, serial: u64, rings: Rings },
    Plan { plan: Plan, arena: Vec<f32> },
    Grow(Vec<Option<Slot>>),
    /// The occupant's state, saved on this thread and answered as [`Retired::Saved`]: the
    /// control half never takes this thread's lock under a live clock, so the box it cannot
    /// reach is read where it lives.
    Save { idx: usize, serial: u64 },
}

/// What a node's `process` did wrong.
pub enum Fault {
    Panic(String),
    Overrun,
    NotANumber,
}

/// The audio thread's ends of a slot's rings, by inbox or output index.
#[derive(Default)]
pub struct Rings {
    pub inboxes: Vec<(usize, Frames)>,
    pub taps: Vec<(usize, rtrb::Producer<f32>)>,
    pub recs: Vec<(usize, rtrb::Producer<f32>)>,
}

/// What comes back to be dropped off the audio thread — and what a node's run did wrong.
pub enum Retired {
    Slot(Slot),
    Rings(Rings),
    Plan(Plan, Vec<f32>),
    Slab(Vec<Option<Slot>>),
    Faulted { uid: Uid, serial: u64, fault: Option<(Fault, bool)> },
    Saved { uid: Uid, type_name: &'static str, bytes: Vec<u8> },
}

pub struct Runtime {
    pub slab: Vec<Option<Slot>>,
    pub plan: Plan,
    pub arena: Vec<f32>,
    pub inbox: rtrb::Consumer<Msg>,
    pub outbox: rtrb::Producer<Retired>,
    /// Rendered output not yet handed to the device, interleaved at `channels()`.
    pub fifo: Vec<f32>,
    /// The device's width while a device is the clock; the summed output's own otherwise.
    device: Option<u16>,
    /// What a node's `process` is held to: `BUDGET` blocks of wall time at the rate.
    pub budget: Duration,
    /// The block count, and its one tie to the clock.
    pub anchor: Arc<Anchor>,
    /// The helpers a level's stages run on beside the audio thread.
    pub pool: crate::pool::Pool,
    /// Rung once something is on the outbox: what the control half parks on for an answer, so it
    /// waits on this thread's block and never holds its lock.
    pub returned: Arc<goofi_supervisor::timing::Event>,
}

impl Runtime {
    pub fn new(slab: usize, inbox: rtrb::Consumer<Msg>, outbox: rtrb::Producer<Retired>, anchor: Arc<Anchor>, pool_wait: Arc<Spent>) -> Runtime {
        Runtime {
            slab: (0..slab).map(|_| None).collect(),
            plan: Plan::default(),
            arena: vec![0.0; BLOCK],
            inbox,
            outbox,
            fifo: Vec::new(),
            device: None,
            budget: Duration::from_secs_f64(BLOCK as f64 / crate::RATE) * BUDGET,
            anchor,
            pool: crate::pool::Pool::new(pool_wait),
            returned: Arc::new(goofi_supervisor::timing::Event::new()),
        }
    }

    /// The width the FIFO is interleaved at.
    pub fn channels(&self) -> u16 {
        self.device.unwrap_or(self.plan.output.1)
    }

    pub fn set_device(&mut self, channels: Option<u16>) {
        self.device = channels;
        self.fifo.clear();
    }

    /// Fill one device buffer: whole blocks until enough is rendered, the surplus carried in
    /// place, so the FIFO keeps its allocation.
    pub fn render_into(&mut self, out: &mut [f32]) {
        while self.fifo.len() < out.len() {
            self.render_block();
        }
        self.pool.rest();
        out.copy_from_slice(&self.fifo[..out.len()]);
        self.fifo.drain(..out.len());
    }

    /// One message, and whether it put anything on the outbox.
    fn apply(&mut self, msg: Msg) -> bool {
        let retired = match msg {
            Msg::Insert { idx, slot } => self.slab[idx].replace(slot).map(Retired::Slot),
            Msg::Remove(idx) => self.slab[idx].take().map(Retired::Slot),
            Msg::Rings { idx, serial, mut rings } => {
                // Swapped in place, the old ends going back; rings for a slot that left go back whole.
                // An inbox takes the new ring and the room for it: the frame in hand and its morph play on.
                if let Some(slot) = self.slab[idx].as_mut().filter(|s| s.serial == serial) {
                    for (i, frames) in &mut rings.inboxes {
                        slot.inboxes[*i].refit(frames);
                    }
                    for (i, tap) in &mut rings.taps {
                        std::mem::swap(&mut slot.taps[*i], tap);
                    }
                    for (i, rec) in &mut rings.recs {
                        std::mem::swap(&mut slot.recs[*i], rec);
                    }
                }
                Some(Retired::Rings(rings))
            }
            Msg::Plan { plan, mut arena } => {
                // A param region the new plan keeps starts where the old one ended, and a fresh
                // one at its param's value: a swap or a birth is not a move the glide should read.
                for stage in &plan.stages {
                    let was = self.plan.stages.iter().find(|s| s.idx == stage.idx && s.serial == stage.serial);
                    let slot = self.slab[stage.idx].as_ref().filter(|s| s.serial == stage.serial);
                    for (i, new) in stage.params.iter().enumerate() {
                        let Some((to, tc)) = param_region(new) else { continue };
                        match was.and_then(|w| param_region(&w.params[i])) {
                            Some((from, fc)) => {
                                let n = tc.min(fc) * BLOCK;
                                arena[to..to + n].copy_from_slice(&self.arena[from..from + n]);
                            }
                            None => {
                                let v = slot.map_or(0.0, |s| f64::from_bits(s.params[i].load(Ordering::Relaxed)) as f32);
                                arena[to..to + tc * BLOCK].fill(v);
                            }
                        }
                    }
                }
                let old = std::mem::replace(&mut self.plan, plan);
                let old_arena = std::mem::replace(&mut self.arena, arena);
                // An inbox the new plan no longer reads is flushed, or what its last producer
                // left would play first when the input is wired again.
                for stage in &old.stages {
                    for src in &stage.ins {
                        let Source::Inbox { inbox, .. } = src else { continue };
                        if !self.plan.reads_inbox(stage.idx, *inbox) {
                            if let Some(slot) = self.slab[stage.idx].as_mut().filter(|s| s.serial == stage.serial) {
                                slot.inboxes[*inbox].flush();
                            }
                        }
                    }
                }
                Some(Retired::Plan(old, old_arena))
            }
            Msg::Grow(mut bigger) => {
                for (i, s) in self.slab.iter_mut().enumerate() {
                    bigger[i] = s.take();
                }
                Some(Retired::Slab(std::mem::replace(&mut self.slab, bigger)))
            }
            Msg::Save { idx, serial } => self.slab[idx]
                .as_ref()
                .filter(|s| s.serial == serial)
                .map(|s| Retired::Saved { uid: s.uid, type_name: s.type_name, bytes: s.node.save() }),
        };
        match retired {
            Some(r) => self.outbox.push(r).is_ok(),
            None => false,
        }
    }

    /// Take every message the control half sent; a pointer move each. What came back is
    /// announced once, after the last.
    pub fn apply_pending(&mut self) {
        let mut answered = false;
        while let Ok(msg) = self.inbox.pop() {
            answered |= self.apply(msg);
        }
        if answered {
            self.returned.ring(0);
        }
    }

    /// One block: drain the inbox, run the plan level by level, each level's stages at once on
    /// the pool, and append the output to the fifo.
    pub fn render_block(&mut self) {
        self.apply_pending();
        let n = self.anchor.blocks.load(Ordering::Relaxed);
        let epoch = self.anchor.epoch();
        let width = self.channels() as usize;
        let arena = Arena::of(&mut self.arena);
        let slab = self.slab.as_mut_ptr();
        let mut from = 0;
        for &to in &self.plan.levels {
            let level = Level { stages: &self.plan.stages[from..to], slab, arena, n, epoch, budget: self.budget };
            self.pool.run(&level, to - from);
            // Pushed here, by the one thread that owns the outbox. A full outbox loses the word,
            // and the node's next run says it again.
            for stage in &self.plan.stages[from..to] {
                let Some(slot) = self.slab[stage.idx].as_mut().filter(|s| s.serial == stage.serial) else { continue };
                if let Some(fault) = slot.news.take() {
                    let faulted = fault.is_some();
                    if self.outbox.push(Retired::Faulted { uid: slot.uid, serial: slot.serial, fault }).is_ok() {
                        slot.told = faulted;
                    }
                }
            }
            from = to;
        }
        let (at, channels) = self.plan.output;
        {
            // SAFETY: every level is done, so this thread alone touches the arena.
            let mut carved = unsafe { carve(arena, &[(at, channels as usize * BLOCK)]) };
            let dst = carved.take(0);
            dst.fill(0.0);
            for (input, gain, sel) in &self.plan.sinks {
                let (input, gain) = (carved.port(input), carved.port(gain));
                // No selection: every device channel is fed by the port's channel of the same
                // number, and `Port::chan` spreads a narrower port across all of them.
                // A selection ROUTES: the sink's own channel `c` lands on the device channel
                // named `c`th, and every device channel nobody named is left as it was — which
                // is what lets two AudioOuts hold different pairs of one card without either
                // clearing the other's. A name past the width the device opened at is dropped,
                // since a device may be narrower than the plan asked for.
                let named = sel.as_ref().map_or(channels as usize, Vec::len);
                for c in 0..named {
                    let dev = sel.as_ref().map_or(c, |sel| usize::from(sel[c]));
                    if dev >= channels as usize {
                        continue;
                    }
                    let (x, g) = (input.chan(c), gain.chan(c));
                    for i in 0..BLOCK {
                        dst[dev * BLOCK + i] += x[i] * g[i];
                    }
                }
            }
        }
        self.anchor.blocks.store(n + 1, Ordering::Relaxed);
        let out = Port::new(&self.arena[at..at + channels as usize * BLOCK], channels, true);
        for i in 0..BLOCK {
            for c in 0..width {
                self.fifo.push(out.chan(c)[i]);
            }
        }
    }
}

/// One level of the plan, as the pool runs it: item `i` is stage `i`.
struct Level<'a> {
    stages: &'a [Stage],
    slab: *mut Option<Slot>,
    arena: Arena,
    n: u64,
    epoch: u64,
    budget: Duration,
}

// SAFETY: items reach disjoint slots and disjoint arena regions; see `Level::run`.
unsafe impl Sync for Level<'_> {}

impl crate::pool::Work for Level<'_> {
    fn run(&self, item: usize) {
        let stage = &self.stages[item];
        // SAFETY: a plan holds one stage per slab index, so no two items reach one slot, and the
        // slab is not resized while a block renders.
        let Some(slot) = (unsafe { (*self.slab.add(stage.idx)).as_mut() }).filter(|s| s.serial == stage.serial) else { return };
        // SAFETY: a stage writes only regions the plan gave it alone, and reads only regions that
        // an earlier level wrote, so nothing it touches is written by another item of this level.
        unsafe { run_stage(stage, slot, self.arena, self.n, self.epoch, self.budget) }
    }
}

/// One stage for one block: its sources filled, its node run, its outputs judged and published.
/// A fault is left on the slot for the audio thread to send.
///
/// # Safety
/// No other thread may touch this stage's write regions, or write the regions it reads.
unsafe fn run_stage(stage: &Stage, slot: &mut Slot, arena: Arena, n: u64, epoch: u64, budget: Duration) {
    take_blocks(&mut slot.blocks, stage, arena);
    for src in stage.params.iter().chain(&stage.ins) {
        match src {
            Source::Scalar { at, param, step } => {
                let region = carve(arena, &[(*at, BLOCK)]).take(0);
                if slot.ramps[*param].fill(n, region) {
                    continue;
                }
                let v = f64::from_bits(slot.params[*param].load(Ordering::Relaxed)) as f32;
                if region[0] != v || region[BLOCK - 1] != v {
                    glide(region, v, *step);
                }
            }
            Source::Sum { at, channels, parts } => {
                let mut carved = carve(arena, &[(*at, *channels as usize * BLOCK)]);
                let dst = carved.take(0);
                dst.fill(0.0);
                for (part, pc) in parts {
                    let src = Port::new(carved.read(*part, *pc as usize * BLOCK), *pc, true);
                    for c in 0..*channels as usize {
                        let from = src.chan(c);
                        for i in 0..BLOCK {
                            dst[c * BLOCK + i] += from[i];
                        }
                    }
                }
            }
            Source::Inbox { at, channels, inbox } => {
                let region = carve(arena, &[(*at, *channels as usize * BLOCK)]).take(0);
                slot.inboxes[*inbox].fill(&mut PortMut::new(region, *channels), &slot.params);
            }
            Source::Silence | Source::Region { .. } | Source::Block { .. } => {}
        }
    }
    // The stage writes its outputs and its scalar strip; everything else it reads.
    let mut wants = [(0, 0); MAX_PORTS + 1];
    for (k, (at, channels)) in stage.outs.iter().enumerate() {
        wants[k] = (*at, *channels as usize * BLOCK);
    }
    wants[stage.outs.len()] = (stage.scalars_at, stage.params.len());
    let (ran, started) = {
        let mut carved = carve(arena, &wants[..stage.outs.len() + 1]);
        // Every param's one value for this block, settled after the sources above, so a
        // control rate param reaches the node without costing a port.
        let scalars = carved.take(stage.outs.len());
        for (i, src) in stage.params.iter().enumerate() {
            scalars[i] = carved.last(src);
        }
        let ins: [Port<'_>; MAX_PORTS] = std::array::from_fn(|i| match stage.ins.get(i) {
            Some(s) => carved.port(s),
            None => Port::new(&[], 0, false),
        });
        let params: [Port<'_>; MAX_PORTS] = std::array::from_fn(|i| match stage.params.get(i).filter(|_| i < stage.audio_params) {
            Some(s) => carved.port(s),
            None => Port::new(&[], 0, false),
        });
        let mut outs: [PortMut<'_>; MAX_PORTS] = std::array::from_fn(|i| match stage.outs.get(i) {
            Some((_, channels)) => PortMut::new(carved.take(i), *channels),
            None => PortMut::new(&mut [], 0),
        });
        let mut block = Block {
            ins: &ins[..stage.ins.len()],
            outs: &mut outs[..stage.outs.len()],
            params: &params[..stage.audio_params],
            scalars,
        };
        let started = Instant::now();
        // `budget` is `BUDGET` blocks long, so this counts a `HOLD` of the audio clock.
        let held = slot.strikes.limited() && budget.as_secs_f64() * (n.wrapping_sub(slot.ran) as f64) < (HOLD * BUDGET).as_secs_f64();
        (if held { None } else { Some(catch_unwind(AssertUnwindSafe(|| slot.node.process(&mut block)))) }, started)
    };
    // The outputs again, now the node is done with them: judged, silenced if need be, published.
    let mut outs = carve(arena, &wants[..stage.outs.len()]);
    let called = ran.is_some();
    if called {
        slot.spent.add(started.elapsed());
    }
    let fault = match ran {
        None => None,
        Some(Err(p)) => Some(Fault::Panic(goofi_core::node::panic_message(p))),
        Some(Ok(())) if (0..stage.outs.len()).any(|k| outs.peek(k).iter().any(|v| !v.is_finite())) => Some(Fault::NotANumber),
        Some(Ok(())) if slot.cost.unwrap_or_else(|| started.elapsed()) > budget => Some(Fault::Overrun),
        Some(Ok(())) => None,
    };
    // One block over its budget is heavy, not broken: it sounds, and is said once it limits.
    let broke = matches!(fault, Some(Fault::Panic(_) | Fault::NotANumber));
    if called {
        slot.ran = n;
        let limited = slot.strikes.note(fault.is_none());
        slot.news = match fault {
            Some(fault) if broke || limited => Some(Some((fault, limited))),
            Some(_) => None,
            None => slot.told.then_some(None),
        };
    }
    for (k, (_, channels)) in stage.outs.iter().enumerate() {
        let out = outs.take(k);
        if broke || slot.strikes.limited() {
            out.fill(0.0);
        }
        if let Some(tap) = slot.taps.get_mut(k) {
            publish(tap, &[*channels as f32], out);
        }
        // An output that is not armed has no recorder: its blocks are not copied for one.
        let armed = slot.armed.get(k).is_some_and(|armed| armed.load(Ordering::Relaxed));
        if let Some(rec) = slot.recs.get_mut(k).filter(|_| armed) {
            // A block that does not fit is simply not there: its NUMBER is the gap the
            // recorder counts, so nothing here has to remember that it was lost.
            let (lo, hi) = number_out(n);
            let head = [*channels as f32, lo, hi, epoch as f32];
            publish(rec, &head, out);
        }
    }
}

/// What a read lands on when the plan put it inside a written region, which it never does.
static QUIET: [f32; crate::plan::CEILING as usize * BLOCK] = [0.0; crate::plan::CEILING as usize * BLOCK];

/// The arena as the stages of a level share it: a stage writes only regions the plan gave it
/// alone, and reads only what an earlier level wrote, so one arena serves several threads at once.
#[derive(Clone, Copy)]
struct Arena {
    ptr: *mut f32,
    len: usize,
}

// SAFETY: the arena outlives every block, and the plan's layout keeps concurrent slices disjoint.
unsafe impl Send for Arena {}
unsafe impl Sync for Arena {}

impl Arena {
    fn of(arena: &mut [f32]) -> Arena {
        Arena { ptr: arena.as_mut_ptr(), len: arena.len() }
    }

    /// # Safety
    /// No thread writes `at..at + len` while the slice lives.
    unsafe fn read<'a>(self, at: usize, len: usize) -> &'a [f32] {
        if at + len > self.len {
            debug_assert!(false, "a read past the arena");
            return &QUIET[..len.min(QUIET.len())];
        }
        std::slice::from_raw_parts(self.ptr.add(at), len)
    }

    /// # Safety
    /// No other thread reads or writes `at..at + len` while the slice lives.
    unsafe fn write<'a>(self, at: usize, len: usize) -> &'a mut [f32] {
        assert!(at + len <= self.len, "a write past the arena");
        std::slice::from_raw_parts_mut(self.ptr.add(at), len)
    }
}

/// One pass over the arena: the regions it writes, each handed out once, and reads of any other.
struct Carved<'a> {
    arena: Arena,
    wants: [(usize, usize); MAX_PORTS + 1],
    count: usize,
    taken: [bool; MAX_PORTS + 1],
    _life: std::marker::PhantomData<&'a mut [f32]>,
}

/// Claim `wants` of `arena` for one pass.
///
/// # Safety
/// The caller holds `wants` alone, and no thread writes what the pass reads.
unsafe fn carve<'a>(arena: Arena, wants: &[(usize, usize)]) -> Carved<'a> {
    let mut held = [(0, 0); MAX_PORTS + 1];
    held[..wants.len()].copy_from_slice(wants);
    Carved { arena, wants: held, count: wants.len(), taken: [false; MAX_PORTS + 1], _life: std::marker::PhantomData }
}

impl<'a> Carved<'a> {
    /// The `i`th wanted region, once.
    fn take(&mut self, i: usize) -> &'a mut [f32] {
        assert!(!std::mem::replace(&mut self.taken[i], true), "a region is taken once");
        let (at, len) = self.wants[i];
        // SAFETY: `carve`'s caller holds it alone, and this hands it out once.
        unsafe { self.arena.write(at, len) }
    }

    /// The `i`th wanted region, read once its writer is done with it.
    fn peek(&self, i: usize) -> &[f32] {
        let (at, len) = self.wants[i];
        // SAFETY: held alone, and not taken: nothing writes it while this lives.
        unsafe { self.arena.read(at, len) }
    }

    /// `len` floats from `at`, which lie outside every wanted region.
    fn read(&self, at: usize, len: usize) -> &'a [f32] {
        debug_assert!(
            self.wants[..self.count].iter().all(|(w, l)| at + len <= *w || w + l <= at),
            "a read region lies inside a written one"
        );
        // SAFETY: `carve`'s caller promised no thread writes what this pass reads.
        unsafe { self.arena.read(at, len) }
    }

    fn port(&self, src: &Source) -> Port<'a> {
        match src.region() {
            Some((at, channels)) => Port::new(self.read(at, channels as usize * BLOCK), channels, true),
            None => Port::new(self.read(SILENCE, BLOCK), 1, false),
        }
    }

    /// This block's one value for a param, whatever it is sourced from: where its glide lands.
    fn last(&self, src: &Source) -> f32 {
        src.region().map_or(0.0, |(at, _)| self.read(at, BLOCK)[BLOCK - 1])
    }
}
