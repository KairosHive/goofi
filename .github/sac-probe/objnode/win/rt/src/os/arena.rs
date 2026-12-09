//! The thread-local arena of node objects on Windows (see `objload::tls::win`).
//!
//! A node's own `thread_local!` reads the TLS block of the module whose `_tls_index` it names.
//! The node loader gives it this library's index, so the node's data must lie in this
//! library's block: [`BLOCK`] is that room, a native thread-local of this library that Windows
//! makes for every thread. The loader takes a place in it for each image (`reserve`) and gives
//! its template (`publish`). A place is a generation word followed by the image's data.
//!
//! When a thread's place is filled from the template:
//! - a thread made later: by [`attach`], this library's TLS callback, which Windows runs in the
//!   new thread after its blocks exist and before its start routine;
//! - the loading thread: by `goofi_rt_tls_publish`;
//! - a thread that existed before the load: by `goofi_rt_tls_enter`, which the host calls before
//!   it runs node code on such a thread. A place whose generation word is the image's own is
//!   ready and is not touched again.
//!
//! A node's thread-local destructor is registered with this library's std and runs in std's own
//! TLS callback at the thread's exit, while the block still exists. An image that registers one
//! is never unloaded, so its place is never given back; a place is given back (`release`) only
//! by an image with no destructor, and a later image's generation tells its stale data apart.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::Mutex;

/// Bytes of the arena in each thread's block. Windows copies the whole block for every new
/// thread, so this is its cost per thread.
pub const ARENA: usize = 16 * 1024;

/// Bytes in front of each place: the generation word, kept 16-aligned.
const HEAD: usize = 16;

#[repr(C, align(16))]
pub struct Block(UnsafeCell<[u8; ARENA]>);

thread_local! {
    /// A `const` thread-local without a destructor: a plain `#[thread_local]` static of this
    /// library, in its `.tls` section, so the same place in every thread's block.
    static BLOCK: Block = const { Block(UnsafeCell::new([0; ARENA])) };
}

fn block() -> *mut u8 {
    BLOCK.with(|b| b.0.get().cast())
}

/// One image's place: where its data starts in the arena, its size, its generation, its
/// template (0 until published).
#[derive(Clone, Copy)]
struct Place {
    at: usize,
    size: usize,
    gen: u64,
    template: usize,
}

struct Places {
    /// Every place given out and not given back, by address.
    taken: Vec<Place>,
    next_gen: u64,
}

static PLACES: Mutex<Places> = Mutex::new(Places { taken: Vec::new(), next_gen: 1 });

fn places() -> std::sync::MutexGuard<'static, Places> {
    PLACES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Copy the template into this thread's place, then mark it ready.
///
/// # Safety
/// `place` is a place of the arena whose template is `size` readable bytes.
unsafe fn fill(arena: *mut u8, place: &Place) {
    std::ptr::copy_nonoverlapping(place.template as *const u8, arena.add(place.at), place.size);
    arena.add(place.at - 8).cast::<u64>().write(place.gen);
}

/// This thread's arena.
#[no_mangle]
pub extern "C" fn goofi_rt_tls_arena() -> *mut u8 {
    block()
}

#[no_mangle]
pub extern "C" fn goofi_rt_tls_arena_size() -> usize {
    ARENA
}

/// A place for `size` bytes with alignment `align` (at most 16): the offset of its data in the
/// arena, or -1 when no room is left. `gen` receives the place's generation.
///
/// # Safety
/// `gen` is writable.
#[no_mangle]
pub unsafe extern "C" fn goofi_rt_tls_reserve(size: usize, align: usize, gen: *mut u64) -> isize {
    if align > 16 || size > ARENA {
        return -1;
    }
    let mut p = places();
    // First fit between the places taken, in address order.
    p.taken.sort_by_key(|t| t.at);
    let mut start = HEAD;
    for t in &p.taken {
        if start + size <= t.at - HEAD {
            break;
        }
        start = (t.at + t.size).next_multiple_of(16) + HEAD;
    }
    if start + size > ARENA {
        return -1;
    }
    let g = p.next_gen;
    p.next_gen += 1;
    p.taken.push(Place { at: start, size, gen: g, template: 0 });
    *gen = g;
    start as isize
}

/// The image's template is at `template`: every thread made from now on starts with it, and
/// the calling thread has it now.
///
/// # Safety
/// `at` is a place `reserve` gave with generation `gen`; `template` is `size` readable bytes
/// that live until `release`.
#[no_mangle]
pub unsafe extern "C" fn goofi_rt_tls_publish(at: usize, template: *const u8, size: usize, gen: u64) {
    let mut p = places();
    if let Some(t) = p.taken.iter_mut().find(|t| t.at == at && t.gen == gen) {
        t.template = template as usize;
        t.size = size;
        fill(block(), t);
    }
}

/// Make the calling thread's place ready, when it is not.
///
/// # Safety
/// As `goofi_rt_tls_publish`, for a published place.
#[no_mangle]
pub unsafe extern "C" fn goofi_rt_tls_enter(at: usize, template: *const u8, size: usize, gen: u64) {
    let arena = block();
    if arena.add(at - 8).cast::<u64>().read() != gen {
        fill(arena, &Place { at, size, gen, template: template as usize });
    }
}

/// The image of the place at `at` is gone and registered no destructor: the place is free.
#[no_mangle]
pub extern "C" fn goofi_rt_tls_release(at: usize) {
    places().taken.retain(|t| t.at != at);
}

/// The TLS callback of this library for a new thread: fill every published place.
unsafe extern "system" fn attach(_module: *mut c_void, reason: u32, _reserved: *mut c_void) {
    const DLL_THREAD_ATTACH: u32 = 2;
    if reason == DLL_THREAD_ATTACH {
        let arena = block();
        for t in places().taken.iter().filter(|t| t.template != 0) {
            fill(arena, t);
        }
    }
}

/// Windows calls every pointer between the CRT's `.CRT$XLA` and `.CRT$XLZ` for each thread
/// (`_tls_used`, which std's own callback in `.CRT$XLB` keeps in the image). `C` sorts after
/// std's `B`.
#[link_section = ".CRT$XLC"]
#[used]
static ATTACH: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) = attach;
