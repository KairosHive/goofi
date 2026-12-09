//! macOS. A node's `thread_local!` compiles to a call through a descriptor of `__thread_vars`:
//! `desc->thunk(desc)` answers the variable's address for the calling thread (`TLVP`
//! relocations; on x86-64 `callq *(%rdi)`, on ARM64 `blr`). dyld fills the descriptors of an
//! image it maps: the thunk `tlv_get_addr`, a pthread key of the image, the variable's offset
//! in the image's per-thread block, which `tlv_get_addr` makes at a thread's first access from
//! the image's template and frees through the key's destructor at the thread's exit.
//!
//! The loader does the same for an image it maps ([`Key`]): a pthread key of the image's own,
//! and [`thunk`], which has the instructions of dyld's fast path (read the key's slot of the
//! thread's TSD, add the offset) and, on a null slot, makes the block from the image's template.
//! So a node's thread-local costs what a library's costs, a thread that existed before the load
//! gets its block at its first access, and a block is freed when its thread ends. The TSD read
//! is checked against `pthread_getspecific` when a key is made; if they ever differ, the
//! descriptors get the thunk that always asks `pthread_getspecific`.
//!
//! Order at thread exit: a node's thread-local destructor runs in std's list, which dyld's
//! terminator key runs (`_tlv_atexit`); that key is made when libSystem starts, so libpthread,
//! which cleans the keys in ascending order, runs it before the key of any image, dyld's or
//! this loader's, frees a block.

use std::ffi::c_void;
use std::sync::Mutex;

/// One image's thread-local blocks.
struct Entry {
    key: libc::pthread_key_t,
    template: usize,
    data: usize,
    size: usize,
    align: usize,
    /// Every block made and not freed: (the address the thunk answers from, the allocation).
    blocks: Vec<(usize, usize)>,
}

static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

fn entries() -> std::sync::MutexGuard<'static, Vec<Entry>> {
    ENTRIES.lock().unwrap_or_else(|e| e.into_inner())
}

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

/// The thunk's slow path: this thread has no block of the image yet (or the fast path is
/// not used). Make it from the template, then answer the variable's address.
#[no_mangle]
unsafe extern "C" fn objload_tlv_slow(desc: *const Desc) -> *mut u8 {
    let desc = &*desc;
    let key = desc.key as libc::pthread_key_t;
    let mut block = libc::pthread_getspecific(key) as usize;
    if block == 0 {
        let mut all = entries();
        let Some(e) = all.iter_mut().find(|e| e.key == key) else {
            // The image is gone: no node code can run here.
            std::process::abort();
        };
        let align = e.align.max(16);
        let mut base: *mut c_void = std::ptr::null_mut();
        if libc::posix_memalign(&mut base, align, e.size.max(1)) != 0 {
            std::process::abort();
        }
        std::ptr::copy_nonoverlapping(e.template as *const u8, base as *mut u8, e.data);
        std::ptr::write_bytes((base as *mut u8).add(e.data), 0, e.size - e.data);
        block = base as usize;
        e.blocks.push((block, block));
        drop(all);
        libc::pthread_setspecific(key, block as *const c_void);
    }
    (block + desc.offset) as *mut u8
}

/// The key's destructor: the thread ends, its block goes.
unsafe extern "C" fn destroy(block: *mut c_void) {
    let mut all = entries();
    for e in all.iter_mut() {
        if let Some(i) = e.blocks.iter().position(|b| b.0 == block as usize) {
            let (_, base) = e.blocks.swap_remove(i);
            libc::free(base as *mut c_void);
            return;
        }
    }
}

/// The pthread key of one image, and its thunk.
pub(crate) struct Key {
    key: libc::pthread_key_t,
    thunk: usize,
    kept: bool,
}

impl Key {
    /// A key for an image whose template is `data` initial bytes at `template` followed by
    /// zeroes up to `size`, with alignment `align`.
    pub fn new(template: usize, data: usize, size: usize, align: usize) -> Result<Key, String> {
        let mut key = 0;
        // SAFETY: a key with this module's destructor; the checks write and clear its own slot.
        unsafe {
            if libc::pthread_key_create(&mut key, Some(destroy)) != 0 {
                return Err(format!("pthread_key_create: {}", std::io::Error::last_os_error()));
            }
            // The fast path reads the TSD slot the way dyld's thunk does: check it once.
            let probe = &key as *const _ as usize;
            libc::pthread_setspecific(key, probe as *const c_void);
            let fast = objload_tsd_read(key as usize) == probe && libc::pthread_getspecific(key) as usize == probe;
            libc::pthread_setspecific(key, std::ptr::null());
            let thunk = if fast { objload_tlv_thunk as *const () as usize } else { objload_tlv_slow_entry as *const () as usize };
            entries().push(Entry { key, template, data, size, align, blocks: Vec::new() });
            Ok(Key { key, thunk, kept: false })
        }
    }

    pub fn thunk(&self) -> usize {
        self.thunk
    }

    pub fn key(&self) -> usize {
        self.key as usize
    }

    /// Never delete the key: a thread may still run a destructor of the image.
    pub fn keep(&mut self) {
        self.kept = true;
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        // SAFETY: libpthread's key delete clears the key's slot in every thread
        // (`pthread_key_delete` in libpthread's `pthread_tsd.c`), so no thread finds a block
        // after this; the blocks are freed here, as no code of the image runs any more.
        unsafe {
            libc::pthread_key_delete(self.key);
            let mut all = entries();
            if let Some(i) = all.iter().position(|e| e.key == self.key) {
                for (_, base) in all.swap_remove(i).blocks {
                    libc::free(base as *mut c_void);
                }
            }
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
