//! Emulated thread-local storage for node objects: the one entry LLVM calls when a crate is
//! compiled with the emulated TLS model (`-Z tls-model=emulated`). A variable is a control record
//! in the object's writable data; its storage for one thread is made at the first use on that
//! thread and freed when that thread ends.
//!
//! Order at thread exit. A `thread_local!` of a node with a destructor registers that destructor
//! with this library's std at its first use, AFTER it asked here for its address. The list of
//! this thread's blocks is itself a thread-local of this library with a destructor, registered
//! at the thread's first call here, so before any node variable's. std runs a thread's
//! destructors last-registered first (`sys::thread_local::destructors::list::run` pops; glibc's
//! `__call_tls_dtors` walks its list from the newest), so every node variable's destructor runs
//! while its block is still alive, and the blocks are freed after the last of them.
//!
//! A first use after this thread's list is gone (a destructor run later by another mechanism)
//! gets a block that is never freed: at most one for each (thread, variable) so used.
//!
//! A bridge. On ELF and Mach-O an emulated-TLS object also names std's own thread-locals as
//! control records (`__emutls_v.<std symbol>`), and this library's std uses native TLS. The node
//! loader makes such a record with alignment 0, which no compiled record has, and points its
//! initial word at a record whose first word is a function that answers the variable's address
//! for the calling thread: [`goofi_rt_tls_bridge`] with glibc's pair on ELF, or the runtime's own
//! TLV descriptor on Mach-O, whose thunk has that form.

use std::alloc::{alloc, alloc_zeroed, dealloc, handle_alloc_error, Layout};
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};

/// `__emutls_control` of LLVM: size, alignment, a slot number (0 until the first use), and the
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

/// Slot numbers are never reused: a thread may still hold the block of an unloaded node.
static SLOTS: AtomicUsize = AtomicUsize::new(0);

/// This thread's blocks, by slot number, with the layout each was made with.
struct Blocks(Vec<(*mut u8, Layout)>);

impl Drop for Blocks {
    fn drop(&mut self) {
        for (block, layout) in self.0.drain(..) {
            if !block.is_null() {
                // SAFETY: made by `make` with this layout, and no node destructor runs after this.
                unsafe { dealloc(block, layout) };
            }
        }
    }
}

thread_local! {
    static BLOCKS: RefCell<Blocks> = const { RefCell::new(Blocks(Vec::new())) };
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

/// # Safety
/// `control` is the control record LLVM made for one thread-local variable.
#[no_mangle]
pub unsafe extern "C" fn __emutls_get_address(control: *const Control) -> *mut u8 {
    let control = &*control;
    if control.align == 0 {
        let record = control.initial;
        return (*(record as *const Bridge))(record);
    }
    let mut slot = control.slot.load(Ordering::Acquire);
    if slot == 0 {
        let fresh = SLOTS.fetch_add(1, Ordering::Relaxed) + 1;
        slot = match control.slot.compare_exchange(0, fresh, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => fresh,
            Err(taken) => taken,
        };
    }
    let found = BLOCKS.try_with(|blocks| {
        let mut blocks = blocks.borrow_mut();
        let list = &mut blocks.0;
        if list.len() < slot {
            list.resize(slot, (std::ptr::null_mut(), Layout::new::<u8>()));
        }
        if list[slot - 1].0.is_null() {
            list[slot - 1] = make(control);
        }
        list[slot - 1].0
    });
    // The list is gone: this thread is past its last destructor.
    found.unwrap_or_else(|_| make(control).0)
}

/// The bridge function of ELF: `record` is (this function, module, offset), and glibc answers
/// the pair's address for the calling thread.
///
/// # Safety
/// `record` is a bridge record the node loader made from this library's own thread-local.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[no_mangle]
pub unsafe extern "C" fn goofi_rt_tls_bridge(record: *const u8) -> *mut u8 {
    extern "C" {
        fn __tls_get_addr(index: *const usize) -> *mut u8;
    }
    __tls_get_addr((record as *const usize).add(1))
}
