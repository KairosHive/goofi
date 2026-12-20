//! macOS. A node's `thread_local!` compiles to a call through a descriptor of `__thread_vars`:
//! `desc->thunk(desc)` answers the variable's address for the calling thread (`TLVP`
//! relocations; on x86-64 `callq *(%rdi)`, on ARM64 `blr`). dyld fills the descriptors of an
//! image it maps: the thunk `tlv_get_addr`, a pthread key of the image, the variable's offset
//! in the image's per-thread block, which `tlv_get_addr` makes at a thread's first access from
//! the image's template and frees through the key's destructor at the thread's exit.
//!
//! The loader keeps one key for every image: its slot in a thread holds the thread's arena,
//! [`places::ARENA`] bytes, in which each image has a place by the rule of
//! `places`, as on Linux and Windows. Every descriptor gets [`thunk`], which has the
//! instructions of dyld's fast path (read the key's slot of the thread's TSD, add the offset:
//! the place's and the variable's) and, on a null slot, makes the thread's arena from the
//! arena's init image, which holds every published template. So a node's thread-local costs
//! what a library's costs. A thread that existed before an image is loaded gets the image's
//! place at [`Place::enter`], before node code runs on it, and a thread's arena is freed when
//! the thread ends.
//!
//! A new arena gets the bytes of the init image up to the end of the last place any image
//! took, and no more: the rest of the arena is never written until a place there is entered.
//! The word in front of the arena counts the bytes that are ready ([`READY`]). So the first
//! access on a thread copies the places that exist, not the arena, and a page of the arena
//! that no place reaches is never touched. The TSD read is checked against `pthread_getspecific` when the key is made;
//! if they ever differ, the descriptors get the thunk that always asks `pthread_getspecific`.
//!
//! Order at thread exit: a node's thread-local destructor runs in std's list, which dyld's
//! terminator key runs (`_tlv_atexit`); that key is made when libSystem starts, so libpthread,
//! which cleans the keys in ascending order, runs it before the key of this loader frees an
//! arena.

use crate::objload::places::{Places, ARENA};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

/// A descriptor as the loader writes it: thunk, key, offset (each 8 bytes).
#[repr(C)]
struct Desc {
    thunk: usize,
    key: usize,
    offset: usize,
}

extern "C" {
    fn objload_tlv_thunk();
    fn objload_tlv_slow_entry();
    fn objload_tsd_read(key: usize) -> usize;
}

/// The arena's init image: the published templates, each after its generation word; and the
/// places.
struct Init {
    bytes: Box<[u8]>,
    places: Places,
    /// The end of the last place any image took: a new arena copies the bytes before it.
    end: usize,
}

static INIT: Mutex<Option<Init>> = Mutex::new(None);

fn init<R>(f: impl FnOnce(&mut Init) -> R) -> R {
    let mut init = INIT.lock().unwrap_or_else(|e| e.into_inner());
    f(init.get_or_insert_with(|| Init { bytes: vec![0; ARENA].into_boxed_slice(), places: Places::new(), end: 0 }))
}

/// The bytes in front of a thread's arena: the first word counts the bytes of the arena that
/// are ready, from its start. The rest keeps the arena aligned to [`places::ALIGN`].
const READY: usize = crate::objload::places::ALIGN;

/// The count of ready bytes of the arena at `block`.
///
/// # Safety
/// `block` is a thread's arena that [`objload_tlv_slow`] made.
unsafe fn ready(block: *mut u8) -> *mut usize {
    block.sub(READY) as *mut usize
}

/// The one key, and the thunk of every descriptor.
struct Key {
    key: libc::pthread_key_t,
    thunk: usize,
}

fn key() -> Result<&'static Key, String> {
    static KEY: OnceLock<Result<Key, String>> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut key = 0;
        // SAFETY: a key with this module's destructor; the checks write and clear its own slot.
        unsafe {
            // The call answers its error; it does not set `errno`.
            let code = libc::pthread_key_create(&mut key, Some(destroy));
            if code != 0 {
                return Err(format!("no key for the node's thread-locals: pthread_key_create: {}", std::io::Error::from_raw_os_error(code)));
            }
            // The fast path reads the TSD slot the way dyld's thunk does: check it once.
            let probe = &key as *const _ as usize;
            libc::pthread_setspecific(key, probe as *const c_void);
            let fast = objload_tsd_read(key as usize) == probe && libc::pthread_getspecific(key) as usize == probe;
            libc::pthread_setspecific(key, std::ptr::null());
            let thunk = if fast { objload_tlv_thunk as *const () as usize } else { objload_tlv_slow_entry as *const () as usize };
            Ok(Key { key, thunk })
        }
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// The calling thread's arena, null until its first access.
fn arena(key: libc::pthread_key_t) -> *mut u8 {
    // SAFETY: the slot of a key this module made.
    unsafe { libc::pthread_getspecific(key) as *mut u8 }
}

/// The thunk's slow path: this thread has no arena yet (or the fast path is not used). Make
/// it from the init image, then answer the variable's address.
#[no_mangle]
unsafe extern "C" fn objload_tlv_slow(desc: *const Desc) -> *mut u8 {
    let desc = &*desc;
    let key = desc.key as libc::pthread_key_t;
    let mut block = arena(key);
    if block.is_null() {
        let mut base: *mut c_void = std::ptr::null_mut();
        if libc::posix_memalign(&mut base, crate::objload::places::ALIGN, READY + ARENA) != 0 {
            std::process::abort();
        }
        block = (base as *mut u8).add(READY);
        init(|i| {
            std::ptr::copy_nonoverlapping(i.bytes.as_ptr(), block, i.end);
            ready(block).write(i.end);
        });
        libc::pthread_setspecific(key, block as *const c_void);
    }
    block.add(desc.offset)
}

/// The key's destructor: the thread ends, its arena goes.
unsafe extern "C" fn destroy(block: *mut c_void) {
    libc::free((block as *mut u8).sub(READY) as *mut c_void);
}

/// One image's place in the arena. Dropping it gives the place back, unless it is kept.
pub(crate) struct Place {
    at: usize,
    size: usize,
    generation: u64,
    /// The template's address in the image.
    template: usize,
    kept: bool,
}

/// A place for an image whose template is `size` bytes at `template` (once the image's data
/// is copied in), with alignment `align`; the thunk and the key of its descriptors.
pub(crate) fn place(template: usize, size: usize, align: usize) -> Result<(Place, usize, usize), String> {
    let key = key()?;
    let (at, generation) = init(|i| {
        let (at, generation) = i.places.take(size, align)?;
        i.end = i.end.max(at + size);
        Some((at, generation))
    })
    .ok_or_else(|| crate::objload::image::no_place(size, align, ARENA))?;
    Ok((Place { at, size, generation, template, kept: false }, key.thunk, key.key as usize))
}

/// Copy the place's bytes of the init image into `block`, then mark it ready.
///
/// # Safety
/// `block` is a thread's arena; `bytes` is the init image.
unsafe fn fill(block: *mut u8, bytes: &[u8], place: &Place) {
    std::ptr::copy_nonoverlapping(bytes.as_ptr().add(place.at), block.add(place.at), place.size);
    (block.add(place.at - 8) as *mut u64).write(place.generation);
}

impl Place {
    /// The place's offset in the arena: the base of each variable's offset.
    pub(crate) fn offset(&self) -> usize {
        self.at
    }

    /// The template is in the image now: into the init image (every arena made from now on),
    /// and into the calling thread's arena.
    pub(crate) fn publish(&self) {
        init(|i| {
            // SAFETY: the template is `size` bytes of the mapped image; the place is this
            // image's alone.
            unsafe {
                std::ptr::copy_nonoverlapping(self.template as *const u8, i.bytes.as_mut_ptr().add(self.at), self.size);
                (i.bytes.as_mut_ptr().add(self.at - 8) as *mut u64).write(self.generation);
            }
        });
        self.enter();
    }

    /// Make the calling thread's place ready, when the thread has an arena and the place is
    /// not ready: two comparisons when it is. A place past the ready bytes gets the init
    /// image's bytes up to its end, as a new arena would.
    pub(crate) fn enter(&self) {
        let Ok(key) = key() else { return };
        let block = arena(key.key);
        if block.is_null() {
            return;
        }
        // SAFETY: this thread's arena, and the same bytes of the init image.
        unsafe {
            let ready = ready(block);
            let end = self.at + self.size;
            if ready.read() < end {
                init(|i| {
                    let from = ready.read();
                    std::ptr::copy_nonoverlapping(i.bytes.as_ptr().add(from), block.add(from), end - from);
                    ready.write(end);
                });
            }
            if (block.add(self.at - 8) as *const u64).read() != self.generation {
                init(|i| fill(block, &i.bytes, self));
            }
        }
    }

    /// Never give the place back: a thread may still run a destructor that uses it.
    pub(crate) fn keep(&mut self) {
        self.kept = true;
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if !self.kept {
            init(|i| i.places.give(self.at));
        }
    }
}

// ARM64: the TLV calling convention (LLVM `CSR_Darwin_AArch64_TLS`) lets the thunk change
// x0, x16, x17 and lr alone; the slow path saves every other register a call may change.
#[cfg(target_arch = "aarch64")]
std::arch::global_asm!(
    ".globl _objload_tlv_thunk",
    ".p2align 2",
    "_objload_tlv_thunk:",
    "ldr x16, [x0, #8]",
    "mrs x17, tpidrro_el0",
    "and x17, x17, #-8",
    "ldr x17, [x17, x16, lsl #3]",
    "cbz x17, Lobjload_tlv_slow",
    "ldr x16, [x0, #16]",
    "add x0, x17, x16",
    "ret",
    ".globl _objload_tsd_read",
    ".p2align 2",
    "_objload_tsd_read:",
    "mrs x17, tpidrro_el0",
    "and x17, x17, #-8",
    "ldr x0, [x17, x0, lsl #3]",
    "ret",
    ".globl _objload_tlv_slow_entry",
    ".p2align 2",
    "_objload_tlv_slow_entry:",
    "Lobjload_tlv_slow:",
    "stp x29, x30, [sp, #-16]!",
    "mov x29, sp",
    "sub sp, sp, #640",
    "stp x1, x2, [sp, #0]",
    "stp x3, x4, [sp, #16]",
    "stp x5, x6, [sp, #32]",
    "stp x7, x8, [sp, #48]",
    "stp x9, x10, [sp, #64]",
    "stp x11, x12, [sp, #80]",
    "stp x13, x14, [sp, #96]",
    "str x15, [sp, #112]",
    "stp q0, q1, [sp, #128]",
    "stp q2, q3, [sp, #160]",
    "stp q4, q5, [sp, #192]",
    "stp q6, q7, [sp, #224]",
    "stp q8, q9, [sp, #256]",
    "stp q10, q11, [sp, #288]",
    "stp q12, q13, [sp, #320]",
    "stp q14, q15, [sp, #352]",
    "stp q16, q17, [sp, #384]",
    "stp q18, q19, [sp, #416]",
    "stp q20, q21, [sp, #448]",
    "stp q22, q23, [sp, #480]",
    "stp q24, q25, [sp, #512]",
    "stp q26, q27, [sp, #544]",
    "stp q28, q29, [sp, #576]",
    "stp q30, q31, [sp, #608]",
    "bl _objload_tlv_slow",
    "ldp q30, q31, [sp, #608]",
    "ldp q28, q29, [sp, #576]",
    "ldp q26, q27, [sp, #544]",
    "ldp q24, q25, [sp, #512]",
    "ldp q22, q23, [sp, #480]",
    "ldp q20, q21, [sp, #448]",
    "ldp q18, q19, [sp, #416]",
    "ldp q16, q17, [sp, #384]",
    "ldp q14, q15, [sp, #352]",
    "ldp q12, q13, [sp, #320]",
    "ldp q10, q11, [sp, #288]",
    "ldp q8, q9, [sp, #256]",
    "ldp q6, q7, [sp, #224]",
    "ldp q4, q5, [sp, #192]",
    "ldp q2, q3, [sp, #160]",
    "ldp q0, q1, [sp, #128]",
    "ldr x15, [sp, #112]",
    "ldp x13, x14, [sp, #96]",
    "ldp x11, x12, [sp, #80]",
    "ldp x9, x10, [sp, #64]",
    "ldp x7, x8, [sp, #48]",
    "ldp x5, x6, [sp, #32]",
    "ldp x3, x4, [sp, #16]",
    "ldp x1, x2, [sp, #0]",
    "mov sp, x29",
    "ldp x29, x30, [sp], #16",
    "ret",
);

// x86-64: the TLV calling convention (LLVM `CSR_64_TLS_Darwin`) lets the thunk change rax,
// rdi and the flags; the slow path saves the other argument registers and every xmm
// register, as dyld's own slow path does.
#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".globl _objload_tlv_thunk",
    ".p2align 4",
    "_objload_tlv_thunk:",
    "movq 8(%rdi), %rax",
    "movq %gs:(,%rax,8), %rax",
    "testq %rax, %rax",
    "je Lobjload_tlv_slow",
    "addq 16(%rdi), %rax",
    "retq",
    ".globl _objload_tsd_read",
    ".p2align 4",
    "_objload_tsd_read:",
    "movq %gs:(,%rdi,8), %rax",
    "retq",
    ".globl _objload_tlv_slow_entry",
    ".p2align 4",
    "_objload_tlv_slow_entry:",
    "Lobjload_tlv_slow:",
    "pushq %rbp",
    "movq %rsp, %rbp",
    "subq $320, %rsp",
    "andq $-16, %rsp",
    "movq %rdi, 0(%rsp)",
    "movq %rsi, 8(%rsp)",
    "movq %rdx, 16(%rsp)",
    "movq %rcx, 24(%rsp)",
    "movq %r8, 32(%rsp)",
    "movq %r9, 40(%rsp)",
    "movq %r10, 48(%rsp)",
    "movq %r11, 56(%rsp)",
    "movdqu %xmm0, 64(%rsp)",
    "movdqu %xmm1, 80(%rsp)",
    "movdqu %xmm2, 96(%rsp)",
    "movdqu %xmm3, 112(%rsp)",
    "movdqu %xmm4, 128(%rsp)",
    "movdqu %xmm5, 144(%rsp)",
    "movdqu %xmm6, 160(%rsp)",
    "movdqu %xmm7, 176(%rsp)",
    "movdqu %xmm8, 192(%rsp)",
    "movdqu %xmm9, 208(%rsp)",
    "movdqu %xmm10, 224(%rsp)",
    "movdqu %xmm11, 240(%rsp)",
    "movdqu %xmm12, 256(%rsp)",
    "movdqu %xmm13, 272(%rsp)",
    "movdqu %xmm14, 288(%rsp)",
    "movdqu %xmm15, 304(%rsp)",
    "callq _objload_tlv_slow",
    "movdqu 304(%rsp), %xmm15",
    "movdqu 288(%rsp), %xmm14",
    "movdqu 272(%rsp), %xmm13",
    "movdqu 256(%rsp), %xmm12",
    "movdqu 240(%rsp), %xmm11",
    "movdqu 224(%rsp), %xmm10",
    "movdqu 208(%rsp), %xmm9",
    "movdqu 192(%rsp), %xmm8",
    "movdqu 176(%rsp), %xmm7",
    "movdqu 160(%rsp), %xmm6",
    "movdqu 144(%rsp), %xmm5",
    "movdqu 128(%rsp), %xmm4",
    "movdqu 112(%rsp), %xmm3",
    "movdqu 96(%rsp), %xmm2",
    "movdqu 80(%rsp), %xmm1",
    "movdqu 64(%rsp), %xmm0",
    "movq 56(%rsp), %r11",
    "movq 48(%rsp), %r10",
    "movq 40(%rsp), %r9",
    "movq 32(%rsp), %r8",
    "movq 24(%rsp), %rcx",
    "movq 16(%rsp), %rdx",
    "movq 8(%rsp), %rsi",
    "movq 0(%rsp), %rdi",
    "movq %rbp, %rsp",
    "popq %rbp",
    "retq",
    options(att_syntax)
);
