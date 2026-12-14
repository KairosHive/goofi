//! What all nodes share in this one std, owned here and nowhere else.
//!
//! - The panic hook. Every node object takes std from this library, so a hook a node set would be
//!   the hook of every node (measured in round 3). The loader refuses a node that names
//!   `set_hook` (class `hooks`, which no grant holds); this module installs the one hook. Quiet:
//!   a node's panic is the answer of its call. Traced: the message and every frame, the frames of
//!   node code named by the host's symbolizer (`objload::trace`), which knows the images.
//! - The holds on each image ([`holds`]): the ways code of an image can still run after the
//!   loader dropped it, and the one moment the image goes.

use std::panic::PanicHookInfo;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Once;

pub use holds::here;

/// Names an instruction address of node code: writes at most `cap` bytes, answers the length.
pub type Symbolizer = unsafe extern "C" fn(ip: usize, buf: *mut u8, cap: usize) -> usize;

static SYMBOLIZER: AtomicUsize = AtomicUsize::new(0);
static TRACE: AtomicBool = AtomicBool::new(false);

/// The host's symbolizer for the frames of node code, or none.
#[no_mangle]
pub extern "C" fn goofi_rt_set_symbolizer(f: Option<Symbolizer>) {
    SYMBOLIZER.store(f.map_or(0, |f| f as usize), Ordering::SeqCst);
}

/// A panic in a node is an answer of the call, not a line on the console.
#[no_mangle]
pub extern "C" fn probe_rt_quiet() {
    install();
    TRACE.store(false, Ordering::SeqCst);
}

/// A panic prints its message and a backtrace with the names of node frames.
#[no_mangle]
pub extern "C" fn goofi_rt_trace_panics() {
    install();
    TRACE.store(true, Ordering::SeqCst);
}

fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| std::panic::set_hook(Box::new(hook)));
}

fn hook(info: &PanicHookInfo) {
    if !TRACE.load(Ordering::SeqCst) {
        return;
    }
    let what = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
    let mut text = format!("panicked at {}: {what}\nstack backtrace:\n", info.location().map(|l| l.to_string()).unwrap_or_default());
    let mut n = 0;
    crate::os::frames(&mut |ip| {
        text.push_str(&format!("  {n:2}: {}\n", name(ip)));
        n += 1;
        n < 64
    });
    eprint!("{text}");
}

/// The name of the function at `ip`: the host's symbolizer for node code, else the system's.
fn name(ip: usize) -> String {
    let f = SYMBOLIZER.load(Ordering::SeqCst);
    if f != 0 {
        let mut buf = [0u8; 256];
        // SAFETY: a `Symbolizer` the host gave, with a buffer of `buf.len()` bytes.
        let len = unsafe { std::mem::transmute::<usize, Symbolizer>(f)(ip, buf.as_mut_ptr(), buf.len()) };
        if len > 0 {
            return String::from_utf8_lossy(&buf[..len]).into_owned();
        }
    }
    crate::os::system_name(ip).unwrap_or_else(|| "<unknown>".into())
}


/// The holds on the images of node code: an image is unmapped when no code of it can run.
///
/// Code of an image runs after the loader dropped the image for three reasons alone, each a
/// name of std the image binds (`objload::holds` binds it to this module in place of std's):
/// - a thread the image started has not ended: `std::sys::thread::<system>::Thread::new` on the
///   starting thread ([`goofi_rt_thread_start`]), `ChildSpawnHooks::inherit_and_run` as the
///   first call of the new thread ([`goofi_rt_thread_enter`]);
/// - a thread holds a value of the image's `thread_local!` whose destructor is code of the image:
///   `std::sys::thread_local::destructors::<system>::register` ([`goofi_rt_tls_register`]);
/// - the panic hook is a closure of the image: the gate refuses `set_hook` (class `hooks`), and
///   an image loaded past the gate is pinned for it (`objload::outlives`).
///
/// A thread runs the destructors of its own values here, never another thread's: at its exit
/// (the one guard of this module, a thread-local of this library), and at [`goofi_rt_drain`],
/// which the host calls on its thread where no code of a node is on the stack. A drain runs the
/// values of dropped images alone.
pub mod holds {
    use std::alloc::Layout;
    use std::cell::{Cell, UnsafeCell};
    use std::mem::ManuallyDrop;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, RwLock};

    /// What the loader runs when the last hold on a dropped image goes: it unmaps the image.
    pub type Release = unsafe extern "C" fn(ctx: usize);

    /// The destructor std registers for a value of a `thread_local!`.
    pub type Dtor = unsafe extern "C" fn(*mut u8);

    /// One image of node code.
    pub struct Image {
        base: usize,
        end: usize,
        /// The image's writable data, where an emulated-TLS control record lies (the code's
        /// mapping on every system but macOS, where the data is a mapping of its own).
        data: (usize, usize),
        /// INVARIANT: two for each hold, plus one when the loader dropped the image. A hold is a
        /// thread the image started that has not run its last destructor, or a value of the
        /// image's thread-locals on some thread whose destructor has not run. Only code of the
        /// image takes a hold, so a hold is taken while the image is mapped. The image is
        /// unmapped once, when this word goes to one: by [`goofi_rt_image_drop`] when no hold
        /// is left, else by the hold that goes last. Then no thread it started runs and every
        /// destructor of its values has run, and no code of it can run any more.
        word: AtomicUsize,
        release: Mutex<Option<(Release, usize)>>,
        /// The emulated-TLS slots of the image's variables (`crate::emutls`): free again when the
        /// image goes.
        pub(crate) slots: Mutex<Vec<usize>>,
    }

    impl Image {
        fn hold(&self) {
            self.word.fetch_add(2, Ordering::Relaxed);
        }

        fn put(self: &Arc<Image>) {
            if self.word.fetch_sub(2, Ordering::AcqRel) == 3 {
                self.end();
            }
        }

        fn dropped(&self) -> bool {
            self.word.load(Ordering::Acquire) & 1 == 1
        }

        /// The image goes: out of the table first, so that no later lookup finds an address
        /// that another image may get, then its slots, then the loader's release.
        fn end(&self) {
            IMAGES.write().unwrap_or_else(|e| e.into_inner()).retain(|i| i.base != self.base);
            crate::emutls::give_back(&std::mem::take(&mut *self.slots.lock().unwrap_or_else(|e| e.into_inner())));
            let release = self.release.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some((release, ctx)) = release {
                // SAFETY: the loader's release of this image, given with the drop.
                unsafe { release(ctx) };
            }
        }
    }

    /// The images not yet ended, by their base.
    static IMAGES: RwLock<Vec<Arc<Image>>> = RwLock::new(Vec::new());

    /// The image whose code is at `addr`.
    pub(crate) fn find(addr: usize) -> Option<Arc<Image>> {
        let images = IMAGES.read().unwrap_or_else(|e| e.into_inner());
        let i = images.partition_point(|i| i.base <= addr);
        images[..i].last().filter(|i| addr < i.end).cloned()
    }

    /// The image whose writable data holds `addr`.
    pub(crate) fn find_data(addr: usize) -> Option<Arc<Image>> {
        IMAGES.read().unwrap_or_else(|e| e.into_inner()).iter().find(|i| addr >= i.data.0 && addr - i.data.0 < i.data.1).cloned()
    }

    /// A new image: its code at `base..base + len`, its writable data at `data..data + data_len`.
    /// The answer is the loader's handle of it, for [`goofi_rt_image_drop`].
    #[no_mangle]
    pub extern "C" fn goofi_rt_image_add(base: usize, len: usize, data: usize, data_len: usize) -> *const Image {
        let image = Arc::new(Image { base, end: base + len, data: (data, data_len), word: AtomicUsize::new(0), release: Mutex::new(None), slots: Mutex::new(Vec::new()) });
        let mut images = IMAGES.write().unwrap_or_else(|e| e.into_inner());
        let at = images.partition_point(|i| i.base < base);
        images.insert(at, image.clone());
        Arc::into_raw(image)
    }

    /// The loader dropped the image. True: no hold is left, and the caller unmaps it now. False:
    /// the hold that goes last calls `release(ctx)`, on its own thread.
    ///
    /// # Safety
    /// `image` is a handle of [`goofi_rt_image_add`], given here once.
    #[no_mangle]
    pub unsafe extern "C" fn goofi_rt_image_drop(image: *const Image, release: Release, ctx: usize) -> bool {
        let image = Arc::from_raw(image);
        *image.release.lock().unwrap_or_else(|e| e.into_inner()) = Some((release, ctx));
        if image.word.fetch_or(1, Ordering::AcqRel) != 0 {
            return false;
        }
        image.release.lock().unwrap_or_else(|e| e.into_inner()).take();
        image.end();
        true
    }

    /// The holds on an image now.
    ///
    /// # Safety
    /// `image` is a handle of [`goofi_rt_image_add`] not yet given to [`goofi_rt_image_drop`].
    #[no_mangle]
    pub unsafe extern "C" fn goofi_rt_image_holds(image: *const Image) -> usize {
        (*image).word.load(Ordering::Acquire) >> 1
    }

    /// The dropped images that something still holds: a thread they started that runs, or a
    /// value of theirs on a thread that has not drained or ended.
    #[no_mangle]
    pub extern "C" fn goofi_rt_images_held() -> usize {
        IMAGES.read().unwrap_or_else(|e| e.into_inner()).iter().filter(|i| i.dropped()).count()
    }

    /// One thing of one thread that holds an image: a value and its destructor, or (none) the
    /// thread itself, which the image started.
    struct Entry {
        image: Arc<Image>,
        value: Option<(*mut u8, Dtor)>,
    }

    /// What a thread keeps here: its holds, newest last, and its emulated-TLS blocks.
    pub struct Here {
        entries: Vec<Entry>,
        /// By slot: the block, its layout, and the slot word it was made for.
        pub(crate) blocks: Vec<(*mut u8, Layout, usize)>,
    }

    /// The states of a thread's record: not used yet, in use (its guard is registered), and
    /// gone (the guard ran: what the thread registers from now on is not destroyed, as std
    /// leaks a value registered so late too).
    const NEW: u8 = 0;
    const LIVE: u8 = 1;
    const GONE: u8 = 2;

    std::thread_local! {
        /// The record in this library's own thread-local block, with no destructor of its
        /// own (the guard empties it): its first use allocates nothing.
        static HERE: UnsafeCell<ManuallyDrop<Here>> = const { UnsafeCell::new(ManuallyDrop::new(Here { entries: Vec::new(), blocks: Vec::new() })) };
        static STATE: Cell<u8> = const { Cell::new(NEW) };
        static GUARD: Guard = const { Guard };
    }

    fn record() -> *mut Here {
        HERE.with(|h| h.get().cast::<Here>())
    }

    struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            if STATE.get() != LIVE {
                return;
            }
            let here = record();
            // Newest first. A destructor may register a value (of its image or another): it
            // joins the list and runs in turn.
            // SAFETY: this thread's record; no reference to it lives across a destructor.
            while let Some(entry) = unsafe { (*here).entries.pop() } {
                run(entry);
            }
            STATE.set(GONE);
            // SAFETY: this thread's record, and no destructor runs after this.
            let Here { entries, blocks } = unsafe { std::mem::replace(&mut *here, Here { entries: Vec::new(), blocks: Vec::new() }) };
            drop(entries);
            for (block, layout, _) in &blocks {
                if !block.is_null() {
                    // SAFETY: made by `emutls` with this layout.
                    unsafe { std::alloc::dealloc(*block, *layout) };
                }
            }
        }
    }

    fn run(entry: Entry) {
        if let Some((value, dtor)) = entry.value {
            // SAFETY: std's destructor of a value of this thread, registered once, run once,
            // while its image holds. It cannot unwind: std aborts on a destructor that panics.
            unsafe { dtor(value) };
        }
        entry.image.put();
    }

    /// The calling thread's record; its first use registers the guard that ends it. None after
    /// the guard ran.
    pub fn here() -> Option<*mut Here> {
        match STATE.get() {
            LIVE => {}
            GONE => return None,
            _ => {
                GUARD.try_with(|_| ()).ok()?;
                STATE.set(LIVE);
            }
        }
        Some(record())
    }

    /// What a node's `thread_local!` calls in place of std's `destructors::register`: the same
    /// signature, so the same ABI. The value is this thread's, and so is the run of `dtor`.
    ///
    /// # Safety
    /// std's contract of `register`.
    #[no_mangle]
    pub unsafe fn goofi_rt_tls_register(value: *mut u8, dtor: Dtor) {
        let Some(image) = find(dtor as usize) else {
            eprintln!("goofi: a thread-local destructor at {:#x} is in no image", dtor as usize);
            std::process::abort();
        };
        if let Some(here) = here() {
            image.hold();
            (*here).entries.push(Entry { image, value: Some((value, dtor)) });
        }
    }

    /// Run the calling thread's destructors of dropped images, newest first. The host calls it
    /// where no code of a node is on this thread's stack.
    #[no_mangle]
    pub extern "C" fn goofi_rt_drain() {
        if STATE.get() != LIVE {
            return;
        }
        let here = record();
        loop {
            // SAFETY: this thread's record; the borrow ends before the destructor runs.
            let entries = unsafe { &mut (*here).entries };
            let Some(i) = entries.iter().rposition(|e| e.value.is_some() && e.image.dropped()) else { break };
            let entry = entries.remove(i);
            run(entry);
        }
    }

    /// std's own `Thread::new` and `inherit_and_run`, which the forwards call after their hold.
    static REAL: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

    /// `which`: 0 the start, 1 the enter. The loader gives std's own function `real` that an
    /// image names, and binds the image to the answer: this module's forward. 0: `real` is not
    /// the function given before.
    #[no_mangle]
    pub extern "C" fn goofi_rt_forward(which: usize, real: usize) -> usize {
        let Some(slot) = REAL.get(which) else { return 0 };
        match slot.compare_exchange(0, real, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {}
            Err(was) if was == real => {}
            Err(_) => return 0,
        }
        [goofi_rt_thread_start as *const () as usize, goofi_rt_thread_enter as *const () as usize][which]
    }

    fn real(which: usize) -> usize {
        match REAL[which].load(Ordering::Acquire) {
            0 => std::process::abort(),
            f => f,
        }
    }

    /// The image whose code called, or an abort: a forward is bound for images alone.
    fn caller(back: usize) -> Arc<Image> {
        find(back).unwrap_or_else(|| {
            eprintln!("goofi: a thread start from {back:#x}, in no image");
            std::process::abort()
        })
    }

    std::thread_local! {
        /// The image of the start in progress on this thread, from [`on_start`] to [`start`]
        /// (`Arc::into_raw`): nothing runs between the two.
        static STARTING: Cell<*const Image> = const { Cell::new(std::ptr::null()) };
    }

    /// Before std starts a thread for an image: the image holds one more, which the new thread
    /// takes over at its enter. The forward goes on to [`start`].
    pub(crate) extern "C" fn on_start(back: usize) -> usize {
        let image = caller(back);
        image.hold();
        STARTING.set(Arc::into_raw(image));
        start as *const () as usize
    }

    /// std's `Thread::new(stack, init: Box<ThreadInit>) -> io::Result<Thread>`. `Thread` is one
    /// word with no niche on every system (a `pthread_t` or a handle), so the result has the
    /// layout and the convention of `io::Result<usize>`; the box is one pointer.
    type ThreadNew = unsafe fn(usize, *mut u8) -> std::io::Result<usize>;

    /// The start, with the arguments and the return address of the image's call: std's own
    /// `Thread::new`, and the hold of the start back when no thread came of it. A thread that
    /// started takes the hold over at its enter. The hold cannot be the image's last: the caller
    /// is code of the image, which runs under a hold of its own or before the loader's drop.
    ///
    /// # Safety
    /// The contract of std's `Thread::new`; [`on_start`] ran just before on this thread.
    unsafe fn start(stack: usize, init: *mut u8) -> std::io::Result<usize> {
        let image = Arc::from_raw(STARTING.replace(std::ptr::null()));
        // SAFETY: std's `Thread::new` (`goofi_rt_forward`), with its own arguments.
        let started = std::mem::transmute::<usize, ThreadNew>(real(0))(stack, init);
        if started.is_err() {
            image.put();
        }
        started
    }

    /// The new thread's first call into std: it keeps the hold of its start until its guard ran
    /// every destructor of this thread.
    pub(crate) extern "C" fn on_enter(back: usize) -> usize {
        let image = caller(back);
        // A new thread has its record: no guard ran on it yet.
        if let Some(here) = here() {
            // SAFETY: this thread's record.
            unsafe { (*here).entries.push(Entry { image, value: None }) };
        }
        real(1)
    }

    pub use crate::os::{goofi_rt_thread_enter, goofi_rt_thread_start};

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::atomic::AtomicBool;
        use std::sync::mpsc;

        /// What the fixtures' destructors saw: (runs on the owning thread, runs on another).
        static RUNS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
        /// The tests share the counters: one at a time.
        static ONE: Mutex<()> = Mutex::new(());

        /// A value of a thread: the thread it was made on, and whether its destructor makes
        /// another value of the same image.
        struct Value {
            owner: std::thread::ThreadId,
            again: bool,
            image: usize,
        }

        /// The destructor of a fixture's value: counts, and makes a value inside itself when
        /// asked. The "image" is this function's first byte.
        unsafe extern "C" fn dtor(p: *mut u8) {
            let v = Box::from_raw(p as *mut Value);
            let i = usize::from(std::thread::current().id() != v.owner);
            RUNS[i].fetch_add(1, Ordering::SeqCst);
            if v.again {
                value(false, v.image);
            }
        }

        fn value(again: bool, image: usize) {
            let v = Box::into_raw(Box::new(Value { owner: std::thread::current().id(), again, image }));
            // SAFETY: a value of this thread with its destructor.
            unsafe { goofi_rt_tls_register(v.cast(), dtor) };
        }

        /// The release of a fixture's image: the counts it saw, once.
        static RELEASED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

        unsafe extern "C" fn release(_ctx: usize) {
            RELEASED.lock().unwrap().push((RUNS[0].load(Ordering::SeqCst), RUNS[1].load(Ordering::SeqCst)));
        }

        fn reset() -> std::sync::MutexGuard<'static, ()> {
            let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            RUNS.iter().for_each(|r| r.store(0, Ordering::SeqCst));
            RELEASED.lock().unwrap().clear();
            one
        }

        fn image() -> *const Image {
            goofi_rt_image_add(dtor as *const () as usize, 1, 0, 0)
        }

        /// Threads that hold values of an image end while the image is dropped, in every order:
        /// each destructor runs once, on its own thread, every one before the release, and the
        /// release comes once. A value made inside a destructor runs too.
        #[test]
        fn a_thread_ends_while_its_image_is_dropped() {
            let _one = reset();
            for round in 0..200 {
                let before = RUNS[0].load(Ordering::SeqCst);
                let image = image();
                let go = Arc::new(AtomicBool::new(false));
                let (made, wait) = mpsc::channel();
                let threads: Vec<_> = (0..4)
                    .map(|_| {
                        let (go, made) = (go.clone(), made.clone());
                        std::thread::spawn(move || {
                            value(true, 0);
                            value(false, 0);
                            made.send(()).unwrap();
                            while !go.load(Ordering::SeqCst) {
                                std::hint::spin_loop();
                            }
                        })
                    })
                    .collect();
                // Only code of the image registers, so every value is made before the drop.
                (0..4).for_each(|_| wait.recv().unwrap());
                // Half the rounds drop first, half let the threads go first.
                if round % 2 == 0 {
                    // SAFETY: the handle of `image`, once.
                    assert!(!unsafe { goofi_rt_image_drop(image, release, 0) });
                    go.store(true, Ordering::SeqCst);
                } else {
                    go.store(true, Ordering::SeqCst);
                    // SAFETY: as above.
                    unsafe { goofi_rt_image_drop(image, release, 0) };
                }
                threads.into_iter().for_each(|t| t.join().unwrap());
                assert_eq!(RUNS[0].load(Ordering::SeqCst) - before, 12, "round {round}");
                assert_eq!(RUNS[1].load(Ordering::SeqCst), 0);
                assert!(find(dtor as *const () as usize).is_none(), "round {round}: the image is still in the table");
            }
            // A drop that found no hold releases nothing: the caller unmaps. Every other drop
            // was released once, after the twelve destructors of its round.
            let released = RELEASED.lock().unwrap();
            assert!(released.len() >= 100 && released.iter().all(|(own, other)| own % 12 == 0 && *other == 0), "{released:?}");
        }

        /// Two threads drain at the same time: each runs its own values of the dropped image
        /// and no other's, and the image goes once, after the last.
        #[test]
        fn two_threads_drain_at_the_same_time() {
            let _one = reset();
            for round in 0..200 {
                let image = image();
                let (made, wait) = mpsc::channel();
                let (drain, drains) = (Arc::new(std::sync::Barrier::new(3)), Arc::new(std::sync::Barrier::new(3)));
                let threads: Vec<_> = (0..2)
                    .map(|_| {
                        let (made, drain, drains) = (made.clone(), drain.clone(), drains.clone());
                        std::thread::spawn(move || {
                            value(true, 0);
                            made.send(()).unwrap();
                            drain.wait();
                            goofi_rt_drain();
                            let after = RUNS[0].load(Ordering::SeqCst);
                            drains.wait();
                            after
                        })
                    })
                    .collect();
                wait.recv().unwrap();
                wait.recv().unwrap();
                // SAFETY: the handle of `image`, once.
                assert!(!unsafe { goofi_rt_image_drop(image, release, 0) });
                drain.wait();
                drains.wait();
                for t in threads {
                    t.join().unwrap();
                }
                assert_eq!(RUNS[0].load(Ordering::SeqCst), 4 * (round + 1));
                assert_eq!(RELEASED.lock().unwrap().len(), round + 1);
                assert_eq!(*RELEASED.lock().unwrap().last().unwrap(), (4 * (round + 1), 0));
            }
        }

        /// A drain runs the values of dropped images alone; a value of an image not dropped
        /// waits for the thread's end.
        #[test]
        fn a_drain_runs_dropped_images_alone() {
            let _one = reset();
            let kept = goofi_rt_image_add(value as *const () as usize, 1, 0, 0);
            let image = image() as usize;
            std::thread::spawn(move || {
                value(false, 0);
                // SAFETY: the handle of `image`, once.
                assert!(!unsafe { goofi_rt_image_drop(image as *const Image, release, 0) });
                goofi_rt_drain();
                assert_eq!(RUNS[0].load(Ordering::SeqCst), 1);
                assert_eq!(RELEASED.lock().unwrap().len(), 1);
                assert_eq!(goofi_rt_images_held(), 0);
            })
            .join()
            .unwrap();
            // SAFETY: the handle of `kept`, once; nothing holds it.
            assert!(unsafe { goofi_rt_image_drop(kept, release, 0) });
        }

        /// The forward keeps every argument register and the result: std's function gets what
        /// the image passed, and the image gets what std answered. The image holds one more
        /// until a thread takes the hold over.
        #[test]
        fn a_forward_keeps_the_arguments() {
            let _one = reset();
            #[allow(clippy::too_many_arguments)]
            extern "C" fn real(a: usize, b: usize, c: usize, d: usize, e: usize, f: usize, g: usize, h: usize, x: f64, y: f64, z: f64, w: f64) -> Four {
                Four(a + b + c + d, e + f + g + h, (x + y) as usize, (z * w) as usize)
            }
            /// A result in memory: its address is an argument of its own (rdi, rcx or x8).
            #[repr(C)]
            #[derive(PartialEq, Debug)]
            struct Four(usize, usize, usize, usize);
            type Real = extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize, f64, f64, f64, f64) -> Four;
            #[inline(never)]
            fn call(f: Real) -> Four {
                f(1, 2, 3, 4, 5, 6, 7, 8, 1.5, 2.5, 3.0, 4.0)
            }
            // The "image" is the code of `call`.
            let image = goofi_rt_image_add(call as *const () as usize, 4096, 0, 0);
            let forward = goofi_rt_forward(0, real as *const () as usize);
            assert_eq!(forward, goofi_rt_thread_start as *const () as usize);
            // SAFETY: the forward stands for `real`, with its signature.
            let got = call(unsafe { std::mem::transmute::<usize, Real>(forward) });
            assert_eq!(got, Four(10, 26, 4, 12));
            // SAFETY: a handle of `goofi_rt_image_add`.
            assert_eq!(unsafe { goofi_rt_image_holds(image) }, 1);
            // A second std function at the same forward is refused.
            assert_eq!(goofi_rt_forward(0, dtor as *const () as usize), 0);
            find(call as *const () as usize).unwrap().put();
            // SAFETY: the handle of `image`, once; nothing holds it.
            assert!(unsafe { goofi_rt_image_drop(image, release, 0) });
        }
    }
}
