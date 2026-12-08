//! objload: link the relocatable objects of ONE crate into the running process, in memory.
//!
//! The objects are what `rustc --emit=obj` makes from a node file. They are not a library: no
//! linker made them, and the operating system's loader never sees them. Their undefined symbols
//! are resolved against the exports of the runtime library that goofi ships (std and the SDK in
//! one dynamic library), then against a fixed list of C symbols.
//!
//! One backend for each object format. Each has a portable part (`Plan`: parse, lay out,
//! relocate into a buffer for a given address) that builds on every system, so a Linux test can
//! link the objects of every target against made-up addresses, and an `os` part (memory, page
//! protection, instruction cache, unwind registration) for its own system:
//! - `elf`: Linux, x86-64 and AArch64
//! - `coff`: Windows, x86-64 and ARM64
//! - `macho`: macOS, x86-64 and ARM64

pub mod coff;
pub mod elf;
pub mod macho;

#[cfg(target_os = "linux")]
mod tls;

#[cfg(target_os = "linux")]
pub use elf::os::{Image, Runtime};

#[cfg(windows)]
pub use coff::os::{Image, Runtime};

#[cfg(target_os = "macos")]
pub use macho::os::{Image, Runtime};

/// The processor an object is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X86_64,
    Aarch64,
}

/// The system whose C names an object may use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum System {
    Linux,
    Windows,
    Macos,
}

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
    /// Far-call stubs (x86-64) or veneers (AArch64) the image needed.
    pub stubs: usize,
    pub unwind_entries: usize,
    /// Mach-O: functions that have compact unwind info and no FDE (0 is required: this loader
    /// registers FDEs only).
    pub no_dwarf: usize,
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
    pub fn u8(&self, off: usize) -> Result<u8, String> {
        Ok(self.at(off, 1)?[0])
    }
    pub fn u16(&self, off: usize) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.at(off, 2)?.try_into().unwrap()))
    }
    pub fn u32(&self, off: usize) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.at(off, 4)?.try_into().unwrap()))
    }
    pub fn u64(&self, off: usize) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.at(off, 8)?.try_into().unwrap()))
    }
    pub fn cstr(&self, off: usize) -> Result<&'a str, String> {
        let tail = self.0.get(off..).ok_or("string offset past the end")?;
        let end = tail.iter().position(|b| *b == 0).ok_or("unterminated string")?;
        std::str::from_utf8(&tail[..end]).map_err(|e| e.to_string())
    }
}

/// Read and write the image buffer that a `Plan` fills: every access is bounds-checked, so a
/// relocation that names a place outside its section is an error, never a write past the end.
pub(crate) struct Buf<'a>(pub &'a mut [u8]);

impl Buf<'_> {
    fn slot<const N: usize>(&mut self, at: usize) -> Result<&mut [u8; N], String> {
        self.0.get_mut(at..at.checked_add(N).ok_or("offset overflow")?).map(|s| s.try_into().unwrap()).ok_or_else(|| format!("a relocation at {at:#x} is outside the image"))
    }
    pub fn r32(&mut self, at: usize) -> Result<u32, String> {
        Ok(u32::from_le_bytes(*self.slot::<4>(at)?))
    }
    pub fn r64(&mut self, at: usize) -> Result<u64, String> {
        Ok(u64::from_le_bytes(*self.slot::<8>(at)?))
    }
    pub fn w32(&mut self, at: usize, v: u32) -> Result<(), String> {
        *self.slot::<4>(at)? = v.to_le_bytes();
        Ok(())
    }
    pub fn w64(&mut self, at: usize, v: u64) -> Result<(), String> {
        *self.slot::<8>(at)? = v.to_le_bytes();
        Ok(())
    }
    pub fn put(&mut self, at: usize, bytes: &[u8]) -> Result<(), String> {
        self.0.get_mut(at..at + bytes.len()).ok_or("a copy past the image")?.copy_from_slice(bytes);
        Ok(())
    }
}

/// AArch64 instruction fields, shared by the ELF, COFF and Mach-O backends.
pub(crate) mod a64 {
    /// A far branch: `ldr x16, #8; br x16; .quad target`. x16 is the intra-procedure-call
    /// scratch register that the AArch64 calling convention gives a linker veneer.
    pub const VENEER: [u8; 8] = [0x50, 0x00, 0x00, 0x58, 0x00, 0x02, 0x1f, 0xd6];

    fn fits(v: i64, bits: u32) -> bool {
        v >= -(1 << (bits - 1)) && v < (1 << (bits - 1))
    }

    /// `B`/`BL`: a 26-bit word offset, +-128 MiB.
    pub fn branch26(insn: u32, delta: i64) -> Option<u32> {
        (delta & 3 == 0 && fits(delta >> 2, 26)).then_some((insn & 0xfc00_0000) | ((delta >> 2) as u32 & 0x03ff_ffff))
    }

    /// `ADRP`: the page delta, +-4 GiB.
    pub fn adrp(insn: u32, target: u64, place: u64) -> Option<u32> {
        let pages = ((target & !0xfff) as i64).wrapping_sub((place & !0xfff) as i64) >> 12;
        fits(pages, 21).then(|| {
            let imm = pages as u32 & 0x1f_ffff;
            (insn & 0x9f00_001f) | ((imm & 3) << 29) | ((imm >> 2) << 5)
        })
    }

    /// `ADR`: a byte delta, +-1 MiB.
    pub fn adr(insn: u32, delta: i64) -> Option<u32> {
        fits(delta, 21).then(|| {
            let imm = delta as u32 & 0x1f_ffff;
            (insn & 0x9f00_001f) | ((imm & 3) << 29) | ((imm >> 2) << 5)
        })
    }

    /// The 12-bit unsigned immediate of `ADD` or of a load or store, scaled by the access size.
    /// For a load or store the scale is read from the instruction; `ADD` has none.
    pub fn lo12(insn: u32, value: u64) -> Option<u32> {
        let low = (value & 0xfff) as u32;
        let is_ldst = insn & 0x3b00_0000 == 0x3900_0000;
        let shift = if is_ldst {
            let size = insn >> 30;
            // A 128-bit vector load or store: size 0 with opc bit 23 set.
            if size == 0 && insn & 0x0480_0000 == 0x0480_0000 { 4 } else { size }
        } else {
            0
        };
        (low & ((1 << shift) - 1) == 0).then(|| (insn & 0xffc0_03ff) | ((low >> shift) << 10))
    }

    /// `ADD` with the high 12 bits of a 24-bit value (shift 12 is in the instruction already).
    pub fn hi12(insn: u32, value: u64) -> Option<u32> {
        (value < 1 << 24).then_some((insn & 0xffc0_03ff) | ((((value >> 12) & 0xfff) as u32) << 10))
    }

    /// A conditional branch or a literal load: a 19-bit word offset, +-1 MiB.
    pub fn imm19(insn: u32, delta: i64) -> Option<u32> {
        (delta & 3 == 0 && fits(delta >> 2, 19)).then_some((insn & 0xff00_001f) | (((delta >> 2) as u32 & 0x7ffff) << 5))
    }

    /// `TBZ`/`TBNZ`: a 14-bit word offset, +-32 KiB.
    pub fn imm14(insn: u32, delta: i64) -> Option<u32> {
        (delta & 3 == 0 && fits(delta >> 2, 14)).then_some((insn & 0xfff8_001f) | (((delta >> 2) as u32 & 0x3fff) << 5))
    }
}

/// The symbols a node object may take from outside the runtime library: the C functions that
/// rustc and LLVM emit calls to (memory, math, unwinding, thread-local access, atomics). Anything
/// else is a refusal: an object that names `system` or `dlopen` did not come from a safe node
/// file. `name` is the C name (a Mach-O object's leading underscore removed).
pub fn system_symbol(name: &str, system: System) -> bool {
    const EXACT: &[&str] = &[
        "memcpy", "memmove", "memset", "memcmp", "bcmp", "strlen",
        "_Unwind_Resume", "__tls_get_addr", "__emutls_get_address",
        // compiler-rt builtins that LLVM calls by name
        "__powisf2", "__powidf2", "__divti3", "__modti3", "__udivti3", "__umodti3", "__muloti4",
        "__floattisf", "__floattidf", "__floatuntisf", "__floatuntidf", "__fixsfti", "__fixdfti", "__fixunssfti", "__fixunsdfti",
    ];
    // The C math library: every function LLVM lowers a float intrinsic to, with its `f` form.
    const MATH: &[&str] = &[
        "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "ceil", "copysign", "cos", "cosh", "erf", "erfc", "exp", "exp10",
        "exp2", "expm1", "fabs", "fdim", "floor", "fma", "fmax", "fmin", "fmod", "frexp", "hypot", "ldexp", "lgamma", "lgamma_r", "log",
        "log10", "log1p", "log2", "modf", "nearbyint", "pow", "remainder", "rint", "round", "roundeven", "scalbn", "sin", "sincos", "sinh",
        "sqrt", "tan", "tanh", "tgamma", "trunc",
    ];
    // Windows: stack probe, C++ frame handler, the type_info vtable of a catch, and the system
    // functions that std's inline and generic code calls by name (the heap behind `Box` and
    // `Vec`, the wait behind `Mutex`, a handle's close, the key of the GNU target's
    // `thread_local!`). Safe Rust cannot name them; they arrive only through std.
    const WINDOWS: &[&str] = &[
        "__chkstk", "___chkstk_ms", "__CxxFrameHandler3", "__CxxFrameHandler4", "??_7type_info@@6B@", "_fltused",
        "__C_specific_handler", "__gxx_personality_seh0", "_GCC_specific_handler",
        "HeapAlloc", "HeapFree", "HeapReAlloc", "GetProcessHeap", "GetLastError", "SetLastError", "CloseHandle",
        "WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll", "TlsGetValue", "TlsSetValue",
        // The names the C runtime of Windows gives to `hypot`.
        "_hypot", "_hypotf",
    ];
    // macOS: the stack probe, the math library's paired sine and cosine, `bzero`, and the
    // pattern fill LLVM emits for a repeated 16-byte store.
    const MACOS: &[&str] = &["__chkstk_darwin", "__sincos_stret", "__sincosf_stret", "bzero", "__bzero", "memset_pattern16", "__exp10", "__exp10f"];
    let listed = match system {
        System::Windows => WINDOWS.contains(&name),
        System::Macos => MACOS.contains(&name),
        System::Linux => false,
    };
    listed || EXACT.contains(&name) || MATH.contains(&name) || name.strip_suffix('f').is_some_and(|base| MATH.contains(&base)) || outline_atomic(name)
}

/// The out-of-line atomics of AArch64 (`__aarch64_ldadd8_relax` and its kin): a compiler
/// builtin that picks the LSE instructions at run time where the processor has them.
fn outline_atomic(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("__aarch64_") else { return false };
    let ops = ["cas", "swp", "ldadd", "ldclr", "ldeor", "ldset"];
    let Some((op_size, order)) = rest.split_once('_') else { return false };
    let size = op_size.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let op = &op_size[..op_size.len() - size.len()];
    ops.contains(&op) && ["1", "2", "4", "8", "16"].contains(&size) && ["relax", "acq", "rel", "acq_rel"].contains(&order)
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

/// Is `name` a Rust symbol, for a dry run that has no runtime library to ask.
pub fn rust_symbol(name: &str) -> bool {
    let n = name.trim_start_matches("__imp_");
    let n = n.strip_prefix('_').filter(|m| m.starts_with("_R") || m.starts_with("_ZN")).unwrap_or(n);
    n.starts_with("_ZN") || n.starts_with("_R") || n.starts_with("__rust") || n.starts_with("__rdl") || n.contains("_rt_tag_") || n == "rust_eh_personality" || n == "rust_begin_unwind"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_atomics() {
        assert!(system_symbol("__aarch64_ldadd8_relax", System::Linux));
        assert!(system_symbol("__aarch64_cas16_acq_rel", System::Linux));
        assert!(!system_symbol("__aarch64_system_relax", System::Linux));
        assert!(!system_symbol("system", System::Linux));
    }

    #[test]
    fn lo12_scales() {
        // ldr x1, [x0, #0]: size 3, scale 8.
        assert_eq!(a64::lo12(0xf940_0001, 0x10), Some(0xf940_0801));
        assert_eq!(a64::lo12(0xf940_0001, 0x11), None);
        // add x0, x0, #0: no scale.
        assert_eq!(a64::lo12(0x9100_0000, 0x123), Some(0x9104_8c00));
        // ldr q0, [x0]: scale 16.
        assert_eq!(a64::lo12(0x3dc0_0000, 0x20), Some(0x3dc0_0800));
    }
}
