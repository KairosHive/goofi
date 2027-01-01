//! The audio engine's executor on a node's runtime: what an arrival becomes, what a tap publishes,
//! and the OS handles a node owns (a device, a MIDI port, a file), opened on this thread alone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use goofi_supervisor::sync::Mutex;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::FromSample;
use goofi_sdk::audio::BLOCK;
use goofi_runtime::{flag, text, Cx, Executor, Out, Ticked};
use goofi_core::{Data, Meta, Param};
use goofi_core::node::{NodeManifest, ParamKey};

use crate::nodes::midi_in::{Note, NO_PORT};
use crate::nodes::{audio_in, audio_out, audio_playback, midi_in};
use crate::runtime::{across, Entry, Resample, Voice, Voices, REC_HEADER};
use crate::{wav, Clock, DEFAULT_DEVICE, NO_DEVICE, RATE};

/// The longest a frame may play, in seconds: what bounds the memory it takes.
pub const LONGEST_FRAME: f64 = 10.0;
/// A device's or a file's feed holds a second at sixteen channels; a chunk that does not fit is dropped.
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
/// The computed results ring holds a few blocks of a few channels; a wider result is dropped.
pub const BLOCKS_RING: usize = (3 + 8 * BLOCK) * 4;
/// Notes a port may hold between two blocks.
pub const NOTE_RING: usize = 1024;
/// How much of a file one read takes, in frames of the file's own rate.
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

/// The control half's ends of grown rings, by output index.
#[derive(Default)]
pub struct Swap {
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
    /// How much of a block's period one `process` took, over the blocks since the last tick.
    share: Option<f64>,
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
    /// One per output: the ring the audio thread fills after every block while the slot is read.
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
            birth,
        }
    }

    /// The node's share of the block period: what a signal node's rate is to an audio node.
    fn block_share(&mut self, rate: f64) -> Option<f64> {
        let now = (self.birth.spent.blocks.load(Ordering::Relaxed), self.birth.spent.nanos.load(Ordering::Relaxed));
        let (blocks, nanos) = (now.0.wrapping_sub(self.reported.0), now.1.wrapping_sub(self.reported.1));
        if blocks > 0 && rate > 0.0 {
            self.reported = now;
            self.share = Some(nanos as f64 / blocks as f64 / (BLOCK as f64 / rate * 1e9));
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
    /// the ring is kept a second ahead. A name that will not open stands as an error until it moves.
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
            play.pos = 0.0;
            let name = named.trim();
            if !name.is_empty() {
                match wav::Reader::open(&source_path(name)) {
                    Ok(f) if f.frames == 0 => play.error = Some(format!("{} holds no samples", f.path.display())),
                    Ok(f) => {
                        moved = play.chans.swap(f.channels, Ordering::Relaxed) != f.channels;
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
                play.pos = 0.0;
            }
            // An eighth of a second ahead: enough over a tick, and what a skip waits out.
            let capacity = play.ring.buffer().capacity();
            let want = (rate as usize / 8).saturating_mul(file.channels as usize).min(capacity / 2);
            while dead.is_none() && capacity - play.ring.slots() < want {
                let (got, planar) = match file.read(READ_CHUNK) {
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
                        let quiet = vec![0.0; file.channels as usize * BLOCK];
                        feed(&mut play.ring, &mut play.pos, file.channels, BLOCK, &quiet, file.rate as f64 / rate);
                    }
                    break;
                }
                feed(&mut play.ring, &mut play.pos, file.channels, got, &planar, file.rate as f64 / rate);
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
        match frame.value() {
            goofi_core::Value::Array(a) => {
                let values = a.as_bytes().as_chunks::<4>().0;
                self.enter(inbox, a.shape(), |i| f32::from_le_bytes(values[i]))
            }
            // A texture crosses as the numbers its pixels are.
            goofi_core::Value::Texture(t) => t.pixels().is_ok_and(|p| {
                self.enter(inbox, &[p.height as usize, p.width as usize, p.format.channels()], p.numbers())
            }),
            _ => false,
        }
    }

    /// A computed result, `[t]` or `[c, t]`, to the audio thread as one chunk; a moved channel
    /// count asks for the re-plan that re-sizes its region. A result that holds no number is not sent.
    fn frame(&mut self, param: usize, frame: &Data) -> bool {
        let goofi_core::Value::Array(a) = frame.value() else { return false };
        if a.values().any(|v| !v.is_finite()) {
            return false;
        }
        let (chans, len) = match a.shape() {
            [t] => (1, *t),
            [c, t] => (*c, *t),
            _ => return false,
        };
        let width = (chans.min(crate::plan::CEILING as usize)) as u16;
        let moved = chans * len > 0 && self.birth.param_chans[param].swap(width, Ordering::Relaxed) != width;
        if let Ok(chunk) = self.birth.blocks.write_chunk_uninit(3 + chans * len) {
            chunk.fill_from_iter([param as f32, chans as f32, len as f32].into_iter().chain(a.values()));
        }
        moved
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
            let inbox = &mut self.birth.inboxes[inbox];
            (inbox.pos, inbox.waiting) = (0.0, None);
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
        self.birth.inboxes.iter_mut().for_each(Inbox::send);
        let rate = self.birth.audio.rate();
        ticked.frame_share = self.block_share(rate);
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
            if let Ok(frame) = Data::array_f32(vec![c, planar.len() / 4 / c], planar, Meta::new().with_sfreq(Some(rate))) {
                publish(i, Out::Wire(&frame));
            }
        }
        // After the drains, so what the old rings still held went out before they go.
        let swap = self.birth.audio.swaps.lock().remove(&cx.uid);
        if let Some(swap) = swap {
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

/// The control half's end of an Array input: each frame is resampled once, into the voice the
/// audio thread then plays it from.
pub struct Inbox {
    voices: Voices,
    /// The newest frame while the crossing is full, which it is when no block is rendered.
    waiting: Option<Box<Voice>>,
    /// The channel count the plan sizes the input's port by.
    chans: Arc<AtomicU16>,
    /// The fractional input position the next output sample reads, carried across frames.
    pos: f64,
}

impl Inbox {
    pub fn new(voices: Voices) -> Inbox {
        Inbox { voices, waiting: None, chans: Arc::new(AtomicU16::new(1)), pos: 0.0 }
    }

    pub fn chans(&self) -> Arc<AtomicU16> {
        self.chans.clone()
    }

    fn send(&mut self) {
        if let Some(Err(rtrb::PushError::Full(voice))) = self.waiting.take().map(|voice| self.voices.to.push(voice)) {
            self.waiting = Some(voice);
        }
    }
}

impl AudioHalf {
    /// One frame of `shape`, its values as `number` answers them, into the voice the audio thread
    /// plays next: at `step` frame samples per audio sample, or as the pitches it is. Answers
    /// whether the channel count moved, which the plan sizes the input's port by.
    fn enter(&mut self, inbox: usize, shape: &[usize], number: impl Fn(usize) -> f32) -> bool {
        let entry = self.playback.entry(&self.birth.params);
        self.refused = None;
        let inbox = &mut self.birth.inboxes[inbox];
        // The last that came back is filled again; the rest are freed here.
        let mut voice = std::iter::from_fn(|| inbox.voices.back.pop().ok()).last().unwrap_or_default();
        voice.buf.clear();
        voice.phasors.clear();
        voice.pos = 0;
        match entry {
            Entry::Pitches { volts } => {
                let (width, n) = match *shape {
                    [n] => (1, n),
                    [2, n] => (2, n),
                    _ => {
                        self.refused = Some(format!("an oscillator takes [n] pitches or [2, n] pitches and phases, not {shape:?}"));
                        return false;
                    }
                };
                // Row 0 is the pitch; row 1, where there is one, stays the phase.
                voice.buf.extend((0..width * n).map(number).enumerate().map(|(i, v)| match v.is_finite() {
                    true if volts && i < n => goofi_sdk::audio::hz_of(v),
                    true => v,
                    false => 0.0,
                }));
                voice.phasors.resize(n, (1.0, 0.0));
                (voice.chans, voice.len, inbox.pos) = (width, n, 0.0);
            }
            Entry::Waveform { mix, range, step, resample } => {
                let Some((rows, t, lane, stride)) = layout(shape).filter(|l| l.0 * l.1 > 0) else { return false };
                let most = crate::plan::CEILING;
                if !mix && rows > most as usize {
                    self.refused = Some(format!("a waveform plays at most {most} channels, not {shape:?}: mix them"));
                    return false;
                }
                if t as f64 / step / self.birth.audio.rate() > LONGEST_FRAME {
                    self.refused = Some(format!("a frame of {t} samples at speed {step} lasts too long to play: at most {LONGEST_FRAME} s"));
                    return false;
                }
                // Any number of rows mix into one channel.
                let mixed: Vec<f32> = match mix && rows > 1 {
                    true => (0..t).map(|i| (0..rows).map(|row| number(row * lane + i * stride)).sum::<f32>() / rows as f32).collect(),
                    false => Vec::new(),
                };
                let chans = if mixed.is_empty() { rows } else { 1 };
                if chans != inbox.chans.load(Ordering::Relaxed) as usize {
                    inbox.pos = 0.0;
                }
                let at = |ch: usize, i: usize| {
                    let v = if mixed.is_empty() { number(ch * lane + i * stride) } else { mixed[i] };
                    // A linear map, not a clamp: a pitch in volts past the range is still a pitch.
                    match range {
                        _ if !v.is_finite() => 0.0,
                        Some((lo, hi)) if hi > lo => (v - lo) / (hi - lo) * 2.0 - 1.0,
                        _ => v,
                    }
                };
                let n = resampled_len(t, inbox.pos, step);
                voice.buf.reserve(n * chans);
                voice.buf.extend(resampled(chans, t, inbox.pos, step, resample, &at));
                inbox.pos += n as f64 * step - t as f64;
                (voice.chans, voice.len) = (chans, n);
            }
        }
        let width = if matches!(entry, Entry::Pitches { .. }) { 1 } else { voice.chans as u16 };
        // A frame too short for one sample plays none.
        if voice.len > 0 {
            inbox.waiting = Some(voice);
            inbox.send();
        }
        inbox.chans.swap(width, Ordering::Relaxed) != width
    }
}

/// How many audio samples `len` samples give, read from `pos` on at `step` of them each.
fn resampled_len(len: usize, pos: f64, step: f64) -> usize {
    ((len as f64 - pos) / step).ceil().max(0.0) as usize
}

/// Those samples, the `chans` channels interleaved. `at` answers a channel's sample; one past an
/// end is that end's.
fn resampled<'a>(chans: usize, len: usize, pos: f64, step: f64, resample: Resample, at: &'a impl Fn(usize, usize) -> f32) -> impl Iterator<Item = f32> + 'a {
    let held = move |ch: usize, i: isize| at(ch, i.clamp(0, len as isize - 1) as usize);
    (0..resampled_len(len, pos, step)).flat_map(move |k| {
        let p = pos + k as f64 * step;
        let i = p.floor();
        let f = (p - i) as f32;
        let i = i as isize;
        (0..chans).map(move |ch| match resample {
            Resample::Nearest => held(ch, if f < 0.5 { i } else { i + 1 }),
            Resample::Linear => held(ch, i) + (held(ch, i + 1) - held(ch, i)) * f,
            Resample::Cubic => {
                let (p0, p1, p2, p3) = (held(ch, i - 1), held(ch, i), held(ch, i + 1), held(ch, i + 2));
                let (b, c2, d) = (p2 - p0, 2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3, 3.0 * (p1 - p2) + p3 - p0);
                p1 + 0.5 * f * (b + f * (c2 + f * d))
            }
        })
    })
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

/// Every block the audio thread pushed into a ring since the last read, up to one whose channel
/// count differs, as the bytes of one planar `[C, T]` frame.
fn drain_blocks(ring: &mut rtrb::Consumer<f32>) -> Option<(usize, Vec<u8>)> {
    let ready = ring.read_chunk(ring.slots()).ok().filter(|ready| !ready.is_empty())?;
    let (at, len) = (across(&ready), ready.len());
    let c = at(0) as usize;
    let block = 1 + c * BLOCK;
    let blocks = (0..len / block).take_while(|b| at(b * block) as usize == c).count();
    let mut planar = Vec::with_capacity(c * blocks * BLOCK * 4);
    for ch in 0..c {
        for from in (0..blocks).map(|b| b * block + 1 + ch * BLOCK) {
            planar.extend((from..from + BLOCK).flat_map(|i| at(i).to_le_bytes()));
        }
    }
    ready.commit(blocks * block);
    (c > 0).then_some((c, planar))
}

/// One block off a recording ring: its width, its own number, the tie it is read against, and the
/// bytes of its planar samples. `None` until a whole block is there.
fn take_block(ring: &mut rtrb::Consumer<f32>) -> Option<(usize, u64, u64, Vec<u8>)> {
    let ready = ring.read_chunk(ring.slots()).ok().filter(|ready| ready.len() > REC_HEADER)?;
    let at = across(&ready);
    let c = at(0) as usize;
    let len = REC_HEADER + c * BLOCK;
    let (number, epoch) = (crate::runtime::number_in(at(1), at(2)), at(3) as u64);
    let planar = (REC_HEADER..len).flat_map(|i| at(i).to_le_bytes()).collect();
    ready.commit(len);
    Some((c, number, epoch, planar))
}

/// Every whole block the audio thread left, as one frame each at the instant its own number gives;
/// an unarmed slot's blocks are dropped, so the ring never fills while nobody records.
fn record_out(ring: &mut rtrb::Consumer<f32>, cx: &Cx<'_>, out: usize, rate: f64, anchor: &crate::runtime::Anchor, publish: &mut dyn FnMut(usize, Out<'_>)) {
    let drift = anchor.drift();
    while let Some((c, n, epoch, planar)) = take_block(ring) {
        if !cx.recorded[out] {
            continue;
        }
        let mut meta = Meta::new().with_sfreq(Some(rate)).with_index(Some(n));
        meta.set_procstart(Some(anchor.seconds(n, epoch)));
        meta.set(goofi_core::META_DRIFT, goofi_core::MetaValue::Float(drift));
        if let Ok(frame) = Data::array_f32(vec![c, BLOCK], planar, meta) {
            publish(out, Out::Record(frame));
        }
    }
}

/// An `AudioPlayback`'s file: the reader, the DSP half's ring it is resampled into and where the
/// next output sample reads, and what the params last asked for.
struct Play {
    ring: rtrb::Producer<f32>,
    chans: Arc<AtomicU16>,
    pos: f64,
    file: Option<wav::Reader>,
    named: Option<String>,
    position: f64,
    ended: bool,
    error: Option<String>,
}

impl Play {
    fn new((ring, chans): (rtrb::Producer<f32>, Arc<AtomicU16>)) -> Play {
        Play { ring, chans, pos: 0.0, file: None, named: None, position: 0.0, ended: false, error: None }
    }
}

/// `frames` of a file's planar samples into its ring at the engine's rate, as one chunk headed by
/// its channel count and length; one that does not fit is dropped.
fn feed(ring: &mut rtrb::Producer<f32>, pos: &mut f64, channels: u16, frames: usize, planar: &[f32], step: f64) {
    let (chans, n) = (channels as usize, resampled_len(frames, *pos, step));
    if let Ok(chunk) = ring.write_chunk_uninit(2 + n * chans) {
        let samples = |ch: usize, i: usize| Some(planar[ch * frames + i]).filter(|v| v.is_finite()).unwrap_or(0.0);
        chunk.fill_from_iter([chans as f32, n as f32].into_iter().chain(resampled(chans, frames, *pos, step, Resample::Linear, &samples)));
    }
    *pos += n as f64 * step - frames as f64;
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
