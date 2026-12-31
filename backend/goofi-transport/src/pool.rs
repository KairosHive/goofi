//! Frames in shared memory. A process writes its large frames into segments of its own [`Pool`]
//! and sends where they lie; the session's process holds what it reads, and a child borrows it
//! for one call. [`Pool::place`] is the one decision of how an array crosses.

use std::alloc::Layout;
use std::any::Any;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use goofi_core::{ArrayStore, Carrier, Memory, Place};
use goofi_supervisor::sync::Mutex;
use goofi_supervisor::timing::Deadline;

use crate::shm::{segment_len, Private, Segment, HEADER};

/// Samples at least this long cross a process boundary in a segment; shorter ones in the
/// message. Measured: below it the message's copies cost less than a segment's bookkeeping.
pub const SHARE_MIN: usize = 32 * 1024;

/// Samples at least this long a child reads through a view of its own, where a page is copied
/// when it is written; shorter ones it copies out. Measured: a view costs a mapping for each
/// frame, which is more than the copy below it.
#[cfg(not(target_os = "macos"))]
const VIEW_MIN: usize = 256 * 1024;
/// macOS maps a shared memory object shared and in no other way, so a child there copies out
/// a frame of every length.
#[cfg(target_os = "macos")]
const VIEW_MIN: usize = usize::MAX;

/// How long a segment nobody holds is kept for the next frame of its size. A frame of at most
/// half a segment takes a smaller one, so a segment that became too large goes the same way.
const IDLE: Duration = Duration::from_secs(2);

/// The pool of the session's own process; a child's is its exchange's number.
const SESSION: u64 = u64::MAX;

/// A pool segment: `[capacity][holders]`, then one frame's samples. `holders` counts who reads
/// it: the process that wrote it, until its frame went, and the session's process, from when it
/// read where the frame lies until its last reader let go.
fn holders(segment: &Segment) -> &AtomicU64 {
    // SAFETY: the second header word of a live, page-aligned mapping.
    unsafe { &*(segment.as_ptr() as *const AtomicU64).add(1) }
}

fn capacity(segment: &Segment) -> usize {
    segment.len() - HEADER
}

fn name(session: &str, pool: u64, serial: u64) -> String {
    let pool = if pool == SESSION { "m".to_string() } else { format!("{pool:x}p") };
    crate::shm::name(session, &format!("{pool}{serial:x}"))
}

fn place_of(pool: u64, serial: u64, at: usize) -> Place {
    let mut place = [0; 24];
    for (word, value) in place.as_chunks_mut::<8>().0.iter_mut().zip([pool, serial, at as u64]) {
        *word = value.to_le_bytes();
    }
    place
}

/// A segment with a frame in it, held: the samples lie after its header. The drop lets go.
pub struct Shared {
    segment: Arc<Segment>,
    pool: u64,
    serial: u64,
}

impl Memory for Shared {
    fn bytes(&self) -> &[u8] {
        // SAFETY: the area after the header of a live mapping, which nobody writes while it is held.
        unsafe { std::slice::from_raw_parts(self.segment.as_ptr().add(HEADER), capacity(&self.segment)) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        holders(&self.segment).fetch_sub(1, Ordering::AcqRel);
    }
}

/// A segment of this process's pool that nobody else holds yet: what a frame is written into.
pub struct Lease(Shared);

impl Lease {
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as `Shared::bytes`, and the one holder is this lease.
        unsafe { std::slice::from_raw_parts_mut(self.0.segment.as_ptr().add(HEADER), capacity(&self.0.segment)) }
    }

    /// The frame written: memory any process of the session can be sent the place of.
    pub fn share(self) -> Arc<dyn Memory> {
        Arc::new(self.0)
    }
}

/// What a child reads a request from, its own to write: a copy of the message's bytes or of a
/// frame's, or a private view of the segment a frame lies in, where a page is copied when it is
/// written. The segment may hold another frame after the call, so a view somebody still holds
/// then is made this process's own in full ([`Pool::settle`]).
pub struct Loan {
    ptr: NonNull<u8>,
    len: usize,
    /// The view the bytes are in, and the pool and serial of its segment; `None` for the heap's.
    view: Option<(Private, u64, u64)>,
    /// Whether the bytes may differ from the segment's: handed out to write, or kept past the call.
    written: AtomicBool,
}

// SAFETY: memory of this process alone; a node writes it only inside its own call.
unsafe impl Send for Loan {}
unsafe impl Sync for Loan {}

/// What a heap loan is aligned to, so numpy reads its samples where they lie.
const ALIGN: usize = 64;

impl Loan {
    /// `bytes`, copied into memory of its own.
    pub fn copy_of(bytes: &[u8]) -> Loan {
        let layout = Layout::from_size_align(bytes.len().max(1), ALIGN).expect("a message's layout");
        // SAFETY: a non-zero layout; the copy fills what is read.
        let ptr = unsafe {
            let ptr = NonNull::new(std::alloc::alloc(layout)).unwrap_or_else(|| std::alloc::handle_alloc_error(layout));
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.as_ptr(), bytes.len());
            ptr
        };
        Loan { ptr, len: bytes.len(), view: None, written: AtomicBool::new(true) }
    }

    /// The bytes to write through. From here on they are not what their segment holds.
    pub fn writable(&self) -> *mut u8 {
        self.written.store(true, Ordering::Release);
        self.ptr.as_ptr()
    }

    /// Copy every page of a view that is still the segment's.
    fn keep(&self) {
        if self.view.is_none() {
            return;
        }
        self.written.store(true, Ordering::Release);
        // SAFETY: each address is inside the private view. The exchange of a byte for itself
        // writes it, which copies its page, and loses no write of a thread of the node. An
        // atomic `or 0` would not do: the compiler makes a read of it.
        for at in (0..self.len).step_by(4096) {
            let byte = unsafe { std::sync::atomic::AtomicU8::from_ptr(self.ptr.as_ptr().add(at)) };
            let held = byte.load(Ordering::Relaxed);
            let _ = byte.compare_exchange(held, held, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
}

impl Memory for Loan {
    fn bytes(&self) -> &[u8] {
        // SAFETY: `len` bytes this loan owns or maps.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for Loan {
    fn drop(&mut self) {
        if self.view.is_none() {
            // SAFETY: the layout `copy_of` allocated with.
            unsafe { std::alloc::dealloc(self.ptr.as_ptr(), Layout::from_size_align(self.len.max(1), ALIGN).expect("a message's layout")) };
        }
    }
}

struct Entry {
    segment: Arc<Segment>,
    idle: Deadline,
}

/// The segments of one process: those it made, reused by size as their holders let go, and
/// those of other pools it has open.
pub struct Pool {
    session: String,
    id: u64,
    serial: AtomicU64,
    made: Mutex<HashMap<u64, Entry>>,
    opened: Mutex<HashMap<(u64, u64), Entry>>,
    /// The session's: the highest serial read of each child's pool, for [`Pool::forget`].
    read: Mutex<HashMap<u64, u64>>,
    /// A child's: the views of the call it is in, and what its last answer placed, which it
    /// holds until the session's process has read the answer.
    borrowed: Mutex<Vec<Arc<Loan>>>,
    placed: Mutex<Vec<Arc<dyn Memory>>>,
}

impl Pool {
    /// The session's own pool.
    pub fn of_session(session: &str) -> Pool {
        Pool::new(session, SESSION)
    }

    /// The pool of the child that `exchange` calls.
    pub fn of_child(session: &str, exchange: u64) -> Pool {
        Pool::new(session, exchange)
    }

    fn new(session: &str, id: u64) -> Pool {
        Pool {
            session: session.to_string(),
            id,
            serial: AtomicU64::new(0),
            made: Mutex::new(HashMap::new()),
            opened: Mutex::new(HashMap::new()),
            read: Mutex::new(HashMap::new()),
            borrowed: Mutex::new(Vec::new()),
            placed: Mutex::new(Vec::new()),
        }
    }

    /// Let go of every segment nobody holds that was not used for [`IDLE`]: one this pool made,
    /// and one of another pool it has open. When the next one is due, if any is kept for now.
    pub fn trim(&self) -> Option<std::time::Instant> {
        let mut due: Option<std::time::Instant> = None;
        let mut keep = |held: bool, idle: Deadline| {
            if !held {
                if idle.passed() {
                    return false;
                }
                due = Some(due.map_or(idle.instant(), |due| due.min(idle.instant())));
            }
            true
        };
        self.made.lock().retain(|_, entry| keep(holders(&entry.segment).load(Ordering::Acquire) > 0, entry.idle));
        self.opened.lock().retain(|_, entry| keep(Arc::strong_count(&entry.segment) > 1, entry.idle));
        due
    }

    /// A segment for a frame `len` bytes long: one of its size that nobody holds, or a new one.
    pub fn lease(&self, len: usize) -> Result<Lease, String> {
        self.trim();
        let class = len.max(SHARE_MIN).next_power_of_two();
        let mut made = self.made.lock();
        let free = made.iter_mut().find(|(_, entry)| capacity(&entry.segment) == class && holders(&entry.segment).load(Ordering::Acquire) == 0);
        let (serial, entry) = match free {
            Some((serial, entry)) => (*serial, entry),
            None => {
                let serial = self.serial.fetch_add(1, Ordering::Relaxed);
                let segment = Segment::create(&name(&self.session, self.id, serial), segment_len(class))?;
                // SAFETY: the first header word of a fresh mapping, which an opener reads its length from.
                unsafe { (*(segment.as_ptr() as *const AtomicU64)).store(class as u64, Ordering::Release) };
                (serial, made.entry(serial).or_insert(Entry { segment: Arc::new(segment), idle: Deadline::within(IDLE) }))
            }
        };
        entry.idle = Deadline::within(IDLE);
        holders(&entry.segment).store(1, Ordering::Release);
        Ok(Lease(Shared { segment: entry.segment.clone(), pool: self.id, serial }))
    }

    /// `bytes` in a segment of this pool.
    pub fn copy(&self, bytes: &[u8]) -> Result<Arc<dyn Memory>, String> {
        let mut lease = self.lease(bytes.len())?;
        lease.bytes_mut()[..bytes.len()].copy_from_slice(bytes);
        Ok(lease.share())
    }

    /// The segment `serial` of `pool`, mapped: this pool's own, or one opened and kept while it is read.
    fn segment(&self, pool: u64, serial: u64) -> Result<Arc<Segment>, String> {
        if pool == self.id {
            return self.made.lock().get(&serial).map(|entry| entry.segment.clone()).ok_or_else(|| "a frame in a segment its pool let go".to_string());
        }
        self.trim();
        let mut opened = self.opened.lock();
        let entry = match opened.entry((pool, serial)) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Entry { segment: Arc::new(Segment::open(&name(&self.session, pool, serial))?), idle: Deadline::within(IDLE) })
            }
        };
        entry.idle = Deadline::within(IDLE);
        Ok(entry.segment.clone())
    }

    /// The child of `exchange` is gone, and unlinks nothing more. A segment of its pool that the
    /// session still reads is unlinked when its last reader lets go, and every other one now: up
    /// to the highest serial read, and on while there is one, for what the child made and never sent.
    pub(crate) fn forget(&self, exchange: u64) {
        let read = self.read.lock().remove(&exchange).unwrap_or(0);
        let opened = self.opened.lock();
        for serial in 0.. {
            let found = match opened.get(&(exchange, serial)) {
                Some(entry) => {
                    entry.segment.own(true);
                    true
                }
                None => Segment::unlink(&name(&self.session, exchange, serial)),
            };
            if serial >= read && !found {
                break;
            }
        }
    }

    /// This pool's process ends: unlink the segments it made. One of a child's that the
    /// session's process still reads keeps its name for the next child that is sent the frame,
    /// and is the session's to unlink ([`Pool::forget`]): at the latest here, with its own.
    pub fn close(&self) {
        self.placed.lock().clear();
        for (serial, entry) in self.made.lock().drain() {
            let read = self.id != SESSION && holders(&entry.segment).load(Ordering::Acquire) > 0;
            entry.segment.own(!read);
            if !read {
                Segment::unlink(&name(&self.session, self.id, serial));
            }
        }
        if self.id == SESSION {
            for ((pool, serial), entry) in self.opened.lock().drain() {
                entry.segment.own(false);
                Segment::unlink(&name(&self.session, pool, serial));
            }
        }
    }

    /// Where `memory` lies for another process, when it lies in a segment that process can read
    /// as it is now.
    fn located(&self, memory: &Arc<dyn Memory>, at: usize) -> Option<Place> {
        let any: &dyn Any = &**memory;
        if let Some(shared) = any.downcast_ref::<Shared>() {
            return Some(place_of(shared.pool, shared.serial, at));
        }
        let loan = any.downcast_ref::<Loan>()?;
        let (_, pool, serial) = loan.view.as_ref()?;
        // What a child borrowed and did not write, the session's process still holds.
        (!loan.written.load(Ordering::Acquire)).then(|| place_of(*pool, *serial, at - HEADER))
    }

    /// A child's request has come: the session's process has read the last answer, and holds
    /// what it placed.
    pub(crate) fn asked(&self) {
        self.placed.lock().clear();
    }

    /// A child's answer is written: a view of the call that somebody still holds becomes this
    /// process's own, and the others go.
    pub(crate) fn settle(&self) {
        for loan in self.borrowed.lock().drain(..) {
            if Arc::strong_count(&loan) > 1 {
                loan.keep();
            }
        }
    }
}

impl Carrier for Pool {
    /// How an array crosses to another process. Short: its samples, in the message. Long, and in
    /// a segment: where it lies. Long, and on the heap: where its copy in a segment lies, made
    /// once for every process it is sent to. In one process an array does not cross at all: its
    /// readers share the `Arc`.
    fn place(&self, store: &ArrayStore) -> Option<Place> {
        let (memory, at) = store.memory();
        if at.len() < SHARE_MIN {
            return None;
        }
        let (memory, place) = match self.located(memory, at.start) {
            Some(place) => (memory.clone(), place),
            // A loan may be written again: its copy is of what it holds now.
            None if (&**memory as &dyn Any).is::<Loan>() => {
                let copy = self.copy(store.as_bytes()).ok()?;
                let place = self.located(&copy, 0)?;
                (copy, place)
            }
            None => {
                let twin = store.twin(|| self.copy(store.as_bytes()).ok())?;
                (twin.clone(), self.located(twin, 0)?)
            }
        };
        if self.id != SESSION {
            self.placed.lock().push(memory);
        }
        Some(place)
    }

    /// The session's process holds the segment, so the frame lives as long as its readers. A
    /// child holds nothing the segment's owner waits for: it copies a short frame out, and reads
    /// a long one through a view it takes for the call.
    fn open(&self, place: &Place, len: usize) -> Result<(Arc<dyn Memory>, usize), String> {
        let word = |i: usize| u64::from_le_bytes(place[i * 8..][..8].try_into().expect("eight bytes"));
        let (pool, serial, at) = (word(0), word(1), word(2) as usize);
        let segment = self.segment(pool, serial)?;
        if at.checked_add(len).is_none_or(|end| end > capacity(&segment)) {
            return Err("a frame longer than the segment it names".into());
        }
        if self.id == SESSION {
            if pool != SESSION {
                let mut read = self.read.lock();
                let high = read.entry(pool).or_insert(serial);
                *high = (*high).max(serial);
            }
            holders(&segment).fetch_add(1, Ordering::AcqRel);
            return Ok((Arc::new(Shared { segment, pool, serial }), at));
        }
        if len < VIEW_MIN {
            // SAFETY: inside the segment's capacity, and the session's process holds the frame for the call.
            let frame = unsafe { std::slice::from_raw_parts(segment.as_ptr().add(HEADER + at), len) };
            return Ok((Arc::new(Loan::copy_of(frame)), 0));
        }
        let view = segment.private()?;
        let ptr = NonNull::new(view.as_ptr()).expect("a mapping");
        let loan = Arc::new(Loan { ptr, len: HEADER + at + len, view: Some((view, pool, serial)), written: AtomicBool::new(false) });
        self.borrowed.lock().push(loan.clone());
        Ok((loan, HEADER + at))
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.close();
    }
}
