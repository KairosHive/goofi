//! The one model of a relocatable object. A reader (`elf`, `coff`, `macho`) turns the bytes of
//! its format into this model and does nothing else; `plan` does the rest once, for every
//! format: which sections live, where they lie, what each relocation writes.
//!
//! What differs between the formats is data here: the kind of a section, the flags of a
//! symbol, the fix a relocation asks for with its addend spelled out, and the few facts of
//! [`Format`].

use crate::objload::{Arch, PAGE};

/// The object format, and the facts of it that are not in an object's bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Elf,
    Coff,
    Macho,
}

impl Format {
    /// The format of `bytes`, by its magic.
    pub fn of(bytes: &[u8]) -> Format {
        if bytes.starts_with(b"\x7fELF") {
            Format::Elf
        } else if bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) {
            Format::Macho
        } else {
            Format::Coff
        }
    }

    /// The C name of a symbol as the format spells it: Mach-O puts `_` before it.
    pub fn c_name(self, name: &str) -> &str {
        match self {
            Format::Macho => name.strip_prefix('_').unwrap_or(name),
            _ => name,
        }
    }

    /// An undefined name that means a pointer cell with the address of another name: the name
    /// in the cell (COFF `__imp_X`).
    pub(crate) fn cell(self, name: &str) -> Option<&str> {
        match self {
            Format::Coff => name.strip_prefix("__imp_"),
            _ => None,
        }
    }

    /// Is `name` the image's base, which the image itself answers (COFF `__ImageBase`).
    pub(crate) fn base(self, name: &str) -> bool {
        self == Format::Coff && name == "__ImageBase"
    }

    /// The grain of the image's zones: each starts on a page of the largest size its system
    /// may run with, so a protection set on one zone never covers the next. Linux on AArch64
    /// runs with 4, 16 or 64 KiB pages, macOS on ARM64 with 16 KiB; the others with 4 KiB.
    pub fn grain(self, arch: Arch) -> usize {
        match (self, arch) {
            (Format::Elf, Arch::Aarch64) => 0x1_0000,
            (Format::Macho, Arch::Aarch64) => 0x4000,
            _ => PAGE,
        }
    }
}

/// What a section is to the image.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// Not loaded: symbol tables, notes, debug sections, and every section no entry reaches.
    Skip,
    Text,
    /// Read-only once the relocations are in: constants, vtables.
    Ro,
    /// DWARF call frame records (`.eh_frame`): read-only, split into records, each FDE
    /// following its function.
    Frames,
    /// A function table (`.pdata`): read-only, joined with the others and sorted.
    Table,
    Rw,
}

pub(crate) struct Section<'a> {
    pub name: &'a str,
    /// Mach-O: the segment. Empty elsewhere.
    pub segment: &'a str,
    pub kind: Kind,
    /// None: zeroes.
    pub data: Option<std::borrow::Cow<'a, [u8]>>,
    pub size: usize,
    pub align: usize,
    /// Where the reader finds the relocation records, and how many there are.
    pub rel: (usize, usize),
    /// Mach-O: the address in the object's own address space. 0 elsewhere.
    pub addr: u64,
    /// The section of the object file this one is, or is an atom of: sections count by it.
    pub origin: u32,
    /// Offset in the image at layout.
    pub at: usize,
}

impl Section<'_> {
    /// The name a person reads: `segment,section` on Mach-O.
    pub fn title(&self) -> String {
        if self.segment.is_empty() { self.name.to_string() } else { format!("{},{}", self.segment, self.name) }
    }
}

/// Where a symbol is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Def {
    /// No symbol a relocation may name: an auxiliary record, a debugger entry.
    None,
    Undefined,
    Absolute,
    /// In a section of its object, at an offset.
    At(u32, u64),
}

/// Symbol flag: the name binds across the objects.
pub(crate) const GLOBAL: u8 = 1;
/// Symbol flag: a definition a linker keeps one copy of (ELF weak, COFF COMDAT, Mach-O weak
/// definition): it may repeat.
pub(crate) const REPEAT: u8 = 2;
/// Symbol flag: an undefined name that may be absent.
pub(crate) const WEAK: u8 = 4;
/// Symbol flag: code, named in a backtrace.
pub(crate) const FUNC: u8 = 8;
/// No symbol index.
pub(crate) const NO: u32 = u32::MAX;

/// One symbol, in 40 bytes: an object of a bundle holds hundreds, and each load writes them all.
pub(crate) struct Symbol<'a> {
    /// As the object spells it.
    pub name: &'a str,
    /// `Def::At`: the offset in the section.
    at: u64,
    /// `Def::At`: the section. Else one of the three marks.
    section: u32,
    /// An undefined symbol's fallback (COFF weak external): the symbol to use when nothing
    /// defines the name, or `NO`.
    pub alt: u32,
    /// What the plan found the name of a global or undefined symbol to be among all objects,
    /// so that it asks once (`plan::definer`). `(0, _)`: not asked. `(o + 1, i)`: symbol `i`
    /// of object `o` defines it. `(NO, n)`: no object defines it, and `n` is 0, or the place
    /// of its bound in the plan's list plus one.
    pub note: std::cell::Cell<(u32, u32)>,
    pub flags: u8,
}

const NONE: u32 = u32::MAX;
const UNDEFINED: u32 = u32::MAX - 1;
const ABSOLUTE: u32 = u32::MAX - 2;

impl<'a> Symbol<'a> {
    pub fn new(name: &'a str, def: Def, flags: u8, alt: u32) -> Symbol<'a> {
        let (section, at) = match def {
            Def::None => (NONE, 0),
            Def::Undefined => (UNDEFINED, 0),
            Def::Absolute => (ABSOLUTE, 0),
            Def::At(section, at) => (section, at),
        };
        Symbol { name, at, section, alt, note: Default::default(), flags }
    }

    pub fn def(&self) -> Def {
        match self.section {
            NONE => Def::None,
            UNDEFINED => Def::Undefined,
            ABSOLUTE => Def::Absolute,
            section => Def::At(section, self.at),
        }
    }

    pub fn is(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

/// What a relocation writes at its site. `S` is the target's address, `A` the addend, `P` the
/// site's address, `G` the address of the target's pointer slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Fix {
    /// 64 bits: `S + A`.
    Abs64,
    /// 32 bits: `S + A`, where `S` fits 32 bits without a sign.
    Abs32,
    /// 32 bits: `S + A`, where it fits 32 bits with a sign.
    Abs32S,
    /// 32 bits: `S + A - base`, where `S - base` fits 32 bits.
    Image32,
    /// 64 bits: `S + A - P`.
    Rel64,
    /// 32 bits: `S + A - P`.
    Rel32,
    /// x86-64 `call`, `jmp`, `jcc`: `Rel32`, through a far jump when out of reach.
    Call32,
    /// 32 bits: `G + A - P`.
    Got32,
    /// The next relocation, at the same site, writes its value less this `S` (Mach-O
    /// `SUBTRACTOR`).
    Minus,
    /// AArch64 `b`, `bl`: through a veneer when out of reach.
    Call26,
    /// AArch64 `adrp`: the page of `S + A`.
    Page21,
    /// AArch64 `adr`.
    Adr21,
    /// AArch64 `add`, load or store: the low 12 bits of `S + A`.
    Lo12,
    /// AArch64 conditional branch or literal load.
    Br19,
    /// AArch64 `tbz`, `tbnz`.
    Br14,
    /// AArch64 `adrp` to `G`, and the low 12 bits of `G`.
    GotPage,
    GotLo12,
    /// The same pair, and the x86-64 field, for the slot that holds the address of a
    /// thread-local's descriptor (Mach-O `TLV`).
    TlvGot32,
    TlvPage,
    TlvLo12,
    /// ELF x86-64 general-dynamic: `Rel32` to the pair of the target.
    TlsGd,
    /// ELF AArch64 descriptor sequence: `adrp`, the two low parts, the call.
    TlsDescPage,
    TlsDescLo12,
    TlsDescCall,
}

/// What a relocation names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Target {
    /// A symbol of the object, by its index.
    Symbol(u32),
    /// A section of the object: its start.
    Section(u32),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Reloc {
    /// The site: an offset in the relocation's section.
    pub at: u32,
    pub fix: Fix,
    /// The site holds the address of code that is only ever called (an unwind handler): when
    /// the fix cannot hold an outside address, the address of a far jump to it serves.
    pub far: bool,
    pub target: Target,
    pub addend: i64,
}

/// The bytes of one object, and what its reader keeps to read the relocations later.
pub(crate) struct Object<'a> {
    pub format: Format,
    pub arch: Arch,
    pub bytes: &'a [u8],
    pub sections: Vec<Section<'a>>,
    pub symbols: Vec<Symbol<'a>>,
    /// The first section of code, or of pointers to code, that a system's loader runs with no
    /// call (a constructor, a destructor). The reader does not load it; the plan refuses the
    /// object.
    pub runs: Option<u32>,
    /// The section of compact unwind entries (Mach-O `__compact_unwind`): not loaded, read.
    pub compact: Option<u32>,
    /// Mach-O: for each section of the load commands, its first atom; and one past the last.
    pub atoms: Vec<u32>,
    /// Mach-O: the file offsets of the relocation records, those of one atom side by side (an
    /// atom's `rel` is its range here).
    pub order: Vec<u32>,
}

impl Object<'_> {
    /// The relocations of section `section`, appended to `out` in the object's order.
    pub fn relocs(&self, section: usize, out: &mut Vec<Reloc>) -> Result<(), String> {
        match self.format {
            Format::Elf => crate::objload::elf::relocs(self, section, out),
            Format::Coff => crate::objload::coff::relocs(self, section, out),
            Format::Macho => crate::objload::macho::relocs(self, section, out),
        }
    }

    /// Do the sections of the object lie in an address space of its own (Mach-O), so that a
    /// field may hold a place with no relocation.
    pub fn spaced(&self) -> bool {
        self.format == Format::Macho
    }

    /// The loaded section that holds address `addr` of the object's own address space, and the
    /// offset in it. None in a format whose objects have no address space.
    pub fn locate(&self, addr: u64) -> Option<(usize, u64)> {
        if !self.spaced() {
            return None;
        }
        let i = self.sections.iter().position(|t| addr >= t.addr && addr < t.addr + t.size as u64 && t.kind != Kind::Skip)?;
        Some((i, addr - self.sections[i].addr))
    }
}

/// Is the 32-bit field at `site` of `data` the target of an x86-64 branch: `call` (`e8`), `jmp`
/// (`e9`) or a conditional jump (`0f 80` to `0f 8f`; LLVM's conditional tail call).
pub(crate) fn branch(data: &[u8], site: usize) -> bool {
    let before = |n: usize| site.checked_sub(n).and_then(|at| data.get(at)).copied();
    matches!(before(1), Some(0xe8 | 0xe9)) || (before(2) == Some(0x0f) && before(1).is_some_and(|b| b & 0xf0 == 0x80))
}

/// Read one object of any of the three formats.
pub(crate) fn read(bytes: &[u8]) -> Result<Object<'_>, String> {
    match Format::of(bytes) {
        Format::Elf => crate::objload::elf::read(bytes),
        Format::Coff => crate::objload::coff::read(bytes),
        Format::Macho => crate::objload::macho::read(bytes),
    }
}
