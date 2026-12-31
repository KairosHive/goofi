//! goofi's runtime library: std, the SDK and the crates a node may use, as ONE Rust `dylib`.
//! A node is objects that one `rustc --emit=obj` call makes (`goofi_build`); the loader links
//! them in memory, and every Rust symbol they do not define comes from this library's exports.
//! The few C symbols rustc emits calls to come from `goofi_rt_c_symbol`: the copies this library
//! itself links, so a panic is thrown and its frames are handled by one C runtime. This file
//! alone names a system: the C names one system's objects call and another's do not.

pub extern crate goofi_core;
pub extern crate goofi_sdk;
pub extern crate libm;
pub extern crate realfft;
pub extern crate rustfft;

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
}

/// The address of a C symbol this library lends to a node object, or null.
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
        name => lend(name),
    }
}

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

// Linux on AArch64: the out-of-line atomics rustc calls, every operation, size and order the
// builtins define (16 bytes for `cas` only).
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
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

/// The C names of this system alone: there is none.
#[cfg(not(any(windows, all(target_os = "linux", target_arch = "aarch64"))))]
fn lend(_name: &[u8]) -> *const c_void {
    std::ptr::null()
}

// MSVC: the C++ frame handler that rustc names in the unwind data of every function with a
// destructor to run, the stack probe, and the `type_info` vtable of a `catch`.
#[cfg(target_env = "msvc")]
extern "C" {
    fn __CxxFrameHandler3();
    fn __chkstk();
    #[link_name = "\x01??_7type_info@@6B@"]
    static TYPE_INFO_VTABLE: *const u8;
}

/// The C names of Windows alone.
#[cfg(windows)]
fn lend(name: &[u8]) -> *const c_void {
    match name {
        #[cfg(target_env = "msvc")]
        b"__CxxFrameHandler3" => __CxxFrameHandler3 as *const c_void,
        #[cfg(target_env = "msvc")]
        b"__chkstk" => __chkstk as *const c_void,
        #[cfg(target_env = "msvc")]
        b"??_7type_info@@6B@" => std::ptr::addr_of!(TYPE_INFO_VTABLE).cast(),
        name => builtins::lend(name),
    }
}

/// Windows: the builtins LLVM calls by name for 128-bit integers and `powi`, and the reentrant
/// gamma std's `ln_gamma` calls. No DLL of the system exports them.
#[cfg(windows)]
mod builtins {
    lend! {
        __powisf2 __powidf2 __divti3 __modti3 __udivti3 __umodti3 __muloti4
        __floattisf __floattidf __floatuntisf __floatuntidf __fixsfti __fixdfti __fixunssfti __fixunsdfti
        lgamma_r lgammaf_r
    }
}

/// The build tag: a symbol whose NAME is this build of the runtime library (see `build.rs`).
/// The wrapper that goofi writes around a node file names it, so an object that was compiled
/// against another build is refused by name: Rust symbol names alone do not change when the
/// SDK's code changes.
pub mod tag {
    include!(concat!(env!("OUT_DIR"), "/tag.rs"));
}

/// How this build lays a frame out, for the program that opens it ([`goofi_core::LAYOUT`]).
#[no_mangle]
pub extern "C" fn goofi_rt_layout() -> u64 {
    goofi_core::LAYOUT
}

/// The name of this build's tag symbol, for the build step that writes a node wrapper and for
/// the loader that checks an object's tag.
#[no_mangle]
pub extern "C" fn goofi_rt_build_tag() -> *const c_char {
    tag::TAG.as_ptr()
}
