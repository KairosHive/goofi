//! The holds on the images of node code: an image is unmapped when no code of it can run.
//!
//! Every node object takes std from this library. Code of an image runs after the loader
//! dropped the image for three reasons alone, each a name of std the image binds (the loader
//! binds it to this module in place of std's):
//! - a thread the image started has not ended: `std::sys::thread::<system>::Thread::new` on the
//!   starting thread ([`goofi_rt_thread_start`]), `ChildSpawnHooks::inherit_and_run` as the
//!   first call of the new thread ([`goofi_rt_thread_enter`]);
//! - a thread holds a value of the image's `thread_local!` whose destructor is code of the image:
//!   `std::sys::thread_local::destructors::<system>::register` ([`goofi_rt_tls_register`]);
//! - the panic hook is a closure of the image: the loader's gate refuses `set_hook` (class
//!   `hooks`, which no grant holds), since a hook a node set would be the hook of every node.
//!
//! A thread runs the destructors of its own values here, never another thread's, at its exit:
//! the one guard of this module, a thread-local of this library.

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
    /// INVARIANT: two for each hold, plus one when the loader dropped the image. A hold is a
    /// thread the image started that has not run its last destructor, or a value of the
    /// image's thread-locals on some thread whose destructor has not run. Only code of the
    /// image takes a hold, so a hold is taken while the image is mapped. The image is
    /// unmapped once, when this word goes to one: by [`goofi_rt_image_drop`] when no hold
    /// is left, else by the hold that goes last. Then no thread it started runs and every
    /// destructor of its values has run, and no code of it can run any more.
    word: AtomicUsize,
    release: Mutex<Option<(Release, usize)>>,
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

    /// The image goes: out of the table first, so that no later lookup finds an address
    /// that another image may get, then the loader's release.
    fn end(&self) {
        IMAGES.write().unwrap_or_else(|e| e.into_inner()).retain(|i| i.base != self.base);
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
fn find(addr: usize) -> Option<Arc<Image>> {
    let images = IMAGES.read().unwrap_or_else(|e| e.into_inner());
    let i = images.partition_point(|i| i.base <= addr);
    images[..i].last().filter(|i| addr < i.end).cloned()
}

/// A new image: its code at `base..base + len`. The answer is the loader's handle of it, for
/// [`goofi_rt_image_drop`].
#[no_mangle]
pub extern "C" fn goofi_rt_image_add(base: usize, len: usize) -> *const Image {
    let image = Arc::new(Image { base, end: base + len, word: AtomicUsize::new(0), release: Mutex::new(None) });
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

/// One thing of one thread that holds an image: a value and its destructor, or (none) the
/// thread itself, which the image started.
struct Entry {
    image: Arc<Image>,
    value: Option<(*mut u8, Dtor)>,
}

/// What a thread keeps here: its holds, newest last.
struct Here {
    entries: Vec<Entry>,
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
    static HERE: UnsafeCell<ManuallyDrop<Here>> = const { UnsafeCell::new(ManuallyDrop::new(Here { entries: Vec::new() })) };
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
        drop(unsafe { std::mem::take(&mut (*here).entries) });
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
fn here() -> Option<*mut Here> {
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
