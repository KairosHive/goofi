//! A spawned child's request/response pair: a mailbox in shared memory each way, and a doorbell
//! between the two processes. Neither side polls: the child rings when it stands, and each side
//! rings once it has written.

use std::alloc::Layout;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use goofi_core::{Carrier, Memory, Place};

use crate::link::{self, Line};
use crate::shm::{segment_len, Segment, HEADER};
use crate::pool::Pool;
use crate::Hub;

/// What a child reads to find its parent: `<session>;<exchange>;<port>;<token>`.
pub const ENV: &str = "GOOFI_EXCHANGE";

/// The bell's three rings: the child's end stands, a request was written, a reply was written.
const READY: u8 = 0;
const ASKED: u8 = 1;
const ANSWERED: u8 = 2;

/// How long one wait on the bell lasts before the other side's liveness is looked at.
pub(crate) const SLICE: Duration = Duration::from_millis(100);

/// What a mailbox's first segment holds; a larger message moves it to a larger one.
const FIRST_CAPACITY: usize = 64 * 1024;

/// The name of one mailbox segment, `/g<session>_<exchange><side><generation>`: under the
/// session's prefix, which the session sweep removes a crash's leftovers by, and short, for
/// macOS's 31-character limit on them.
fn segment_name(session: &str, exchange: u64, side: char, generation: u64) -> String {
    crate::shm::name(session, &format!("{exchange}{side}{generation}"))
}

/// The header words of a mailbox segment: `[capacity][seq][len][moved]`, then the message. `seq`
/// is odd while a write is in progress; `moved` names the generation the mailbox went on to, or 0.
struct Head {
    capacity: *const AtomicU64,
    seq: *const AtomicU64,
    len: *const AtomicU64,
    moved: *const AtomicU64,
}

impl Head {
    fn of(segment: &Segment) -> Head {
        let base = segment.as_ptr() as *const AtomicU64;
        // SAFETY: the segment is page-aligned and at least HEADER bytes long.
        unsafe { Head { capacity: base, seq: base.add(1), len: base.add(2), moved: base.add(3) } }
    }
    fn capacity(&self) -> usize {
        // SAFETY: a word of a live mapping.
        unsafe { (*self.capacity).load(Ordering::Relaxed) as usize }
    }
}

/// One direction of an exchange: the newest message, seqlocked, in the segment of its current
/// generation. The writer grows it; the reader follows.
struct Mailbox {
    session: String,
    exchange: u64,
    side: char,
    generation: u64,
    current: Segment,
    /// What the reader took last, so a message is handed over once.
    taken: u64,
}

impl Mailbox {
    fn make(session: &str, exchange: u64, side: char, generation: u64, capacity: usize) -> Result<Mailbox, String> {
        let name = segment_name(session, exchange, side, generation);
        let current = Segment::create(&name, segment_len(capacity))?;
        // SAFETY: a fresh, zeroed mapping; the capacity is what `open` reads first.
        unsafe { (*Head::of(&current).capacity).store(capacity as u64, Ordering::Release) };
        Ok(Mailbox { session: session.to_string(), exchange, side, generation, current, taken: 0 })
    }

    fn open(session: &str, exchange: u64, side: char, generation: u64) -> Result<Mailbox, String> {
        let name = segment_name(session, exchange, side, generation);
        let current = Segment::open(&name, true)?;
        if current.len() < HEADER {
            return Err(format!("the segment {name} is too short"));
        }
        Ok(Mailbox { session: session.to_string(), exchange, side, generation, current, taken: 0 })
    }

    /// Write one message, `parts` end to end, and bump the sequence. A message the segment
    /// cannot hold goes into a larger one, and the old segment says where.
    fn write(&mut self, parts: &[&[u8]]) -> Result<(), String> {
        let len: usize = parts.iter().map(|p| p.len()).sum();
        let head = Head::of(&self.current);
        if len > head.capacity() {
            let bigger = len.next_power_of_two().max(head.capacity() * 2);
            let next = Mailbox::make(&self.session, self.exchange, self.side, self.generation + 1, bigger)?;
            // SAFETY: header words of a live mapping; the move is published after the sequence,
            // so a reader that saw the sequence move finds the forward.
            unsafe {
                (*head.moved).store(next.generation, Ordering::Release);
                (*head.seq).fetch_add(2, Ordering::AcqRel);
            }
            self.current = next.current;
            self.generation = next.generation;
            return self.write(parts);
        }
        // SAFETY: the header and the message area of a mapping sized by `capacity`; the odd
        // sequence tells a concurrent reader the bytes are in flight.
        unsafe {
            (*head.seq).fetch_add(1, Ordering::AcqRel);
            let mut at = self.current.as_ptr().add(HEADER);
            for part in parts {
                std::ptr::copy_nonoverlapping(part.as_ptr(), at, part.len());
                at = at.add(part.len());
            }
            (*head.len).store(len as u64, Ordering::Release);
            (*head.seq).fetch_add(1, Ordering::AcqRel);
        }
        Ok(())
    }

    /// The newest `[u32 seq][frame]` message not yet taken, its frame copied out once by `take`;
    /// `None` when nothing new is there.
    fn read<T>(&mut self, take: impl Fn(&[u8]) -> T) -> Result<Option<(u32, T)>, String> {
        loop {
            let head = Head::of(&self.current);
            // SAFETY: header words of a live mapping.
            let moved = unsafe { (*head.moved).load(Ordering::Acquire) };
            if moved != 0 {
                let next = Mailbox::open(&self.session, self.exchange, self.side, moved)?;
                self.current = next.current;
                self.generation = moved;
                // The new segment counts from zero; what was taken from the old one is no guide.
                self.taken = 0;
                continue;
            }
            // SAFETY: as above.
            let seq = unsafe { (*head.seq).load(Ordering::Acquire) };
            if seq == self.taken || seq == 0 {
                return Ok(None);
            }
            // A write is in flight: nothing is there to take yet, and its writer rings once it
            // is. Waiting here instead never ends on a writer that died inside its copy, and
            // keeps the caller from the look at its peer that would say so.
            if seq & 1 == 1 {
                return Ok(None);
            }
            // SAFETY: the message area, read under the sequence and checked against it after.
            let copied = unsafe {
                let len = (*head.len).load(Ordering::Acquire) as usize;
                if len > head.capacity() {
                    return Err("a mailbox message longer than its segment".into());
                }
                let message = std::slice::from_raw_parts(self.current.as_ptr().add(HEADER), len);
                message.split_first_chunk::<4>().map(|(seq, frame)| (u32::from_le_bytes(*seq), take(frame)))
            };
            // The copy must be complete before the sequence is checked again; an acquire load
            // alone orders only what follows it.
            std::sync::atomic::fence(Ordering::Acquire);
            // SAFETY: as above.
            let again = unsafe { (*head.seq).load(Ordering::Acquire) };
            if again != seq {
                continue;
            }
            self.taken = seq;
            return Ok(copied);
        }
    }
}

/// The parent's end: `[u32 seq][frame]` each way, the reply carrying the request's sequence. It
/// opens BEFORE the child starts, so the child's `READY` ring is never missed.
pub struct Exchange {
    request: Mailbox,
    reply: Mailbox,
    host: link::Host,
    line: Option<Line>,
    env: String,
    seq: u32,
    /// The session's pool and this exchange's number, which names its child's pool there.
    pool: Arc<Pool>,
    number: u64,
    /// The frames the child's last answer said it still reads where they lie, each held.
    kept: HashMap<Place, Arc<dyn Memory>>,
}

impl Drop for Exchange {
    fn drop(&mut self) {
        self.pool.forget(self.number);
    }
}

impl Exchange {
    /// Open a fresh pair under `hub`'s session; [`Exchange::env`] is what the child is told.
    pub fn open(hub: &Hub) -> Result<Exchange, String> {
        let exchange = hub.exchanges.fetch_add(1, Ordering::Relaxed);
        let request = Mailbox::make(hub.id(), exchange, 'q', 0, FIRST_CAPACITY)?;
        let reply = Mailbox::make(hub.id(), exchange, 'a', 0, FIRST_CAPACITY)?;
        let host = link::Host::open()?;
        let env = format!("{};{exchange};{};{}", hub.id(), host.port(), host.token());
        Ok(Exchange { request, reply, host, line: None, env, seq: 0, pool: hub.pool().clone(), number: exchange, kept: HashMap::new() })
    }

    /// The value of [`ENV`] the child reads.
    pub fn env(&self) -> &str {
        &self.env
    }

    /// One request to `child` and its answer. The wait ends only when the child answers, exits, or
    /// the thread's halt is raised: a slow child is not an error.
    pub fn ask(&mut self, child: &mut goofi_supervisor::child::Child, frame: &[&[u8]]) -> Result<Vec<u8>, String> {
        let seq = self.send(child, frame)?;
        self.answer(child, seq, None)
    }

    /// The answer to request `seq`. With `by`, the wait is a stop's and ends at that deadline;
    /// without it, at the thread's halt.
    pub fn answer(&mut self, child: &mut goofi_supervisor::child::Child, seq: u32, by: Option<Instant>) -> Result<Vec<u8>, String> {
        // What ends the wait is reported one read late: a child that answered and then exited is
        // found gone before its answer is read, and the answer goes through first.
        let mut ended: Option<Result<String, std::io::Error>> = None;
        loop {
            if let Some((_, mut frame)) = self.reply.read(<[u8]>::to_vec)?.filter(|(s, _)| *s == seq) {
                self.keep(&mut frame)?;
                return Ok(frame);
            }
            match ended {
                None => {}
                Some(Ok(why)) => return Err(why),
                // A peer that closed its doorbell is a child that died or is dying: its exit is
                // the cause to report, the closed socket only how it was noticed.
                Some(Err(e)) => return Err(child.ended_within(SLICE).map_or_else(|| format!("the doorbell: {e}"), |status| format!("the child exited: {status}"))),
            }
            ended = match check(child, by) {
                Err(why) => Some(Ok(why)),
                Ok(()) => self.line.as_mut().ok_or("the child's doorbell is not connected")?.wait_until(Some(Instant::now() + SLICE)).err().map(Err),
            };
        }
    }

    /// Take the end off an answer: the places of the frames the child still reads where they
    /// lie, and how many bytes they are. This process holds each until an answer names it no
    /// more. One the answer before did not name is there to open: the call's sender has it.
    fn keep(&mut self, answer: &mut Vec<u8>) -> Result<(), String> {
        let mut end = |len: usize| answer.len().checked_sub(len).map(|at| answer.split_off(at)).ok_or("an answer shorter than its end");
        let len = u32::from_le_bytes(end(4)?.try_into().expect("four bytes")) as usize;
        let mut kept = HashMap::new();
        for place in end(len)?.as_chunks::<24>().0 {
            let held = match self.kept.get(place) {
                Some(held) => held.clone(),
                None => self.pool.open(place, 0)?.0,
            };
            kept.insert(*place, held);
        }
        self.kept = kept;
        Ok(())
    }

    /// Write one request and ring; [`Self::answer`] waits for what comes back.
    pub fn send(&mut self, child: &mut goofi_supervisor::child::Child, frame: &[&[u8]]) -> Result<u32, String> {
        while self.line.is_none() {
            match self.host.accept_until(Instant::now() + SLICE)? {
                Some(mut line) => {
                    // Its READY may already be in flight; what matters is that the end stands.
                    let _ = line.wait_until(Some(Instant::now()));
                    self.line = Some(line);
                }
                None => check(child, None)?,
            }
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let seq_bytes = seq.to_le_bytes();
        let parts: Vec<&[u8]> = std::iter::once(&seq_bytes[..]).chain(frame.iter().copied()).collect();
        self.request.write(&parts)?;
        self.line.as_mut().expect("connected above").ring(ASKED).map_err(|e| format!("the doorbell: {e}"))?;
        Ok(seq)
    }
}

/// Whether the child is still there to answer, and the wait still runs: to `by` when given,
/// else until this thread's halt.
fn check(child: &mut goofi_supervisor::child::Child, by: Option<Instant>) -> Result<(), String> {
    if let Ok(Some(status)) = child.try_wait() {
        return Err(format!("the child exited: {status}"));
    }
    match by {
        Some(by) if Instant::now() >= by => Err("the child did not answer its stop".into()),
        None if crate::Halt::worn_stopped() => Err("the node is stopping".into()),
        _ => Ok(()),
    }
}

/// A request as a child takes it: its number, and its bytes in memory of the child's own.
pub type Asked = (u32, Arc<dyn Memory>);

/// A request's bytes, copied out of the mailbox into memory aligned so numpy reads its samples
/// where they lie.
struct Copied(NonNull<u8>, usize);

// SAFETY: memory of its own that nobody writes.
unsafe impl Send for Copied {}
unsafe impl Sync for Copied {}

impl Copied {
    fn layout(len: usize) -> Layout {
        Layout::from_size_align(len.max(1), 64).expect("a message's layout")
    }

    fn of(bytes: &[u8]) -> Copied {
        // SAFETY: a non-zero layout; the copy fills what is read.
        unsafe {
            let ptr = NonNull::new(std::alloc::alloc(Self::layout(bytes.len()))).unwrap_or_else(|| std::alloc::handle_alloc_error(Self::layout(bytes.len())));
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.as_ptr(), bytes.len());
            Copied(ptr, bytes.len())
        }
    }
}

impl Memory for Copied {
    fn bytes(&self) -> &[u8] {
        // SAFETY: the bytes `of` copied.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr(), self.1) }
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        // SAFETY: the layout `of` allocated with.
        unsafe { std::alloc::dealloc(self.0.as_ptr(), Self::layout(self.1)) };
    }
}

/// The child's end of an [`Exchange`]: the newest request not yet answered, and its answer.
pub struct Served {
    request: Mailbox,
    reply: Mailbox,
    line: Line,
    answered: Option<u32>,
    pool: Arc<Pool>,
}

impl Served {
    /// The child's frames in shared memory: how a long frame of a request is read, and one
    /// of an answer sent.
    pub fn pool(&self) -> &Arc<Pool> {
        &self.pool
    }

    /// The pair [`ENV`] names, connected and announced `READY`: from here on a request reaches it.
    pub fn open_from_env() -> Result<Served, String> {
        let value = std::env::var(ENV).map_err(|_| format!("{ENV} is not set: not started by goofi"))?;
        let parts: Vec<&str> = value.split(';').collect();
        let [session, exchange, port, token] = parts.as_slice() else {
            return Err(format!("{ENV} is not `session;exchange;port;token`"));
        };
        let exchange: u64 = exchange.parse().map_err(|_| format!("{ENV}: a bad exchange number"))?;
        let port: u16 = port.parse().map_err(|_| format!("{ENV}: a bad port"))?;
        let request = Mailbox::open(session, exchange, 'q', 0)?;
        let reply = Mailbox::open(session, exchange, 'a', 0)?;
        let mut line = link::connect(port, token)?;
        line.ring(READY).map_err(|e| format!("the doorbell: {e}"))?;
        Ok(Served { request, reply, line, answered: None, pool: Arc::new(Pool::of_child(session, exchange)) })
    }

    /// Wait for a request, then the newest one: latest wins, and the one already answered is
    /// not a request.
    pub fn wait(&mut self) -> Result<Asked, String> {
        loop {
            let read = self.request.read(|frame| Arc::new(Copied::of(frame)) as Arc<dyn Memory>)?;
            if let Some(request) = read.filter(|(seq, _)| self.answered != Some(*seq)) {
                self.pool.asked();
                return Ok(request);
            }
            // An idle child still lets go of what it holds for a frame that does not come.
            let trim = self.pool.trim();
            self.line.wait_until(trim).map_err(|e| format!("the doorbell: {e}"))?;
        }
    }

    pub fn answer(&mut self, seq: u32, reply: &[u8]) -> Result<(), String> {
        let seq_bytes = seq.to_le_bytes();
        // The answer ends with the frames this child still reads where they lie, those it
        // places among them. The session's process holds each on, and lets every other one go.
        let kept = self.pool.kept();
        let kept = kept.as_flattened();
        self.reply.write(&[&seq_bytes[..], reply, kept, &(kept.len() as u32).to_le_bytes()])?;
        self.answered = Some(seq);
        self.line.ring(ANSWERED).map_err(|e| format!("the doorbell: {e}"))
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.pool.close();
    }
}
