//! The thread-locals of the runtime library (std's own) as an ELF object reaches them. On
//! x86-64 the object calls `__tls_get_addr` with glibc's pair, which [`locate`] finds: the
//! system's own function answers. On AArch64 the object calls through a TLS descriptor, whose
//! resolver is [`entry`].
use std::ffi::c_void;

/// The resolver of the image's TLS descriptors, where the processor has them.
pub(crate) fn entry() -> Option<usize> {
    #[cfg(target_arch = "aarch64")]
    {
        extern "C" {
            fn objload_tlsdesc();
        }
        Some(objload_tlsdesc as *const () as usize)
    }
    #[cfg(not(target_arch = "aarch64"))]
    None
}

/// The TLS descriptor's answer: the variable's offset from the thread pointer. `ti` is glibc's
/// pair (module id, offset) that the linker wrote.
#[cfg(target_arch = "aarch64")]
#[no_mangle]
unsafe extern "C" fn objload_tlsdesc_offset(ti: *const [usize; 2]) -> isize {
    extern "C" {
        fn __tls_get_addr(ti: *const [usize; 2]) -> *mut u8;
    }
    let tp: usize;
    std::arch::asm!("mrs {}, tpidr_el0", out(reg) tp, options(nomem, nostack, preserves_flags));
    (__tls_get_addr(ti) as usize).wrapping_sub(tp) as isize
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
