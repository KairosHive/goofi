//! Emulated thread-local storage for node objects: the one entry LLVM calls when a crate is
//! compiled with the emulated TLS model (`-Z tls-model=emulated`). A variable is a control record
//! in the object's writable data; its storage for one thread is made at the first use on that
//! thread and freed when that thread ends.
//!
//! Order at thread exit. A thread's blocks are kept in its record of `hook::holds`, and its guard
//! frees them after it ran every destructor of a node value of the thread, so every node
//! variable's destructor runs while its block is still alive.
//!
//! A first use after the guard ran (a destructor run later by another mechanism) gets a block
//! that is never freed: at most one for each (thread, variable) so used.
//!
//! A slot goes back when the image of its variable goes (`hook::holds`): then every destructor
//! of the image's values has run, and the block a thread still keeps for the slot is dead. The
//! slot word in the control record holds the slot and the round in which the slot was given; a
//! thread's block of an earlier round is freed and made again from the new image's bytes.
//!
//! A bridge. On ELF and Mach-O an emulated-TLS object also names std's own thread-locals as
//! control records (`__emutls_v.<std symbol>`), and this library's std uses native TLS. The node
//! loader makes such a record with alignment 0, which no compiled record has, and points its
//! initial word at a record whose first word is a function that answers the variable's address
//! for the calling thread: `goofi_rt_tls_bridge` (`os`) with glibc's pair on ELF, or the runtime's own
//! TLV descriptor on Mach-O, whose thunk has that form.

use std::alloc::{alloc, alloc_zeroed, dealloc, handle_alloc_error, Layout};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// `__emutls_control` of LLVM: size, alignment, a slot word (0 until the first use), and the
/// initial bytes (null for zeroes).
#[repr(C)]
pub struct Control {
    size: usize,
    align: usize,
    slot: AtomicUsize,
    initial: *const u8,
}

/// What a bridge record starts with: a function given the record.
type Bridge = unsafe extern "C" fn(*const u8) -> *mut u8;

/// A slot word: the slot, counted from 1, in the low half; the round in the high half.
const ROUND: u32 = usize::BITS / 2;

/// The slots: how many were ever made, and the free ones with their next round.
struct Slots {
    made: usize,
    free: Vec<usize>,
}

static SLOTS: Mutex<Slots> = Mutex::new(Slots { made: 0, free: Vec::new() });

/// A slot word for a variable, a new slot or a free one in its next round.
fn take_slot() -> usize {
    let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    match slots.free.pop() {
        Some(word) => word,
        None => {
            slots.made += 1;
            slots.made
        }
    }
}

/// The slots of an image that went: each comes back in its next round.
pub(crate) fn give_back(words: &[usize]) {
    let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    slots.free.extend(words.iter().map(|w| w.wrapping_add(1 << ROUND)));
}

/// A block for `control`, filled from its initial bytes.
unsafe fn make(control: &Control) -> (*mut u8, Layout) {
    let layout = Layout::from_size_align(control.size.max(1), control.align.max(1)).unwrap_or_else(|_| std::process::abort());
    let block = if control.initial.is_null() { alloc_zeroed(layout) } else { alloc(layout) };
    if block.is_null() {
        handle_alloc_error(layout);
    }
    if !control.initial.is_null() {
        std::ptr::copy_nonoverlapping(control.initial, block, control.size);
    }
    (block, layout)
}

/// The slot word of `control`, given at its first use on any thread. A variable of an image
/// takes the image's slots, which go back with it.
fn slot(control: &Control) -> usize {
    let word = control.slot.load(Ordering::Acquire);
    if word != 0 {
        return word;
    }
    let fresh = take_slot();
    match control.slot.compare_exchange(0, fresh, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {
            if let Some(image) = crate::hook::holds::find_data(control as *const Control as usize) {
                image.slots.lock().unwrap_or_else(|e| e.into_inner()).push(fresh);
            }
            fresh
        }
        Err(taken) => {
            give_back_now(fresh);
            taken
        }
    }
}

/// A slot word that lost the race to another thread: free again in the same round.
fn give_back_now(word: usize) {
    SLOTS.lock().unwrap_or_else(|e| e.into_inner()).free.push(word);
}

/// # Safety
/// `control` is the control record LLVM made for one thread-local variable.
#[no_mangle]
pub unsafe extern "C" fn __emutls_get_address(control: *const Control) -> *mut u8 {
    let control = &*control;
    if control.align == 0 {
        let record = control.initial;
        return (*(record as *const Bridge))(record);
    }
    let word = slot(control);
    let at = (word & ((1 << ROUND) - 1)) - 1;
    // The guard ran: this thread is past its last destructor.
    let Some(here) = crate::hook::here() else { return make(control).0 };
    let blocks = &mut (*here).blocks;
    if blocks.len() <= at {
        blocks.resize(at + 1, (std::ptr::null_mut(), Layout::new::<u8>(), 0));
    }
    let (block, layout, made_for) = &mut blocks[at];
    if *made_for != word || block.is_null() {
        if !block.is_null() {
            // SAFETY: a block of an image that went, made with this layout.
            dealloc(*block, *layout);
        }
        (*block, *layout) = make(control);
        *made_for = word;
    }
    *block
}
