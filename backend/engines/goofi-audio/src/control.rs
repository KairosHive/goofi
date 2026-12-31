//! The audio engine's executor on a node's runtime: what an arrival becomes, what a tap publishes,
//! and the OS handles a node owns (a device, a MIDI port, a file), opened on this thread alone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use goofi_supervisor::sync::Mutex;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::FromSample;
use goofi_sdk::audio::BLOCK;
use goofi_runtime::{flag, text, Cx, Executor, Out, Ticked};
use goofi_core::{Data, Meta, Param};
use goofi_core::node::{NodeManifest, ParamKey, HOLD};

use crate::nodes::midi_in::{Note, NO_PORT};
use crate::nodes::{audio_in, audio_out, audio_playback, midi_in};
use crate::runtime::{Entry, Resample, REC_HEADER};
use crate::{wav, Clock, DEFAULT_DEVICE, NO_DEVICE, RATE};

/// An inbox is born this many floats wide and follows the frames that arrive: four of the
/// newest, grown when one does not fit and shrunk when it is sixteen times too wide.
pub const INBOX_SEED: usize = 4096;
/// The longest a frame may play, in seconds: what bounds the ring minted for it.
pub const LONGEST_FRAME: f64 = 10.0;
/// A device's or a file's feed holds a second at sixteen channels: a device's chunk that does not
/// fit is dropped, and a file is read by what the ring lacks.
pub const DEVICE_RING: usize = RATE as usize * 16;
/// A tap holds a quarter second of blocks at `width`, what a reader takes between two ticks;
/// what does not fit is dropped, newest first.
pub fn tap_ring(width: u16) -> usize {
    (1 + width.max(1) as usize * BLOCK) * (RATE as usize / BLOCK / 4)
}
/// A recording ring holds one second of blocks at `width`: the control half drains it every tick,
/// and a second is what a parked recorder may cost before it counts a gap.
pub fn rec_ring(width: u16) -> usize {
    (REC_HEADER + width.max(1) as usize * BLOCK) * (RATE as usize / BLOCK)
}
/// The computed results ring holds a few blocks of a few channels; a result wider than all of it
/// is its binding's error.
pub const BLOCKS_RING: usize = (3 + 8 * BLOCK) * 4;
/// Notes a port may hold between two blocks.
pub const NOTE_RING: usize = 1024;
/// The most of a file one read takes, in frames of the file's own rate.
const READ_CHUNK: usize = 2048;

/// A ring's producer as an OS callback holds it: successive streams on one node share it, and a
/// callback that finds it taken drops that buffer rather than wait.
pub type Feed<T> = Arc<Mutex<rtrb::Producer<T>>>;

/// The control half's ends of a device's or a port's rings — none for a node that owns no OS
/// handle.
#[derive(Default)]
pub struct Ports {
    pub audio_in: Option<(Feed<f32>, Arc<AtomicU16>)>,
    pub midi_in: Option<Feed<Note>>,
    /// The ring an `AudioPlayback` fills from its file, and the width the file answered.
    pub play: Option<(rtrb::Producer<f32>, Arc<AtomicU16>)>,
}

/// What a control half opens on its own thread and never lets cross it: a stream is not `Send`
/// on every host. A device is opened at the clock's rate, so the name AND the rate gate a reopen.
#[derive(Default)]
struct Io {
    stream: Option<goofi_supervisor::scope::Leased<cpal::Stream>>,
    midi: Option<goofi_supervisor::scope::Leased<midir::MidiInputConnection<()>>>,
    /// The device name, the clock's rate, the channel selection and the frames per callback —
    /// every input the open depends on, so a move in any one of them reopens the stream.
    device: Option<(String, f64, String, u32)>,
    port: Option<String>,
    /// Raised by the input stream's error callback; the name is then tried once more.
    dead: Arc<AtomicBool>,
}

/// What every audio executor shares, beside the generic `goofi_runtime::Shared`: the clock's
/// rate, what drives it, and what a plugin's own editor wrote.
pub struct AudioShared {
    /// The clock's rate, `f64` bits: what a crossing resamples to and a tap is stamped with.
    pub rate: AtomicU64,
    /// `audio.buffer_size` as the last settle read it: the frames per callback every device stream
    /// asks for, the clock's output and each input alike; 0 is the host's own.
    pub buffer: AtomicU32,
    /// What drives the blocks: a live stream is opened only where the device does.
    pub clock: Clock,
    /// An `AudioOut` read the device list again: a clock device that failed its open is tried again.
    pub retry: AtomicBool,
    /// What a plugin reported of its own values — node, plugin param id, normalized value, and
    /// what moved it — for the worker to put into the document.
    pub edits: Mutex<Vec<(goofi_core::node::Uid, u32, f64, goofi_core::node::Origin)>>,
    /// The drain's door, so an edit made on the window thread is taken without waiting for a tick.
    pub waker: Arc<goofi_core::node::DrainWaker>,
    /// The block count and its one tie to the clock: what dates every recorded block.
    pub anchor: Arc<crate::runtime::Anchor>,
    /// The control halves' ends of rings the engine grew, by node, taken at the half's next tick.
    pub swaps: Mutex<HashMap<goofi_core::node::Uid, Swap>>,
    /// A plugin's state, readable OFF the runtime lock — VST3 lets a host read it beside
    /// `process` — so a save never holds the callback's lock for the plugin's serialization.
    pub savers: Mutex<HashMap<goofi_core::node::Uid, Saver>>,
    pub tracks: TrackPorts,
}

/// The timeline's note tracks as the MIDI ports a `MidiIn` may pick: the names there are, and
/// each port by its name.
#[derive(Clone, Default)]
pub struct TrackPorts(Arc<Mutex<Listed>>);

type Listed = (Vec<String>, HashMap<String, TrackPort>);

/// A track's port: the note rings of the nodes on it, each held as long as its node holds it, and
/// the notes that sound, which a node that joins takes as struck.
#[derive(Default)]
struct TrackPort {
    rings: Vec<std::sync::Weak<Mutex<rtrb::Producer<Note>>>>,
    held: Vec<Note>,
}

/// What a track's port is listed as, before the track's name.
const TRACK: &str = "timeline: ";

impl TrackPorts {
    /// The ports there are: one per note track, by the track's name.
    pub fn list(&self, names: Vec<String>) {
        self.0.lock().0 = names;
    }

    /// One note into every node on `port`, as a device's callback hands one over: it lands at the
    /// start of the next block. A velocity of 0 is the note's end.
    pub fn strike(&self, port: &str, pitch: u8, velocity: f64) {
        let note = Note { on: velocity > 0.0, note: pitch, velocity: (velocity * 127.0).round() as u8, pedal: false, wheel: None };
        let mut ports = self.0.lock();
        let port = ports.1.entry(port.to_string()).or_default();
        port.held.retain(|held| held.note != pitch);
        port.held.extend(note.on.then_some(note));
        port.rings.retain(|ring| ring.upgrade().map(|ring| ring.lock().push(note)).is_some());
    }
}

/// What answers a plugin node's opaque state from any thread.
pub type Saver = Arc<dyn Fn() -> Vec<u8> + Send + Sync>;

/// The control half's ends of grown rings, by inbox or output index.
#[derive(Default)]
pub struct Swap {
    pub inboxes: Vec<(usize, rtrb::Producer<f32>)>,
    pub taps: Vec<(usize, rtrb::Consumer<f32>)>,
    pub recs: Vec<(usize, rtrb::Consumer<f32>)>,
}

impl AudioShared {
    pub fn rate(&self) -> f64 {
        f64::from_bits(self.rate.load(Ordering::Relaxed))
    }

    pub fn buffer(&self) -> u32 {
        self.buffer.load(Ordering::Relaxed)
    }
}

/// The key of one declared param, off the `'static` manifest — never off `&self`, which a caller
/// mid-borrow of its own fields cannot take.
fn key_of(manifest: &NodeManifest, param: usize) -> ParamKey {
    ParamKey::new(manifest.params[param].group, manifest.params[param].name)
}

/// The audio plane's half of a control thread.
pub struct AudioHalf {
    /// What the engine handed it; `ports.play` is taken out into `play`.
    birth: Birth,
    /// Per param, the functional a bare binding holds, and the ramp it is rendered by.
    functionals: Vec<Option<Arc<[u8]>>>,
    /// Per param, what its ramp's points were read from.
    ramped: Vec<Option<Ramped>>,
    playback: crate::runtime::Playback,
    /// Why the last frame an oscillator was handed could not sound, shown on its `mode`.
    refused: Option<String>,
    /// The pulse params raised since the last run, by index.
    pulses: Vec<usize>,
    io: Io,
    /// An `AudioPlayback`'s file; every other node has none.
    play: Option<Play>,
    /// How much of the audio thread's tally of this node's `process` cost is reported.
    reported: (u64, u64),
    /// How much of a block's period one `process` took, over the blocks of the last `HOLD`.
    share: Option<f64>,
    /// When the next `HOLD` of blocks is read.
    window: goofi_supervisor::timing::Pace,
}

/// What the engine hands a birth for its half; the half itself is built on the control thread.
pub struct Birth {
    pub manifest: &'static NodeManifest,
    /// The node's scalar params, which say how its inboxes play what enters them.
    pub params: Arc<[AtomicU64]>,
    /// Per param, the ramp a functional is rendered by.
    pub ramps: Arc<[crate::runtime::Ramps]>,
    pub evaluator: goofi_runtime::SharedEvaluator,
    pub inboxes: Vec<Inbox>,
    /// The computed params' results to the audio thread, and per param the channel count the
    /// plan sizes its region by.
    pub blocks: rtrb::Producer<f32>,
    pub param_chans: Vec<Arc<AtomicU16>>,
    /// One per output: the ring the audio thread fills after every block.
    pub taps: Vec<rtrb::Consumer<f32>>,
    /// One per output: the blocks the audio thread left, each wearing its own number.
    pub recs: Vec<rtrb::Consumer<f32>>,
    pub ports: Ports,
    pub audio: Arc<AudioShared>,
    /// Raised once the node is on the audio thread: until then this half is a node in setup.
    pub born: Arc<std::sync::atomic::AtomicBool>,
    /// The audio thread's tally of this node's `process` cost.
    pub spent: Arc<crate::runtime::Spent>,
}

impl AudioHalf {
    /// The cells of each Array input: the channel count the plan sizes its port by, and the ring
    /// size the engine mints for it. Read before the half moves to its thread.
    pub fn cells(inboxes: &[Inbox]) -> (Vec<Arc<AtomicU16>>, Vec<Arc<AtomicUsize>>) {
        (inboxes.iter().map(|i| i.crossing.chans.clone()).collect(), inboxes.iter().map(|i| i.wanted.clone()).collect())
    }

    pub fn new(mut birth: Birth) -> AudioHalf {
        let params = birth.manifest.params.len();
        AudioHalf {
            functionals: vec![None; params],
            ramped: vec![None; params],
            playback: crate::runtime::Playback::of(birth.manifest),
            refused: None,
            pulses: Vec::new(),
            io: Io::default(),
            play: birth.ports.play.take().map(Play::new),
            reported: (0, 0),
            share: None,
            window: goofi_supervisor::timing::Pace::new(HOLD),
            birth,
        }
    }

    /// The node's share of the block period: what a signal node's rate is to an audio node. The
    /// mean over a `HOLD`, so one long block is not slowness, and zero for a node that did not run.
    fn block_share(&mut self, rate: f64) -> Option<f64> {
        if self.window.due() && rate > 0.0 {
            self.window.reset();
            let spent = (self.birth.spent.blocks.load(Ordering::Relaxed), self.birth.spent.nanos.load(Ordering::Relaxed));
            let (blocks, nanos) = (spent.0.wrapping_sub(self.reported.0), spent.1.wrapping_sub(self.reported.1));
            self.reported = spent;
            self.share = Some(if blocks > 0 { nanos as f64 / blocks as f64 / (BLOCK as f64 / rate * 1e9) } else { 0.0 });
        }
        self.share
    }

    /// The type's one refreshable list, off the graph lock: every host's devices behind the
    /// platform default, or the MIDI ports behind `none`.
    fn enumerate(&self) -> Option<Vec<String>> {
        let named = |kind: crate::host::Kind| {
            let mut names = vec![DEFAULT_DEVICE.to_string()];
            names.extend(crate::host::named(kind).into_iter().map(|(n, _)| n));
            names
        };
        match self.birth.manifest.type_name {
            // The browser device stands after the default: it is there on every machine.
            audio_out::TYPE => {
                let mut names = named(crate::host::Kind::Output);
                names.insert(1, crate::BROWSER_DEVICE.to_string());
                Some(names)
            }
            audio_in::TYPE => Some(named(crate::host::Kind::Input)),
            midi_in::TYPE => {
                let mut names = vec![NO_PORT.to_string()];
                if let Ok(input) = midir::MidiInput::new("goofi") {
                    names.extend(input.ports().iter().filter_map(|p| input.port_name(p).ok()));
                }
                names.extend(self.birth.audio.tracks.0.lock().0.iter().map(|track| format!("{TRACK}{track}")));
                Some(names)
            }
            _ => None,
        }
    }

    /// Open the device or port a param names when the name, the clock's rate or the stream moves;
    /// a name that failed stands as an error on that param until it moves.
    fn open_io(&mut self, consts: &[Param], errors: &mut Vec<(ParamKey, Option<String>)>) -> bool {
        let manifest = self.birth.manifest;
        let (rate, clock, buffer) = (self.birth.audio.rate(), self.birth.audio.clock, self.birth.audio.buffer());
        let (io, ports) = (&mut self.io, &self.birth.ports);
        let mut replan = false;
        if io.dead.swap(false, Ordering::Acquire) {
            io.stream = None;
            io.device = None;
        }
        if let Some((producer, chans)) = ports.audio_in.clone() {
            let wanted = (text(consts, audio_in::P::DEVICE), rate, text(consts, audio_in::P::CHANNELS), buffer);
            if io.device.as_ref() != Some(&wanted) {
                io.stream = None;
                // A selection that does not parse is the CHANNELS param's error, not the device's.
                let (stream, error, sel_error) = match crate::chanmap::parse(&wanted.2) {
                    Err(why) => (None, None, Some(why)),
                    Ok(sel) => match open_input(&wanted.0, wanted.1, wanted.3, sel.as_deref(), producer, io.dead.clone(), clock) {
                        Ok(Some((stream, c))) => {
                            chans.store(c, Ordering::Relaxed);
                            (Some(stream), None, None)
                        }
                        Ok(None) => (None, Some(NO_DEVICE.to_string()), None),
                        Err(e) => (None, Some(e), None),
                    },
                };
                replan = true;
                io.stream = stream.map(|s| {
                    goofi_supervisor::scope::leased(goofi_supervisor::scope::Kind::Device, format!("audio in {}", wanted.0), s)
                });
                io.device = Some(wanted);
                errors.push((key_of(manifest, audio_in::P::DEVICE), error));
                errors.push((key_of(manifest, audio_in::P::CHANNELS), sel_error));
            }
        }
        if let Some(producer) = ports.midi_in.clone() {
            let wanted = text(consts, midi_in::P::PORT);
            if io.port.as_deref() != Some(wanted.as_str()) {
                io.midi = None;
                let (ring, mut tracks) = (Arc::downgrade(&producer), self.birth.audio.tracks.0.lock());
                // The track the node leaves ends the notes that sound there.
                for port in tracks.1.values_mut().filter(|port| port.rings.iter().any(|r| r.ptr_eq(&ring))) {
                    port.rings.retain(|r| !r.ptr_eq(&ring));
                    for note in &port.held {
                        let _ = producer.lock().push(Note { on: false, ..*note });
                    }
                }
                let error = if wanted == NO_PORT {
                    None
                } else if let Some(track) = wanted.strip_prefix(TRACK) {
                    let port = tracks.1.entry(track.to_string()).or_default();
                    for note in &port.held {
                        let _ = producer.lock().push(*note);
                    }
                    port.rings.push(ring);
                    None
                } else {
                    drop(tracks);
                    match open_port(&wanted, producer) {
                        Ok(connection) => {
                            io.midi = Some(goofi_supervisor::scope::leased(
                                goofi_supervisor::scope::Kind::Device,
                                format!("midi in {wanted}"),
                                connection,
                            ));
                            None
                        }
                        Err(e) => Some(e),
                    }
                };
                io.port = Some(wanted);
                errors.push((key_of(manifest, midi_in::P::PORT), error));
            }
        }
        replan
    }

    /// The file, from settled state: a moved name opens, a moved `position` or a `reset` skips, and
    /// the ring is kept an eighth of a second ahead. A name that will not open stands as an error
    /// until it moves.
    fn playback(&mut self, cx: &Cx<'_>) -> (Option<String>, bool) {
        let rate = self.birth.audio.rate();
        let named = text(cx.consts, audio_playback::P::FILE);
        let position = f64::from_bits(cx.params[audio_playback::P::POSITION].load(Ordering::Relaxed));
        let reset = self.pulses.contains(&audio_playback::P::RESET);
        let looping = flag(cx.consts, audio_playback::P::LOOPING);
        let Some(play) = self.play.as_mut() else { return (None, false) };
        let mut moved = false;
        if play.named.as_deref() != Some(named.as_str()) {
            play.named = Some(named.clone());
            play.file = None;
            play.error = None;
            play.ended = false;
            play.position = position;
            play.crossing.pos = 0.0;
            let name = named.trim();
            if !name.is_empty() {
                match wav::Reader::open(&source_path(name)) {
                    Ok(f) if f.frames == 0 => play.error = Some(format!("{} holds no samples", f.path.display())),
                    Ok(f) => {
                        moved = play.crossing.chans.swap(f.channels, Ordering::Relaxed) != f.channels;
                        play.file = Some(f);
                    }
                    Err(e) => play.error = Some(e),
                }
            }
        }
        let mut dead = None;
        if let Some(file) = play.file.as_mut() {
            if reset || position != play.position {
                play.position = position;
                let at = if reset { 0 } else { (position * file.frames as f64) as u64 };
                dead = file.seek(at).err();
                play.ended = false;
                play.crossing.pos = 0.0;
            }
            // An eighth of a second ahead: enough over a tick, and what a skip waits out. A read is
            // what the ring lacks in the file's own frames, so a chunk fits at any rate of the file.
            let capacity = play.crossing.ring.buffer().capacity();
            let (channels, step) = (file.channels as usize, file.rate as f64 / rate);
            let want = (rate as usize / 8).saturating_mul(channels).min(capacity / 2);
            while dead.is_none() && capacity - play.crossing.ring.slots() < want {
                let lack = (want + play.crossing.ring.slots() - capacity).div_ceil(channels);
                let (got, planar) = match file.read(((lack as f64 * step).ceil() as usize).clamp(1, READ_CHUNK)) {
                    Ok(chunk) => chunk,
                    Err(e) => {
                        dead = Some(e);
                        break;
                    }
                };
                if got == 0 {
                    if looping {
                        dead = file.seek(0).err();
                        // A wrap is not an end: leaving this set costs the quiet chunk the NEXT
                        // end needs, and the DSP half then holds the file's last sample for good.
                        play.ended = false;
                        continue;
                    }
                    if !play.ended {
                        play.ended = true;
                        // One quiet chunk, or `fill` holds the last sample it had as an offset.
                        let quiet = vec![0.0; channels * BLOCK];
                        enter_planar(&mut play.crossing, channels, BLOCK, &quiet, step);
                    }
                    break;
                }
                if !enter_planar(&mut play.crossing, channels, got, &planar, step) {
                    dead = Some(format!("{}: {channels} channels at {} Hz do not fit the ring a file plays through", file.path.display(), file.rate));
                }
            }
        }
        if let Some(e) = dead {
            play.error = Some(e);
            play.file = None;
        }
        (play.error.clone(), moved)
    }
}

/// What a ramp's points depend on: the first block, the epoch, the code, and as bits the range
/// and the first and last instant.
type Ramped = (u64, u64, usize, [u64; 4]);

impl AudioHalf {
    /// Every functional read at the start of each of the `POINTS` blocks from the one the audio
    /// thread renders next, which the clock tie places in patch time; the ramps take the points.
    fn breakpoints(&mut self, cx: &Cx<'_>, anchor: &crate::runtime::Anchor) {
        if self.functionals.iter().all(Option::is_none) {
            return;
        }
        let Some(ev) = self.birth.evaluator.lock().clone() else { return };
        let (first, epoch) = (anchor.blocks.load(Ordering::Relaxed), anchor.epoch());
        for (param, code) in self.functionals.iter().enumerate() {
            let Some(code) = code else { continue };
            let range = match &cx.consts[param] {
                goofi_core::Param::Num { vmin, vmax, .. } => (*vmin, *vmax),
                _ => (0.0, 1.0),
            };
            // A functional is of `t` alone: the same code over the same instants gives the points
            // the ramp holds. No block moved and no clock was steered, so nothing is read again.
            let at = |i: usize| cx.time.position_at(anchor.seconds(first + i as u64, epoch));
            let key = (first, epoch, Arc::as_ptr(code) as *const u8 as usize, [range.0, range.1, at(0), at(crate::runtime::POINTS - 1)].map(f64::to_bits));
            if self.ramped[param] == Some(key) {
                continue;
            }
            let mut values = [0f32; crate::runtime::POINTS];
            let mut whole = true;
            for (i, v) in values.iter_mut().enumerate() {
                let t = at(i);
                match ev.run(code, &goofi_core::node::EvalCtx { locals: &[], t, range, state: None }) {
                    Ok(frame) => *v = goofi_core::control::number_of(&frame) as f32,
                    Err(_) => {
                        whole = false;
                        break;
                    }
                }
            }
            // A functional that cannot be read holds its ramp where it is; the binding's own error
            // is the runtime's to report.
            if whole {
                self.birth.ramps[param].set(first, &values);
                self.ramped[param] = Some(key);
            }
        }
    }
}

impl Executor for AudioHalf {
    /// Setup while the node is still being made on its own thread; ready once it processes.
    fn stage(&self) -> goofi_core::node::NodeStage {
        if self.birth.born.load(Ordering::Acquire) { goofi_core::node::NodeStage::Ready } else { goofi_core::node::NodeStage::Setup }
    }

    /// One frame into the crossing that resamples it by its `speed`, or that enters its values as
    /// they are for an oscillator to sound.
    fn arrive(&mut self, inbox: usize, _wire: usize, frame: &Data) -> bool {
        // A texture crosses as the numbers its pixels are.
        let Ok(frame) = &frame.pixels_as_array() else { return false };
        let rate = self.birth.audio.rate();
        let entry = self.playback.entry(&self.birth.params);
        self.refused = None;
        if let goofi_core::Value::Array(a) = frame.value() {
            match entry {
                Entry::Pitches { .. } if pitch_width(a.shape()).is_none() => {
                    self.refused = Some(format!("an oscillator takes [n] pitches or [2, n] pitches and phases, not {:?}", a.shape()));
                    return false;
                }
                Entry::Waveform { mix: false, .. } if layout(a.shape()).is_some_and(|l| l.0 > crate::plan::CEILING as usize) => {
                    let most = crate::plan::CEILING;
                    self.refused = Some(format!("a waveform plays at most {most} channels, not {:?}: mix them", a.shape()));
                    return false;
                }
                Entry::Waveform { step, .. } if lasts(a.shape(), step, rate) > LONGEST_FRAME => {
                    let t = layout(a.shape()).map_or(0, |l| l.1);
                    self.refused = Some(format!("a frame of {t} samples at speed {step} lasts too long to play: at most {LONGEST_FRAME} s"));
                    return false;
                }
                _ => {}
            }
        }
        self.birth.inboxes[inbox].enter(frame, entry)
    }

    /// A computed result, `[t]` or `[c, t]`, to the audio thread as one chunk of what a block reads
    /// of it: per channel its first `BLOCK` samples, or of a shorter one the last, which the block
    /// glides to. A moved channel count asks for the re-plan that re-sizes its region. A result
    /// that holds no number is not sent, and one the whole ring cannot hold is refused.
    fn frame(&mut self, param: usize, frame: &Data) -> Result<bool, String> {
        let goofi_core::Value::Array(a) = frame.value() else { return Ok(false) };
        let (chans, len) = match a.shape() {
            [t] => (1, *t),
            [c, t] => (*c, *t),
            _ => return Ok(false),
        };
        if chans * len == 0 || a.values().any(|v| !v.is_finite()) {
            return Ok(false);
        }
        let width = chans.min(crate::plan::CEILING as usize);
        let read = if len < BLOCK { len - 1..len } else { 0..BLOCK };
        let need = 3 + width * read.len();
        if need > self.birth.blocks.buffer().capacity() {
            return Err(format!("a result of {:?} is too wide: a param computed per sample takes at most {} channels", a.shape(), (BLOCKS_RING - 3) / BLOCK));
        }
        if let Ok(chunk) = self.birth.blocks.write_chunk_uninit(need) {
            let values = a.values().enumerate().filter(|(i, _)| i / len < width && read.contains(&(i % len))).map(|(_, v)| v);
            chunk.fill_from_iter([param as f32, width as f32, read.len() as f32].into_iter().chain(values));
        }
        Ok(self.birth.param_chans[param].swap(width as u16, Ordering::Relaxed) != width as u16)
    }

    /// A functional on a param is rendered by a ramp through the block boundaries ahead; without
    /// one the scalar fills as before.
    fn functional(&mut self, param: usize, code: Option<&Arc<[u8]>>) {
        if code.is_none() && self.functionals[param].is_some() {
            self.birth.ramps[param].clear();
        }
        self.ramped[param] = None;
        self.functionals[param] = code.cloned();
    }

    fn rewire(&mut self, inbox: usize, wires: &[(String, String)]) {
        if wires.is_empty() {
            self.birth.inboxes[inbox].crossing.pos = 0.0;
        }
    }

    fn pulse(&mut self, param: usize) -> Ticked {
        self.pulses.push(param);
        Ticked::default()
    }

    fn run(&mut self, cx: &Cx<'_>, publish: &mut dyn FnMut(usize, Out<'_>)) -> Ticked {
        let mut ticked = Ticked::default();
        ticked.replan |= self.open_io(cx.consts, &mut ticked.errors);
        if let Some(mode) = self.playback.mode() {
            ticked.errors.push((key_of(self.birth.manifest, mode), self.refused.clone()));
        }
        if self.play.is_some() {
            let (error, moved) = self.playback(cx);
            let key = key_of(self.birth.manifest, audio_playback::P::FILE);
            ticked.errors.push((key, error));
            ticked.replan |= moved;
        }
        self.pulses.clear();
        let rate = self.birth.audio.rate();
        ticked.frame_share = self.block_share(rate);
        ticked.slow = ticked.frame_share.is_some_and(|share| share > 1.0);
        let anchor = self.birth.audio.anchor.clone();
        self.breakpoints(cx, &anchor);
        for (i, ring) in self.birth.recs.iter_mut().enumerate() {
            record_out(ring, cx, i, rate, &anchor, publish);
        }
        for (i, tap) in self.birth.taps.iter_mut().enumerate() {
            let Some((c, planar)) = drain_blocks(tap) else { continue };
            if !cx.readers[i] {
                continue;
            }
            let t = planar.len() / c;
            let bytes: Vec<u8> = planar.iter().flat_map(|v| v.to_le_bytes()).collect();
            if let Ok(frame) = Data::array_f32(vec![c, t], bytes, Meta::new().with_sfreq(Some(rate))) {
                publish(i, Out::Wire(&frame));
            }
        }
        // After the drains, so what the old rings still held went out before they go.
        let swap = self.birth.audio.swaps.lock().remove(&cx.uid);
        if let Some(swap) = swap {
            let entry = self.playback.entry(&self.birth.params);
            for (i, ring) in swap.inboxes {
                self.birth.inboxes[i].crossing.ring = ring;
                // The frame the old ring could not take enters the one minted for it.
                if let Some(frame) = self.birth.inboxes[i].pending.take() {
                    ticked.replan |= self.birth.inboxes[i].enter(&frame, entry);
                }
            }
            for (i, ring) in swap.taps {
                self.birth.taps[i] = ring;
            }
            for (i, ring) in swap.recs {
                self.birth.recs[i] = ring;
            }
        }
        ticked
    }

    /// The list is read again, so a device that was not there may be: a name that failed its
    /// open, this node's input or the clock's output, is tried once more.
    fn refresh(&mut self, _: usize) -> Option<Vec<String>> {
        if self.io.stream.is_none() {
            self.io.device = None;
        }
        if self.birth.manifest.type_name == audio_out::TYPE {
            self.birth.audio.retry.store(true, Ordering::Release);
        }
        self.enumerate()
    }
}

/// A ring's entry: a frame resampled into one chunk headed by its channel count and length.
struct Crossing {
    ring: rtrb::Producer<f32>,
    chans: Arc<AtomicU16>,
    /// The fractional input position the next output sample reads, carried across frames.
    pos: f64,
}

/// What a frame did at a crossing: whether the channel count moved, the floats its chunk takes,
/// and whether the ring had room for them.
struct Entered {
    moved: bool,
    need: usize,
    wrote: bool,
}

/// An Array input's crossing, into a ring the engine mints to the size of the frames it takes.
pub struct Inbox {
    crossing: Crossing,
    /// The ring size the frames ask for, in floats; the engine mints a ring of it at the settle.
    wanted: Arc<AtomicUsize>,
    /// A frame the ring could not take, entered once the ring minted for it arrives.
    pending: Option<Data>,
}

impl Inbox {
    pub fn new(ring: rtrb::Producer<f32>) -> Inbox {
        let wanted = Arc::new(AtomicUsize::new(ring.buffer().capacity()));
        Inbox { crossing: Crossing { ring, chans: Arc::new(AtomicU16::new(1)), pos: 0.0 }, wanted, pending: None }
    }

    /// One frame through the crossing. Answers whether a settle is owed: the channel count moved,
    /// or the ring must be re-minted, for a chunk it cannot hold or one sixteen times smaller.
    fn enter(&mut self, frame: &Data, entry: Entry) -> bool {
        let Some(Entered { moved, need, .. }) = self.crossing.enter(frame, entry) else { return false };
        let capacity = self.crossing.ring.buffer().capacity();
        let resize = need > capacity || need.saturating_mul(16) < capacity;
        if resize {
            self.wanted.store(need.saturating_mul(4), Ordering::Relaxed);
        }
        // A frame the ring cannot hold is kept for the ring minted for it. So is one that moved the
        // channel count: the replan it asks for may mint a new ring, and a producer at rest — a
        // variable — sends no next frame to fill it.
        self.pending = (moved || need > capacity).then(|| frame.clone());
        moved || resize
    }
}

impl Crossing {
    /// Resample one frame at `step` frame samples per audio sample and enter it as one chunk headed
    /// by its channel count and length. `None` for a frame that is nothing the entry takes.
    fn enter(&mut self, frame: &Data, entry: Entry) -> Option<Entered> {
        let goofi_core::Value::Array(a) = frame.value() else { return None };
        let (mix, range, step, resample) = match entry {
            Entry::Waveform { mix, range, step, resample } => (mix, range, step, resample),
            Entry::Pitches { volts } => {
                let width = pitch_width(a.shape())?;
                let n = a.as_bytes().len() / 4;
                let moved = self.chans.swap(1, Ordering::Relaxed) != 1;
                let Ok(chunk) = self.ring.write_chunk_uninit(n + 2) else { return Some(Entered { moved, need: n + 2, wrote: false }) };
                let head = [width as f32, (n / width) as f32];
                // Row 0 is the pitch; row 1, where there is one, stays the phase.
                let values = a.values().enumerate().map(|(i, v)| match v.is_finite() {
                    true if volts && i < n / width => goofi_sdk::audio::hz_of(v),
                    true => v,
                    false => 0.0,
                });
                chunk.fill_from_iter(head.into_iter().chain(values));
                self.pos = 0.0;
                return Some(Entered { moved, need: n + 2, wrote: true });
            }
        };
        let (c, t, lane, stride) = layout(a.shape())?;
        if c == 0 || t == 0 {
            return None;
        }
        let mut x: Vec<f32> = a.values().collect();
        // Any number of rows mix into one channel; unmixed, a port carries at most the ceiling.
        let (c, lane, stride) = match mix && c > 1 {
            true => {
                x = (0..t).map(|i| (0..c).map(|ch| x[ch * lane + i * stride]).sum::<f32>() / c as f32).collect();
                (1, t, 1)
            }
            false if c > crate::plan::CEILING as usize => return None,
            false => (c, lane, stride),
        };
        let moved = self.chans.swap(c as u16, Ordering::Relaxed) != c as u16;
        if moved {
            self.pos = 0.0;
        }
        let pos = self.pos;
        let n = ((t as f64 - pos) / step).ceil().max(0.0) as usize;
        let need = n.checked_mul(c)?.checked_add(2)?;
        let wrote = self.ring.write_chunk_uninit(need).map(|chunk| {
            let at = |ch: usize, i: isize| {
                let v = x[ch * lane + (i.clamp(0, t as isize - 1) as usize) * stride];
                // A linear map, not a clamp: a pitch in volts past the range is still a pitch.
                match range {
                    _ if !v.is_finite() => 0.0,
                    Some((lo, hi)) if hi > lo => (v - lo) / (hi - lo) * 2.0 - 1.0,
                    _ => v,
                }
            };
            let samples = (0..n).flat_map(|k| {
                let p = pos + k as f64 * step;
                let i = p.floor();
                let f = (p - i) as f32;
                let i = i as isize;
                (0..c).map(move |ch| match resample {
                    Resample::Nearest => at(ch, if f < 0.5 { i } else { i + 1 }),
                    Resample::Linear => at(ch, i) + (at(ch, i + 1) - at(ch, i)) * f,
                    Resample::Cubic => {
                        let (p0, p1, p2, p3) = (at(ch, i - 1), at(ch, i), at(ch, i + 1), at(ch, i + 2));
                        let (b, c2, d) = (p2 - p0, 2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3, 3.0 * (p1 - p2) + p3 - p0);
                        p1 + 0.5 * f * (b + f * (c2 + f * d))
                    }
                })
            });
            chunk.fill_from_iter([c as f32, n as f32].into_iter().chain(samples));
            self.pos = pos + n as f64 * step - t as f64;
        }).is_ok();
        Some(Entered { moved, need, wrote })
    }
}

/// A waveform frame's channels, samples per channel, and where lane `ch` sample `i` sits
/// (`ch * lane + i * stride`): planar `[T]` or `[C, T]`, or `[H, W, C]` texels in scan order.
fn layout(shape: &[usize]) -> Option<(usize, usize, usize, usize)> {
    match *shape {
        [t] => Some((1, t, t, 1)),
        [c, t] => Some((c, t, t, 1)),
        [h, w, c] => Some((c, h * w, 1, c)),
        _ => None,
    }
}

/// How long a frame plays at `step` frame samples per audio sample, in seconds.
fn lasts(shape: &[usize], step: f64, rate: f64) -> f64 {
    layout(shape).map_or(0, |l| l.1) as f64 / step / rate
}

/// How many rows an oscillator's frame has: pitches, or pitches over phases.
fn pitch_width(shape: &[usize]) -> Option<usize> {
    match *shape {
        [_] => Some(1),
        [2, _] => Some(2),
        _ => None,
    }
}

/// Everything the audio thread pushed into a ring since the last read, as one planar `[C, T]`
/// frame, up to a block whose channel count differs.
fn drain_blocks(ring: &mut rtrb::Consumer<f32>) -> Option<(usize, Vec<f32>)> {
    let mut chans = 0;
    let mut planar: Vec<Vec<f32>> = Vec::new();
    while let Ok(head) = ring.read_chunk(1) {
        let c = head.as_slices().0.first().copied().unwrap_or(0.0) as usize;
        if c == 0 || (chans != 0 && c != chans) {
            if c == 0 {
                head.commit_all();
            }
            break;
        }
        head.commit_all();
        let Ok(block) = ring.read_chunk(c * BLOCK) else { break };
        if chans == 0 {
            chans = c;
            planar = vec![Vec::new(); c];
        }
        let (a, b) = block.as_slices();
        let samples: Vec<f32> = a.iter().chain(b).copied().collect();
        for (ch, lane) in planar.iter_mut().enumerate() {
            lane.extend_from_slice(&samples[ch * BLOCK..(ch + 1) * BLOCK]);
        }
        block.commit_all();
    }
    (chans != 0).then(|| (chans, planar.concat()))
}

/// One block off a recording ring: its width, its own number, the tie it is read against, and its
/// planar samples. `None` until a whole block is there.
fn take_block(ring: &mut rtrb::Consumer<f32>) -> Option<(usize, u64, u64, Vec<f32>)> {
    // `as_slices` rather than an iterator: iterating a chunk COMMITS what it yields, so a header
    // read that way is eaten — and a partial block would then leave the reader between two blocks.
    let head = {
        let peek = ring.read_chunk(REC_HEADER).ok()?;
        let (a, b) = peek.as_slices();
        let at = |i: usize| if i < a.len() { a[i] } else { b[i - a.len()] };
        [at(0), at(1), at(2), at(3)]
    };
    let c = head[0] as usize;
    if c == 0 || ring.slots() < REC_HEADER + c * BLOCK {
        return None;
    }
    let whole = ring.read_chunk(REC_HEADER + c * BLOCK).ok()?;
    let (a, b) = whole.as_slices();
    let planar: Vec<f32> = a.iter().chain(b).skip(REC_HEADER).copied().collect();
    whole.commit_all();
    Some((c, crate::runtime::number_in(head[1], head[2]), head[3] as u64, planar))
}

/// Every whole block the audio thread left, as one frame each at the instant its own number gives;
/// an unarmed slot's blocks are dropped, so the ring never fills while nobody records.
fn record_out(ring: &mut rtrb::Consumer<f32>, cx: &Cx<'_>, out: usize, rate: f64, anchor: &crate::runtime::Anchor, publish: &mut dyn FnMut(usize, Out<'_>)) {
    let drift = anchor.drift();
    while let Some((c, n, epoch, planar)) = take_block(ring) {
        if !cx.recorded[out] {
            continue;
        }
        let bytes: Vec<u8> = planar.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut meta = Meta::new().with_sfreq(Some(rate)).with_index(Some(n));
        meta.set_procstart(Some(anchor.seconds(n, epoch)));
        meta.set(goofi_core::META_DRIFT, goofi_core::MetaValue::Float(drift));
        if let Ok(frame) = Data::array_f32(vec![c, BLOCK], bytes, meta) {
            publish(out, Out::Record(goofi_core::record::Frame::Data(frame)));
        }
    }
}

/// An `AudioPlayback`'s file: the reader, the crossing that resamples it into the DSP half's
/// ring, and what the params last asked for.
struct Play {
    crossing: Crossing,
    file: Option<wav::Reader>,
    named: Option<String>,
    position: f64,
    ended: bool,
    error: Option<String>,
}

impl Play {
    fn new((ring, chans): (rtrb::Producer<f32>, Arc<AtomicU16>)) -> Play {
        Play { crossing: Crossing { ring, chans, pos: 0.0 }, file: None, named: None, position: 0.0, ended: false, error: None }
    }
}

/// One planar chunk of a file through the crossing every Array input enters by, at `step` of the
/// file's frames per one of the engine's. Answers whether the ring took it.
fn enter_planar(crossing: &mut Crossing, channels: usize, frames: usize, planar: &[f32], step: f64) -> bool {
    let bytes: Vec<u8> = planar.iter().flat_map(|v| v.to_le_bytes()).collect();
    let entry = Entry::Waveform { mix: false, range: None, step, resample: Resample::Linear };
    Data::array_f32(vec![channels, frames], bytes, Meta::new()).is_ok_and(|frame| crossing.enter(&frame, entry).is_some_and(|e| e.wrote))
}

/// Whether a name names a place of its own. `has_root` as well as `is_absolute`, because on
/// Windows `/x.wav` is rooted and NOT absolute — and `join` on a rooted path drops the folder.
fn rooted(p: &Path) -> bool {
    p.is_absolute() || p.has_root()
}

/// Where a name is looked for: the recordings folder for a bare one, an absolute path as it is,
/// and `.wav` joined on where it is not already there.
fn source_path(name: &str) -> PathBuf {
    let name = name.trim();
    let name = if name.to_ascii_lowercase().ends_with(".wav") { name.to_string() } else { format!("{name}.wav") };
    if rooted(Path::new(&name)) {
        PathBuf::from(name)
    } else {
        goofi_supervisor::layout::recordings().join(name)
    }
}

/// The device's input stream, opened AT the clock's rate and with the output's frames per
/// callback, its callback entering frames into the node's inbox. Only the device clock opens it;
/// an absent name is an error under any clock.
fn open_input(
    name: &str,
    rate: f64,
    buffer: u32,
    sel: Option<&[u16]>,
    producer: Feed<f32>,
    dead: Arc<AtomicBool>,
    clock: Clock,
) -> Result<Option<(cpal::Stream, u16)>, String> {
    let device = crate::host::device(crate::host::Kind::Input, name)?;
    if !crate::owns_devices(clock) {
        return Ok(None);
    }
    let supported = device.default_input_config().map_err(|e| format!("`{name}`: {e}"))?;
    let format = supported.sample_format();
    let mut config = supported.config();
    config.sample_rate = rate as u32;
    // A host left to itself may hold seconds of input, as it does of output.
    if buffer > 0 {
        config.buffer_size = cpal::BufferSize::Fixed(buffer);
    }
    // A selection opens the stream just wide enough to contain the highest channel it names, and
    // only the selection leaves the callback.
    let device_width = config.channels;
    config.channels = match sel {
        Some(sel) => crate::chanmap::needed_width(sel).min(device_width),
        None => device_width,
    };
    let opened = config.channels;
    // A selection naming a channel the device does not have is the selection's error, and it is
    // worth saying how wide the device actually is — the number is not written on the front panel.
    if let Some(sel) = sel {
        if let Some(past) = sel.iter().copied().find(|c| *c >= device_width) {
            return Err(format!("`{name}` has {device_width} input channels and the selection names channel {}", past + 1));
        }
    }
    let channels = sel.map_or(opened, |s| s.len() as u16);
    if let Ok(configs) = device.supported_input_configs() {
        let ranges: Vec<(u32, u32)> = configs.map(|c| (c.min_sample_rate(), c.max_sample_rate())).collect();
        if let Some(why) = rate_refusal(config.sample_rate, &ranges) {
            return Err(format!("`{name}`: {why}"));
        }
    }
    // The sample format the DRIVER speaks, converted in the callback: an exclusive host hands over
    // the device's own word.
    let refused = |f| format!("the driver's sample format {f} is one goofi does not read");
    let sel = sel.map(<[u16]>::to_vec);
    let open = |f| {
        crate::by_format!(f, input_stream, refused, &device, config, opened, sel.clone(), producer.clone(), dead.clone())
    };
    let stream = open(format).map_err(|e| format!("`{name}`: {e}"))?;
    stream.play().map_err(|e| format!("`{name}`: {e}"))?;
    Ok(Some((stream, channels)))
}

/// Why `wanted` Hz cannot be had from a device offering `ranges`, naming the rates it offers; an
/// empty `ranges` refuses nothing and leaves the open to fail on its own.
fn rate_refusal(wanted: u32, ranges: &[(u32, u32)]) -> Option<String> {
    if ranges.is_empty() || ranges.iter().any(|(lo, hi)| (*lo..=*hi).contains(&wanted)) {
        return None;
    }
    let mut offered: Vec<u32> = ranges.iter().flat_map(|(lo, hi)| [*lo, *hi]).collect();
    offered.sort_unstable();
    offered.dedup();
    let offered: Vec<String> = offered.iter().map(|r| r.to_string()).collect();
    Some(format!(
        "the clock runs at {wanted} Hz and this device offers only {} Hz. Set the device to \
         {wanted} Hz, or clock the graph from an output that runs at one of those.",
        offered.join(", ")
    ))
}

/// One device callback, entering interleaved frames into the node's inbox as `f32` whatever word
/// the driver hands over. The two numbers ahead of the samples are the crossing's own header.
fn input_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    opened: u16,
    sel: Option<Vec<u16>>,
    producer: Feed<f32>,
    dead: Arc<AtomicBool>,
) -> Result<cpal::Stream, String>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    // The width the node emits: the selection's length, or the whole stream. A new selection is a
    // new stream, as the callback holds this one by value.
    let emitted = sel.as_ref().map_or(opened, |s| s.len() as u16);
    let rate = config.sample_rate;
    let mut realtime = false;
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| {
                let frames = data.len() / opened as usize;
                crate::rt::claim(&mut realtime, frames, rate);
                let Some(mut inbox) = producer.try_lock() else { return };
                let len = frames * emitted as usize;
                if let Ok(chunk) = inbox.write_chunk_uninit(2 + len) {
                    let header = [f32::from(emitted), frames as f32].into_iter();
                    let _ = match &sel {
                        // No selection: the stream's own interleaving is already the answer.
                        None => chunk.fill_from_iter(header.chain(data.iter().map(|s| f32::from_sample_(*s)))),
                        // A selection gathers the named channels in order, per frame; open checked
                        // it against the opened width.
                        Some(sel) => chunk.fill_from_iter(header.chain((0..frames).flat_map(|f| {
                            sel.iter().map(move |c| f32::from_sample_(data[f * opened as usize + *c as usize]))
                        }))),
                    };
                }
            },
            move |e| {
                if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable) {
                    dead.store(true, Ordering::Release);
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/// A MIDI port, its callback handing every note to the node's ring.
fn open_port(name: &str, producer: Feed<Note>) -> Result<midir::MidiInputConnection<()>, String> {
    let mut input = midir::MidiInput::new("goofi").map_err(|e| format!("midi: {e}"))?;
    input.ignore(midir::Ignore::All);
    let port = input
        .ports()
        .into_iter()
        .find(|p| input.port_name(p).is_ok_and(|n| n == name))
        .ok_or_else(|| format!("no MIDI port `{name}`"))?;
    input
        .connect(
            &port,
            "goofi-in",
            move |_, bytes, _| {
                if let (Some(note), Some(mut notes)) = (Note::parse(bytes), producer.try_lock()) {
                    let _ = notes.push(note);
                }
            },
            (),
        )
        .map_err(|e| format!("`{name}`: {e}"))
}
