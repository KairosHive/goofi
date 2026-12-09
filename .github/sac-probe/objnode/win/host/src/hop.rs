//! The hop between goofi and a confined child: one shared region with a request area and a reply
//! area, a sequence word for each direction, and a bell that wakes the side that parks.
//!
//! Two wake methods, each with or without a bounded spin before it parks:
//! - `futex` (Linux): the waiter parks on the sequence word itself.
//! - `sock` (Linux, macOS): one byte on a socket pair, as goofi's doorbell today (loopback TCP).
//! - `event` (Windows): an auto-reset event for each direction. A futex does not cross processes
//!   on Windows (`WaitOnAddress` is for one process).
//!
//! `block`: the waker rings on every message and the waiter parks at once. `spin:<ns>`: the waiter
//! looks at the word for up to `ns` before it parks, and the waker rings only when the waiter has
//! said it parks (the `sleep` word), so a reply that comes inside the spin costs no system call.
//!
//! The region is the child's to write: everything the parent reads from it is checked (lengths
//! against the capacity) and copied out before it is used.
//!
//!   objhost hop <bell> <mode> <confine> [--rounds N] [--calls N] [--pace-us N] [--cpu P,C]
//!       the time of one empty request and its reply through a child confined at <confine>
//!       (`open` is the unconfined control); `--pace-us` sends one request every N us so the child
//!       parks between them, as the audio engine's one request a block does

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::confine;

/// The header page: the words of each direction on cache lines of their own.
pub const HEAD: usize = 4096;
const REQ_SEQ: usize = 0;
const REQ_SLEEP: usize = 64;
const REP_SEQ: usize = 128;
const REP_SLEEP: usize = 192;
const REQ_OP: usize = 256;
const REQ_LEN: usize = 264;
const REP_STATUS: usize = 320;
const REP_LEN: usize = 328;

/// Ops every child answers.
pub const OP_PING: u32 = 1;
pub const OP_HELLO: u32 = 2;
pub const OP_QUIT: u32 = 3;
// Ops from 16 up are a child's own (`bench.rs`).

/// How long one park lasts before the waiter asks whether its peer still lives.
const SLICE: Duration = Duration::from_millis(200);

/// How long a living child may stay silent on one request. A refused connect of the reach control
/// can take the system's connect timeout, so the bound is above it.
const ANSWER: Duration = Duration::from_secs(120);

/// The shared region, mapped in this process.
pub struct Region {
    base: *mut u8,
    len: usize,
    /// The descriptor of the region for a child's command line: `<handle>:<len>`.
    pub arg: String,
    /// The handle or descriptor the child inherits (closed in the child once it is mapped).
    pub handle: confine::Raw,
}

// SAFETY: the region is plain memory; every access goes through atomics or raw copies.
unsafe impl Send for Region {}

impl Region {
    fn word(&self, at: usize) -> &AtomicU32 {
        // SAFETY: `at` is a 4-aligned offset inside the header page of a live mapping.
        unsafe { &*(self.base.add(at) as *const AtomicU32) }
    }
    fn long(&self, at: usize) -> &AtomicU64 {
        // SAFETY: `at` is an 8-aligned offset inside the header page of a live mapping.
        unsafe { &*(self.base.add(at) as *const AtomicU64) }
    }
    /// The bytes of each of the two areas.
    pub fn cap(&self) -> usize {
        (self.len - HEAD) / 2
    }
    /// The request area: the parent writes, the child reads.
    pub fn req(&self) -> *mut u8 {
        // SAFETY: inside the mapping.
        unsafe { self.base.add(HEAD) }
    }
    /// The reply area: the child writes, the parent reads.
    pub fn rep(&self) -> *mut u8 {
        // SAFETY: inside the mapping.
        unsafe { self.base.add(HEAD + self.cap()) }
    }
    /// Copy `bytes` to `at` in the request area.
    pub fn put_req(&self, at: usize, bytes: &[u8]) -> Result<(), String> {
        put(self.req(), self.cap(), at, bytes)
    }
    /// Copy `bytes` to `at` in the reply area.
    pub fn put_rep(&self, at: usize, bytes: &[u8]) -> Result<(), String> {
        put(self.rep(), self.cap(), at, bytes)
    }
    /// A copy of `len` bytes of the reply area, checked against its capacity.
    pub fn take_rep(&self, len: usize) -> Result<Vec<u8>, String> {
        if len > self.cap() {
            return Err(format!("a reply of {len} bytes in an area of {}", self.cap()));
        }
        let mut v = vec![0u8; len];
        // SAFETY: `len` bytes of the reply area, checked above.
        unsafe { std::ptr::copy_nonoverlapping(self.rep(), v.as_mut_ptr(), len) };
        Ok(v)
    }
}

fn put(area: *mut u8, cap: usize, at: usize, bytes: &[u8]) -> Result<(), String> {
    if at.checked_add(bytes.len()).is_none_or(|end| end > cap) {
        return Err(format!("{} bytes at {at} do not fit an area of {cap}", bytes.len()));
    }
    // SAFETY: inside the area, checked above.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), area.add(at), bytes.len()) };
    Ok(())
}

/// How a waiter waits.
#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Block,
    Spin(Duration),
}

impl Mode {
    pub fn parse(text: &str) -> Result<Mode, String> {
        match text.split_once(':') {
            None if text == "block" => Ok(Mode::Block),
            Some(("spin", ns)) => Ok(Mode::Spin(Duration::from_nanos(ns.parse().map_err(|_| format!("spin:<ns>, not {text}"))?))),
            _ => Err(format!("a mode is `block` or `spin:<ns>`, not {text}")),
        }
    }
    pub fn arg(&self) -> String {
        match self {
            Mode::Block => "block".into(),
            Mode::Spin(d) => format!("spin:{}", d.as_nanos()),
        }
    }
}

/// One end of a request and reply pair.
pub struct Channel {
    pub region: Region,
    bell: os::Bell,
    mode: Mode,
    /// The last sequence this end took from its peer.
    last: u32,
}

/// What a waiter asks while it parks: `Err` when the peer is gone.
pub type Alive<'a> = &'a mut dyn FnMut() -> Result<(), String>;

impl Channel {
    /// The parent's end: one request, `len` bytes of it already in the request area; the reply's
    /// status and length.
    pub fn ask(&mut self, op: u32, len: usize, alive: Alive<'_>) -> Result<(u32, usize), String> {
        let r = &self.region;
        r.word(REQ_OP).store(op, Ordering::Relaxed);
        r.long(REQ_LEN).store(len as u64, Ordering::Relaxed);
        r.word(REQ_SEQ).fetch_add(1, Ordering::SeqCst);
        self.ring(REQ_SEQ, REQ_SLEEP)?;
        self.last = self.wait(REP_SEQ, REP_SLEEP, self.last, alive, Some(ANSWER))?;
        let r = &self.region;
        let (status, len) = (r.word(REP_STATUS).load(Ordering::Acquire), r.long(REP_LEN).load(Ordering::Acquire) as usize);
        if len > r.cap() {
            return Err(format!("the child answered a length of {len} for an area of {}", r.cap()));
        }
        Ok((status, len))
    }

    /// The child's end: the next request's op and length.
    pub fn next(&mut self) -> Result<(u32, usize), String> {
        self.last = self.wait(REQ_SEQ, REQ_SLEEP, self.last, &mut || Ok(()), None)?;
        let r = &self.region;
        let (op, len) = (r.word(REQ_OP).load(Ordering::Acquire), r.long(REQ_LEN).load(Ordering::Acquire) as usize);
        if len > r.cap() {
            return Err(format!("a request of {len} bytes for an area of {}", r.cap()));
        }
        Ok((op, len))
    }

    /// The child's end: the answer to the request taken last, `len` bytes of it already in the reply area.
    pub fn reply(&mut self, status: u32, len: usize) -> Result<(), String> {
        let r = &self.region;
        r.word(REP_STATUS).store(status, Ordering::Relaxed);
        r.long(REP_LEN).store(len as u64, Ordering::Relaxed);
        r.word(REP_SEQ).fetch_add(1, Ordering::SeqCst);
        self.ring(REP_SEQ, REP_SLEEP)
    }

    /// The child's end: a text answer.
    pub fn reply_text(&mut self, status: u32, text: &str) -> Result<(), String> {
        let bytes = &text.as_bytes()[..text.len().min(self.region.cap())];
        self.region.put_rep(0, bytes)?;
        self.reply(status, bytes.len())
    }

    fn ring(&self, seq: usize, sleep: usize) -> Result<(), String> {
        match self.mode {
            Mode::Block => self.bell.wake(self.region.word(seq)),
            Mode::Spin(_) if self.region.word(sleep).swap(0, Ordering::SeqCst) == 1 => self.bell.wake(self.region.word(seq)),
            Mode::Spin(_) => Ok(()),
        }
    }

    /// The peer's next sequence after `old`. `limit`: how long the peer may stay silent while it
    /// lives; the parent sets one, so that a child that hangs is an error and not a wait.
    fn wait(&self, seq: usize, sleep: usize, old: u32, alive: Alive<'_>, limit: Option<Duration>) -> Result<u32, String> {
        let word = self.region.word(seq);
        let begin = Instant::now();
        if let Mode::Spin(bound) = self.mode {
            let start = Instant::now();
            let mut i = 0u32;
            loop {
                let now = word.load(Ordering::Acquire);
                if now != old {
                    return Ok(now);
                }
                std::hint::spin_loop();
                i = i.wrapping_add(1);
                if i.is_multiple_of(256) && start.elapsed() >= bound {
                    break;
                }
            }
        }
        loop {
            // Say that this side parks, then look once more: a waker that wrote before it read
            // `sleep` is seen here; one that wrote after rings. Again after every park: a park can
            // end on a stale ring, and the waker that rang it has cleared `sleep`.
            if let Mode::Spin(_) = self.mode {
                self.region.word(sleep).store(1, Ordering::SeqCst);
            }
            let now = word.load(Ordering::SeqCst);
            if now != old {
                if let Mode::Spin(_) = self.mode {
                    self.region.word(sleep).store(0, Ordering::SeqCst);
                }
                return Ok(now);
            }
            if !self.bell.park(word, old, SLICE)? {
                alive()?;
                if limit.is_some_and(|limit| begin.elapsed() >= limit) {
                    return Err(format!("the child lives and did not answer in {} s", begin.elapsed().as_secs()));
                }
            }
        }
    }
}

/// The child's side of the generic loop: `PING` and `QUIT` here, every other op to `serve`,
/// which writes its answer into the reply area and says its status and length.
pub fn serve(chan: &mut Channel, mut handle: impl FnMut(&Region, u32, usize) -> (u32, usize)) -> Result<(), String> {
    loop {
        let (op, len) = chan.next()?;
        match op {
            OP_PING => chan.reply(0, 0)?,
            OP_QUIT => {
                chan.reply(0, 0)?;
                return Ok(());
            }
            _ => {
                let (status, len) = handle(&chan.region, op, len);
                chan.reply(status, len)?;
            }
        }
    }
}

/// The bell's name and the mode, as the parent makes them, for the child's command line.
pub struct Ends {
    pub parent: Channel,
    /// `<region> <bell> <mode>` for the child.
    pub child_args: Vec<String>,
    /// What the child must inherit.
    pub inherit: Vec<confine::Raw>,
}

/// A region of `cap` bytes each way and a bell of `kind` (`futex`, `sock`, `event`).
pub fn ends(kind: &str, mode: Mode, cap: usize) -> Result<Ends, String> {
    let region = os::region(HEAD + 2 * cap)?;
    let (bell, child_bell, mut inherit) = os::bell(kind)?;
    inherit.push(region.handle);
    let child_args = vec![region.arg.clone(), child_bell, mode.arg()];
    Ok(Ends { parent: Channel { region, bell, mode, last: 0 }, child_args, inherit })
}

/// The child's end from its command line: `<region> <bell> <mode>`.
pub fn child_end(region: &str, bell: &str, mode: &str) -> Result<Channel, String> {
    Ok(Channel { region: os::open_region(region)?, bell: os::open_bell(bell)?, mode: Mode::parse(mode)?, last: 0 })
}

#[cfg(unix)]
mod os {
    use super::{Region, HEAD};
    use std::sync::atomic::AtomicU32;
    use std::time::Duration;

    pub enum Bell {
        #[cfg(target_os = "linux")]
        Futex,
        Sock(i32),
    }

    fn err(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    pub fn region(len: usize) -> Result<Region, String> {
        #[cfg(target_os = "linux")]
        // SAFETY: a NUL-terminated name; no CLOEXEC, so the child inherits it.
        let fd = unsafe { libc::memfd_create(c"goofi-hop".as_ptr(), 0) };
        #[cfg(not(target_os = "linux"))]
        let fd = {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let name = std::ffi::CString::new(format!("/ghop{}_{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))).map_err(|e| e.to_string())?;
            // SAFETY: a NUL-terminated name; the name is removed at once, the descriptor stays.
            unsafe {
                let fd = libc::shm_open(name.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_EXCL, 0o600 as libc::c_uint);
                if fd >= 0 {
                    libc::shm_unlink(name.as_ptr());
                    libc::fcntl(fd, libc::F_SETFD, 0);
                }
                fd
            }
        };
        if fd < 0 {
            return Err(err("the shared region"));
        }
        // SAFETY: a fresh descriptor of ours.
        if unsafe { libc::ftruncate(fd, len as libc::off_t) } != 0 {
            return Err(err("the shared region's size"));
        }
        let base = map(fd, len)?;
        Ok(Region { base, len, arg: format!("{fd}:{len}"), handle: fd })
    }

    fn map(fd: i32, len: usize) -> Result<*mut u8, String> {
        // SAFETY: a shared mapping of a descriptor of `len` bytes.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0) };
        if p == libc::MAP_FAILED {
            return Err(err("the shared region's map"));
        }
        Ok(p.cast())
    }

    pub fn open_region(arg: &str) -> Result<Region, String> {
        let (fd, len) = arg.split_once(':').ok_or("a region is <fd>:<len>")?;
        let (fd, len): (i32, usize) = (fd.parse().map_err(|_| "a region fd")?, len.parse().map_err(|_| "a region length")?);
        if len < HEAD * 2 {
            return Err("a region shorter than its header".into());
        }
        let base = map(fd, len)?;
        // SAFETY: the inherited descriptor; the mapping stays without it.
        unsafe { libc::close(fd) };
        Ok(Region { base, len, arg: arg.to_string(), handle: -1 })
    }

    pub fn bell(kind: &str) -> Result<(Bell, String, Vec<i32>), String> {
        match kind {
            #[cfg(target_os = "linux")]
            "futex" => Ok((Bell::Futex, "futex".into(), Vec::new())),
            "sock" => {
                let mut fds = [0i32; 2];
                // SAFETY: two descriptors written; no CLOEXEC, so the child inherits its end.
                if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, fds.as_mut_ptr()) } != 0 {
                    return Err(err("the socket pair"));
                }
                // SAFETY: the parent's end must not leak into the child.
                unsafe { libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC) };
                Ok((Bell::Sock(fds[0]), format!("sock:{}", fds[1]), vec![fds[1]]))
            }
            other => Err(format!("no bell `{other}` on this system")),
        }
    }

    pub fn open_bell(arg: &str) -> Result<Bell, String> {
        match arg.split_once(':') {
            #[cfg(target_os = "linux")]
            None if arg == "futex" => Ok(Bell::Futex),
            Some(("sock", fd)) => Ok(Bell::Sock(fd.parse().map_err(|_| "a socket fd")?)),
            _ => Err(format!("no bell `{arg}` on this system")),
        }
    }

    impl Bell {
        pub fn wake(&self, word: &AtomicU32) -> Result<(), String> {
            let _ = word;
            match self {
                #[cfg(target_os = "linux")]
                // SAFETY: a futex wake on a word of a shared mapping (not FUTEX_PRIVATE).
                Bell::Futex => unsafe {
                    libc::syscall(libc::SYS_futex, word.as_ptr(), libc::FUTEX_WAKE, 1);
                    Ok(())
                },
                Bell::Sock(fd) => loop {
                    // SAFETY: one byte from a live buffer.
                    match unsafe { libc::write(*fd, [1u8].as_ptr().cast(), 1) } {
                        1 => return Ok(()),
                        _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
                        _ => return Err(err("the bell")),
                    }
                },
            }
        }

        /// Park until a ring or for `slice`: `false` when the slice ended with no ring.
        pub fn park(&self, word: &AtomicU32, old: u32, slice: Duration) -> Result<bool, String> {
            let _ = (word, old, slice);
            match self {
                #[cfg(target_os = "linux")]
                Bell::Futex => {
                    let ts = libc::timespec { tv_sec: slice.as_secs() as _, tv_nsec: slice.subsec_nanos() as _ };
                    // SAFETY: a futex wait on a word of a shared mapping, with a relative timeout.
                    let r = unsafe { libc::syscall(libc::SYS_futex, word.as_ptr(), libc::FUTEX_WAIT, old, &ts as *const libc::timespec) };
                    if r == 0 {
                        return Ok(true);
                    }
                    match std::io::Error::last_os_error().raw_os_error() {
                        Some(libc::ETIMEDOUT) => Ok(false),
                        Some(libc::EAGAIN) | Some(libc::EINTR) => Ok(true),
                        _ => Err(err("the futex wait")),
                    }
                }
                // A blocking read: a peer that ends closes its end, and the read answers 0.
                Bell::Sock(fd) => {
                    let mut buf = [0u8; 64];
                    // SAFETY: a live buffer.
                    match unsafe { libc::read(*fd, buf.as_mut_ptr().cast(), buf.len()) } {
                        0 => Err("the peer closed the bell".into()),
                        n if n > 0 => Ok(true),
                        _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => Ok(true),
                        _ => Err(err("the bell")),
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
mod os {
    use super::{Region, HEAD};
    use crate::confine::win::*;
    use std::sync::atomic::AtomicU32;
    use std::time::Duration;

    pub struct Bell {
        wait: Handle,
        wake: Handle,
    }

    fn err(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    fn inheritable() -> SecurityAttributes {
        SecurityAttributes { length: std::mem::size_of::<SecurityAttributes>() as u32, descriptor: std::ptr::null_mut(), inherit: 1 }
    }

    pub fn region(len: usize) -> Result<Region, String> {
        let sa = inheritable();
        // SAFETY: a pagefile-backed section with an inheritable handle.
        let h = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, (len as u64 >> 32) as u32, len as u32, std::ptr::null()) };
        if h.is_null() {
            return Err(err("CreateFileMappingW"));
        }
        let base = map(h, len)?;
        Ok(Region { base, len, arg: format!("{}:{len}", h as usize), handle: h })
    }

    fn map(h: Handle, len: usize) -> Result<*mut u8, String> {
        // SAFETY: a view of a live section handle.
        let p = unsafe { MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, len) };
        if p.is_null() {
            return Err(err("MapViewOfFile"));
        }
        Ok(p.cast())
    }

    pub fn open_region(arg: &str) -> Result<Region, String> {
        let (h, len) = arg.split_once(':').ok_or("a region is <handle>:<len>")?;
        let (h, len): (usize, usize) = (h.parse().map_err(|_| "a region handle")?, len.parse().map_err(|_| "a region length")?);
        if len < HEAD * 2 {
            return Err("a region shorter than its header".into());
        }
        let base = map(h as Handle, len)?;
        Ok(Region { base, len, arg: arg.to_string(), handle: h as Handle })
    }

    fn event() -> Result<Handle, String> {
        let sa = inheritable();
        // SAFETY: an unnamed auto-reset event with an inheritable handle.
        let h = unsafe { CreateEventW(&sa, 0, 0, std::ptr::null()) };
        if h.is_null() {
            return Err(err("CreateEventW"));
        }
        Ok(h)
    }

    pub fn bell(kind: &str) -> Result<(Bell, String, Vec<Handle>), String> {
        if kind != "event" {
            return Err(format!("no bell `{kind}` on Windows: `event`"));
        }
        let (to_child, to_parent) = (event()?, event()?);
        Ok((Bell { wait: to_parent, wake: to_child }, format!("event:{}:{}", to_child as usize, to_parent as usize), vec![to_child, to_parent]))
    }

    pub fn open_bell(arg: &str) -> Result<Bell, String> {
        let parts: Vec<&str> = arg.split(':').collect();
        let ["event", wait, wake] = parts[..] else {
            return Err(format!("no bell `{arg}` on Windows"));
        };
        Ok(Bell { wait: wait.parse::<usize>().map_err(|_| "an event handle")? as Handle, wake: wake.parse::<usize>().map_err(|_| "an event handle")? as Handle })
    }

    impl Bell {
        pub fn wake(&self, _word: &AtomicU32) -> Result<(), String> {
            // SAFETY: a live event handle.
            match unsafe { SetEvent(self.wake) } {
                0 => Err(err("SetEvent")),
                _ => Ok(()),
            }
        }

        pub fn park(&self, _word: &AtomicU32, _old: u32, slice: Duration) -> Result<bool, String> {
            // SAFETY: a live event handle.
            match unsafe { WaitForSingleObject(self.wait, slice.as_millis() as u32) } {
                WAIT_OBJECT_0 => Ok(true),
                WAIT_TIMEOUT => Ok(false),
                _ => Err(err("WaitForSingleObject")),
            }
        }
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

/// `objhost hop ...`: see the head of this file.
pub fn hop(args: &[&str]) -> Result<String, String> {
    let [bell, mode, level, rest @ ..] = args else {
        return Err("usage: objhost hop <bell> <mode> <confine> [--rounds N] [--calls N] [--pace-us N] [--cpu P,C]".into());
    };
    let mode = Mode::parse(mode)?;
    let level = confine::Level::parse(level)?;
    let (mut rounds, mut calls, mut pace, mut cpus) = (9usize, 20_000usize, 0u64, None);
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let v = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match *flag {
            "--rounds" => rounds = v.parse().map_err(|_| "--rounds")?,
            "--calls" => calls = v.parse().map_err(|_| "--calls")?,
            "--pace-us" => pace = v.parse().map_err(|_| "--pace-us")?,
            "--cpu" => {
                let (p, c) = v.split_once(',').ok_or("--cpu P,C")?;
                cpus = Some((p.parse::<usize>().map_err(|_| "--cpu")?, c.parse::<usize>().map_err(|_| "--cpu")?));
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    if rounds < 9 {
        return Err("at least 9 rounds".into());
    }
    if let Some((p, _)) = cpus {
        confine::pin(p)?;
    }
    let mut ends = ends(bell, mode, 64 * 1024)?;
    let mut child_args = vec!["hop-child".to_string(), level.arg().to_string()];
    child_args.append(&mut ends.child_args);
    if let Some((_, c)) = cpus {
        child_args.push(c.to_string());
    }
    let mut child = confine::spawn(&child_args, level, &ends.inherit)?;
    let chan = &mut ends.parent;
    let mut alive = || child.alive();
    // The child's first answer: what its confinement is.
    let (status, len) = chan.ask(OP_HELLO, 0, &mut alive)?;
    let said = String::from_utf8_lossy(&chan.region.take_rep(len)?).into_owned();
    if status != 0 {
        return Err(format!("the child: {said}"));
    }
    let mut lines = Vec::new();
    for _ in 0..1000 {
        chan.ask(OP_PING, 0, &mut alive)?;
    }
    if pace == 0 {
        let mut per = Vec::new();
        for _ in 0..rounds {
            let t = Instant::now();
            for _ in 0..calls {
                chan.ask(OP_PING, 0, &mut alive)?;
            }
            per.push(t.elapsed().as_nanos() as f64 / calls as f64);
        }
        let (lo, hi) = (per.iter().copied().fold(f64::INFINITY, f64::min), per.iter().copied().fold(0.0, f64::max));
        let md = median(&mut per);
        lines.push(format!("back to back: ns per round trip median {md:.0} min {lo:.0} max {hi:.0} spread {:.1}% ({rounds} rounds of {calls})", 100.0 * (hi - lo) / md));
    } else {
        // One request every `pace` us: the child parks between them. Each sample is one round
        // trip; the worst case is the largest of them.
        let mut medians = Vec::new();
        let (mut worst, mut p99s) = (0f64, Vec::new());
        let period = Duration::from_micros(pace);
        for _ in 0..rounds {
            let mut each = Vec::with_capacity(calls);
            let mut due = Instant::now() + period;
            for _ in 0..calls {
                while Instant::now() < due {
                    std::thread::sleep(due - Instant::now());
                }
                due += period;
                let t = Instant::now();
                chan.ask(OP_PING, 0, &mut alive)?;
                each.push(t.elapsed().as_nanos() as f64);
            }
            each.sort_by(|a, b| a.total_cmp(b));
            worst = worst.max(each[each.len() - 1]);
            p99s.push(each[each.len() * 99 / 100]);
            medians.push(each[each.len() / 2]);
        }
        let (lo, hi) = (medians.iter().copied().fold(f64::INFINITY, f64::min), medians.iter().copied().fold(0.0, f64::max));
        let md = median(&mut medians);
        let p99 = median(&mut p99s);
        lines.push(format!(
            "paced every {pace} us: ns per round trip median {md:.0} (round medians {lo:.0} to {hi:.0}) p99 {p99:.0} worst {worst:.0} ({rounds} rounds of {calls})"
        ));
    }
    chan.ask(OP_QUIT, 0, &mut alive)?;
    let code = child.wait()?;
    Ok(format!("hop {} {} {} :: child: {said} :: {} :: child exit {code}", bell, mode.arg(), level.arg(), lines.join(" :: ")))
}

/// `objhost hop-child <confine> <region> <bell> <mode> [cpu]`: confine, then answer pings.
pub fn hop_child(args: &[&str]) -> Result<String, String> {
    let [level, region, bell, mode, rest @ ..] = args else {
        return Err("usage: objhost hop-child <confine> <region> <bell> <mode> [cpu]".into());
    };
    if let [cpu] = rest {
        confine::pin(cpu.parse().map_err(|_| "a cpu")?)?;
    }
    let mut chan = child_end(region, bell, mode)?;
    let level = confine::Level::parse(level)?;
    let applied = confine::enter(level, &confine::keep_of(bell));
    let (op, _) = chan.next()?;
    if op != OP_HELLO {
        return Err(format!("the first request was op {op}, not HELLO"));
    }
    match applied {
        Ok(text) => chan.reply_text(0, &text)?,
        Err(text) => {
            chan.reply_text(1, &text)?;
            return Err(text);
        }
    }
    serve(&mut chan, |_, _, _| (1, 0))?;
    Ok(String::new())
}
