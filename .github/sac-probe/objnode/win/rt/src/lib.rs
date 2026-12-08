//! The runtime library of the probe: std and the SDK in ONE Rust dylib, as goofi would ship and
//! sign it. A node object takes every Rust symbol it does not define from this library's exports,
//! and the few C symbols rustc emits calls to from `goofi_rt_c_symbol`: the copies this library
//! itself links, so a panic is thrown and its frames are handled by one C runtime.

pub extern crate probe_sdk;

pub mod emutls;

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
    #[cfg(target_env = "gnu")]
    extern "C" {
        pub fn _Unwind_Resume();
        pub fn ___chkstk_ms();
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
        #[cfg(target_env = "msvc")]
        b"__CxxFrameHandler3" => c::__CxxFrameHandler3 as *const c_void,
        #[cfg(target_env = "msvc")]
        b"__chkstk" => c::__chkstk as *const c_void,
        #[cfg(target_env = "msvc")]
        b"??_7type_info@@6B@" => std::ptr::addr_of!(c::TYPE_INFO_VTABLE).cast(),
        #[cfg(target_env = "gnu")]
        b"_Unwind_Resume" => c::_Unwind_Resume as *const c_void,
        #[cfg(target_env = "gnu")]
        b"___chkstk_ms" => c::___chkstk_ms as *const c_void,
        _ => std::ptr::null(),
    }
}

/// The build tag: a symbol whose NAME is this build of the runtime library. The wrapper that
/// goofi writes around a node file names it, so an object that was compiled against another
/// build does not link: Rust symbol names alone do not change when the SDK's code changes.
#[export_name = "probe_rt_tag_v1"]
pub static RT_TAG: u8 = 1;

/// A panic in a node is an answer of the call, not a line on the console.
#[no_mangle]
pub extern "C" fn probe_rt_quiet() {
    std::panic::set_hook(Box::new(|_| {}));
}
