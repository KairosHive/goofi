//! What one system gives this library and another does not: the C names it lends to a node
//! beside those of every system (`lend`), the walk of a stack (`frames`), the name of a system
//! function (`system_name`), what its thread-locals need, and the calling convention of a
//! forward (`forward!`). One file for Windows and one for the Unix systems, with the same names
//! in each; no other file of this library names a system.

/// Symbols this library links from the compiler builtins and does not export, and `lend`: the
/// address of one by its name, or null.
#[cfg(any(windows, all(target_os = "linux", target_arch = "aarch64")))]
macro_rules! lend {
    ($($name:ident)*) => {
        extern "C" {
            $(fn $name();)*
        }
        pub fn lend(name: &[u8]) -> *const std::ffi::c_void {
            $(if name == stringify!($name).as_bytes() {
                return $name as *const std::ffi::c_void;
            })*
            std::ptr::null()
        }
    };
}

/// A forward: a function that an image calls in place of one of std, with std's arguments. It
/// calls `$on` with its own return address (a place in the image that called), then jumps to the
/// address `$on` answers with every argument register as it found it. So it holds for any
/// signature of the function it stands for, and it is never on the stack while that function
/// runs. `$on` is `extern "C"`: it cannot unwind.
///
/// AArch64, every system: x0 to x8 (x8 the address of a result) and v0 to v7 carry arguments;
/// x16 is the scratch register a veneer may use.
#[cfg(target_arch = "aarch64")]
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
                "stp x29, x30, [sp, #-16]!",
                "mov x29, sp",
                "sub sp, sp, #208",
                "stp x0, x1, [sp, #0]",
                "stp x2, x3, [sp, #16]",
                "stp x4, x5, [sp, #32]",
                "stp x6, x7, [sp, #48]",
                "str x8, [sp, #64]",
                "stp q0, q1, [sp, #80]",
                "stp q2, q3, [sp, #112]",
                "stp q4, q5, [sp, #144]",
                "stp q6, q7, [sp, #176]",
                "mov x0, x30",
                "bl {on}",
                "mov x16, x0",
                "ldp q6, q7, [sp, #176]",
                "ldp q4, q5, [sp, #144]",
                "ldp q2, q3, [sp, #112]",
                "ldp q0, q1, [sp, #80]",
                "ldr x8, [sp, #64]",
                "ldp x6, x7, [sp, #48]",
                "ldp x4, x5, [sp, #32]",
                "ldp x2, x3, [sp, #16]",
                "ldp x0, x1, [sp, #0]",
                "add sp, sp, #208",
                "ldp x29, x30, [sp], #16",
                "br x16",
                on = sym $on,
            )
        }
    };
}

#[macro_use]
#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod system;
pub use system::*;

// The two names of std by which an image starts a thread (see `hook::holds`).
forward!(goofi_rt_thread_start, crate::hook::holds::on_start);
forward!(goofi_rt_thread_enter, crate::hook::holds::on_enter);
