//! Windows: the MSVC ABI, and the names of the MinGW ABI (goofi's C front).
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
#[path = "../../../../objload/src/places.rs"]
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
    // MinGW: the unwinder of libgcc and its stack probe.
    #[cfg(target_env = "gnu")]
    extern "C" {
        pub fn _Unwind_Resume();
        pub fn ___chkstk_ms();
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
        #[cfg(target_env = "gnu")]
        b"_Unwind_Resume" => c::_Unwind_Resume as *const c_void,
        #[cfg(target_env = "gnu")]
        b"___chkstk_ms" => c::___chkstk_ms as *const c_void,
        name => builtins::lend(name),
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

/// Windows: the builtins LLVM calls by name for 128-bit integers and `powi` (`__udivti3` and the
/// rest; the loader's base list holds the same names), and the reentrant gamma. No DLL of the system exports them.
mod builtins {
    lend! {
        __powisf2 __powidf2 __divti3 __modti3 __udivti3 __umodti3 __muloti4
        __floattisf __floattidf __floatuntisf __floatuntidf __fixsfti __fixdfti __fixunssfti __fixunsdfti
        // r8/J: std's `ln_gamma` calls these on every target; the C runtime of Windows has no
        // reentrant gamma, and compiler_builtins defines both.
        lgamma_r lgammaf_r
    }
}

/// The name of the system function at `ip`: Windows has none without a symbol file.
pub fn system_name(_ip: usize) -> Option<String> {
    None
}

/// Every return address of the calling thread's stack, innermost first, while `f` says go on.
/// The unwinder walks node frames through the tables the loader registered.
pub fn frames(f: &mut dyn FnMut(usize) -> bool) {
    #[link(name = "kernel32")]
    extern "system" {
        fn RtlCaptureStackBackTrace(skip: u32, count: u32, frames: *mut *mut c_void, hash: *mut u32) -> u16;
    }
    let mut buf = [std::ptr::null_mut(); 64];
    // SAFETY: a buffer of 64 pointers; the system walks the stack with the registered tables.
    let n = unsafe { RtlCaptureStackBackTrace(0, buf.len() as u32, buf.as_mut_ptr(), std::ptr::null_mut()) };
    for ip in &buf[..n as usize] {
        if !f(*ip as usize) {
            break;
        }
    }
}
