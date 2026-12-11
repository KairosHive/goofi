//! The runtime library of the probe: std and the SDK in ONE Rust dylib, as goofi would ship and
//! sign it. A node object takes every Rust symbol it does not define from this library's exports,
//! and the few C symbols rustc emits calls to from `goofi_rt_c_symbol`: the copies this library
//! itself links, so a panic is thrown and its frames are handled by one C runtime.

#![cfg_attr(all(feature = "c-glue", target_env = "msvc"), feature(c_variadic))]

// The SDK this library exports: the probe's, or with the feature `goofi` (the manifest that
// `win/sac-fragment.ps1` and `bench/bench.sh` write, which builds these sources in place) goofi's
// SDK and the crates its nodes call.
#[cfg(not(feature = "goofi"))]
pub extern crate probe_sdk;
#[cfg(feature = "goofi")]
pub extern crate goofi_core;
#[cfg(feature = "goofi")]
pub extern crate goofi_sdk;
#[cfg(feature = "goofi")]
pub extern crate libm;
#[cfg(feature = "goofi")]
pub extern crate realfft;
#[cfg(feature = "goofi")]
pub extern crate rustfft;

pub mod emutls;

/// The one panic hook of the std all nodes share, its backtrace names, and the holds that keep
/// an image mapped while its code can run.
pub mod hook;

/// What one system gives this library and another does not.
pub mod os;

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
        name => os::lend(name),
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
