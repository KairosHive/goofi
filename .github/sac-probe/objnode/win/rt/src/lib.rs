//! The runtime library of the probe: std and the SDK in ONE Rust dylib, as goofi would ship and
//! sign it. A node object takes every Rust symbol it does not define from this library's exports,
//! and the few C symbols rustc emits calls to from `goofi_rt_c_symbol`: the copies this library
//! itself links, so a panic is thrown and its frames are handled by one C runtime.

#![cfg_attr(feature = "counted-threads", feature(thread_spawn_hook))]
#![cfg_attr(all(feature = "c-glue", target_env = "msvc"), feature(c_variadic))]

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
        // C objects of the MinGW ABI (goofi's C front on Windows): their stack probe. On x86-64
        // LLVM emits the same call for `___chkstk_ms` as for MSVC's `__chkstk` (RAX the size, the
        // caller moves RSP; measured: one code for both triples), and `__chkstk` changes only R10,
        // R11 and the flags, which hold nothing at a prologue's probe.
        #[cfg(all(target_env = "msvc", target_arch = "x86_64"))]
        b"___chkstk_ms" => c::__chkstk as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"fprintf" => glue::fprintf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"vfprintf" => glue::vfprintf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"printf" => glue::printf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"snprintf" => glue::snprintf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"vsnprintf" => glue::vsnprintf as *const c_void,
        // ---- r8/J begin: the other names MinGW-w64's headers declare and ucrtbase does not export ----
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"vprintf" => glue::vprintf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"frexpf" => glue::frexpf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"ldexpf" => glue::ldexpf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"hypotf" => glue::hypotf as *const c_void,
        #[cfg(all(target_env = "msvc", target_arch = "x86_64", feature = "c-glue"))]
        b"fabsf" => glue::fabsf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"sincos" => glue::sincos as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"sincosf" => glue::sincosf as *const c_void,
        #[cfg(all(target_env = "msvc", feature = "c-glue"))]
        b"gettimeofday" => glue::gettimeofday as *const c_void,
        // ---- r8/J end ----
        #[cfg(all(windows, target_env = "gnu"))]
        b"_Unwind_Resume" => c::_Unwind_Resume as *const c_void,
        #[cfg(all(windows, target_env = "gnu"))]
        b"___chkstk_ms" => c::___chkstk_ms as *const c_void,
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        name => atomics::lend(name),
        #[cfg(windows)]
        name => builtins::lend(name),
        #[cfg(not(any(windows, all(target_os = "linux", target_arch = "aarch64"))))]
        _ => std::ptr::null(),
    }
}

/// The stdio functions that the C runtime of Windows (ucrtbase) does not export: its headers make
/// each an inline call of one `__stdio_common_*` export, and MinGW-w64 puts that call in its
/// static library (`mingw/stdio/ucrt_fprintf.c` and its kin), which C objects of the MinGW ABI
/// name. The same bodies, with MinGW-w64's options (`ucrt___local_stdio_printf_options.c`).
#[cfg(all(target_env = "msvc", feature = "c-glue"))]
mod glue {
    use std::ffi::{c_char, c_int, c_void, VaList};

    extern "C" {
        fn __acrt_iob_func(index: u32) -> *mut c_void;
        fn __stdio_common_vfprintf(options: u64, file: *mut c_void, format: *const c_char, locale: *mut c_void, args: VaList) -> c_int;
        fn __stdio_common_vsprintf(options: u64, buf: *mut c_char, len: usize, format: *const c_char, locale: *mut c_void, args: VaList) -> c_int;
    }

    /// `_CRT_INTERNAL_PRINTF_LEGACY_WIDE_SPECIFIERS | _CRT_INTERNAL_PRINTF_STANDARD_ROUNDING`.
    const OPTIONS: u64 = 0x4 | 0x20;
    /// `_CRT_INTERNAL_PRINTF_STANDARD_SNPRINTF_BEHAVIOR`: C99 `snprintf`.
    const SNPRINTF: u64 = 0x2;

    pub unsafe extern "C" fn vfprintf(file: *mut c_void, format: *const c_char, args: VaList) -> c_int {
        __stdio_common_vfprintf(OPTIONS, file, format, std::ptr::null_mut(), args)
    }

    pub unsafe extern "C" fn fprintf(file: *mut c_void, format: *const c_char, args: ...) -> c_int {
        vfprintf(file, format, args)
    }

    pub unsafe extern "C" fn printf(format: *const c_char, args: ...) -> c_int {
        vfprintf(__acrt_iob_func(1), format, args)
    }

    pub unsafe extern "C" fn vsnprintf(buf: *mut c_char, len: usize, format: *const c_char, args: VaList) -> c_int {
        __stdio_common_vsprintf(OPTIONS | SNPRINTF, buf, len, format, std::ptr::null_mut(), args)
    }

    pub unsafe extern "C" fn snprintf(buf: *mut c_char, len: usize, format: *const c_char, args: ...) -> c_int {
        vsnprintf(buf, len, format, args)
    }

    // ---- r8/J begin ----
    pub unsafe extern "C" fn vprintf(format: *const c_char, args: VaList) -> c_int {
        vfprintf(__acrt_iob_func(1), format, args)
    }

    // The float forms that the headers of the C runtime of Windows make inline calls of the
    // `double` form (`corecrt_math.h`), and MinGW-w64 puts in its static library: the same bodies.
    // Each `double` result of a `float` argument is exact or rounds once, as in those headers.
    extern "C" {
        fn frexp(x: f64, exp: *mut c_int) -> f64;
        fn ldexp(x: f64, exp: c_int) -> f64;
        fn _hypot(x: f64, y: f64) -> f64;
        fn sin(x: f64) -> f64;
        fn cos(x: f64) -> f64;
        fn sinf(x: f32) -> f32;
        fn cosf(x: f32) -> f32;
    }

    pub unsafe extern "C" fn frexpf(x: f32, exp: *mut c_int) -> f32 {
        frexp(x as f64, exp) as f32
    }

    pub unsafe extern "C" fn ldexpf(x: f32, exp: c_int) -> f32 {
        ldexp(x as f64, exp) as f32
    }

    pub unsafe extern "C" fn hypotf(x: f32, y: f32) -> f32 {
        _hypot(x as f64, y as f64) as f32
    }

    #[cfg(target_arch = "x86_64")]
    pub extern "C" fn fabsf(x: f32) -> f32 {
        x.abs()
    }

    // MinGW-w64's GNU extension (`mingwex/math/sincos.c`): the two calls.
    pub unsafe extern "C" fn sincos(x: f64, s: *mut f64, c: *mut f64) {
        *s = sin(x);
        *c = cos(x);
    }

    pub unsafe extern "C" fn sincosf(x: f32, s: *mut f32, c: *mut f32) {
        *s = sinf(x);
        *c = cosf(x);
    }

    /// The `struct timeval` of Windows: two 32-bit `long`.
    #[repr(C)]
    pub struct Timeval {
        sec: c_int,
        usec: c_int,
    }

    // MinGW-w64's `gettimeofday` (`mingwex/gettimeofday.c`): the system time, no time zone.
    pub unsafe extern "C" fn gettimeofday(tv: *mut Timeval, _tz: *mut c_void) -> c_int {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        if !tv.is_null() {
            *tv = Timeval { sec: now.as_secs() as c_int, usec: now.subsec_micros() as c_int };
        }
        0
    }
    // ---- r8/J end ----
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

/// Windows: the builtins LLVM calls by name for 128-bit integers and `powi` (`__udivti3` and the
/// rest; the loader's base list holds the same names), and the reentrant gamma. No DLL of the system exports them.
#[cfg(windows)]
mod builtins {
    lend! {
        __powisf2 __powidf2 __divti3 __modti3 __udivti3 __umodti3 __muloti4
        __floattisf __floattidf __floatuntisf __floatuntidf __fixsfti __fixdfti __fixunssfti __fixunsdfti
        // r8/J: std's `ln_gamma` calls these on every target; the C runtime of Windows has no
        // reentrant gamma, and compiler_builtins defines both.
        lgamma_r lgammaf_r
    }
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
