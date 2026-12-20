//! Linux and macOS.

/// A forward (see `os::forward!`), x86-64 of the System V convention: rdi, rsi, rdx, rcx, r8,
/// r9 and xmm0 to xmm7 carry arguments (rdi the address of a result); r11 is scratch.
#[cfg(target_arch = "x86_64")]
macro_rules! forward {
    ($name:ident, $on:path) => {
        /// A forward of a std function the loader binds here: it gives the caller to the hold code, then jumps to std.
        ///
        /// # Safety
        ///
        /// Only an image the loader linked calls it, with the arguments of the std function.
        #[unsafe(naked)]
        #[no_mangle]
        pub unsafe extern "C" fn $name() {
            core::arch::naked_asm!(
                "push rdi",
                "push rsi",
                "push rdx",
                "push rcx",
                "push r8",
                "push r9",
                "sub rsp, 136",
                "movdqu [rsp], xmm0",
                "movdqu [rsp + 16], xmm1",
                "movdqu [rsp + 32], xmm2",
                "movdqu [rsp + 48], xmm3",
                "movdqu [rsp + 64], xmm4",
                "movdqu [rsp + 80], xmm5",
                "movdqu [rsp + 96], xmm6",
                "movdqu [rsp + 112], xmm7",
                "mov rdi, [rsp + 184]",
                "call {on}",
                "mov r11, rax",
                "movdqu xmm7, [rsp + 112]",
                "movdqu xmm6, [rsp + 96]",
                "movdqu xmm5, [rsp + 80]",
                "movdqu xmm4, [rsp + 64]",
                "movdqu xmm3, [rsp + 48]",
                "movdqu xmm2, [rsp + 32]",
                "movdqu xmm1, [rsp + 16]",
                "movdqu xmm0, [rsp]",
                "add rsp, 136",
                "pop r9",
                "pop r8",
                "pop rcx",
                "pop rdx",
                "pop rsi",
                "pop rdi",
                "jmp r11",
                on = sym $on,
            )
        }
    };
}

/// Linux: the C math library, which a node object calls (`sinf`, `powf`) and this library's own
/// code does not. One use keeps it a dependency of this library (the linker drops a library
/// nothing uses), so its symbols are found through this library's handle.
#[cfg(target_os = "linux")]
mod math {
    extern "C" {
        fn sinf(x: f32) -> f32;
    }
    #[used]
    static KEEP: unsafe extern "C" fn(f32) -> f32 = sinf;
}

/// Linux on AArch64: the out-of-line atomics rustc calls (`__aarch64_cas8_acq` and the rest).
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
mod atomics {

    // Every operation, size and order the builtins define (16 bytes for `cas` only).
    lend! {
        __aarch64_cas1_relax __aarch64_cas1_acq __aarch64_cas1_rel __aarch64_cas1_acq_rel
        __aarch64_cas2_relax __aarch64_cas2_acq __aarch64_cas2_rel __aarch64_cas2_acq_rel
        __aarch64_cas4_relax __aarch64_cas4_acq __aarch64_cas4_rel __aarch64_cas4_acq_rel
        __aarch64_cas8_relax __aarch64_cas8_acq __aarch64_cas8_rel __aarch64_cas8_acq_rel
        __aarch64_cas16_relax __aarch64_cas16_acq __aarch64_cas16_rel __aarch64_cas16_acq_rel
        __aarch64_swp1_relax __aarch64_swp1_acq __aarch64_swp1_rel __aarch64_swp1_acq_rel
        __aarch64_swp2_relax __aarch64_swp2_acq __aarch64_swp2_rel __aarch64_swp2_acq_rel
        __aarch64_swp4_relax __aarch64_swp4_acq __aarch64_swp4_rel __aarch64_swp4_acq_rel
        __aarch64_swp8_relax __aarch64_swp8_acq __aarch64_swp8_rel __aarch64_swp8_acq_rel
        __aarch64_ldadd1_relax __aarch64_ldadd1_acq __aarch64_ldadd1_rel __aarch64_ldadd1_acq_rel
        __aarch64_ldadd2_relax __aarch64_ldadd2_acq __aarch64_ldadd2_rel __aarch64_ldadd2_acq_rel
        __aarch64_ldadd4_relax __aarch64_ldadd4_acq __aarch64_ldadd4_rel __aarch64_ldadd4_acq_rel
        __aarch64_ldadd8_relax __aarch64_ldadd8_acq __aarch64_ldadd8_rel __aarch64_ldadd8_acq_rel
        __aarch64_ldclr1_relax __aarch64_ldclr1_acq __aarch64_ldclr1_rel __aarch64_ldclr1_acq_rel
        __aarch64_ldclr2_relax __aarch64_ldclr2_acq __aarch64_ldclr2_rel __aarch64_ldclr2_acq_rel
        __aarch64_ldclr4_relax __aarch64_ldclr4_acq __aarch64_ldclr4_rel __aarch64_ldclr4_acq_rel
        __aarch64_ldclr8_relax __aarch64_ldclr8_acq __aarch64_ldclr8_rel __aarch64_ldclr8_acq_rel
        __aarch64_ldeor1_relax __aarch64_ldeor1_acq __aarch64_ldeor1_rel __aarch64_ldeor1_acq_rel
        __aarch64_ldeor2_relax __aarch64_ldeor2_acq __aarch64_ldeor2_rel __aarch64_ldeor2_acq_rel
        __aarch64_ldeor4_relax __aarch64_ldeor4_acq __aarch64_ldeor4_rel __aarch64_ldeor4_acq_rel
        __aarch64_ldeor8_relax __aarch64_ldeor8_acq __aarch64_ldeor8_rel __aarch64_ldeor8_acq_rel
        __aarch64_ldset1_relax __aarch64_ldset1_acq __aarch64_ldset1_rel __aarch64_ldset1_acq_rel
        __aarch64_ldset2_relax __aarch64_ldset2_acq __aarch64_ldset2_rel __aarch64_ldset2_acq_rel
        __aarch64_ldset4_relax __aarch64_ldset4_acq __aarch64_ldset4_rel __aarch64_ldset4_acq_rel
        __aarch64_ldset8_relax __aarch64_ldset8_acq __aarch64_ldset8_rel __aarch64_ldset8_acq_rel
    }
}

/// The address of a C symbol that this system's objects alone name, or null.
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub use atomics::lend;

/// The address of a C symbol that this system's objects alone name, or null: there is none.
#[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
pub fn lend(_name: &[u8]) -> *const std::ffi::c_void {
    std::ptr::null()
}
