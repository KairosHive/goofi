//! Linux and macOS.
use std::ffi::c_void;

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
pub fn lend(_name: &[u8]) -> *const c_void {
    std::ptr::null()
}

/// The name of the system function at `ip`, when the system's loader knows one.
pub fn system_name(ip: usize) -> Option<String> {
    #[repr(C)]
    struct DlInfo {
        fname: *const std::ffi::c_char,
        fbase: *mut c_void,
        sname: *const std::ffi::c_char,
        saddr: *mut c_void,
    }
    extern "C" {
        fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32;
    }
    let mut info = DlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
    // SAFETY: dladdr fills `info` for an address of a loaded library and answers 0 otherwise.
    if unsafe { dladdr(ip as *const c_void, &mut info) } == 0 || info.sname.is_null() {
        return None;
    }
    // SAFETY: `sname` is a NUL-terminated name of the library's symbol table.
    Some(format!("{}+{:#x}", unsafe { std::ffi::CStr::from_ptr(info.sname) }.to_string_lossy(), ip - info.saddr as usize))
}

/// Every return address of the calling thread's stack, innermost first, while `f` says go on.
/// The unwinder walks node frames through the tables the loader registered.
pub fn frames(f: &mut dyn FnMut(usize) -> bool) {
    extern "C" {
        fn _Unwind_Backtrace(trace: extern "C" fn(*mut c_void, *mut c_void) -> i32, arg: *mut c_void) -> i32;
        fn _Unwind_GetIP(ctx: *mut c_void) -> usize;
    }
    extern "C" fn each(ctx: *mut c_void, arg: *mut c_void) -> i32 {
        // SAFETY: `arg` is the `&mut dyn FnMut` below, alive for the walk; `ctx` is the unwinder's.
        let f = unsafe { &mut *(arg as *mut &mut dyn FnMut(usize) -> bool) };
        // 0 is `_URC_NO_REASON` (go on), 5 `_URC_END_OF_STACK` (stop).
        if f(unsafe { _Unwind_GetIP(ctx) }) {
            0
        } else {
            5
        }
    }
    let mut f = f;
    // SAFETY: `each` reads `arg` as the closure reference for the length of this call.
    unsafe { _Unwind_Backtrace(each, &mut f as *mut &mut dyn FnMut(usize) -> bool as *mut c_void) };
}

/// The bridge function of ELF: `record` is (this function, module, offset), and glibc answers
/// the pair's address for the calling thread.
///
/// # Safety
/// `record` is a bridge record the node loader made from this library's own thread-local.
#[cfg(not(target_vendor = "apple"))]
#[no_mangle]
pub unsafe extern "C" fn goofi_rt_tls_bridge(record: *const u8) -> *mut u8 {
    extern "C" {
        fn __tls_get_addr(index: *const usize) -> *mut u8;
    }
    __tls_get_addr((record as *const usize).add(1))
}
