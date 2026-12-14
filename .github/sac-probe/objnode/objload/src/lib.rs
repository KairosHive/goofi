//! objload: link the relocatable objects of ONE crate into the running process, in memory.
//!
//! The objects are what `rustc --emit=obj` makes from a node file. They are not a library: no
//! linker made them, and the operating system's loader never sees them. Their undefined symbols
//! are resolved against the exports of the runtime library that goofi ships (std and the SDK in
//! one dynamic library), then against a fixed list of C symbols.
//!
//! One reader for each object format (`elf`: Linux; `coff`: Windows; `macho`: macOS; x86-64 and
//! AArch64 each) turns the bytes into one model (`model`). One pipeline (`plan::Plan`: bind,
//! keep what the entries reach, lay out, relocate into a buffer for a given address) does the
//! rest for every format and builds on every system, so a Linux test can link the objects of
//! every target against made-up addresses. The `os` part (memory, page protection, instruction
//! cache, unwind registration) is each system's own.

pub mod archive;
// r8/K: the checked versions of `syscall`, `dlsym`, `sched_getaffinity`, `GetModuleHandleA` and
// `GetProcAddress`.
pub mod bounded;
pub mod cache;
pub mod caps;
mod coff;
mod directives;
mod elf;
mod frames;
pub mod holds;
pub mod image;
pub mod link;
mod macho;
mod many;
mod model;
pub mod plan;
pub mod profile;
pub mod reach;
pub mod system;
pub mod trace;

mod os;
// Windows: the runtime library has the places of its arena (`probe_rt::os::arena`).
#[cfg(any(not(windows), test))]
mod places;

pub use holds::{drain, held};
pub use image::{Image, Options};
pub use os::Runtime;

pub use caps::{load, load_granted, load_with};

pub use os::Libraries;

/// The processor an object is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X86_64,
    Aarch64,
}

/// How far from a call its target may lie for the call to be direct, less a margin: `BL` on
/// AArch64 reaches +-128 MiB, `CALL rel32` on x86-64 +-2 GiB. A target farther away is reached
/// through a stub (x86-64) or a veneer (AArch64), which costs a load and an indirect branch.
pub fn call_reach(arch: Arch) -> usize {
    match arch {
        Arch::X86_64 => 0x7000_0000,
        Arch::Aarch64 => 0x0780_0000,
    }
}

/// The system whose C names an object may use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum System {
    Linux,
    Windows,
    Macos,
}

/// The system this loader runs on.
pub use os::HERE;

impl System {
    /// The libraries of this system that a program in a process of its own may call beside
    /// those the import records of its archives name: the C library, and on Windows the DLLs
    /// that a Rust program binds by name without an import record (`#[link(name = ...)]` with
    /// an import library of the Windows SDK, as `jobserver` and `find-msvc-tools` do).
    pub fn program_libraries(self) -> &'static [&'static str] {
        match self {
            System::Linux => &["libc.so.6", "libm.so.6"],
            System::Macos => &["/usr/lib/libSystem.B.dylib"],
            System::Windows => &["kernel32.dll", "kernelbase.dll", "ntdll.dll", "advapi32.dll", "ole32.dll", "oleaut32.dll", "ws2_32.dll", "bcryptprimitives.dll", "userenv.dll", "shell32.dll", "ucrtbase.dll"],
        }
    }

    /// Does a symbol of a library bind by an import record of an archive (COFF): then a grant
    /// of libraries reads the records of the node's archives. The other formats have no such
    /// record, and a read of every archive would give nothing.
    pub fn import_records(self) -> bool {
        self == System::Windows
    }
}

/// What one load did, for a log line and for the tests.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// Bytes mapped: text, read-only data, writable data.
    pub text: usize,
    pub ro: usize,
    pub rw: usize,
    pub sections: usize,
    /// r7/H: loadable sections that no entry of the image reaches, left out (no memory, no
    /// symbol, no import).
    pub dropped: usize,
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
    /// Mach-O: `__objc_selrefs` slots given their selector.
    pub selectors: usize,
    /// Why the image is never unmapped, when it is not.
    pub pinned: Option<String>,
}

pub(crate) const PAGE: usize = 4096;

/// r8/M: a hash map keyed by the loader's own data (section and symbol numbers, symbol names of
/// the objects being linked), with the multiply-rotate hash of rustc's own tables in place of
/// SipHash: the load spent about a tenth of its time hashing. A crafted object can make its own
/// load slow with colliding names; it can make it slow with size as well, and gains nothing else.
pub(crate) type Map<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<Fx>>;

#[derive(Default, Clone, Copy)]
pub(crate) struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.add(u64::from_le_bytes(c.try_into().unwrap()));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut last = [0u8; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(last) ^ rest.len() as u64);
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.add(n as u64);
    }
    fn write_u32(&mut self, n: u32) {
        self.add(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }
    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

impl Fx {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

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
        // r8/M: the word-at-a-time search of `CStr` (a byte loop here was a tenth of a load).
        std::ffi::CStr::from_bytes_until_nul(tail).map_err(|_| "unterminated string")?.to_str().map_err(|e| e.to_string())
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

/// A far call's code of `arch`: eight bytes of code that jump to the address in the eight bytes
/// after them. One form for each processor, on every format: the x86-64 stub
/// (`jmp *2(%rip); ud2`) and the AArch64 veneer.
pub(crate) fn far_jump(arch: Arch) -> &'static [u8; 8] {
    match arch {
        Arch::X86_64 => &[0xff, 0x25, 0x02, 0x00, 0x00, 0x00, 0x0f, 0x0b],
        Arch::Aarch64 => &a64::VENEER,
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
/// rustc and LLVM emit calls to (memory, math, unwinding, thread-local access, atomics), and the
/// few that std's inline code calls for a capability. Anything else is a refusal: an object that
/// names `system` or `dlopen` did not come from a safe node file. `name` is the C name (a Mach-O
/// object's leading underscore removed). The list and the class of each name: [`caps::c_symbol`].
pub fn system_symbol(name: &str, system: System) -> bool {
    caps::c_symbol(name, system).is_some()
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

/// Why an image that takes `name` from the runtime can leave code running after its node is
/// gone where no hold of the runtime counts it (`holds`): such an image stays mapped for the life
/// of the process. The gate refuses the hooks (class `hooks`); the other two are generic code of
/// std that the runtime library itself would hold, which a release build of it does not export.
pub(crate) fn outlives(name: &str) -> Option<&'static str> {
    // v0 mangling spells a path as length-prefixed identifiers.
    let has = |parts: &[&str]| parts.iter().all(|p| name.contains(&format!("{}{p}", p.len())));
    if has(&["std", "panicking"]) && (name.contains("set_hook") || name.contains("take_hook")) {
        return Some("it sets the panic hook");
    }
    if has(&["std", "thread", "spawnhook", "SPAWN_HOOKS"]) {
        return Some("it adds a spawn hook");
    }
    // A generic function of std (`_RI`) that the runtime library defines: its call of
    // `Thread::new` or of `register` is the runtime's own, which no forward sees.
    if name.starts_with("_RI") && has(&["std", "thread"]) && name.contains("spawn") {
        return Some("it starts a thread through generic code of the runtime library");
    }
    if name.starts_with("_RI") && has(&["std", "thread_local"]) {
        return Some("it registers a thread-local destructor through generic code of the runtime library");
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

    /// r15/L: a host knows a full arena from every other refusal, and answers it with the call
    /// model; another refusal stays a refusal, and a node that fits is loaded as built.
    #[test]
    fn full_arena_call_model() {
        use image::{load_or_call_model, no_place, no_room, NoPlace};
        let full = NoPlace { size: 52, align: 8, arena: 16384 };
        assert_eq!(NoPlace::read(&no_place(52, 8, 16384)), Some(full));
        assert_eq!(NoPlace::read(&format!("{full}, and more")), None);
        assert_eq!(NoPlace::read(&no_room(10)), None);
        let (native, emulated): (&[u8], &[u8]) = (b"native", b"emulated");
        let mut builds = 0;
        let mut arena = |objects: &[&[u8]]| if objects[0] == native { Err(no_place(52, 8, 16384)) } else { Ok(objects[0].to_vec()) };
        let mut build = |n: &NoPlace| {
            builds += 1;
            assert_eq!(*n, full);
            Ok(vec![emulated.to_vec()])
        };
        let (loaded, why) = load_or_call_model(&[native], &mut arena, &mut build).unwrap();
        assert_eq!((loaded.as_slice(), builds), (emulated, 1));
        assert_eq!(why.as_deref(), Some("the node uses the call model of thread-locals: the thread-local arena (16384 bytes) has no room for its 52 bytes with alignment 8"));
        let mut refuse = |_: &[&[u8]]| Err::<Vec<u8>, _>("no room".to_string());
        assert_eq!(load_or_call_model(&[native], &mut refuse, |_| Ok(vec![])).err().as_deref(), Some("no room"));
        let mut fits = |o: &[&[u8]]| Ok::<_, String>(o[0].to_vec());
        assert_eq!(load_or_call_model(&[native], &mut fits, |_| Err("not asked".into())).unwrap(), (native.to_vec(), None));
    }
}
