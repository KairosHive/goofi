//! Link the relocatable objects of ONE crate into the running process, in memory.
//!
//! The objects are what `rustc --emit=obj` makes from a node file. They are not a library: no
//! linker made them, and the operating system's loader never sees them. Their undefined symbols
//! are resolved against the exports of the runtime library that goofi ships (std and the SDK in
//! one dynamic library), then against the C symbols it lends and those of the process.
//!
//! One reader for each object format (`elf`: Linux; `coff`: Windows; `macho`: macOS; x86-64 and
//! AArch64 each) turns the bytes into one model (`model`). One pipeline (`plan::Plan`: bind,
//! keep what the entries reach, lay out, relocate into a buffer for a given address) does the
//! rest for every format. The `os` part (memory, page protection, instruction
//! cache, unwind registration) is each system's own.

mod coff;
mod elf;
mod frames;
mod image;
mod link;
mod macho;
mod model;
mod os;
mod plan;

pub use image::Image;
pub use os::Runtime;

/// The processor an object is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X86_64,
    Aarch64,
}

pub(crate) const PAGE: usize = 4096;

/// Link the objects of one node into this process against `rt`. An object that was compiled
/// against another build of the runtime library is refused by name before memory is mapped:
/// Rust symbol names alone do not change when the SDK's code changes.
pub fn load(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
    let plan = plan::Plan::new(objects)?;
    // SAFETY: `goofi_rt_build_tag` is `extern "C" fn() -> *const c_char` and answers a static
    // NUL-terminated name.
    let want = rt.symbol("goofi_rt_build_tag").map(|f| unsafe { std::ffi::CStr::from_ptr(std::mem::transmute::<*const u8, extern "C" fn() -> *const std::ffi::c_char>(f)()) }.to_string_lossy().into_owned());
    match (want, plan.tag()) {
        (Some(want), Some(have)) if want != have => return Err(format!("the object was compiled for the runtime build `{have}`; this runtime is `{want}`")),
        (Some(want), None) => return Err(format!("the object names no runtime build; this runtime is `{want}`")),
        (None, _) => return Err("the runtime library names no build (`goofi_rt_build_tag`)".into()),
        _ => {}
    }
    Image::load(plan, rt)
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
        // The word-at-a-time search of `CStr` (a byte loop here was a tenth of a load).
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

    /// A conditional branch or a literal load: a 19-bit word offset, +-1 MiB.
    pub fn imm19(insn: u32, delta: i64) -> Option<u32> {
        (delta & 3 == 0 && fits(delta >> 2, 19)).then_some((insn & 0xff00_001f) | (((delta >> 2) as u32 & 0x7ffff) << 5))
    }

    /// `TBZ`/`TBNZ`: a 14-bit word offset, +-32 KiB.
    pub fn imm14(insn: u32, delta: i64) -> Option<u32> {
        (delta & 3 == 0 && fits(delta >> 2, 14)).then_some((insn & 0xfff8_001f) | (((delta >> 2) as u32 & 0x3fff) << 5))
    }
}
