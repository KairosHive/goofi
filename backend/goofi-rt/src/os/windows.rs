//! Windows, the MSVC ABI.
use std::ffi::c_void;

/// A forward (see `os::forward!`), x86-64 of Windows: rcx, rdx, r8, r9 and xmm0 to xmm3 carry
/// arguments (rcx the address of a result); a call takes 32 bytes of home space; r11 is scratch.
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
                "push rcx",
                "push rdx",
                "push r8",
                "push r9",
                "sub rsp, 104",
                "movdqu [rsp + 32], xmm0",
                "movdqu [rsp + 48], xmm1",
                "movdqu [rsp + 64], xmm2",
                "movdqu [rsp + 80], xmm3",
                "mov rcx, [rsp + 136]",
                "call {on}",
                "mov r11, rax",
                "movdqu xmm3, [rsp + 80]",
                "movdqu xmm2, [rsp + 64]",
                "movdqu xmm1, [rsp + 48]",
                "movdqu xmm0, [rsp + 32]",
                "add rsp, 104",
                "pop r9",
                "pop r8",
                "pop rdx",
                "pop rcx",
                "jmp r11",
                on = sym $on,
            )
        }
    };
}

/// MSVC: the place in this library's own thread-local block for node objects that declare
/// thread-locals of their own.
#[cfg(target_env = "msvc")]
#[path = "arena.rs"]
pub mod arena;
#[path = "../places.rs"]
mod places;

mod c {
    // MSVC: the C++ frame handler that rustc names in the unwind data of every function with a
    // destructor to run, the stack probe, and the `type_info` vtable of a `catch`.
    #[cfg(target_env = "msvc")]
    extern "C" {
        pub fn __CxxFrameHandler3();
        pub fn __chkstk();
        #[link_name = "\x01??_7type_info@@6B@"]
        pub static TYPE_INFO_VTABLE: *const u8;
    }
}

/// The address of a C symbol that this system's objects alone name, or null.
pub fn lend(name: &[u8]) -> *const c_void {
    match name {
        #[cfg(target_env = "msvc")]
        b"__CxxFrameHandler3" => c::__CxxFrameHandler3 as *const c_void,
        #[cfg(target_env = "msvc")]
        b"__chkstk" => c::__chkstk as *const c_void,
        #[cfg(target_env = "msvc")]
        b"??_7type_info@@6B@" => std::ptr::addr_of!(c::TYPE_INFO_VTABLE).cast(),
        name => builtins::lend(name),
    }
}

/// Windows: the builtins LLVM calls by name for 128-bit integers and `powi` (`__udivti3` and the
/// rest; the loader's base list holds the same names), and the reentrant gamma. No DLL of the system exports them.
mod builtins {
    lend! {
        __powisf2 __powidf2 __divti3 __modti3 __udivti3 __umodti3 __muloti4
        __floattisf __floattidf __floatuntisf __floatuntidf __fixsfti __fixdfti __fixunssfti __fixunsdfti
        // std's `ln_gamma` calls these on every target; the C runtime of Windows has no
        // reentrant gamma, and compiler_builtins defines both.
        lgamma_r lgammaf_r
    }
}
