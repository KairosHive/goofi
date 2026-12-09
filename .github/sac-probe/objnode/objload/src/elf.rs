//! ELF relocatable objects (Linux, x86-64 and AArch64): lay out the sections, resolve the
//! symbols, apply the relocations, name the unwind tables.
//!
//! `Plan` is plain byte work and builds on every system: a test links the objects of either
//! processor against made-up addresses. `os` is the Linux part: memory near the runtime library,
//! page protection, the instruction cache, `__register_frame`.
//!
//! One image is one crate: the objects of its codegen units, linked together, in one mapping of
//! three zones: text (with far-call stubs or veneers), read-only data (with the offset table and
//! the thread-local descriptors), writable data.

use std::collections::HashMap;

use crate::{a64, up, Arch, Buf, Bytes, Map, Stats, PAGE};

/// The grain of the image's three zones: each starts on a page of the largest size its system
/// may run with, so a protection set on one zone never covers the next. Linux on AArch64 runs
/// with 4, 16 or 64 KiB pages (the linkers' maximum page size there is 64 KiB); x86-64 with 4 KiB.
pub(crate) fn page(arch: Arch) -> usize {
    match arch {
        Arch::Aarch64 => 0x1_0000,
        Arch::X86_64 => PAGE,
    }
}

const SHT_PROGBITS: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_RELA: u32 = 4;
const SHT_NOTE: u32 = 7;
const SHT_NOBITS: u32 = 8;
const SHT_REL: u32 = 9;
const SHT_INIT_ARRAY: u32 = 14;
const SHT_FINI_ARRAY: u32 = 15;
const SHT_PREINIT_ARRAY: u32 = 16;
const SHT_GROUP: u32 = 17;
const SHT_X86_64_UNWIND: u32 = 0x7000_0001;

const SHF_WRITE: u64 = 1;
const SHF_ALLOC: u64 = 2;
const SHF_EXECINSTR: u64 = 4;
const SHF_LINK_ORDER: u64 = 0x80;
const SHF_TLS: u64 = 0x400;
const SHF_GNU_RETAIN: u64 = 0x20_0000;

const SHN_UNDEF: u16 = 0;
const SHN_ABS: u16 = 0xfff1;

const STB_LOCAL: u8 = 0;
const STB_WEAK: u8 = 2;
const STT_FUNC: u8 = 2;
const STT_SECTION: u8 = 3;
const STT_FILE: u8 = 4;
const STT_TLS: u8 = 6;

mod x64 {
    pub const R_64: u32 = 1;
    pub const R_PC32: u32 = 2;
    pub const R_PLT32: u32 = 4;
    pub const R_GOTPCREL: u32 = 9;
    pub const R_32: u32 = 10;
    pub const R_32S: u32 = 11;
    pub const R_DTPOFF64: u32 = 17;
    pub const R_TLSGD: u32 = 19;
    pub const R_TLSLD: u32 = 20;
    pub const R_DTPOFF32: u32 = 21;
    pub const R_PC64: u32 = 24;
    pub const R_GOTPCRELX: u32 = 41;
    pub const R_REX_GOTPCRELX: u32 = 42;
}

mod aa {
    pub const NONE: u32 = 0;
    pub const ABS64: u32 = 257;
    pub const ABS32: u32 = 258;
    pub const PREL64: u32 = 260;
    pub const PREL32: u32 = 261;
    pub const LD_PREL_LO19: u32 = 273;
    pub const ADR_PREL_LO21: u32 = 274;
    pub const ADR_PREL_PG_HI21: u32 = 275;
    pub const ADD_ABS_LO12_NC: u32 = 277;
    pub const LDST8_ABS_LO12_NC: u32 = 278;
    pub const TSTBR14: u32 = 279;
    pub const CONDBR19: u32 = 280;
    pub const JUMP26: u32 = 282;
    pub const CALL26: u32 = 283;
    pub const LDST16_ABS_LO12_NC: u32 = 284;
    pub const LDST32_ABS_LO12_NC: u32 = 285;
    pub const LDST64_ABS_LO12_NC: u32 = 286;
    pub const LDST128_ABS_LO12_NC: u32 = 299;
    pub const ADR_GOT_PAGE: u32 = 311;
    pub const LD64_GOT_LO12_NC: u32 = 312;
    pub const TLSLD_ADD_DTPREL_HI12: u32 = 528;
    pub const TLSLD_ADD_DTPREL_LO12_NC: u32 = 530;
    pub const TLSDESC_ADR_PAGE21: u32 = 562;
    pub const TLSDESC_LD64_LO12: u32 = 563;
    pub const TLSDESC_ADD_LO12: u32 = 564;
    pub const TLSDESC_CALL: u32 = 569;
}

/// One far-call stub of x86-64: `jmp *2(%rip)`, `ud2`, and the address it jumps to.
const STUB: usize = 16;
/// The symbol LLVM names for a local-dynamic access on AArch64: the base of the image's block.
const TLS_MODULE_BASE: &str = "_TLS_MODULE_BASE_";
/// The prefix of an emulated-TLS control record (`-Z tls-model=emulated`).
pub const EMUTLS: &str = "__emutls_v.";
/// A control record the image makes for a runtime thread-local an emulated-TLS object names:
/// the record (size 0, align 0, slot, bridge) and the bridge (function, module, offset).
const BRIDGE: usize = 56;
/// The runtime function a bridge calls: glibc's `__tls_get_addr` on the bridge's pair.
pub const BRIDGE_FN: &str = "goofi_rt_tls_bridge";

/// What the linker asks of the process it links into. The dry run answers with made-up values.
pub trait Host {
    /// The address of `name` outside the image, and whether the runtime library defines it.
    fn find(&mut self, name: &str) -> Option<(u64, bool)>;
    /// Keep the image's thread-local template (its bytes, its alignment) for every thread; the
    /// module word that its descriptors name.
    fn tls_template(&mut self, bytes: Vec<u8>, align: usize) -> u64;
    /// glibc's pair (module id, offset) for a thread-local variable of the runtime library.
    fn tls_runtime(&mut self, name: &str) -> Option<(u64, u64)>;
    /// The function the image's thread-local accesses call: `__tls_get_addr` (x86-64) or the
    /// TLS descriptor resolver (AArch64).
    fn tls_entry(&mut self) -> u64;
    /// A place for the image's whole template at one offset from the thread pointer in every
    /// thread, with the template published; the offset. None: the template goes to
    /// `tls_template`, and every access keeps its call.
    fn tls_static(&mut self, _template: &[u8], _align: usize) -> Option<i64> {
        None
    }
    /// A name of the system class (`caps::system_import`) when the image has the system grant:
    /// its address in the libraries of the grant, or why it has none. None: not such a name, or
    /// no grant; the name then takes the runtime's path.
    fn granted(&mut self, _name: &str) -> Option<Result<u64, String>> {
        None
    }
}

/// The module word of a pair whose offset is from the thread pointer (see `tls::STATIC`).
pub const TLS_STATIC: u64 = 1 << 62;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
    /// Not loaded: symbol tables, notes, debug sections.
    None,
    Text,
    /// Read-only once the relocations are in: constants, vtables (`.data.rel.ro`), unwind tables.
    Ro,
    Rw,
    Tls,
}

struct Section<'a> {
    name: &'a str,
    kind: u32,
    off: usize,
    size: usize,
    info: usize,
    align: usize,
    zone: Zone,
    unwind: bool,
    /// The offset in the image at layout (for `Tls`: the offset in the thread-local block).
    at: usize,
    flags: u64,
    link: usize,
    /// r7/H: the bytes the image takes when they are not the object's own: an `.eh_frame` with
    /// the entries of dropped functions taken out.
    owned: Option<Vec<u8>>,
}

struct Symbol<'a> {
    name: &'a str,
    bind: u8,
    kind: u8,
    shndx: u16,
    value: usize,
    size: usize,
    /// `st_other`: the visibility in its low two bits.
    other: u8,
}

struct Rela {
    target: usize,
    offset: usize,
    kind: u32,
    sym: usize,
    addend: i64,
}

struct Object<'a> {
    bytes: Bytes<'a>,
    sections: Vec<Section<'a>>,
    symbols: Vec<Symbol<'a>>,
    /// The relocations of the kept sections, once `collect` has run (before: none).
    relas: Vec<Rela>,
    /// r8/M: for each section, the relocation section that applies to it, if it is loaded and
    /// has one. The entries are read when the section is kept (`collect`), not before: the
    /// loader reads no relocation of a section that no entry reaches.
    rela_of: Vec<Option<usize>>,
    /// The object names the runtime build tag (an undefined symbol with a tag's name).
    names_tag: bool,
}

/// The relocations of section `rela` (an `SHT_RELA` section of `object`), appended to `out`.
fn read_relas(object: &Object, rela: usize, out: &mut Vec<Rela>) -> Result<(), String> {
    let (b, s) = (object.bytes, &object.sections[rela]);
    let table = b.at(s.off, s.size)?;
    out.reserve(table.len() / 24);
    for r in table.chunks_exact(24) {
        let word = |at: usize| u64::from_le_bytes(r[at..at + 8].try_into().unwrap());
        let info = word(8);
        let sym = (info >> 32) as usize;
        if sym >= object.symbols.len() {
            return Err("a relocation names no symbol".into());
        }
        out.push(Rela { target: s.info, offset: word(0) as usize, kind: info as u32, sym, addend: word(16) as i64 });
    }
    Ok(())
}

/// r8/M: the call sites of rewritten thread-local sequences, by object and image offset (a list
/// searched for each relocation was linear in the number of rewrites).
type Sites = std::collections::HashSet<(usize, usize), std::hash::BuildHasherDefault<crate::Fx>>;

/// What a relocation's symbol is, once the objects are seen together.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Target {
    /// Defined by object `.0` as its symbol `.1`.
    Here(usize, usize),
    /// Defined outside the image: an index into the names to resolve.
    Outside(usize),
}

fn parse(bytes: &[u8], arch: Option<Arch>) -> Result<(Object<'_>, Arch), String> {
    let b = Bytes(bytes);
    if b.at(0, 4)? != b"\x7fELF" || b.u8(4)? != 2 || b.u8(5)? != 1 {
        return Err("not a 64-bit little-endian ELF file".into());
    }
    if b.u16(16)? != 1 {
        return Err("not a relocatable object (a linked library is refused here)".into());
    }
    let this = match b.u16(18)? {
        62 => Arch::X86_64,
        183 => Arch::Aarch64,
        m => return Err(format!("an ELF object for machine {m}, not x86-64 or AArch64")),
    };
    if arch.is_some_and(|a| a != this) {
        return Err("the objects are for two processors".into());
    }
    let shoff = b.u64(40)? as usize;
    let (shentsize, shnum, shstrndx) = (b.u16(58)? as usize, b.u16(60)? as usize, b.u16(62)? as usize);
    if shentsize != 64 || shnum == 0 || shstrndx >= shnum {
        return Err("an unusual section table (more than 65279 sections?)".into());
    }
    let names = b.u64(shoff + shstrndx * 64 + 24)? as usize;
    let mut sections: Vec<Section<'_>> = Vec::with_capacity(shnum);
    let mut links = Vec::with_capacity(shnum);
    for i in 0..shnum {
        let h = shoff + i * 64;
        let (kind, flags) = (b.u32(h + 4)?, b.u64(h + 8)?);
        let mut s = Section {
            name: b.cstr(names + b.u32(h)? as usize)?,
            kind,
            off: b.u64(h + 24)? as usize,
            size: b.u64(h + 32)? as usize,
            info: b.u32(h + 44)? as usize,
            align: (b.u64(h + 48)? as usize).max(1),
            zone: Zone::None,
            unwind: false,
            at: 0,
            flags,
            link: b.u32(h + 40)? as usize,
            owned: None,
        };
        if !s.align.is_power_of_two() || s.align > PAGE {
            return Err(format!("section `{}` asks for alignment {}", s.name, s.align));
        }
        links.push(b.u32(h + 40)? as usize);
        // A note (gcc's `.note.gnu.property`: the CET marks of the object) is a word to a linker
        // that writes a program header; nothing reads it at run time, so it is not loaded.
        if flags & SHF_ALLOC != 0 && kind != SHT_NOTE {
            if matches!(kind, SHT_INIT_ARRAY | SHT_FINI_ARRAY | SHT_PREINIT_ARRAY) || [".ctors", ".dtors", ".init", ".fini"].iter().any(|p| s.name.starts_with(p)) {
                return Err(format!("the object has a static constructor section `{}`", s.name));
            }
            if kind != SHT_PROGBITS && kind != SHT_NOBITS && kind != SHT_X86_64_UNWIND {
                return Err(format!("section `{}` has a type this linker does not load ({kind:#x})", s.name));
            }
            if kind != SHT_NOBITS {
                b.at(s.off, s.size)?;
            }
            s.zone = if flags & SHF_TLS != 0 {
                Zone::Tls
            } else if flags & SHF_EXECINSTR != 0 {
                Zone::Text
            } else if flags & SHF_WRITE != 0 && !s.name.starts_with(".data.rel.ro") {
                Zone::Rw
            } else {
                Zone::Ro
            };
            s.unwind = s.name == ".eh_frame";
        }
        sections.push(s);
    }
    let symtab = sections.iter().position(|s| s.kind == SHT_SYMTAB).ok_or("the object has no symbol table")?;
    let strings = sections.get(links[symtab]).ok_or("a bad string table link")?.off;
    b.at(sections[symtab].off, sections[symtab].size)?;
    let mut symbols: Vec<Symbol<'_>> = Vec::with_capacity(sections[symtab].size / 24);
    for i in 0..sections[symtab].size / 24 {
        let s = sections[symtab].off + i * 24;
        let info = b.u8(s + 4)?;
        let shndx = b.u16(s + 6)?;
        if (shndx >= 0xff00 && shndx != SHN_ABS) || (shndx < 0xff00 && shndx as usize >= shnum) {
            return Err(format!("symbol {i} lives in a section this linker does not know ({shndx:#x})"));
        }
        symbols.push(Symbol { name: b.cstr(strings + b.u32(s)? as usize)?, bind: info >> 4, kind: info & 0xf, shndx, value: b.u64(s + 8)? as usize, size: b.u64(s + 16)? as usize, other: b.u8(s + 5)? });
    }
    let mut rela_of = vec![None; sections.len()];
    for (i, s) in sections.iter().enumerate() {
        let loaded = sections.get(s.info).is_some_and(|t| t.zone != Zone::None);
        if s.kind == SHT_REL && loaded {
            return Err(format!("`{}`: relocations without addends are not used on x86-64 or AArch64", s.name));
        }
        if s.kind != SHT_RELA || !loaded {
            continue;
        }
        b.at(s.off, s.size)?;
        if rela_of[s.info].replace(i).is_some() {
            return Err(format!("section {} has two relocation sections", s.info));
        }
    }
    let names_tag = symbols.iter().any(|s| s.shndx == SHN_UNDEF && crate::reach::loader_reads(s.name));
    Ok((Object { bytes: b, sections, symbols, relas: Vec::new(), rela_of, names_tag }, this))
}

/// Give `key` the next number of `map`, once.
fn add<K: std::hash::Hash + Eq>(map: &mut Map<K, usize>, key: K) {
    let n = map.len();
    map.entry(key).or_insert(n);
}

/// One record of an `.eh_frame`: where it starts, its whole length (with the length word), and
/// for an FDE the offset of its CIE.
struct Record {
    start: usize,
    len: usize,
    cie: Option<usize>,
}

/// The records of one `.eh_frame`, or None when it is not the plain form this loader reads
/// (a 64-bit length, a record past the end): such a section is then kept whole, as a root.
fn records(bytes: &[u8]) -> Option<Vec<Record>> {
    let b = Bytes(bytes);
    let (mut off, mut out) = (0, Vec::new());
    while off + 4 <= bytes.len() {
        let len = b.u32(off).ok()? as usize;
        if len == 0 {
            break;
        }
        if len == 0xffff_ffff || off + 4 + len > bytes.len() || len < 4 {
            return None;
        }
        let id = b.u32(off + 4).ok()? as usize;
        let cie = if id == 0 { None } else { Some((off + 4).checked_sub(id)?) };
        out.push(Record { start: off, len: 4 + len, cie });
        off += 4 + len;
    }
    // Every FDE names a CIE of this section.
    out.iter().all(|r| r.cie.is_none_or(|c| out.iter().any(|q| q.start == c && q.cie.is_none()))).then_some(out)
}

/// The symbol of the first relocation at `offset` in `relocs` (offset, symbol), which is sorted by
/// offset and otherwise in the object's order.
fn first_at(relocs: &[(usize, usize)], offset: usize) -> Option<usize> {
    relocs.get(relocs.partition_point(|q| q.0 < offset)).filter(|q| q.0 == offset).map(|q| q.1)
}

/// The record of `records` (in order of their starts) that holds `offset`.
fn record_at(records: &[Record], offset: usize) -> Option<&Record> {
    let i = records.partition_point(|q| q.start <= offset).checked_sub(1)?;
    records.get(i).filter(|q| offset < q.start + q.len)
}

/// r7/H: keep the sections the entries reach (`reach`), leave the others out (`Zone::None`), keep
/// the relocations of kept sections alone, and take the entries of dropped functions out of each
/// `.eh_frame`. The count of loadable sections left out, and the kept sections.
///
/// ELF rules beside "a relocation keeps its target":
/// - Roots: a section that defines a global of default or protected visibility that is an entry
///   (`reach::entry`); an `SHF_GNU_RETAIN` section (`#[used]`, `llvm.used`); a section that names
///   the runtime build tag. Static constructor sections (`.init_array`, `.ctors`, ...) would be
///   roots, as for a linker; `parse` refuses them, in any object, as before.
/// - A section group (`SHT_GROUP`, COMDAT) lives or dies as one. An `SHF_LINK_ORDER` section
///   follows the section it names.
/// - `.eh_frame` is no root and keeps nothing by itself. An FDE follows its function (the
///   relocation at its `pc_begin`); a kept FDE keeps what its other relocations name (the LSDA in
///   `.gcc_except_table`) and what its CIE names (the personality reference). The FDEs of dropped
///   functions, and CIEs no kept FDE uses, are taken out.
/// - Thread-local data (`.tdata`, `.tbss`) is kept by the relocations of its accesses
///   (`R_X86_64_TLSGD`, `DTPOFF`, `TLSDESC`), as any section.
///
/// r8/M: the mark reads the relocations of a section when it keeps it, so the relocations of a
/// dropped section are never read.
fn collect(objects: &mut [Object], globals: &Map<&str, (usize, usize)>) -> Result<usize, String> {
    let (graph, first, frames, plain) = graph(objects, globals, false)?;
    let home = |o: usize, sym: usize| home(objects, &first, globals, o, sym);
    let owner = |g: usize| -> (usize, usize) {
        let o = first.partition_point(|f| *f <= g) - 1;
        (o, g - first[o])
    };
    // The relocations of each kept plain section, read once, by object and section.
    let mut read: Vec<Map<usize, Vec<Rela>>> = (0..objects.len()).map(|_| Map::default()).collect();
    let mut read_err = None;
    let kept = graph.mark_with(|g, out| {
        let (o, i) = owner(g);
        let object = &objects[o];
        let (Some(rela), true) = (object.rela_of[i], plain[g]) else { return };
        let mut relas = Vec::new();
        if let Err(e) = read_relas(object, rela, &mut relas) {
            read_err.get_or_insert(e);
            return;
        }
        out.extend(relas.iter().filter_map(|r| home(o, r.sym)));
        read[o].insert(i, relas);
    });
    if let Some(e) = read_err {
        return Err(e);
    }

    // Each `.eh_frame`: the FDEs of kept functions, and the CIEs they use, in their order.
    // The function of each FDE, read before the objects change.
    let homes: Vec<Vec<Option<usize>>> = frames
        .iter()
        .map(|(o, _, records, relas)| {
            let relocs = by_offset(relas);
            records.iter().map(|rec| first_at(&relocs, rec.start + 8).and_then(|sym| home(*o, sym))).collect()
        })
        .collect();
    for ((o, i, records, mut relas), homes) in frames.into_iter().zip(homes) {
        let object = &mut objects[o];
        let live: Vec<bool> = records.iter().zip(&homes).map(|(r, h)| r.cie.is_some() && h.is_some_and(|h| kept[h])).collect();
        let used_cie = |c: usize| records.iter().zip(&live).any(|(r, l)| *l && r.cie == Some(c));
        let keep: Vec<bool> = records.iter().zip(&live).map(|(r, l)| *l || (r.cie.is_none() && used_cie(r.start))).collect();
        let old = object.bytes.at(object.sections[i].off, object.sections[i].size)?;
        let mut new = Vec::with_capacity(old.len());
        let mut moved: Vec<(usize, usize, usize)> = Vec::new();
        for (r, _) in records.iter().zip(&keep).filter(|(_, k)| **k) {
            let at = new.len();
            new.extend_from_slice(&old[r.start..r.start + r.len]);
            if let Some(c) = r.cie {
                let cie_at = moved.iter().find(|m| m.0 == c).map(|m| m.2).ok_or("an FDE before its CIE")?;
                new[at + 4..at + 8].copy_from_slice(&((at + 4 - cie_at) as u32).to_le_bytes());
            }
            moved.push((r.start, r.len, at));
        }
        relas.retain_mut(|q| match record_at_moved(&moved, q.offset) {
            Some(m) => {
                q.offset = q.offset - m.0 + m.2;
                true
            }
            None => false,
        });
        let s = &mut object.sections[i];
        if moved.iter().any(|m| records.iter().any(|r| r.start == m.0 && r.cie.is_some())) {
            s.size = new.len();
            s.owned = Some(new);
            read[o].insert(i, relas);
        } else {
            s.zone = Zone::None;
        }
    }

    let mut dropped = 0;
    for (o, object) in objects.iter_mut().enumerate() {
        for (i, s) in object.sections.iter_mut().enumerate() {
            if s.zone != Zone::None && !s.unwind && !kept[first[o] + i] {
                s.zone = Zone::None;
                dropped += 1;
            }
        }
        // The relocations of the loaded sections, in the order of their relocation sections.
        let mut done: Vec<(usize, Vec<Rela>)> = read[o].drain().filter(|(i, _)| object.sections[*i].zone != Zone::None).map(|(i, relas)| (object.rela_of[i].unwrap_or(usize::MAX), relas)).collect();
        done.sort_unstable_by_key(|d| d.0);
        object.relas = done.into_iter().flat_map(|d| d.1).collect();
    }
    Ok(dropped)
}

/// The kept record of an `.eh_frame` (start, length, new start) that holds `offset`; `moved` is
/// in order of the old starts.
fn record_at_moved(moved: &[(usize, usize, usize)], offset: usize) -> Option<(usize, usize, usize)> {
    let i = moved.partition_point(|m| m.0 <= offset).checked_sub(1)?;
    moved.get(i).copied().filter(|m| offset < m.0 + m.1)
}

/// (offset, symbol) of each relocation, sorted by offset and otherwise in the object's order.
fn by_offset(relas: &[Rela]) -> Vec<(usize, usize)> {
    let mut relocs: Vec<(usize, usize)> = relas.iter().map(|q| (q.offset, q.sym)).collect();
    relocs.sort_by_key(|q| q.0);
    relocs
}

/// The section that defines what symbol `sym` of object `o` names, if the image holds it.
/// `first`: the graph number of each object's section 0.
fn home(objects: &[Object], first: &[usize], globals: &Map<&str, (usize, usize)>, o: usize, sym: usize) -> Option<usize> {
    let s = &objects[o].symbols[sym];
    let (o, shndx) = if s.shndx != SHN_UNDEF {
        (o, s.shndx)
    } else {
        let &(o2, i2) = globals.get(s.name)?;
        (o2, objects[o2].symbols[i2].shndx)
    };
    (shndx != SHN_ABS && shndx != SHN_UNDEF).then(|| first[o] + shndx as usize)
}

/// The FDE records of each parsed `.eh_frame`: (object, section, records, its relocations).
type Frames = Vec<(usize, usize, Vec<Record>, Vec<Rela>)>;

/// The reach graph of `objects` (see `collect`), the graph number of each object's section 0,
/// the parsed `.eh_frame` records, and for each section whether its relocations are plain edges
/// (not an `.eh_frame` this loader splits). `explain`: also record which section names each
/// outside name (r8/L, `why`), and read every relocation as an edge now. r8/M: without
/// `explain`, the edges of plain relocations are left to the mark (`collect`), which reads them
/// only for a kept section.
fn graph(objects: &[Object], globals: &Map<&str, (usize, usize)>, explain: bool) -> Result<(crate::reach::Graph, Vec<usize>, Frames, Vec<bool>), String> {
    use crate::reach::Via;
    let mut first = Vec::with_capacity(objects.len());
    let mut n = 0;
    for o in objects.iter() {
        first.push(n);
        n += o.sections.len();
    }
    let home = |o: usize, sym: usize| home(objects, &first, globals, o, sym);
    // An outside name a relocation's symbol names: undefined here and in every object.
    let outside = |o: usize, sym: usize| {
        let s = &objects[o].symbols[sym];
        (s.shndx == SHN_UNDEF && !s.name.is_empty() && !globals.contains_key(s.name)).then(|| crate::caps::undecorate(s.name, crate::System::Linux))
    };
    let mut graph = if explain { crate::reach::Graph::explaining(n) } else { crate::reach::Graph::new(n) };
    let mut frames: Frames = Vec::new();
    let mut plain = vec![true; n];
    for (o, object) in objects.iter().enumerate() {
        let base = first[o];
        // Each `.eh_frame` this loader splits: its records and relocations.
        let mut parsed: Map<usize, (Vec<Record>, Vec<Rela>)> = Map::default();
        for (i, s) in object.sections.iter().enumerate() {
            if s.unwind && s.zone != Zone::None {
                match object.bytes.at(s.off, s.size).ok().and_then(records) {
                    Some(r) => {
                        let mut relas = Vec::new();
                        if let Some(rela) = object.rela_of[i] {
                            read_relas(object, rela, &mut relas)?;
                        }
                        plain[base + i] = false;
                        parsed.insert(i, (r, relas));
                    }
                    None => graph.root(base + i),
                }
            }
            if s.zone != Zone::None && s.flags & SHF_GNU_RETAIN != 0 {
                graph.root(base + i);
            }
            if s.flags & SHF_LINK_ORDER != 0 && s.link < object.sections.len() {
                graph.link(base + s.link, base + i, Via::Group);
            }
            if s.kind == SHT_GROUP {
                let words = object.bytes.at(s.off, s.size)?;
                let members: Vec<usize> = words.chunks_exact(4).skip(1).map(|w| u32::from_le_bytes(w.try_into().unwrap()) as usize).filter(|m| *m < object.sections.len()).collect();
                for a in &members {
                    for b in &members {
                        graph.link(base + a, base + b, Via::Group);
                    }
                }
            }
        }
        for s in &object.symbols {
            let visible = s.other & 3 == 0 || s.other & 3 == 3;
            if s.bind != STB_LOCAL && s.shndx != SHN_UNDEF && s.shndx != SHN_ABS && visible && crate::reach::entry(s.name) {
                graph.entry(base + s.shndx as usize);
            }
        }
        // The plain relocations: read now to explain, or for the roots of an object that names
        // the build tag (a section that names it is a root).
        if explain || object.names_tag {
            let mut relas = Vec::new();
            for (i, rela) in object.rela_of.iter().enumerate() {
                if let (Some(rela), true) = (rela, plain[base + i]) {
                    read_relas(object, *rela, &mut relas)?;
                }
            }
            for r in &relas {
                let target = home(o, r.sym);
                if target.is_none() && crate::reach::loader_reads(object.symbols[r.sym].name) {
                    graph.root(base + r.target);
                }
                if !explain {
                    continue;
                }
                match target {
                    Some(t) => graph.edge(base + r.target, t),
                    None => {
                        if let Some(name) = outside(o, r.sym) {
                            graph.ask(base + r.target, name);
                        }
                    }
                }
            }
        }
        // An FDE keeps nothing by itself; its function keeps what the FDE and its CIE name.
        for (&i, (records, relas)) in &parsed {
            let relocs = by_offset(relas);
            // An FDE's function: the relocation at `pc_begin`.
            let fde_of = |rec: &Record| first_at(&relocs, rec.start + 8).and_then(|sym| home(o, sym));
            for r in relas {
                let target = home(o, r.sym);
                if target.is_none() && crate::reach::loader_reads(object.symbols[r.sym].name) {
                    graph.root(base + i);
                }
                let Some(rec) = record_at(records, r.offset) else { continue };
                let name = explain.then(|| outside(o, r.sym)).flatten();
                let keep = |graph: &mut crate::reach::Graph, f: usize| match (target, name) {
                    (Some(t), _) => graph.link(f, t, Via::Unwind),
                    (None, Some(name)) => graph.ask(f, name),
                    (None, None) => {}
                };
                match rec.cie {
                    Some(_) if r.offset == rec.start + 8 => {}
                    Some(_) => {
                        if let Some(f) = fde_of(rec) {
                            keep(&mut graph, f);
                        }
                    }
                    // A CIE's relocation (the personality): kept by every function whose FDE uses it.
                    None => {
                        for fde in records.iter().filter(|q| q.cie == Some(rec.start)) {
                            if let Some(f) = fde_of(fde) {
                                keep(&mut graph, f);
                            }
                        }
                    }
                }
            }
        }
        frames.extend(parsed.into_iter().map(|(i, (r, relas))| (o, i, r, relas)));
    }
    Ok((graph, first, frames, plain))
}

/// The parsed objects, their processor, and every global definition: name to (object, symbol).
type Parsed<'a> = (Vec<Object<'a>>, Arch, Map<&'a str, (usize, usize)>);

fn parse_all<'a>(files: &[&'a [u8]]) -> Result<Parsed<'a>, String> {
    let mut arch = None;
    let mut objects = Vec::with_capacity(files.len());
    for f in files {
        let (o, a) = parse(f, arch)?;
        arch = Some(a);
        objects.push(o);
    }
    crate::profile::lap("parse");
    let arch = arch.ok_or("no object")?;

    // 1. Bind every relocation's symbol: its own object's definition, else another object's
    // global one, else a name to find outside. (A symbol two units both define, such as the
    // personality reference LLVM adds to each, is the same thing twice; each keeps its own.)
    let mut globals: Map<&str, (usize, usize)> = Map::default();
    for (o, object) in objects.iter().enumerate() {
        for (i, s) in object.symbols.iter().enumerate() {
            if s.bind != STB_LOCAL && s.shndx != SHN_UNDEF && !s.name.is_empty() {
                // r5/Z: the objects of several crates (a node and its dependencies) are one
                // image. A strong name defined twice is two crates that claim one symbol
                // (`#[no_mangle]` in a dependency, or one crate given twice): refused, as a
                // linker refuses it. A weak name (LLVM's personality reference) is the same
                // thing twice, and the first is kept.
                match globals.get(s.name) {
                    Some(&(o2, i2)) if s.bind != STB_WEAK && objects[o2].symbols[i2].bind != STB_WEAK => {
                        return Err(format!("the symbol `{}` is defined twice (objects {o2} and {o})", crate::caps::readable(s.name)));
                    }
                    Some(_) => {}
                    None => {
                        globals.insert(s.name, (o, i));
                    }
                }
            }
        }
    }
    crate::profile::lap("symbols");
    Ok((objects, arch, globals))
}

/// r8/L: the reach graph of a node's objects, read for a person (`reach::Why`): what the load
/// path builds and drops, with the name of each section and the outside names it asks.
pub fn why(files: &[&[u8]]) -> Result<crate::reach::Why, String> {
    let (objects, _, globals) = parse_all(files)?;
    let (graph, ..) = graph(&objects, &globals, true)?;
    let mut labels = Vec::new();
    for (o, object) in objects.iter().enumerate() {
        // The named symbols of each section, in one pass.
        let mut by: Vec<Vec<&Symbol>> = vec![Vec::new(); object.sections.len()];
        for y in object.symbols.iter().filter(|y| y.shndx != SHN_UNDEF && y.kind != STT_SECTION && y.kind != STT_FILE && !y.name.is_empty()) {
            if let Some(list) = by.get_mut(y.shndx as usize) {
                list.push(y);
            }
        }
        for (i, s) in object.sections.iter().enumerate() {
            let own = || by[i].iter().copied();
            let symbol = own().min_by_key(|y| (y.value, y.kind != STT_FUNC, y.bind == STB_LOCAL)).map(|y| y.name.to_string());
            let mut starts: Vec<usize> = own().filter(|y| y.kind == STT_FUNC).map(|y| y.value).collect();
            starts.sort_unstable();
            starts.dedup();
            labels.push(crate::reach::Label { object: o, section: s.name.to_string(), symbol, functions: starts.len(), code: s.flags & SHF_EXECINSTR != 0 });
        }
    }
    Ok(crate::reach::Why::new(graph, labels))
}

/// The parsed objects with every section placed: what the image needs before memory exists.
pub struct Plan<'a> {
    pub arch: Arch,
    objects: Vec<Object<'a>>,
    /// The target of each symbol a relocation names, by object and symbol index.
    bound: Vec<Vec<Option<Target>>>,
    globals: Map<&'a str, (usize, usize)>,
    outside: Vec<(&'a str, bool)>,
    got: Map<Target, usize>,
    /// A thread-local's descriptor: x86-64 `tls_index` pair (16 bytes); AArch64 a TLS
    /// descriptor and its pair (32 bytes).
    pairs: Map<Target, usize>,
    far: Map<usize, usize>,
    local_dynamic: bool,
    pub text: usize,
    pub ro: usize,
    pub rw: usize,
    stubs_at: usize,
    got_at: usize,
    pairs_at: usize,
    ld_at: usize,
    /// Each runtime thread-local an emulated-TLS object names, by its outside index.
    bridges: Map<usize, usize>,
    bridges_at: usize,
    tls_size: usize,
    tls_align: usize,
    loaded: usize,
    /// r7/H: loadable sections that no entry reaches, left out.
    dropped: usize,
}

/// The image after relocation: where the entry symbols are and what to register.
pub struct Linked {
    pub exports: HashMap<String, u64>,
    /// Offset and size of each `.eh_frame` in the image, each followed by a zero word.
    pub eh_frames: Vec<(usize, usize)>,
    /// Every function of the objects, local ones too: its address, size and name, for the
    /// names of node frames in a backtrace (`trace`).
    pub functions: Vec<crate::trace::Function>,
    pub stats: Stats,
}

impl<'a> Plan<'a> {
    pub fn new(files: &[&'a [u8]]) -> Result<Plan<'a>, String> {
        let (mut objects, arch, globals) = parse_all(files)?;
        let pair_len = if arch == Arch::X86_64 { 16 } else { 32 };
        // r7/H: only what the entries reach is loaded (`reach`).
        let dropped = collect(&mut objects, &globals)?;
        crate::profile::lap("mark");
        let mut outside: Vec<(&str, bool)> = Vec::new();
        let mut outside_index: Map<&str, usize> = Map::default();
        let mut bound: Vec<Vec<Option<Target>>> = objects.iter().map(|o| vec![None; o.symbols.len()]).collect();
        for (o, object) in objects.iter().enumerate() {
            for r in &object.relas {
                let s = &object.symbols[r.sym];
                let target = if s.shndx != SHN_UNDEF {
                    Target::Here(o, r.sym)
                } else if let Some((o2, i2)) = globals.get(s.name) {
                    Target::Here(*o2, *i2)
                } else {
                    let n = outside.len();
                    let at = *outside_index.entry(s.name).or_insert(n);
                    if at == n {
                        outside.push((s.name, s.bind == STB_WEAK));
                    }
                    // A name is weak only when every reference to it is weak.
                    outside[at].1 &= s.bind == STB_WEAK;
                    Target::Outside(at)
                };
                bound[o][r.sym] = Some(target);
            }
        }

        // 2. What the relocations need beside the sections: a slot of the offset table for each
        // symbol reached through it, a descriptor for each thread-local, a stub or a veneer for
        // each call that may be out of reach.
        let (mut got, mut pairs, mut far) = (Map::default(), Map::default(), Map::default());
        let mut local_dynamic = false;
        let mut bridges = Map::default();
        for (n, (name, _)) in outside.iter().enumerate() {
            if name.starts_with(EMUTLS) {
                add(&mut bridges, n);
            }
        }
        for (o, object) in objects.iter().enumerate() {
            for r in &object.relas {
                let target = bound[o][r.sym].expect("a bound symbol");
                match (arch, r.kind, target) {
                    (Arch::X86_64, x64::R_GOTPCREL | x64::R_GOTPCRELX | x64::R_REX_GOTPCRELX, _) | (Arch::Aarch64, aa::ADR_GOT_PAGE | aa::LD64_GOT_LO12_NC, _) => add(&mut got, target),
                    (Arch::X86_64, x64::R_TLSGD, _) => add(&mut pairs, target),
                    (Arch::X86_64, x64::R_TLSLD, _) => local_dynamic = true,
                    (Arch::Aarch64, aa::TLSDESC_ADR_PAGE21 | aa::TLSDESC_LD64_LO12 | aa::TLSDESC_ADD_LO12, Target::Outside(n)) if outside[n].0 == TLS_MODULE_BASE => local_dynamic = true,
                    (Arch::Aarch64, aa::TLSDESC_ADR_PAGE21 | aa::TLSDESC_LD64_LO12 | aa::TLSDESC_ADD_LO12, _) => add(&mut pairs, target),
                    (Arch::X86_64, x64::R_PC32 | x64::R_PLT32, Target::Outside(name)) | (Arch::Aarch64, aa::CALL26 | aa::JUMP26, Target::Outside(name)) => add(&mut far, name),
                    _ => {}
                }
            }
        }

        // 3. Layout: three zones in one mapping, so every section reaches every other.
        let zone_index = |z: Zone| match z {
            Zone::Text => 0,
            Zone::Ro => 1,
            _ => 2,
        };
        let mut size = [0usize; 3];
        let (mut tls_size, mut tls_align, mut loaded) = (0, 1, 0);
        for s in objects.iter_mut().flat_map(|o| o.sections.iter_mut()) {
            match s.zone {
                Zone::None => continue,
                Zone::Tls => {
                    tls_size = up(tls_size, s.align);
                    s.at = tls_size;
                    tls_size += s.size;
                    tls_align = tls_align.max(s.align);
                }
                zone => {
                    let z = zone_index(zone);
                    size[z] = up(size[z], s.align);
                    s.at = size[z];
                    // libgcc reads `.eh_frame` up to a zero length word: leave one after it.
                    size[z] += s.size + if s.unwind { 8 } else { 0 };
                }
            }
            loaded += 1;
        }
        let stubs_at = up(size[0], 16);
        size[0] = stubs_at + far.len() * STUB;
        let got_at = up(size[1], 16);
        let pairs_at = got_at + got.len() * 8;
        let ld_at = pairs_at + pairs.len() * pair_len;
        let bridges_at = ld_at + if local_dynamic { pair_len } else { 0 };
        size[1] = bridges_at + bridges.len() * BRIDGE;
        let grain = page(arch);
        let (text, ro, rw) = (up(size[0], grain), up(size[1], grain), up(size[2], grain));
        for s in objects.iter_mut().flat_map(|o| o.sections.iter_mut()) {
            s.at += match s.zone {
                Zone::Ro => text,
                Zone::Rw => text + ro,
                _ => 0,
            };
        }
        if text + ro + rw >= 1 << 31 {
            return Err("the image is larger than 2 GiB".into());
        }
        crate::profile::lap("place");
        Ok(Plan { arch, objects, bound, globals, outside, got, pairs, far, local_dynamic, text, ro, rw, stubs_at, got_at: got_at + text, pairs_at: pairs_at + text, ld_at: ld_at + text, bridges, bridges_at: bridges_at + text, tls_size, tls_align, loaded, dropped })
    }

    /// Bytes of the whole image.
    pub fn size(&self) -> usize {
        (self.text + self.ro + self.rw).max(page(self.arch))
    }

    /// The names the objects take from outside, for a log or a test.
    pub fn undefined(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.outside.iter().map(|o| o.0)
    }

    /// The names the objects take from outside, without the weak references that bind to null
    /// (`caps::null_weak`): what the capability gate reads.
    pub fn asked(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.outside.iter().filter(|o| !(o.1 && crate::caps::null_weak(o.0, crate::System::Linux))).map(|o| o.0)
    }

    /// Write the image for address `base` into `image`, which is zeroed and `size()` bytes long.
    pub fn write(&self, base: u64, image: &mut [u8], host: &mut dyn Host) -> Result<Linked, String> {
        if image.len() != self.size() {
            return Err("the image buffer has the wrong length".into());
        }
        let objects = &self.objects;
        let mut buf = Buf(image);
        let mut template = vec![0u8; self.tls_size];
        for object in objects {
            for s in object.sections.iter().filter(|s| s.kind != SHT_NOBITS) {
                let bytes = match &s.owned {
                    Some(owned) => owned.as_slice(),
                    None => object.bytes.at(s.off, s.size)?,
                };
                match s.zone {
                    Zone::None => {}
                    Zone::Tls => template[s.at..s.at + s.size].copy_from_slice(bytes),
                    _ => buf.put(s.at, bytes)?,
                }
            }
        }

        // Symbol values.
        let mut stats = Stats { text: self.text, ro: self.ro, rw: self.rw, sections: self.loaded, dropped: self.dropped, relocations: objects.iter().map(|o| o.relas.len()).sum(), got_slots: self.got.len(), tls: self.tls_size, ..Stats::default() };
        let mut resolved: Map<usize, u64> = Map::default();
        let outside = &self.outside;
        let mut address = |target: Target, stats: &mut Stats, host: &mut dyn Host| -> Result<u64, String> {
            match target {
                Target::Here(o, i) => {
                    let sym = &objects[o].symbols[i];
                    if sym.shndx == SHN_ABS {
                        return Ok(sym.value as u64);
                    }
                    let s = &objects[o].sections[sym.shndx as usize];
                    match s.zone {
                        Zone::None => Err(format!("`{}` lives in `{}`, which is not loaded", sym.name, s.name)),
                        Zone::Tls => Err(format!("`{}` is a thread-local, used as an address", sym.name)),
                        _ => Ok(base + (s.at + sym.value) as u64),
                    }
                }
                Target::Outside(n) => {
                    if let Some(addr) = resolved.get(&n) {
                        return Ok(*addr);
                    }
                    let (name, weak) = outside[n];
                    let addr = if let Some(slot) = self.bridges.get(&n) {
                        base + (self.bridges_at + slot * BRIDGE) as u64
                    } else if weak && crate::caps::null_weak(name, crate::System::Linux) {
                        // An optional hook of the C code that no list names: null, never looked up.
                        0
                    } else if name == "__tls_get_addr" {
                        host.tls_entry()
                    } else if let Some(found) = host.granted(name) {
                        stats.from_system += 1;
                        match found {
                            Ok(addr) => addr,
                            Err(_) if weak => 0,
                            Err(why) => return Err(why),
                        }
                    } else {
                        match host.find(name) {
                            Some((addr, true)) => {
                                stats.from_runtime += 1;
                                addr
                            }
                            Some((addr, false)) if crate::system_symbol(name, crate::System::Linux) => {
                                stats.from_system += 1;
                                addr
                            }
                            Some(_) => return Err(format!("`{name}` is neither a symbol of the runtime library nor one of the C symbols a node may use")),
                            None if weak => 0,
                            None => return Err(format!("undefined symbol `{name}`")),
                        }
                    };
                    resolved.insert(n, addr);
                    Ok(addr)
                }
            }
        };
        // The offset of a thread-local of this image in its block, or None.
        let thread_local = |target: Target| -> Option<u64> {
            let Target::Here(o, i) = target else { return None };
            let sym = &objects[o].symbols[i];
            objects[o].sections.get(sym.shndx as usize).filter(|s| s.zone == Zone::Tls).map(|s| (s.at + sym.value) as u64)
        };
        let name_of = |target: Target| match target {
            Target::Here(o, i) => objects[o].symbols[i].name,
            Target::Outside(n) => outside[n].0,
        };

        // Every outside name first, in the order the objects name them: a missing one is the
        // same error on every run, not the first one a hash map happens to visit. (A thread-local
        // of the runtime has no address to find: its descriptor is made below.)
        for (n, (name, _)) in outside.iter().enumerate() {
            if *name != TLS_MODULE_BASE && !self.pairs.contains_key(&Target::Outside(n)) {
                address(Target::Outside(n), &mut stats, host)?;
            }
        }

        // The offset table, the thread-local template and descriptors.
        for (target, slot) in &self.got {
            if thread_local(*target).is_some() {
                return Err(format!("`{}`: initial-exec thread-local access is not supported", name_of(*target)));
            }
            buf.w64(self.got_at + slot * 8, address(*target, &mut stats, host)?)?;
        }
        // The template must be whole before it is registered: apply what relocates it first.
        for (o, object) in objects.iter().enumerate() {
            for r in object.relas.iter().filter(|r| object.sections[r.target].zone == Zone::Tls) {
                let abs = if self.arch == Arch::X86_64 { x64::R_64 } else { aa::ABS64 };
                if r.kind != abs {
                    return Err(format!("relocation {} in a thread-local template", r.kind));
                }
                let at = object.sections[r.target].at + r.offset;
                let value = (address(self.bind(o, r.sym), &mut stats, host)? as i64 + r.addend) as u64;
                template.get_mut(at..at + 8).ok_or("a relocation past its section")?.copy_from_slice(&value.to_le_bytes());
            }
        }
        // The static form when the host has a place: every access below is rewritten to the
        // local-exec form where its sequence is the standard one, and the pairs of the rest give
        // the same address through the call.
        let fixed = if self.tls_size > 0 { host.tls_static(&template, self.tls_align) } else { None };
        let own = match fixed {
            Some(_) => Some(TLS_STATIC),
            None => (self.tls_size > 0).then(|| host.tls_template(template, self.tls_align)),
        };
        let fixed_or_0 = fixed.unwrap_or(0) as u64;
        let entry = if self.pairs.is_empty() && !self.local_dynamic { 0 } else { host.tls_entry() };
        let pair_len = if self.arch == Arch::X86_64 { 16 } else { 32 };
        let descriptor = |buf: &mut Buf, at: usize, module: u64, offset: u64| -> Result<(), String> {
            let pair = if self.arch == Arch::X86_64 {
                at
            } else {
                // A TLS descriptor: the resolver, and its argument (the pair after it).
                buf.w64(at, entry)?;
                buf.w64(at + 8, base + at as u64 + 16)?;
                at + 16
            };
            buf.w64(pair, module)?;
            buf.w64(pair + 8, offset)
        };
        for (target, slot) in &self.pairs {
            let (module, offset) = match (thread_local(*target), *target) {
                (Some(offset), _) => (own.expect("a template"), fixed_or_0.wrapping_add(offset)),
                // A thread-local of the runtime library (std's own): glibc's pair for it.
                (None, Target::Outside(n)) => {
                    stats.from_runtime += 1;
                    host.tls_runtime(outside[n].0).ok_or_else(|| format!("`{}` is in no library's thread-local block", outside[n].0))?
                }
                (None, _) => return Err(format!("`{}` is not a thread-local", name_of(*target))),
            };
            descriptor(&mut buf, self.pairs_at + slot * pair_len, module, offset)?;
        }
        if self.local_dynamic {
            let module = own.ok_or("a local-dynamic access with no thread-local section")?;
            descriptor(&mut buf, self.ld_at, module, 0)?;
        }
        // An emulated-TLS object reaches std's thread-locals through control records; the
        // runtime's std uses native TLS, so each record bridges to glibc's pair for the variable.
        if !self.bridges.is_empty() {
            let bridge = match host.find(BRIDGE_FN) {
                Some((addr, true)) => addr,
                _ => return Err(format!("the runtime library has no `{BRIDGE_FN}` for an emulated-TLS object")),
            };
            for (n, slot) in &self.bridges {
                let name = outside[*n].0;
                let var = &name[EMUTLS.len()..];
                let (module, offset) = host.tls_runtime(var).ok_or_else(|| format!("`{name}`: `{var}` is in no library's thread-local block"))?;
                stats.from_runtime += 1;
                let at = self.bridges_at + slot * BRIDGE;
                // size 0, align 0 (the mark no compiled record has), slot 0, then the bridge.
                buf.w64(at + 24, base + at as u64 + 32)?;
                buf.w64(at + 32, bridge)?;
                buf.w64(at + 40, module)?;
                buf.w64(at + 48, offset)?;
            }
        }

        // The relocations.
        let mut stubs_used: Map<usize, u64> = Map::default();
        // The call sites of rewritten thread-local sequences: no relocation applies there.
        let mut rewritten: Sites = Sites::default();
        for (o, object) in objects.iter().enumerate() {
            for r in &object.relas {
                let section = &object.sections[r.target];
                if section.zone == Zone::Tls || rewritten.contains(&(o, section.at + r.offset)) {
                    continue;
                }
                if r.offset + 4 > section.size || section.kind == SHT_NOBITS {
                    return Err(format!("a relocation past the end of `{}`", section.name));
                }
                let target = self.bind(o, r.sym);
                let site = section.at + r.offset;
                let p = base + site as u64;
                let (pc, a) = (p as i64, r.addend);
                let fits = |v: i64, what: &str| i32::try_from(v).map(|v| v as u32).map_err(|_| format!("`{}` is out of 32-bit reach ({what})", name_of(target)));
                let mut stub = |s: u64, buf: &mut Buf| -> Result<u64, String> {
                    let Target::Outside(name) = target else { return Err(format!("`{}` is out of reach inside the image", name_of(target))) };
                    let at = self.stubs_at + self.far[&name] * STUB;
                    if stubs_used.insert(name, base + at as u64).is_none() {
                        match self.arch {
                            // jmp *2(%rip); ud2; the 64-bit target
                            Arch::X86_64 => buf.put(at, &[0xff, 0x25, 2, 0, 0, 0, 0x0f, 0x0b])?,
                            Arch::Aarch64 => buf.put(at, &a64::VENEER)?,
                        }
                        buf.w64(at + 8, s)?;
                    }
                    Ok(base + at as u64)
                };
                let tls_slot = |target: Target| -> Result<u64, String> {
                    if let Target::Outside(n) = target {
                        if outside[n].0 == TLS_MODULE_BASE {
                            return Ok(base + self.ld_at as u64);
                        }
                    }
                    Ok(base + (self.pairs_at + self.pairs[&target] * pair_len) as u64)
                };
                let insn = |buf: &mut Buf, f: &dyn Fn(u32) -> Option<u32>, what: &str| -> Result<(), String> {
                    let old = buf.r32(site)?;
                    let new = f(old).ok_or_else(|| format!("`{}` is out of reach of the instruction ({what})", name_of(target)))?;
                    buf.w32(site, new)
                };
                match (self.arch, r.kind) {
                    (Arch::X86_64, x64::R_64) | (Arch::Aarch64, aa::ABS64) => buf.w64(site, (address(target, &mut stats, host)? as i64 + a) as u64)?,
                    (Arch::X86_64, x64::R_PC64) | (Arch::Aarch64, aa::PREL64) => buf.w64(site, (address(target, &mut stats, host)? as i64 + a - pc) as u64)?,
                    (Arch::X86_64, x64::R_PC32 | x64::R_PLT32) => {
                        let mut s = address(target, &mut stats, host)? as i64;
                        if i32::try_from(s + a - pc).is_err() {
                            // A call to a function more than 2 GiB away goes through a stub here.
                            s = stub(s as u64, &mut buf)? as i64;
                        }
                        buf.w32(site, fits(s + a - pc, "pc-relative")?)?;
                    }
                    (Arch::X86_64, x64::R_GOTPCREL | x64::R_GOTPCRELX | x64::R_REX_GOTPCRELX) => buf.w32(site, fits((base as usize + self.got_at + self.got[&target] * 8) as i64 + a - pc, "offset table")?)?,
                    (Arch::X86_64, x64::R_TLSGD | x64::R_TLSLD) if fixed.is_some() && self.x64_le(o, r, &mut buf, site, thread_local(target), fixed.unwrap_or(0), &mut rewritten)? => {}
                    (Arch::X86_64, x64::R_TLSGD) => buf.w32(site, fits(tls_slot(target)? as i64 + a - pc, "thread-local pair")?)?,
                    (Arch::X86_64, x64::R_TLSLD) => buf.w32(site, fits((base as usize + self.ld_at) as i64 + a - pc, "thread-local pair")?)?,
                    (Arch::X86_64, x64::R_DTPOFF32 | x64::R_DTPOFF64) => {
                        let v = thread_local(target).ok_or_else(|| format!("`{}` is not a thread-local of this image", name_of(target)))? as i64 + a + fixed.unwrap_or(0);
                        if r.kind == x64::R_DTPOFF64 {
                            buf.w64(site, v as u64)?
                        } else {
                            buf.w32(site, fits(v, "thread-local offset")?)?
                        }
                    }
                    (Arch::X86_64, x64::R_32) => {
                        let v = address(target, &mut stats, host)? as i64 + a;
                        buf.w32(site, u32::try_from(v).map_err(|_| format!("`{}` does not fit 32 bits: compile the node as position-independent code", name_of(target)))?)?;
                    }
                    (Arch::X86_64, x64::R_32S) => buf.w32(site, fits(address(target, &mut stats, host)? as i64 + a, "absolute: compile the node as position-independent code")?)?,

                    (Arch::Aarch64, aa::NONE | aa::TLSDESC_CALL) => {}
                    (Arch::Aarch64, aa::ABS32) => {
                        let v = address(target, &mut stats, host)? as i64 + a;
                        buf.w32(site, u32::try_from(v).map_err(|_| format!("`{}` does not fit 32 bits", name_of(target)))?)?;
                    }
                    (Arch::Aarch64, aa::PREL32) => buf.w32(site, fits(address(target, &mut stats, host)? as i64 + a - pc, "pc-relative data: the runtime is too far")?)?,
                    (Arch::Aarch64, aa::CALL26 | aa::JUMP26) => {
                        let mut s = address(target, &mut stats, host)? as i64;
                        if a64::branch26(0, s + a - pc).is_none() {
                            // A call more than 128 MiB away goes through a veneer here.
                            s = stub(s as u64, &mut buf)? as i64;
                        }
                        insn(&mut buf, &|i| a64::branch26(i, s + a - pc), "branch")?;
                    }
                    (Arch::Aarch64, aa::ADR_PREL_PG_HI21) => {
                        let s = (address(target, &mut stats, host)? as i64 + a) as u64;
                        insn(&mut buf, &|i| a64::adrp(i, s, p), "page address: the runtime is more than 4 GiB away")?;
                    }
                    (Arch::Aarch64, aa::ADR_PREL_LO21) => {
                        let s = address(target, &mut stats, host)? as i64 + a;
                        insn(&mut buf, &|i| a64::adr(i, s - pc), "adr")?;
                    }
                    (Arch::Aarch64, aa::ADD_ABS_LO12_NC | aa::LDST8_ABS_LO12_NC | aa::LDST16_ABS_LO12_NC | aa::LDST32_ABS_LO12_NC | aa::LDST64_ABS_LO12_NC | aa::LDST128_ABS_LO12_NC) => {
                        let s = (address(target, &mut stats, host)? as i64 + a) as u64;
                        insn(&mut buf, &|i| a64::lo12(i, s), "low 12 bits, misaligned")?;
                    }
                    (Arch::Aarch64, aa::CONDBR19 | aa::LD_PREL_LO19) => {
                        let s = address(target, &mut stats, host)? as i64 + a;
                        insn(&mut buf, &|i| a64::imm19(i, s - pc), "19-bit branch")?;
                    }
                    (Arch::Aarch64, aa::TSTBR14) => {
                        let s = address(target, &mut stats, host)? as i64 + a;
                        insn(&mut buf, &|i| a64::imm14(i, s - pc), "14-bit branch")?;
                    }
                    (Arch::Aarch64, aa::ADR_GOT_PAGE) => {
                        let s = base + (self.got_at + self.got[&target] * 8) as u64;
                        insn(&mut buf, &|i| a64::adrp(i, s, p), "offset table")?;
                    }
                    (Arch::Aarch64, aa::LD64_GOT_LO12_NC) => {
                        let s = base + (self.got_at + self.got[&target] * 8) as u64;
                        insn(&mut buf, &|i| a64::lo12(i, s), "offset table")?;
                    }
                    (Arch::Aarch64, aa::TLSDESC_ADR_PAGE21) if fixed.is_some() && (thread_local(target).is_some() || name_of(target) == TLS_MODULE_BASE) && self.a64_le(o, r, &mut buf, site, thread_local(target).map(|v| v as i64 + a), fixed.unwrap_or(0), &mut rewritten)? => {}
                    (Arch::Aarch64, aa::TLSDESC_ADR_PAGE21) => {
                        let s = (tls_slot(target)? as i64 + a) as u64;
                        insn(&mut buf, &|i| a64::adrp(i, s, p), "thread-local descriptor")?;
                    }
                    (Arch::Aarch64, aa::TLSDESC_LD64_LO12 | aa::TLSDESC_ADD_LO12) => {
                        let s = (tls_slot(target)? as i64 + a) as u64;
                        insn(&mut buf, &|i| a64::lo12(i, s), "thread-local descriptor")?;
                    }
                    (Arch::Aarch64, aa::TLSLD_ADD_DTPREL_HI12 | aa::TLSLD_ADD_DTPREL_LO12_NC) => {
                        let v = (thread_local(target).ok_or_else(|| format!("`{}` is not a thread-local of this image", name_of(target)))? as i64 + a + fixed.unwrap_or(0)) as u64;
                        if r.kind == aa::TLSLD_ADD_DTPREL_HI12 {
                            insn(&mut buf, &|i| a64::hi12(i, v), "thread-local offset")?;
                        } else {
                            // The ADD form: no scale.
                            insn(&mut buf, &|i| Some((i & 0xffc0_03ff) | (((v & 0xfff) as u32) << 10)), "thread-local offset")?;
                        }
                    }
                    (_, other) => return Err(format!("relocation type {other} in `{}` is not one this linker applies", section.name)),
                }
            }
        }
        stats.stubs = stubs_used.len();

        // What the host may look up: the defined global symbols that are entries (r8/M: what a
        // cdylib exports, `reach::entry`; a copy of every mangled name cost a tenth of the link).
        let mut exports = HashMap::new();
        for (name, (o, i)) in &self.globals {
            if !matches!(objects[*o].symbols[*i].kind, STT_SECTION | STT_FILE | STT_TLS) && crate::reach::entry(name) {
                if let Ok(addr) = address(Target::Here(*o, *i), &mut stats, host) {
                    exports.insert(name.to_string(), addr);
                }
            }
        }
        let eh_frames: Vec<(usize, usize)> = objects.iter().flat_map(|o| o.sections.iter()).filter(|s| s.unwind && s.zone != Zone::None).map(|s| (s.at, s.size)).collect();
        stats.unwind_entries = eh_frames.iter().map(|(at, size)| entries(buf.0, *at, *size)).sum();
        // An image that can leave code running, or a pointer into itself, stays mapped.
        stats.pinned = (self.tls_size > 0)
            .then(|| "it declares a thread-local, whose destructor can run at any thread's exit".to_string())
            .or_else(|| resolved.keys().filter_map(|n| crate::outlives(outside[*n].0)).min().map(str::to_string));
        let functions = objects
            .iter()
            .flat_map(|o| o.symbols.iter().map(move |s| (o, s)))
            .filter(|(o, s)| s.kind == STT_FUNC && o.sections.get(s.shndx as usize).is_some_and(|t| t.zone == Zone::Text))
            .map(|(o, s)| (base + (o.sections[s.shndx as usize].at + s.value) as u64, s.size as u64, s.name.to_string()))
            .collect();
        Ok(Linked { exports, eh_frames, functions, stats })
    }
}

impl Plan<'_> {
    /// What symbol `sym` of object `o`, which a relocation names, is.
    fn bind(&self, o: usize, sym: usize) -> Target {
        self.bound[o][sym].expect("every symbol a relocation names is bound")
    }

    /// Is the relocation at `offset` of object `o`'s section `section` a call of
    /// `__tls_get_addr`, of kind `kind`.
    fn tls_call(&self, o: usize, section: usize, offset: usize, kinds: &[u32]) -> bool {
        let object = &self.objects[o];
        object.relas.iter().any(|q| {
            q.target == section
                && q.offset == offset
                && kinds.contains(&q.kind)
                && match self.bind(o, q.sym) {
                    Target::Outside(n) => self.outside[n].0 == "__tls_get_addr",
                    Target::Here(..) => false,
                }
        })
    }

    /// x86-64: rewrite a general-dynamic (`lea x@tlsgd(%rip),%rdi` with prefixes, `call
    /// __tls_get_addr`, 16 bytes) or local-dynamic (`lea x@tlsld(%rip),%rdi; call
    /// __tls_get_addr`, 12 bytes) sequence to the local-exec form `ld` writes; `fixed` is the
    /// block's offset from the thread pointer, `var` the variable's offset in the block (None
    /// for local-dynamic). False when the bytes are not the standard sequence: it keeps its call.
    #[allow(clippy::too_many_arguments)]
    fn x64_le(&self, o: usize, r: &Rela, buf: &mut Buf, site: usize, var: Option<u64>, fixed: i64, rewritten: &mut Sites) -> Result<bool, String> {
        let section = r.target;
        let at = self.objects[o].sections[section].at;
        let calls = [x64::R_PLT32, x64::R_PC32];
        if r.kind == x64::R_TLSLD {
            let Some(start) = site.checked_sub(3) else { return Ok(false) };
            let b = buf.0.get(start..start + 12).ok_or("a relocation past the image")?;
            if b[..3] != [0x48, 0x8d, 0x3d] || b[7] != 0xe8 || !self.tls_call(o, section, r.offset + 5, &calls) {
                return Ok(false);
            }
            // data16 data16 data16 mov %fs:0, %rax: the block's offsets are added by the
            // DTPOFF32 fields after it, which hold offsets from the thread pointer.
            buf.put(start, &[0x66, 0x66, 0x66, 0x64, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0])?;
            rewritten.insert((o, at + r.offset + 5));
            return Ok(true);
        }
        let Some(var) = var else { return Ok(false) };
        let Some(start) = site.checked_sub(4) else { return Ok(false) };
        let b = buf.0.get(start..start + 16).ok_or("a relocation past the image")?;
        if b[..4] != [0x66, 0x48, 0x8d, 0x3d] || b[8..12] != [0x66, 0x66, 0x48, 0xe8] || !self.tls_call(o, section, r.offset + 8, &calls) {
            return Ok(false);
        }
        let Ok(off) = i32::try_from(fixed + var as i64) else { return Ok(false) };
        // mov %fs:0, %rax; lea off(%rax), %rax
        buf.put(start, &[0x64, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0, 0x48, 0x8d, 0x80])?;
        buf.put(start + 12, &off.to_le_bytes())?;
        rewritten.insert((o, at + r.offset + 8));
        Ok(true)
    }

    /// AArch64: rewrite a TLS descriptor sequence (`adrp x0; ldr xN, [x0]; add x0, x0; blr xN`)
    /// to the local-exec form `ld` writes: `movz x0, #hi, lsl 16; movk x0, #lo; nop; nop`, x0
    /// the variable's offset from the thread pointer (for `_TLS_MODULE_BASE_`, `var` None, the
    /// block's base: 0, since the DTPREL offsets after it hold the whole offset). False when the
    /// instructions are not that sequence: it keeps its descriptor.
    #[allow(clippy::too_many_arguments)]
    fn a64_le(&self, o: usize, r: &Rela, buf: &mut Buf, site: usize, var: Option<i64>, fixed: i64, rewritten: &mut Sites) -> Result<bool, String> {
        let section = r.target;
        let at = self.objects[o].sections[section].at;
        let ins: Vec<u32> = (0..4).map(|i| buf.r32(site + 4 * i)).collect::<Result<_, _>>()?;
        let ldr_rt = ins[1] & 31;
        let standard = ins[0] & 0x9f00_001f == 0x9000_0000
            && ins[1] & 0xffc0_03e0 == 0xf940_0000
            && ins[2] & 0xffc0_03ff == 0x9100_0000
            && ins[3] & 0xffff_fc1f == 0xd63f_0000
            && (ins[3] >> 5) & 31 == ldr_rt
            && [(4, aa::TLSDESC_LD64_LO12), (8, aa::TLSDESC_ADD_LO12), (12, aa::TLSDESC_CALL)].iter().all(|(d, k)| self.objects[o].relas.iter().any(|q| q.target == section && q.offset == r.offset + d && q.kind == *k && q.sym == r.sym));
        if !standard {
            return Ok(false);
        }
        let value = match var {
            Some(v) => fixed + v,
            None => 0,
        };
        let Ok(v) = u32::try_from(value) else { return Ok(false) };
        const NOP: u32 = 0xd503_201f;
        buf.w32(site, 0xd2a0_0000 | ((v >> 16) << 5))?;
        buf.w32(site + 4, 0xf280_0000 | ((v & 0xffff) << 5))?;
        buf.w32(site + 8, NOP)?;
        buf.w32(site + 12, NOP)?;
        for d in [4, 8, 12] {
            rewritten.insert((o, at + r.offset + d));
        }
        Ok(true)
    }
}

/// The records of an `.eh_frame` section (CIEs and FDEs together): a count for the log.
fn entries(image: &[u8], at: usize, size: usize) -> usize {
    let (mut off, mut n) = (0, 0);
    while off + 4 <= size {
        let len = u32::from_le_bytes(image[at + off..at + off + 4].try_into().unwrap()) as usize;
        if len == 0 {
            break;
        }
        off += 4 + len;
        n += 1;
    }
    n
}

#[cfg(target_os = "linux")]
pub mod os {
    use super::{Host, Plan};
    use crate::tls;
    use crate::{Arch, Stats};
    use std::collections::HashMap;
    use std::ffi::{c_void, CString};
    use std::path::Path;

    extern "C" {
        // libgcc's registry of unwind tables that no loaded library owns.
        fn __register_frame(begin: *const u8);
        fn __deregister_frame(begin: *const u8);
    }

    /// The libraries a node object is linked against: files goofi ships, opened by the system loader.
    pub struct Runtime {
        /// Each library's handle and the range its image occupies.
        libraries: Vec<(*mut c_void, usize, usize)>,
    }

    // The handles are process-wide and never closed.
    unsafe impl Send for Runtime {}
    unsafe impl Sync for Runtime {}

    impl Runtime {
        pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
            let mut libraries = Vec::new();
            for path in paths {
                let path = path.as_ref();
                let c = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
                // SAFETY: a plain dlopen; the symbols are bound now and stay private to the handle.
                let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
                if handle.is_null() {
                    let why = unsafe { std::ffi::CStr::from_ptr(libc::dlerror()) }.to_string_lossy().into_owned();
                    return Err(format!("{}: {why}", path.display()));
                }
                let (lo, hi) = extent(handle).ok_or_else(|| format!("{}: no program headers", path.display()))?;
                libraries.push((handle, lo, hi));
            }
            Ok(Runtime { libraries })
        }

        /// An export of the runtime libraries, by its exact name.
        pub fn symbol(&self, name: &str) -> Option<*const u8> {
            self.find(name).filter(|f| f.1).map(|f| f.0 as *const u8)
        }

        /// r8/J: the address a C name of the loader's list binds to without the system grant:
        /// the runtime library's export, the C symbol it lends, the process's own (`dlsym`), or
        /// for `__tls_get_addr` the loader's own entry. What `objhost names` checks.
        pub fn c_address(&self, name: &str) -> Option<usize> {
            if name == "__tls_get_addr" {
                return Some(tls::entry());
            }
            self.find(name).map(|f| f.0)
        }

        /// The address of `name` in a runtime library, and whether that library itself defines it
        /// (a handle also answers for the C library it depends on). The C symbols a library lends
        /// (`goofi_rt_c_symbol`: the compiler builtins it links, which it does not export) come
        /// next, then the process's own.
        fn find(&self, name: &str) -> Option<(usize, bool)> {
            // r8/K: a bounded name binds goofi's checked version, never the system's own.
            if let Some(addr) = crate::bounded::address(crate::caps::undecorate(name, crate::System::Linux)) {
                return Some((addr as usize, false));
            }
            let c = CString::new(name).ok()?;
            for (handle, lo, hi) in &self.libraries {
                let addr = unsafe { libc::dlsym(*handle, c.as_ptr()) } as usize;
                if addr != 0 {
                    return Some((addr, addr >= *lo && addr < *hi));
                }
            }
            for (handle, ..) in &self.libraries {
                let lend = unsafe { libc::dlsym(*handle, c"goofi_rt_c_symbol".as_ptr()) };
                if !lend.is_null() {
                    // SAFETY: the runtime's table of C symbols, which takes a NUL-terminated name.
                    let lend = unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const libc::c_char) -> *const c_void>(lend) };
                    let addr = unsafe { lend(c.as_ptr()) } as usize;
                    if addr != 0 {
                        return Some((addr, false));
                    }
                }
            }
            let addr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) } as usize;
            (addr != 0).then_some((addr, false))
        }

        fn low(&self) -> Option<usize> {
            self.libraries.iter().map(|l| l.1).min()
        }
    }

    /// The address range of a loaded library, from its link map and program headers.
    fn extent(handle: *mut c_void) -> Option<(usize, usize)> {
        #[repr(C)]
        struct LinkMap {
            addr: usize,
            name: *const libc::c_char,
        }
        let mut map: *const LinkMap = std::ptr::null();
        // SAFETY: RTLD_DI_LINKMAP stores a `link_map *`.
        if unsafe { libc::dlinfo(handle, libc::RTLD_DI_LINKMAP, &mut map as *mut _ as *mut c_void) } != 0 || map.is_null() {
            return None;
        }
        struct Find {
            base: usize,
            range: Option<(usize, usize)>,
        }
        unsafe extern "C" fn visit(info: *mut libc::dl_phdr_info, _size: usize, data: *mut c_void) -> i32 {
            let find = &mut *(data as *mut Find);
            let info = &*info;
            if info.dlpi_addr as usize != find.base {
                return 0;
            }
            let (mut lo, mut hi) = (usize::MAX, 0);
            for i in 0..info.dlpi_phnum as usize {
                let ph = &*info.dlpi_phdr.add(i);
                if ph.p_type == libc::PT_LOAD {
                    lo = lo.min(find.base + ph.p_vaddr as usize);
                    hi = hi.max(find.base + (ph.p_vaddr + ph.p_memsz) as usize);
                }
            }
            find.range = Some((lo, hi));
            1
        }
        let mut find = Find { base: unsafe { (*map).addr }, range: None };
        unsafe { libc::dl_iterate_phdr(Some(visit), &mut find as *mut Find as *mut c_void) };
        find.range
    }

    /// Write the `len` bytes of text at `base` to a sealed memfd and map it read+execute there.
    unsafe fn map_text_memfd(base: usize, len: usize) -> Result<(), String> {
        let fd = libc::memfd_create(c"goofi-node-text".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING);
        if fd < 0 {
            return Err(format!("memfd_create: {}", std::io::Error::last_os_error()));
        }
        let mut off = 0usize;
        while off < len {
            let n = libc::pwrite(fd, (base + off) as *const c_void, len - off, off as libc::off_t);
            if n <= 0 {
                let why = std::io::Error::last_os_error();
                libc::close(fd);
                return Err(format!("write to memfd: {why}"));
            }
            off += n as usize;
        }
        // The file can no longer change, so the executable view is the code that was written.
        libc::fcntl(fd, libc::F_ADD_SEALS, libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL);
        let at = libc::mmap(base as *mut c_void, len, libc::PROT_READ | libc::PROT_EXEC, libc::MAP_SHARED | libc::MAP_FIXED, fd, 0);
        libc::close(fd);
        if at == libc::MAP_FAILED {
            return Err(format!("the system refused a memfd-backed executable mapping: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    /// An image whose one reason to stay mapped is a thread it may start, counted by the runtime
    /// (`goofi_rt_image_add`) when the runtime counts threads: then it is unmapped once its
    /// threads have ended, instead of never.
    fn counted(plan: &Plan, rt: &Runtime, base: usize, len: usize) -> Option<(u64, extern "C" fn(u64) -> usize, extern "C" fn(u64))> {
        let mut reasons = plan.undefined().filter_map(crate::outlives);
        if plan.tls_size > 0 || !reasons.all(|r| r.starts_with("it can start a thread")) {
            return None;
        }
        let (add, live, remove) = (rt.symbol("goofi_rt_image_add")?, rt.symbol("goofi_rt_image_live")?, rt.symbol("goofi_rt_image_remove")?);
        // SAFETY: the runtime's three functions of `hook::threads`, with these C signatures.
        unsafe {
            let add = std::mem::transmute::<*const u8, extern "C" fn(usize, usize) -> u64>(add);
            Some((add(base, len), std::mem::transmute::<*const u8, extern "C" fn(u64) -> usize>(live), std::mem::transmute::<*const u8, extern "C" fn(u64)>(remove)))
        }
    }

    struct Live<'a>(&'a Runtime, Option<tls::arena::Place>, Option<&'a crate::Libraries>);

    impl Host for Live<'_> {
        fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
            let libs = self.2?;
            let system = crate::System::Linux;
            // r8/K: under the system grant a bounded name binds the system's own function from
            // the grant's libraries, as before; with none of them it keeps the checked version.
            if crate::bounded::is_bounded(crate::caps::undecorate(name, system), system) {
                return libs.find(name).map(Ok);
            }
            crate::caps::system_import(crate::caps::undecorate(name, system), system).then(|| libs.find(name).ok_or_else(|| libs.refusal(name)))
        }
        fn tls_static(&mut self, template: &[u8], align: usize) -> Option<i64> {
            let (place, offset) = tls::arena::place(template, align)?;
            self.1 = Some(place);
            Some(offset as i64)
        }
        fn find(&mut self, name: &str) -> Option<(u64, bool)> {
            self.0.find(name).map(|(a, r)| (a as u64, r))
        }
        fn tls_template(&mut self, bytes: Vec<u8>, align: usize) -> u64 {
            (tls::EMULATED | tls::register(tls::Template { bytes, align })) as u64
        }
        fn tls_runtime(&mut self, name: &str) -> Option<(u64, u64)> {
            let (addr, _) = self.0.find(name)?;
            tls::locate(addr).map(|(m, o)| (m as u64, o as u64))
        }
        fn tls_entry(&mut self) -> u64 {
            tls::entry() as u64
        }
    }

    /// One crate's objects, linked and mapped. Dropping it unmaps it, unless it is pinned.
    pub struct Image {
        base: usize,
        len: usize,
        eh_frames: Vec<usize>,
        exports: HashMap<String, u64>,
        stats: Stats,
        /// The runtime's count of the threads this image started (feature `counted-threads` of
        /// the runtime): its id, and the runtime's `goofi_rt_image_live` and `_remove`.
        counted: Option<(u64, extern "C" fn(u64) -> usize, extern "C" fn(u64))>,
        /// The place of the image's own thread-locals in the static arena, if it has one.
        tls: Option<tls::arena::Place>,
    }

    // The mapping is plain memory; what runs in it is the caller's contract.
    unsafe impl Send for Image {}
    unsafe impl Sync for Image {}

    /// A fresh writable mapping of `len` bytes, below the runtime library when the system has a
    /// hole there, so that calls into the runtime are direct.
    fn map(rt: &Runtime, len: usize) -> Result<usize, String> {
        const STEP: usize = 64 << 20;
        let anon = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
        let hints = rt.low().into_iter().flat_map(|low| (1..8).filter_map(move |k| low.checked_sub(len + k * STEP)));
        for hint in hints.chain(std::iter::once(0)) {
            let hint = hint & !(super::page(here()) - 1);
            // SAFETY: a fresh private mapping; with a hint and no MAP_FIXED it never replaces one.
            let at = unsafe { libc::mmap(hint as *mut c_void, len, libc::PROT_READ | libc::PROT_WRITE, anon, -1, 0) };
            if at == libc::MAP_FAILED {
                continue;
            }
            if hint == 0 || at as usize == hint {
                return Ok(at as usize);
            }
            unsafe { libc::munmap(at, len) };
        }
        Err(format!("mmap of {len} bytes failed: {}", std::io::Error::last_os_error()))
    }

    /// The instruction cache of AArch64 does not see what the data side wrote: clean the data
    /// cache to the point of unification and drop the stale instructions, line by line.
    #[cfg(target_arch = "aarch64")]
    unsafe fn sync_icache(start: usize, len: usize) {
        let ctr: u64;
        std::arch::asm!("mrs {}, ctr_el0", out(reg) ctr);
        let dline = 4usize << ((ctr >> 16) & 0xf);
        let iline = 4usize << (ctr & 0xf);
        let mut at = start & !(dline - 1);
        while at < start + len {
            std::arch::asm!("dc cvau, {}", in(reg) at);
            at += dline;
        }
        std::arch::asm!("dsb ish");
        at = start & !(iline - 1);
        while at < start + len {
            std::arch::asm!("ic ivau, {}", in(reg) at);
            at += iline;
        }
        std::arch::asm!("dsb ish", "isb");
    }

    #[cfg(not(target_arch = "aarch64"))]
    unsafe fn sync_icache(_start: usize, _len: usize) {}

    fn here() -> Arch {
        if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else {
            Arch::X86_64
        }
    }

    impl Image {
        /// Link `objects`, the ELF relocatable objects of one crate, against `rt`.
        pub fn load(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
            Image::load_with(objects, rt, true)
        }

        /// [`Image::load`], with the unwind tables registered or (`unwind` false) left out: the
        /// broken variant of the panic fixture, where a panic in the image cannot unwind.
        pub fn load_with(objects: &[&[u8]], rt: &Runtime, unwind: bool) -> Result<Image, String> {
            Image::load_full(objects, rt, unwind, false, None)
        }

        /// [`Image::load`] with the system grant: the system names come from `libs`.
        pub fn load_granted(objects: &[&[u8]], rt: &Runtime, libs: &crate::Libraries) -> Result<Image, String> {
            Image::load_full(objects, rt, true, false, Some(libs))
        }

        /// [`Image::load`], with the text backed by a memfd: the relocated code is written to the
        /// file, then the file is mapped read+execute over the text. No anonymous page is ever
        /// made executable (what SELinux `deny_execmem` refuses), and no writable view of the
        /// code stays mapped. The address is the same, so no relocation differs.
        pub fn load_memfd(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
            Image::load_full(objects, rt, true, true, None)
        }

        fn load_full(objects: &[&[u8]], rt: &Runtime, unwind: bool, memfd: bool, libs: Option<&crate::Libraries>) -> Result<Image, String> {
            Image::load_plan(Plan::new(objects)?, rt, unwind, memfd, libs)
        }

        /// r8/M: map and link a plan that the capability gate has read (`caps::load`): one
        /// parse for the check and the link.
        pub(crate) fn load_plan(plan: Plan, rt: &Runtime, unwind: bool, memfd: bool, libs: Option<&crate::Libraries>) -> Result<Image, String> {
            let here = here();
            if plan.arch != here {
                return Err(format!("the objects are for {:?}, this process is {here:?}", plan.arch));
            }
            // SAFETY: sysconf reads a constant of the system.
            let kernel = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
            if kernel > super::page(here) {
                return Err(format!("this system's pages are {kernel} bytes, larger than the image's grain of {}", super::page(here)));
            }
            let len = plan.size();
            let base = map(rt, len)?;
            crate::profile::lap("map");
            // From here a failure drops `image`, which gives the mapping back.
            let mut image = Image { base, len, eh_frames: Vec::new(), exports: HashMap::new(), stats: Stats::default(), counted: None, tls: None };
            // SAFETY: `base` is `len` fresh, zeroed, writable bytes that only this function knows.
            let bytes = unsafe { std::slice::from_raw_parts_mut(base as *mut u8, len) };
            let mut live = Live(rt, None, libs);
            let linked = plan.write(base as u64, bytes, &mut live)?;
            crate::profile::lap("relocate");
            image.tls = live.1;
            image.exports = linked.exports;
            image.stats = linked.stats;
            // Seal: code is never writable and executable at once.
            // SAFETY: the two ranges are whole pages of the mapping.
            unsafe {
                if plan.text > 0 && memfd {
                    map_text_memfd(base, plan.text)?;
                } else if plan.text > 0 && libc::mprotect(base as *mut c_void, plan.text, libc::PROT_READ | libc::PROT_EXEC) != 0 {
                    return Err(format!("the system refused executable memory: {}", std::io::Error::last_os_error()));
                }
                if plan.ro > 0 && libc::mprotect((base + plan.text) as *mut c_void, plan.ro, libc::PROT_READ) != 0 {
                    return Err(format!("mprotect: {}", std::io::Error::last_os_error()));
                }
                sync_icache(base, plan.text);
            }
            if unwind {
                for (at, _) in linked.eh_frames {
                    // SAFETY: a relocated `.eh_frame` with a zero terminator after it, alive until `drop`.
                    unsafe { __register_frame((base + at) as *const u8) };
                    image.eh_frames.push(base + at);
                }
            }
            crate::trace::register(base, len, linked.functions);
            image.counted = image.stats.pinned.as_ref().and_then(|_| counted(&plan, rt, base, len));
            if image.counted.is_some() {
                image.stats.pinned = None;
            }
            crate::profile::lap("protect");
            Ok(image)
        }

        /// The address of a global symbol the image defines.
        pub fn symbol(&self, name: &str) -> Option<*const u8> {
            self.exports.get(name).map(|a| *a as *const u8)
        }

        /// Make the node's thread-local data of the calling thread ready: once on each thread
        /// that existed before `load` (the loading thread and every thread made later are
        /// ready already), before node code runs on it. One comparison when it is ready.
        pub fn enter(&self) {
            if let Some(p) = &self.tls {
                p.enter();
            }
        }

        /// Does the image reach its own thread-locals at a fixed offset from the thread pointer
        /// (the local-exec form), rather than through a call.
        pub fn tls_static(&self) -> bool {
            self.tls.is_some()
        }

        pub fn stats(&self) -> &Stats {
            &self.stats
        }

        /// The mapping: where it starts and how long it is.
        pub fn range(&self) -> (usize, usize) {
            (self.base, self.len)
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            if self.stats.pinned.is_some() {
                return;
            }
            if let Some((id, live, remove)) = self.counted {
                // A thread the image started still runs: the image stays, as a pinned one does.
                if live(id) > 0 {
                    return;
                }
                remove(id);
            }
            crate::trace::unregister(self.base);
            // SAFETY: the frames were registered by `load`; the range is the mapping `load` made.
            // The range stays reserved with no access, so a stale pointer into it faults and no
            // later mapping can land there.
            unsafe {
                for frame in &self.eh_frames {
                    __deregister_frame(*frame as *const u8);
                }
                libc::mmap(self.base as *mut c_void, self.len, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED | libc::MAP_NORESERVE, -1, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// r7/H: rustc 1.97, `--crate-type lib --emit=obj -C opt-level=2 -C codegen-units=1` of: a
    /// `#[no_mangle] extern "C" fn probe_entry` that calls a helper and `kept_import`; a
    /// `pub fn unreached` (a Rust name, so no entry) that calls `dropped_import`; and a
    /// `#[used] static KEEP` that nothing names.
    #[test]
    fn keeps_what_the_entry_reaches() {
        use super::{records, Plan, Zone};
        for file in ["reach-x86_64-unknown-linux-gnu.o", "reach-aarch64-unknown-linux-gnu.o"] {
            let mut bytes = crate::directives::fixture(file);
            let plan = Plan::new(&[&bytes]).unwrap();
            let names: Vec<&str> = plan.undefined().collect();
            assert_eq!(names, ["kept_import"], "{file}: an import of a dropped section is no import");
            let o = &plan.objects[0];
            let home = |name: &str| o.symbols.iter().find(|s| s.name.ends_with(name)).unwrap().shndx as usize;
            let kept = |name: &str| o.sections[home(name)].zone != Zone::None;
            assert!(kept("probe_entry") && kept("6helper") && kept("4KEEP") && !kept("9unreached"), "{file}");
            // The object has three FDEs (the three functions). The FDE of `unreached` is taken out
            // of `.eh_frame`; it did not keep its function.
            let eh = o.sections.iter().find(|s| s.unwind).unwrap();
            let fdes = records(eh.owned.as_deref().unwrap()).unwrap().iter().filter(|r| r.cie.is_some()).count();
            assert_eq!(fdes, 2, "{file}");
            // Without `SHF_GNU_RETAIN`, nothing keeps `KEEP`.
            let at = u64::from_le_bytes(bytes[0x28..0x30].try_into().unwrap()) as usize + home("4KEEP") * u16::from_le_bytes(bytes[0x3a..0x3c].try_into().unwrap()) as usize + 8;
            let flags = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
            assert!(flags & super::SHF_GNU_RETAIN != 0);
            bytes[at..at + 8].copy_from_slice(&(flags & !super::SHF_GNU_RETAIN).to_le_bytes());
            let plan = Plan::new(&[&bytes]).unwrap();
            let o = &plan.objects[0];
            let s = o.symbols.iter().find(|s| s.name.ends_with("4KEEP")).unwrap();
            assert_eq!(o.sections[s.shndx as usize].zone, Zone::None, "{file}");
        }
    }

    /// Each zone of an AArch64 image starts on a 64 KiB boundary (any page size of Linux there),
    /// an x86-64 image's on 4 KiB. The objects: a node file with read-only data (`#[used]`).
    #[test]
    fn zones_on_the_largest_page() {
        for (file, grain) in [("used-elf-a64.o", 0x1_0000), ("used-elf.o", 0x1000)] {
            let bytes = crate::directives::fixture(file);
            let plan = super::Plan::new(&[&bytes]).unwrap();
            assert!(plan.text > 0 && plan.ro > 0, "{file}: text {} ro {}", plan.text, plan.ro);
            assert!(plan.text.is_multiple_of(grain) && plan.ro.is_multiple_of(grain) && plan.rw.is_multiple_of(grain), "{file}: text {} ro {} rw {}", plan.text, plan.ro, plan.rw);
        }
    }
}
