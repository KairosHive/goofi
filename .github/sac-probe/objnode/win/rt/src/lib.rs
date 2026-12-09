//! The runtime library of the probe: std and the SDK in ONE Rust dylib, as goofi would ship and
//! sign it. A node object takes every Rust symbol it does not define from this library's exports,
//! and the few C symbols rustc emits calls to from `goofi_rt_c_symbol`: the copies this library
//! itself links, so a panic is thrown and its frames are handled by one C runtime.

#![cfg_attr(feature = "counted-threads", feature(thread_spawn_hook))]

pub extern crate probe_sdk;

pub mod emutls;

/// Windows (MSVC): the place in this library's own thread-local block for node objects that
/// declare thread-locals of their own.
#[cfg(target_env = "msvc")]
pub mod arena;

use std::ffi::{c_char, c_void, CStr};

mod c {
    use std::ffi::{c_char, c_void};
    extern "C" {
        pub fn memcpy(to: *mut c_void, from: *const c_void, len: usize) -> *mut c_void;
        pub fn memmove(to: *mut c_void, from: *const c_void, len: usize) -> *mut c_void;
        pub fn memset(to: *mut c_void, byte: i32, len: usize) -> *mut c_void;
        pub fn memcmp(a: *const c_void, b: *const c_void, len: usize) -> i32;
        pub fn strlen(text: *const c_char) -> usize;
    }
    // MSVC: the C++ frame handler that rustc names in the unwind data of every function with a
    // destructor to run, the stack probe, and the `type_info` vtable of a `catch`.
    #[cfg(target_env = "msvc")]
    extern "C" {
        pub fn __CxxFrameHandler3();
        pub fn __chkstk();
        #[link_name = "\x01??_7type_info@@6B@"]
        pub static TYPE_INFO_VTABLE: *const u8;
    }
    // MinGW: the unwinder of libgcc and its stack probe.
    #[cfg(all(windows, target_env = "gnu"))]
    extern "C" {
        pub fn _Unwind_Resume();
        pub fn ___chkstk_ms();
    }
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

/// The address of a C symbol this library lends to a node object, or null. The loader asks only
/// for names on its own list (`objload::system_symbol`); this is the second list they must be on.
///
/// # Safety
/// `name` is a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn goofi_rt_c_symbol(name: *const c_char) -> *const c_void {
    match CStr::from_ptr(name).to_bytes() {
        b"memcpy" => c::memcpy as *const c_void,
        b"memmove" => c::memmove as *const c_void,
        b"memset" => c::memset as *const c_void,
        b"memcmp" => c::memcmp as *const c_void,
        b"strlen" => c::strlen as *const c_void,
        #[cfg(target_env = "msvc")]
        b"__CxxFrameHandler3" => c::__CxxFrameHandler3 as *const c_void,
        #[cfg(target_env = "msvc")]
        b"__chkstk" => c::__chkstk as *const c_void,
        #[cfg(target_env = "msvc")]
        b"??_7type_info@@6B@" => std::ptr::addr_of!(c::TYPE_INFO_VTABLE).cast(),
        #[cfg(all(windows, target_env = "gnu"))]
        b"_Unwind_Resume" => c::_Unwind_Resume as *const c_void,
        #[cfg(all(windows, target_env = "gnu"))]
        b"___chkstk_ms" => c::___chkstk_ms as *const c_void,
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        name => atomics::lend(name),
        #[cfg(not(all(target_os = "linux", target_arch = "aarch64")))]
        _ => std::ptr::null(),
    }
}

/// The build tag: a symbol whose NAME is this build of the runtime library (see `build.rs`).
/// The wrapper that goofi writes around a node file names it, so an object that was compiled
/// against another build is refused by name: Rust symbol names alone do not change when the
/// SDK's code changes.
pub mod tag {
    include!(concat!(env!("OUT_DIR"), "/tag.rs"));
}

/// The name of this build's tag symbol, for the build step that writes a node wrapper and for
/// the loader that checks an object's tag.
#[no_mangle]
pub extern "C" fn goofi_rt_build_tag() -> *const c_char {
    tag::TAG.as_ptr()
}

/// The one panic hook of the std all nodes share, its backtrace names, and the threads each
/// image started.
pub mod hook;

/// Linux on AArch64: the out-of-line atomics rustc calls (`__aarch64_cas8_acq` and the rest),
/// which this library links from the compiler builtins and does not export.
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
mod atomics {
    use std::ffi::c_void;

    macro_rules! lend {
        ($($name:ident)*) => {
            extern "C" {
                $(fn $name();)*
            }
            pub fn lend(name: &[u8]) -> *const c_void {
                $(if name == stringify!($name).as_bytes() {
                    return $name as *const c_void;
                })*
                std::ptr::null()
            }
        };
    }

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
