//! objload: link ONE relocatable object file into the running process, in memory.
//!
//! The object is what `rustc --emit=obj` makes from a node file. It is not a library: no linker
//! made it, and the operating system's loader never sees it. Its undefined symbols are resolved
//! against the exports of the runtime library that goofi ships (std and the SDK in one dynamic
//! library), then against a fixed list of C symbols.
//!
//! One backend for each object format: `elf` (Linux x86-64), `coff` (Windows x86-64). The
//! backends share only the byte reader and the page arithmetic in this file.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod elf;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod tls;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use elf::{Image, Runtime};

// The COFF linker is plain byte work and builds everywhere, so a Linux test can link the objects
// rustc makes for Windows against made-up addresses. Only `coff::os` needs Windows.
pub mod coff;
#[cfg(all(windows, target_arch = "x86_64"))]
pub use coff::os::{Image, Runtime};

/// What one load did, for a log line and for the tests.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// Bytes mapped: text, read-only data, writable data.
    pub text: usize,
    pub ro: usize,
    pub rw: usize,
    pub sections: usize,
    pub relocations: usize,
    /// Symbols taken from the runtime library, and from the C symbol list.
    pub from_runtime: usize,
    pub from_system: usize,
    pub got_slots: usize,
    pub stubs: usize,
    pub unwind_entries: usize,
    /// Bytes of thread-local storage the object declares for each thread.
    pub tls: usize,
    /// Why the image is never unmapped, when it is not.
    pub pinned: Option<String>,
}

pub(crate) const PAGE: usize = 4096;

pub(crate) fn up(n: usize, align: usize) -> usize {
    let a = align.max(1);
    n.div_ceil(a) * a
}

/// A bounds-checked little-endian reader: a cached object that is cut short is an error, never
/// a read past the end.
#[derive(Clone, Copy)]
pub(crate) struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn at(&self, off: usize, len: usize) -> Result<&'a [u8], String> {
        self.0.get(off..off.checked_add(len).ok_or("offset overflow")?).ok_or_else(|| format!("the object is cut short at {off:#x}+{len:#x}"))
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn u8(&self, off: usize) -> Result<u8, String> {
        Ok(self.at(off, 1)?[0])
    }
    pub fn u16(&self, off: usize) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.at(off, 2)?.try_into().unwrap()))
    }
    pub fn u32(&self, off: usize) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.at(off, 4)?.try_into().unwrap()))
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn u64(&self, off: usize) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.at(off, 8)?.try_into().unwrap()))
    }
    pub fn cstr(&self, off: usize) -> Result<&'a str, String> {
        let tail = self.0.get(off..).ok_or("string offset past the end")?;
        let end = tail.iter().position(|b| *b == 0).ok_or("unterminated string")?;
        std::str::from_utf8(&tail[..end]).map_err(|e| e.to_string())
    }
}

/// The symbols a node object may take from outside the runtime library: the C functions that
/// rustc and LLVM emit calls to (memory, math, unwinding, thread-local access). Anything else is
/// a refusal: an object that names `system` or `dlopen` did not come from a safe node file.
pub fn system_symbol(name: &str, windows: bool) -> bool {
    const EXACT: &[&str] = &[
        "memcpy", "memmove", "memset", "memcmp", "bcmp", "strlen",
        "_Unwind_Resume", "__tls_get_addr",
        // compiler-rt builtins that LLVM calls by name
        "__powisf2", "__powidf2", "__divti3", "__modti3", "__udivti3", "__umodti3", "__muloti4",
        "__floattisf", "__floattidf", "__floatuntisf", "__floatuntidf", "__fixsfti", "__fixdfti", "__fixunssfti", "__fixunsdfti",
        // Windows: stack probe, C++ frame handler, the type_info vtable of a catch
        "__chkstk", "___chkstk_ms", "__CxxFrameHandler3", "__CxxFrameHandler4", "??_7type_info@@6B@", "_fltused", "_tls_index",
        "__C_specific_handler", "__gxx_personality_seh0", "_GCC_specific_handler",
    ];
    // The C math library: every function LLVM lowers a float intrinsic to, with its `f` form.
    const MATH: &[&str] = &[
        "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "ceil", "copysign", "cos", "cosh", "erf", "erfc", "exp", "exp10",
        "exp2", "expm1", "fabs", "fdim", "floor", "fma", "fmax", "fmin", "fmod", "frexp", "hypot", "ldexp", "lgamma", "lgamma_r", "log",
        "log10", "log1p", "log2", "modf", "nearbyint", "pow", "remainder", "rint", "round", "roundeven", "scalbn", "sin", "sincos", "sinh",
        "sqrt", "tan", "tanh", "tgamma", "trunc",
    ];
    // Windows: the system functions that std's inline and generic code calls by name (the heap
    // behind `Box` and `Vec`, the wait behind `Mutex`, the key behind a `thread_local!` of the
    // GNU target). Safe Rust cannot name them; they arrive only through std.
    const WIN32: &[&str] = &[
        "HeapAlloc", "HeapFree", "HeapReAlloc", "GetProcessHeap", "GetLastError", "SetLastError", "CloseHandle",
        "WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll", "TlsGetValue", "TlsSetValue",
        // The names the C runtime of Windows gives to `hypot`.
        "_hypot", "_hypotf",
    ];
    if windows && WIN32.contains(&name) {
        return true;
    }
    EXACT.contains(&name) || MATH.contains(&name) || name.strip_suffix('f').is_some_and(|base| MATH.contains(&base))
}

/// Why an image that takes `name` from the runtime can leave code running, or a pointer into
/// itself, after its node is gone: such an image stays mapped for the life of the process.
pub(crate) fn outlives(name: &str) -> Option<&'static str> {
    // v0 mangling spells a path as length-prefixed identifiers.
    let has = |parts: &[&str]| parts.iter().all(|p| name.contains(&format!("{}{p}", p.len())));
    if has(&["std", "thread"]) && (name.contains("spawn") || name.contains("Builder") || name.contains("6Thread3new")) {
        return Some("it can start a thread, which may run its code after the node is dropped");
    }
    if has(&["std", "thread_local"]) || name == "__cxa_thread_atexit_impl" {
        return Some("it registers a thread-local destructor");
    }
    if has(&["std", "panicking"]) && (name.contains("set_hook") || name.contains("take_hook")) {
        return Some("it sets the panic hook");
    }
    None
}
