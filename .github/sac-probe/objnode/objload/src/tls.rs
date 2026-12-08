//! Thread-local storage for an object that declares its own (`.tdata`, `.tbss`). The operating
//! system gives a thread-local block only to a library its loader mapped, so the block of a node
//! object is kept here: one allocation for each (thread, object), made at the first access and
//! filled from the object's template. The object's code reaches it through the same call it
//! makes for any thread-local: on x86-64 `__tls_get_addr`, which the linker points at
//! [`get_addr`]; on AArch64 a TLS descriptor, whose resolver is [`entry`].

use std::alloc::Layout;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, OnceLock};

/// The initial image of one object's thread-local block.
pub(crate) struct Template {
    pub bytes: Vec<u8>,
    pub align: usize,
}

/// Marks a `module` word as one of ours; glibc's own module ids are small counts.
pub(crate) const EMULATED: usize = 1 << 63;

/// The argument of `__tls_get_addr`: glibc's `tls_index`.
#[repr(C)]
pub(crate) struct Index {
    pub module: usize,
    pub offset: usize,
}

/// Every template ever registered, by key. A key is never reused: a thread that still holds a
/// block of an unloaded object holds it under a key no new object gets.
static TEMPLATES: Mutex<Vec<Arc<Template>>> = Mutex::new(Vec::new());

pub(crate) fn register(template: Template) -> usize {
    let mut all = TEMPLATES.lock().unwrap_or_else(|e| e.into_inner());
    all.push(Arc::new(template));
    all.len() - 1
}

struct Blocks(Vec<(*mut u8, Layout)>);

thread_local! {
    /// This thread's blocks. A plain pointer with no destructor: the blocks are freed by the
    /// pthread key below, which glibc runs AFTER every Rust thread-local destructor, so a node's
    /// destructor still finds its value.
    static BLOCKS: Cell<*mut Blocks> = const { Cell::new(std::ptr::null_mut()) };
}

unsafe extern "C" fn free_blocks(p: *mut c_void) {
    let blocks = Box::from_raw(p as *mut Blocks);
    for (ptr, layout) in &blocks.0 {
        if !ptr.is_null() {
            std::alloc::dealloc(*ptr, *layout);
        }
    }
}

fn cleanup_key() -> libc::pthread_key_t {
    static KEY: OnceLock<libc::pthread_key_t> = OnceLock::new();
    *KEY.get_or_init(|| {
        let mut key = 0;
        // SAFETY: a plain key with a destructor that takes back the box `block` stored.
        unsafe { libc::pthread_key_create(&mut key, Some(free_blocks)) };
        key
    })
}

#[cold]
unsafe fn make(blocks: &mut Blocks, key: usize) -> *mut u8 {
    let template = TEMPLATES.lock().unwrap_or_else(|e| e.into_inner())[key].clone();
    let layout = Layout::from_size_align(template.bytes.len().max(1), template.align.max(16)).expect("a thread-local layout");
    let ptr = std::alloc::alloc(layout);
    assert!(!ptr.is_null(), "out of memory for a node's thread-local block");
    std::ptr::copy_nonoverlapping(template.bytes.as_ptr(), ptr, template.bytes.len());
    if blocks.0.len() <= key {
        blocks.0.resize(key + 1, (std::ptr::null_mut(), layout));
    }
    blocks.0[key] = (ptr, layout);
    ptr
}

unsafe fn block(key: usize) -> *mut u8 {
    let mut blocks = BLOCKS.get();
    if blocks.is_null() {
        blocks = Box::into_raw(Box::new(Blocks(Vec::new())));
        BLOCKS.set(blocks);
        libc::pthread_setspecific(cleanup_key(), blocks as *const c_void);
    }
    let blocks = &mut *blocks;
    match blocks.0.get(key) {
        Some((ptr, _)) if !ptr.is_null() => *ptr,
        _ => make(blocks, key),
    }
}

type GetAddr = unsafe extern "C" fn(*const Index) -> *mut u8;

fn real() -> GetAddr {
    static REAL: OnceLock<usize> = OnceLock::new();
    let addr = *REAL.get_or_init(|| unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"__tls_get_addr".as_ptr()) as usize });
    assert!(addr != 0, "the C library exports no __tls_get_addr");
    // SAFETY: the address of glibc's `__tls_get_addr`, which has this signature.
    unsafe { std::mem::transmute::<usize, GetAddr>(addr) }
}

/// What a node object's `__tls_get_addr` resolves to: glibc's own for a thread-local of a real
/// library (the runtime's std), the emulated block for one the object declares.
///
/// # Safety
/// `ti` is a pair the linker wrote.
pub(crate) unsafe extern "C" fn get_addr(ti: *const Index) -> *mut u8 {
    let index = &*ti;
    if index.module & EMULATED == 0 {
        return real()(ti);
    }
    block(index.module & !EMULATED).add(index.offset)
}

/// The function a thread-local access of a node object calls.
pub(crate) fn entry() -> usize {
    #[cfg(target_arch = "x86_64")]
    return get_addr as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    {
        extern "C" {
            fn objload_tlsdesc();
        }
        objload_tlsdesc as *const () as usize
    }
}

/// The TLS descriptor's answer: the variable's offset from the thread pointer.
#[cfg(target_arch = "aarch64")]
#[no_mangle]
unsafe extern "C" fn objload_tlsdesc_offset(ti: *const Index) -> isize {
    let tp: usize;
    std::arch::asm!("mrs {}, tpidr_el0", out(reg) tp, options(nomem, nostack, preserves_flags));
    (get_addr(ti) as usize).wrapping_sub(tp) as isize
}

// The resolver of a TLS descriptor (AArch64 ELF ABI): x0 holds the descriptor, whose second
// word is our pair; the answer is the offset from the thread pointer in x0. Every other register
// and the flags are preserved, as the caller assumes. The descriptor's Rust function may clobber
// the caller-saved registers and the high halves of v8 to v15, so all of them are saved here.
#[cfg(target_arch = "aarch64")]
std::arch::global_asm!(
    ".globl objload_tlsdesc",
    ".p2align 2",
    "objload_tlsdesc:",
    "sub sp, sp, #688",
    "stp x1, x2, [sp, #0]",
    "stp x3, x4, [sp, #16]",
    "stp x5, x6, [sp, #32]",
    "stp x7, x8, [sp, #48]",
    "stp x9, x10, [sp, #64]",
    "stp x11, x12, [sp, #80]",
    "stp x13, x14, [sp, #96]",
    "stp x15, x16, [sp, #112]",
    "stp x17, x18, [sp, #128]",
    "stp x29, x30, [sp, #144]",
    "mrs x1, nzcv",
    "str x1, [sp, #160]",
    "stp q0, q1, [sp, #176]",
    "stp q2, q3, [sp, #208]",
    "stp q4, q5, [sp, #240]",
    "stp q6, q7, [sp, #272]",
    "stp q8, q9, [sp, #304]",
    "stp q10, q11, [sp, #336]",
    "stp q12, q13, [sp, #368]",
    "stp q14, q15, [sp, #400]",
    "stp q16, q17, [sp, #432]",
    "stp q18, q19, [sp, #464]",
    "stp q20, q21, [sp, #496]",
    "stp q22, q23, [sp, #528]",
    "stp q24, q25, [sp, #560]",
    "stp q26, q27, [sp, #592]",
    "stp q28, q29, [sp, #624]",
    "stp q30, q31, [sp, #656]",
    "add x29, sp, #144",
    "ldr x0, [x0, #8]",
    "bl objload_tlsdesc_offset",
    "ldp q30, q31, [sp, #656]",
    "ldp q28, q29, [sp, #624]",
    "ldp q26, q27, [sp, #592]",
    "ldp q24, q25, [sp, #560]",
    "ldp q22, q23, [sp, #528]",
    "ldp q20, q21, [sp, #496]",
    "ldp q18, q19, [sp, #464]",
    "ldp q16, q17, [sp, #432]",
    "ldp q14, q15, [sp, #400]",
    "ldp q12, q13, [sp, #368]",
    "ldp q10, q11, [sp, #336]",
    "ldp q8, q9, [sp, #304]",
    "ldp q6, q7, [sp, #272]",
    "ldp q4, q5, [sp, #240]",
    "ldp q2, q3, [sp, #208]",
    "ldp q0, q1, [sp, #176]",
    "ldr x1, [sp, #160]",
    "msr nzcv, x1",
    "ldp x29, x30, [sp, #144]",
    "ldp x17, x18, [sp, #128]",
    "ldp x15, x16, [sp, #112]",
    "ldp x13, x14, [sp, #96]",
    "ldp x11, x12, [sp, #80]",
    "ldp x9, x10, [sp, #64]",
    "ldp x7, x8, [sp, #48]",
    "ldp x5, x6, [sp, #32]",
    "ldp x3, x4, [sp, #16]",
    "ldp x1, x2, [sp, #0]",
    "add sp, sp, #688",
    "ret",
);

/// Where a thread-local of a real library lives, as glibc's pair: the module id and the offset
/// in that module's block. `addr` is the variable's address in the calling thread.
pub(crate) fn locate(addr: usize) -> Option<(usize, usize)> {
    struct Find {
        addr: usize,
        found: Option<(usize, usize)>,
    }
    unsafe extern "C" fn visit(info: *mut libc::dl_phdr_info, _size: usize, data: *mut c_void) -> i32 {
        let find = &mut *(data as *mut Find);
        let info = &*info;
        let block = info.dlpi_tls_data as usize;
        if block == 0 {
            return 0;
        }
        for i in 0..info.dlpi_phnum as usize {
            let ph = &*info.dlpi_phdr.add(i);
            if ph.p_type == libc::PT_TLS && find.addr >= block && find.addr < block + ph.p_memsz as usize {
                find.found = Some((info.dlpi_tls_modid, find.addr - block));
                return 1;
            }
        }
        0
    }
    let mut find = Find { addr, found: None };
    // SAFETY: `visit` reads what glibc hands it for the call.
    unsafe { libc::dl_iterate_phdr(Some(visit), &mut find as *mut Find as *mut c_void) };
    find.found
}
