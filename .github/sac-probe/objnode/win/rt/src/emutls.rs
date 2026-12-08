//! Emulated thread-local storage for node objects: the one entry LLVM calls when a crate is
//! compiled with the emulated TLS model. A variable is a control record in the object's writable
//! data; its storage for one thread is made at the first use on that thread.
use std::alloc::{alloc, alloc_zeroed, handle_alloc_error, Layout};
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

static SLOTS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// This thread's storage, by slot number. A block lives as long as its thread's process:
    /// a destructor of the variable may still run after this list is gone.
    static BLOCKS: RefCell<Vec<*mut u8>> = const { RefCell::new(Vec::new()) };
}

/// # Safety
/// `control` is the control record LLVM made for one thread-local variable.
#[no_mangle]
pub unsafe extern "C" fn __emutls_get_address(control: *const Control) -> *mut u8 {
    let control = &*control;
    let mut slot = control.slot.load(Ordering::Acquire);
    if slot == 0 {
        let fresh = SLOTS.fetch_add(1, Ordering::Relaxed) + 1;
        slot = match control.slot.compare_exchange(0, fresh, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => fresh,
            Err(taken) => taken,
        };
    }
    BLOCKS.with(|blocks| {
        let mut blocks = blocks.borrow_mut();
        if blocks.len() < slot {
            blocks.resize(slot, std::ptr::null_mut());
        }
        if blocks[slot - 1].is_null() {
            let layout = Layout::from_size_align(control.size.max(1), control.align.max(1)).expect("a thread-local's layout");
            let block = if control.initial.is_null() { alloc_zeroed(layout) } else { alloc(layout) };
            if block.is_null() {
                handle_alloc_error(layout);
            }
            if !control.initial.is_null() {
                std::ptr::copy_nonoverlapping(control.initial, block, control.size);
            }
            blocks[slot - 1] = block;
        }
        blocks[slot - 1]
    })
}
