//! Mach-O relocatable objects (macOS, ARM64 and x86-64): the objects `rustc --emit=obj` makes
//! for Apple targets, linked in memory.
//!
//! `Plan` is plain byte work and builds on every system. `os` is the macOS part: code memory
//! from `mmap(MAP_JIT)` (the one kind of memory the hardened runtime lets a signed process make
//! executable, with the `com.apple.security.cs.allow-jit` entitlement), written while the thread
//! has JIT write access (`pthread_jit_write_protect_np` on Apple silicon); data memory next to it;
//! `__register_frame` for each FDE of `__eh_frame`.
//!
//! Unwinding uses DWARF FDEs only: each FDE of `__eh_frame`, and for a function whose unwind
//! info is compact alone (`__compact_unwind`, the linker's input for an image's `__unwind_info`,
//! which this loader does not build) an FDE the plan writes from the compact encoding
//! (`compact_fde`). A function whose unwind info is neither is counted (`Stats::no_dwarf`) and
//! the image is refused: a panic through it could not be caught.
//!
//! A node's own thread-locals (`__thread_vars`): the plan writes each descriptor with the
//! loader's thunk and the image's key (`Plan::set_tls`, `tls::mac`), so the node's code, which
//! calls `desc->thunk(desc)` for every access, reaches a block the loader makes for each thread.
//!
//! Text and data are two mappings (a `MAP_JIT` mapping cannot be placed with `MAP_FIXED`), so the
//! plan takes two base addresses. They must be within reach of each other: 4 GiB on ARM64
//! (`ADRP`), 2 GiB on x86-64.

use std::collections::HashMap;

use crate::{a64, up, Arch, Buf, Bytes, Stats};

/// The grain of the layout: the largest page of the machines that run the format. Apple silicon
/// has 16 KiB pages, so a protection set on a 4 KiB zone would also cover its neighbour.
pub(crate) fn page(arch: Arch) -> usize {
    match arch {
        Arch::Aarch64 => 0x4000,
        Arch::X86_64 => 0x1000,
    }
}

const MH_MAGIC_64: u32 = 0xfeed_facf;
const CPU_X86_64: u32 = 0x0100_0007;
const CPU_ARM64: u32 = 0x0100_000c;
const MH_OBJECT: u32 = 1;
const MH_SUBSECTIONS_VIA_SYMBOLS: u32 = 0x2000;
const LC_SEGMENT_64: u32 = 0x19;
const LC_SYMTAB: u32 = 0x2;

const S_ZEROFILL: u32 = 0x1;
const S_CSTRING_LITERALS: u32 = 0x2;
const S_4BYTE_LITERALS: u32 = 0x3;
const S_8BYTE_LITERALS: u32 = 0x4;
const S_16BYTE_LITERALS: u32 = 0xe;
const S_MOD_INIT_FUNC_POINTERS: u32 = 0x9;
const S_MOD_TERM_FUNC_POINTERS: u32 = 0xa;
const S_THREAD_LOCAL_REGULAR: u32 = 0x11;
const S_THREAD_LOCAL_ZEROFILL: u32 = 0x12;
const S_THREAD_LOCAL_VARIABLES: u32 = 0x13;
const S_THREAD_LOCAL_VARIABLE_POINTERS: u32 = 0x14;
const S_THREAD_LOCAL_INIT_FUNCTION_POINTERS: u32 = 0x15;
const S_ATTR_PURE_INSTRUCTIONS: u32 = 0x8000_0000;
const S_ATTR_SOME_INSTRUCTIONS: u32 = 0x400;
const S_ATTR_DEBUG: u32 = 0x0200_0000;
const S_ATTR_NO_DEAD_STRIP: u32 = 0x1000_0000;

const N_STAB: u8 = 0xe0;
const N_TYPE: u8 = 0x0e;
const N_UNDF: u8 = 0x0;
const N_ABS: u8 = 0x2;
const N_SECT: u8 = 0xe;
const N_EXT: u8 = 0x01;
const N_PEXT: u8 = 0x10;
const N_NO_DEAD_STRIP: u16 = 0x20;
const N_ALT_ENTRY: u16 = 0x200;
const N_WEAK_REF: u16 = 0x40;
const N_WEAK_DEF: u16 = 0x80;

mod arm {
    pub const UNSIGNED: u8 = 0;
    pub const SUBTRACTOR: u8 = 1;
    pub const BRANCH26: u8 = 2;
    pub const PAGE21: u8 = 3;
    pub const PAGEOFF12: u8 = 4;
    pub const GOT_LOAD_PAGE21: u8 = 5;
    pub const GOT_LOAD_PAGEOFF12: u8 = 6;
    pub const POINTER_TO_GOT: u8 = 7;
    pub const TLVP_LOAD_PAGE21: u8 = 8;
    pub const TLVP_LOAD_PAGEOFF12: u8 = 9;
    pub const ADDEND: u8 = 10;
}

mod x64 {
    pub const UNSIGNED: u8 = 0;
    pub const SIGNED: u8 = 1;
    pub const BRANCH: u8 = 2;
    pub const GOT_LOAD: u8 = 3;
    pub const GOT: u8 = 4;
    pub const SUBTRACTOR: u8 = 5;
    pub const SIGNED_1: u8 = 6;
    pub const SIGNED_2: u8 = 7;
    pub const SIGNED_4: u8 = 8;
    pub const TLV: u8 = 9;
}

/// A control record for a runtime thread-local an emulated-TLS object names.
const BRIDGE: usize = 32;
/// A far call: on x86-64 `jmp *2(%rip); ud2; .quad target`, on ARM64 a veneer.
const STUB: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
    Skip,
    Text,
    Ro,
    Rw,
    /// Thread-local data: the template of each thread's block (`__thread_data` is copied into
    /// the read-only zone; `__thread_bss` has only an offset).
    Tls,
    /// Thread-local descriptors (`__thread_vars`): 24 bytes each, thunk, key, offset.
    Tlv,
}

struct Section<'a> {
    seg: &'a str,
    name: &'a str,
    /// Address in the object's own address space.
    addr: u64,
    size: usize,
    data: Option<&'a [u8]>,
    align: usize,
    /// r7/H: the section's flags, its relocations (offsets from this section's start), and the
    /// FDEs of `__eh_frame` whose function is dropped (offset, length): inert bytes, neither
    /// fixed nor registered.
    flags: u32,
    rel: Vec<Reloc>,
    dead: Vec<(usize, usize)>,
    zone: Zone,
    /// Offset in the image at layout.
    at: usize,
    /// Thread-local data: offset in each thread's block.
    tls: usize,
}

struct Symbol<'a> {
    name: &'a str,
    kind: u8,
    ext: bool,
    /// r7/H: a private external (hidden visibility: no entry), a debugger entry.
    pext: bool,
    stab: bool,
    /// 1-based section ordinal, or 0.
    sect: usize,
    desc: u16,
    value: u64,
}

#[derive(Clone, Copy)]
struct Reloc {
    offset: usize,
    index: usize,
    pcrel: bool,
    length: u8,
    external: bool,
    kind: u8,
}

struct Object<'a> {
    sections: Vec<Section<'a>>,
    symbols: Vec<Symbol<'a>>,
    /// r7/H: the sections (pieces, see `split`) each section of the load commands became.
    ords: Vec<Vec<usize>>,
}

impl Object<'_> {
    /// The piece of load-command section `ord` that holds the object address `old`. An address
    /// at a piece's end is its own when no piece starts there.
    fn locate(&self, ord: usize, old: u64) -> Option<usize> {
        let mut found = None;
        for &p in self.ords.get(ord)? {
            let s = &self.sections[p];
            if old >= s.addr && old <= s.addr + s.size as u64 {
                found = Some(p);
                if old < s.addr + s.size as u64 {
                    break;
                }
            }
        }
        found
    }

    /// The loaded piece of any section that holds the object address `old`.
    fn holder(&self, old: u64) -> Option<usize> {
        self.sections.iter().position(|t| old >= t.addr && old < t.addr + t.size as u64 && t.zone != Zone::Skip)
    }
}

fn name16(raw: &[u8]) -> Result<&str, String> {
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    std::str::from_utf8(&raw[..end]).map_err(|e| e.to_string())
}

fn parse(bytes: &[u8]) -> Result<(Object<'_>, Arch), String> {
    let b = Bytes(bytes);
    if b.u32(0)? != MH_MAGIC_64 {
        return Err("not a 64-bit Mach-O file".into());
    }
    let arch = match b.u32(4)? {
        CPU_X86_64 => Arch::X86_64,
        CPU_ARM64 => Arch::Aarch64,
        cpu => return Err(format!("a Mach-O object for cpu {cpu:#x}, not x86-64 or ARM64")),
    };
    if b.u32(12)? != MH_OBJECT {
        return Err("not a relocatable object (a linked image is refused here)".into());
    }
    let ncmds = b.u32(16)? as usize;
    let mut sections = Vec::new();
    let mut symtab = None;
    let mut at = 32;
    for _ in 0..ncmds {
        let (cmd, size) = (b.u32(at)?, b.u32(at + 4)? as usize);
        if size < 8 {
            return Err("a load command of size 0".into());
        }
        b.at(at, size)?;
        match cmd {
            LC_SEGMENT_64 => {
                let n = b.u32(at + 64)? as usize;
                for i in 0..n {
                    let h = at + 72 + i * 80;
                    let (name, seg) = (name16(b.at(h, 16)?)?, name16(b.at(h + 16, 16)?)?);
                    let (addr, size) = (b.u64(h + 32)?, b.u64(h + 40)? as usize);
                    let (offset, align_log) = (b.u32(h + 48)? as usize, b.u32(h + 52)?);
                    let (reloff, nreloc, flags) = (b.u32(h + 56)? as usize, b.u32(h + 60)? as usize, b.u32(h + 64)?);
                    if align_log > 12 {
                        return Err(format!("section `{seg},{name}` asks for alignment 2^{align_log}"));
                    }
                    b.at(reloff, nreloc.checked_mul(8).ok_or("relocation count overflow")?)?;
                    let kind = flags & 0xff;
                    let zerofill = matches!(kind, S_ZEROFILL | S_THREAD_LOCAL_ZEROFILL);
                    let zone = if flags & S_ATTR_DEBUG != 0 || seg == "__DWARF" || (seg == "__LD" && name == "__compact_unwind") || name == "__objc_imageinfo" {
                        Zone::Skip
                    } else if matches!(name, "__objc_classlist" | "__objc_nlclslist" | "__objc_catlist" | "__objc_nlcatlist" | "__objc_protolist") {
                        // A class, category or protocol written into the object: only dyld's
                        // registration of an image (`_objc_map_images`) reads these, and it has
                        // no public entry. objc2 defines classes at run time (`define_class!`).
                        return Err(format!("the object defines Objective-C classes, categories or protocols statically (`{seg},{name}`): define them at run time"));
                    } else if matches!(kind, S_MOD_INIT_FUNC_POINTERS | S_MOD_TERM_FUNC_POINTERS | S_THREAD_LOCAL_INIT_FUNCTION_POINTERS) {
                        return Err(format!("the object has section `{seg},{name}`: code that runs at load or exit is refused"));
                    } else if matches!(kind, S_THREAD_LOCAL_REGULAR | S_THREAD_LOCAL_ZEROFILL) {
                        Zone::Tls
                    } else if kind == S_THREAD_LOCAL_VARIABLES {
                        if size % 24 != 0 {
                            return Err(format!("section `{seg},{name}`: {size} bytes are not thread-local descriptors"));
                        }
                        Zone::Tlv
                    } else if kind == S_THREAD_LOCAL_VARIABLE_POINTERS {
                        return Err(format!("the object has section `{seg},{name}`: a linked image's section, refused here"));
                    } else if flags & (S_ATTR_PURE_INSTRUCTIONS | S_ATTR_SOME_INSTRUCTIONS) != 0 {
                        Zone::Text
                    } else if seg == "__TEXT" || (seg == "__DATA" && name == "__const") {
                        Zone::Ro
                    } else {
                        Zone::Rw
                    };
                    let data = if zerofill || size == 0 { None } else { Some(b.at(offset, size)?) };
                    // The relocations of a section that is not loaded are not read (debug
                    // sections), except the compact unwind entries.
                    let rel = if zone == Zone::Skip && name != "__compact_unwind" { Vec::new() } else { relocs(bytes, reloff, nreloc)? };
                    sections.push(Section { seg, name, addr, size, data, align: 1 << align_log, flags, rel, dead: Vec::new(), zone, at: 0, tls: 0 });
                }
            }
            LC_SYMTAB => symtab = Some((b.u32(at + 8)? as usize, b.u32(at + 12)? as usize, b.u32(at + 16)? as usize, b.u32(at + 20)? as usize)),
            _ => {}
        }
        at += size;
    }
    // An empty codegen unit has no symbol table.
    let (symoff, nsyms, stroff, strsize) = symtab.unwrap_or((0, 0, 0, 0));
    b.at(stroff, strsize)?;
    let mut symbols = Vec::with_capacity(nsyms);
    for i in 0..nsyms {
        let s = symoff + i * 16;
        let (strx, kind, sect, desc, value) = (b.u32(s)? as usize, b.u8(s + 4)?, b.u8(s + 5)? as usize, b.u16(s + 6)?, b.u64(s + 8)?);
        if strx >= strsize {
            return Err(format!("symbol {i} has a name outside the string table"));
        }
        if kind & N_STAB == 0 && kind & N_TYPE == N_SECT {
            let s = sect.checked_sub(1).and_then(|s| sections.get(s)).ok_or_else(|| format!("symbol {i} names section {sect} of {}", sections.len()))?;
            if value < s.addr || value > s.addr + s.size as u64 {
                return Err(format!("symbol {i} lies outside its section"));
            }
        }
        let stab = kind & N_STAB != 0;
        symbols.push(Symbol { name: b.cstr(stroff + strx)?, kind: kind & N_TYPE, ext: kind & N_EXT != 0 && !stab, pext: kind & N_PEXT != 0, stab, sect, desc, value });
    }
    let mut object = Object { ords: (0..sections.len()).map(|i| vec![i]).collect(), sections, symbols };
    if b.u32(24)? & MH_SUBSECTIONS_VIA_SYMBOLS != 0 {
        split(&mut object);
    }
    Ok((object, arch))
}

/// r7/H: an object with `MH_SUBSECTIONS_VIA_SYMBOLS` (LLVM sets it) promises that each section
/// is a run of atoms, one from each symbol to the next, and that no code falls through an atom's
/// end or refers into another atom without a relocation. Each atom becomes a section of its own
/// (a piece): the unit `collect` keeps or drops, as `ld -dead_strip` does. Not split: literal
/// sections (C strings, 4-, 8- and 16-byte literals; whole), `__eh_frame` (its FDEs follow their
/// functions, see `collect`), thread-local data and descriptors, sections that are not loaded.
/// A temporary label (`L...`) and an alternate entry (`N_ALT_ENTRY`) start no atom.
fn split(object: &mut Object) {
    let old = std::mem::take(&mut object.sections);
    let mut cuts: Vec<Vec<usize>> = vec![vec![0]; old.len()];
    for s in object.symbols.iter().filter(|s| s.kind == N_SECT && !s.stab && s.desc & N_ALT_ENTRY == 0 && !s.name.starts_with('L')) {
        let at = (s.value - old[s.sect - 1].addr) as usize;
        if at < old[s.sect - 1].size {
            cuts[s.sect - 1].push(at);
        }
    }
    object.ords.clear();
    for (k, s) in old.into_iter().enumerate() {
        let whole = !matches!(s.zone, Zone::Text | Zone::Ro | Zone::Rw) || s.name == "__eh_frame" || matches!(s.flags & 0xff, S_CSTRING_LITERALS | S_4BYTE_LITERALS | S_8BYTE_LITERALS | S_16BYTE_LITERALS);
        let mut at = std::mem::take(&mut cuts[k]);
        if whole {
            at.truncate(1);
        }
        at.sort_unstable();
        at.dedup();
        let mut rel: Vec<Vec<Reloc>> = vec![Vec::new(); at.len()];
        for r in &s.rel {
            let p = at.partition_point(|a| *a <= r.offset) - 1;
            rel[p].push(Reloc { offset: r.offset - at[p], ..*r });
        }
        let first = object.sections.len();
        for (j, (&start, rel)) in at.iter().zip(rel).enumerate() {
            let end = at.get(j + 1).copied().unwrap_or(s.size);
            // The atom keeps the alignment its offset had in the section.
            let align = if start == 0 { s.align } else { s.align.min(1 << start.trailing_zeros()) };
            object.sections.push(Section { addr: s.addr + start as u64, size: end - start, data: s.data.map(|d| &d[start..end]), align, rel, dead: Vec::new(), ..s });
        }
        object.ords.push((first..object.sections.len()).collect());
    }
    for s in object.symbols.iter_mut().filter(|s| s.kind == N_SECT && !s.stab) {
        let pieces = &object.ords[s.sect - 1];
        let p = pieces.iter().rev().find(|p| object.sections[**p].addr <= s.value).copied().unwrap_or(pieces[0]);
        s.sect = p + 1;
    }
}

fn relocs(bytes: &[u8], reloff: usize, n: usize) -> Result<Vec<Reloc>, String> {
    let b = Bytes(bytes);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let r = reloff + i * 8;
        let (address, info) = (b.u32(r)?, b.u32(r + 4)?);
        if address & 0x8000_0000 != 0 {
            return Err("a scattered relocation: not used on x86-64 or ARM64".into());
        }
        out.push(Reloc { offset: address as usize, index: (info & 0x00ff_ffff) as usize, pcrel: info >> 24 & 1 != 0, length: (info >> 25 & 3) as u8, external: info >> 27 & 1 != 0, kind: (info >> 28) as u8 });
    }
    Ok(out)
}

/// Where a relocation of a section points, for `collect`.
enum Aim {
    /// A section (piece) of the image, numbered across the objects.
    Here(usize),
    /// A name no object defines (its C name).
    Outside(String),
    /// Somewhere in a load-command section whose pieces cannot be told apart from the field.
    Any(usize),
    None,
}

/// The object address a section-relative relocation's field holds: absolute (`UNSIGNED`), or on
/// x86-64 pc-relative from the field's end plus the bytes after it.
fn field_address(arch: Arch, s: &Section, r: &Reloc) -> Option<u64> {
    let data = s.data?;
    let width = 1usize << r.length;
    let raw = data.get(r.offset..r.offset + width)?;
    let content = match width {
        4 => i32::from_le_bytes(raw.try_into().ok()?) as i64,
        8 => i64::from_le_bytes(raw.try_into().ok()?),
        _ => return None,
    };
    match (arch, r.pcrel, r.kind) {
        (_, false, 0) => Some(if width == 4 { content as u32 as u64 } else { content as u64 }),
        (Arch::X86_64, true, x64::SIGNED | x64::BRANCH | x64::SIGNED_1 | x64::SIGNED_2 | x64::SIGNED_4) => {
            let extra = match r.kind {
                x64::SIGNED_1 => 1,
                x64::SIGNED_2 => 2,
                x64::SIGNED_4 => 4,
                _ => 0,
            };
            Some((s.addr as i64 + r.offset as i64 + 4 + extra + content) as u64)
        }
        _ => None,
    }
}

fn aim(objects: &[Object], base: &[usize], defs: &HashMap<&str, (usize, usize)>, arch: Arch, o: usize, s: &Section, r: &Reloc) -> Aim {
    let object = &objects[o];
    if arch == Arch::Aarch64 && r.kind == arm::ADDEND {
        return Aim::None;
    }
    if !r.external {
        let Some(k) = r.index.checked_sub(1).filter(|k| *k < object.ords.len()) else { return Aim::None };
        return match field_address(arch, s, r).and_then(|old| object.locate(k, old)) {
            Some(p) => Aim::Here(base[o] + p),
            None => Aim::Any(k),
        };
    }
    let Some(sym) = object.symbols.get(r.index) else { return Aim::None };
    if sym.kind == N_SECT {
        Aim::Here(base[o] + sym.sect - 1)
    } else if let Some(&(o2, i2)) = defs.get(sym.name) {
        Aim::Here(base[o2] + objects[o2].symbols[i2].sect - 1)
    } else if sym.kind == N_UNDF {
        Aim::Outside(sym.name.strip_prefix('_').unwrap_or(sym.name).to_string())
    } else {
        Aim::None
    }
}

/// r7/H: keep the pieces the node reaches, as `ld -dead_strip` does (see `crate::reach`); give
/// the others no memory (`Zone::Skip`) and answer their count.
///
/// Mach-O rules:
/// - Roots: an external symbol that is not private (`N_PEXT`) and is an entry; a symbol with
///   `N_NO_DEAD_STRIP` (`#[used]`); a section with `S_ATTR_NO_DEAD_STRIP`; a piece that names
///   the runtime build tag.
/// - Edges: each relocation of a piece to the piece that defines its target (a name defined in
///   another object: its first definition, as the plan resolves it). A section-relative
///   relocation points at the piece that holds the address its field holds; when the field does
///   not tell (an ARM64 instruction), at every piece of that section.
/// - `__eh_frame`: an FDE follows its function and does not keep it. Its function is the target
///   of the relocation at its function pointer, or, with no relocation (x86-64), the address the
///   pointer holds. A kept function keeps what its FDE names (the LSDA) and what the FDE's CIE
///   names (the personality). The section is kept when one FDE is; the FDEs of dropped functions
///   stay as bytes that nothing registers, and their relocations are taken out. A
///   `__eh_frame` that does not parse keeps everything it names.
/// - `__compact_unwind` (not loaded): an entry follows its function; a kept function keeps the
///   entry's personality and LSDA.
/// - Static constructors (`__mod_init_func`, `__thread_init`) and Objective-C class, category
///   and protocol lists are refused at parse, as before. `__objc_selrefs` is split at its
///   symbols: a slot is registered only when kept code names it. Thread-local descriptors and
///   their data are whole sections, kept when code names a descriptor.
///
/// The references with no relocation: inside one atom (a function's own branches and literal
/// pools: one piece), the x86-64 `__eh_frame` pointers (handled above), and a
/// `__compact_unwind` entry (handled above). Nothing else may cross an atom's end
/// (`MH_SUBSECTIONS_VIA_SYMBOLS`); an object without that flag is one piece per section.
fn collect(objects: &mut [Object], defs: &HashMap<&str, (usize, usize)>, arch: Arch) -> Result<usize, String> {
    let (graph, base, frames) = graph(objects, defs, arch, false);
    let mut kept = graph.mark();
    for (o, si, list) in frames {
        let s = &mut objects[o].sections[si];
        let dead: Vec<(usize, usize)> = list.iter().filter(|f| f.func.is_some_and(|p| !kept[p])).map(|f| (f.off, f.len)).collect();
        if list.iter().any(|f| f.func.is_none_or(|p| kept[p])) {
            kept[base[o] + si] = true;
        }
        s.rel.retain(|r| !dead.iter().any(|d| r.offset >= d.0 && r.offset < d.0 + d.1));
        s.dead = dead;
    }
    let mut dropped = 0;
    for (o, object) in objects.iter_mut().enumerate() {
        for (si, s) in object.sections.iter_mut().enumerate() {
            if s.zone != Zone::Skip && !kept[base[o] + si] {
                s.zone = Zone::Skip;
                dropped += 1;
            }
        }
    }
    Ok(dropped)
}

/// An `__eh_frame` piece's FDEs, each with the piece of its function: (object, piece, FDEs).
type Frames = Vec<(usize, usize, Vec<Follows>)>;

/// The reach graph of `objects` (see `collect`), the graph number of each object's piece 0, and
/// the FDEs of each `__eh_frame`. `explain`: also record which piece names each outside name
/// (r8/L, `why`).
fn graph(objects: &[Object], defs: &HashMap<&str, (usize, usize)>, arch: Arch, explain: bool) -> (crate::reach::Graph, Vec<usize>, Frames) {
    use crate::reach::Via;
    let mut base = Vec::with_capacity(objects.len());
    let mut n = 0;
    for o in objects.iter() {
        base.push(n);
        n += o.sections.len();
    }
    let mut graph = if explain { crate::reach::Graph::explaining(n) } else { crate::reach::Graph::new(n) };
    // Per `__eh_frame` piece (object, piece): each FDE's offset and length, and the piece of its
    // function (None: a pointer this collector cannot place; the FDE stays).
    let mut frames: Frames = Vec::new();
    let mut rooted_frames: Vec<usize> = Vec::new();
    {
        for (o, object) in objects.iter().enumerate() {
            for (i, s) in object.symbols.iter().enumerate() {
                if s.kind != N_SECT || s.stab {
                    continue;
                }
                let c = s.name.strip_prefix('_').unwrap_or(s.name);
                let entry = s.ext && !s.pext && crate::reach::entry(c) && defs.get(s.name) == Some(&(o, i));
                if entry {
                    graph.entry(base[o] + s.sect - 1);
                } else if s.desc & N_NO_DEAD_STRIP != 0 {
                    graph.root(base[o] + s.sect - 1);
                }
            }
            for (si, s) in object.sections.iter().enumerate() {
                let node = base[o] + si;
                let link_to = |graph: &mut crate::reach::Graph, from: usize, a: Aim, via: Via| match a {
                    Aim::Here(t) => graph.link(from, t, via),
                    Aim::Any(k) => {
                        for p in &object.ords[k] {
                            graph.link(from, base[o] + p, via);
                        }
                    }
                    Aim::Outside(name) if crate::reach::loader_reads(&name) => graph.root(from),
                    Aim::Outside(name) => graph.ask(from, &name),
                    Aim::None => {}
                };
                let edge_to = |graph: &mut crate::reach::Graph, from: usize, a: Aim| link_to(graph, from, a, Via::Reference);
                let unwind_to = |graph: &mut crate::reach::Graph, from: usize, a: Aim| link_to(graph, from, a, Via::Unwind);
                if s.seg == "__LD" && s.name == "__compact_unwind" {
                    for r in s.rel.iter().filter(|r| r.offset % 32 == 0) {
                        let Some(func) = s.data.and_then(|d| d.get(r.offset..r.offset + 8)).map(|f| u64::from_le_bytes(f.try_into().unwrap())) else { continue };
                        let f = if r.external {
                            match aim(objects, &base, defs, arch, o, s, r) {
                                Aim::Here(t) => Some(t),
                                _ => None,
                            }
                        } else {
                            r.index.checked_sub(1).and_then(|k| object.locate(k, func)).map(|p| base[o] + p)
                        };
                        let Some(f) = f else { continue };
                        for q in s.rel.iter().filter(|q| q.offset == r.offset + 16 || q.offset == r.offset + 24) {
                            unwind_to(&mut graph, f, aim(objects, &base, defs, arch, o, s, q));
                        }
                    }
                    continue;
                }
                if s.zone == Zone::Skip {
                    continue;
                }
                if s.flags & S_ATTR_NO_DEAD_STRIP != 0 {
                    graph.root(node);
                }
                if s.name == "__eh_frame" {
                    match fdes(s) {
                        Ok(Records { fdes: list, cies }) => {
                            let mut out = Vec::new();
                            for Fde { off, len, cie: cie_at, func: ptr, lsda } in list {
                                let at = |q: usize| s.rel.iter().filter(move |r| r.offset == q);
                                // The function: the UNSIGNED relocation at the pointer (after a
                                // SUBTRACTOR), or the address the pointer holds.
                                let f = match at(off + 8).find(|r| r.kind == 0) {
                                    Some(r) => match aim(objects, &base, defs, arch, o, s, r) {
                                        Aim::Here(t) => Some(t),
                                        _ => None,
                                    },
                                    None => ptr.and_then(|old| object.holder(old)).map(|p| base[o] + p),
                                };
                                let Some(f) = f else {
                                    // A pointer this collector cannot place: the FDE keeps what
                                    // it names, and stays.
                                    for r in s.rel.iter().filter(|r| r.offset >= off && r.offset < off + len) {
                                        edge_to(&mut graph, node, aim(objects, &base, defs, arch, o, s, r));
                                    }
                                    rooted_frames.push(node);
                                    out.push(Follows { off, len, func: None });
                                    continue;
                                };
                                for r in s.rel.iter().filter(|r| r.offset > off + 8 && r.offset < off + len) {
                                    unwind_to(&mut graph, f, aim(objects, &base, defs, arch, o, s, r));
                                }
                                if let Some((q, old)) = lsda {
                                    if at(q).next().is_none() {
                                        if let Some(p) = object.holder(old) {
                                            graph.link(f, base[o] + p, Via::Unwind);
                                        }
                                    }
                                }
                                if let Some(&(c, clen)) = cies.iter().find(|c| c.0 == cie_at) {
                                    for r in s.rel.iter().filter(|r| r.offset >= c && r.offset < c + clen) {
                                        unwind_to(&mut graph, f, aim(objects, &base, defs, arch, o, s, r));
                                    }
                                }
                                out.push(Follows { off, len, func: Some(f) });
                            }
                            frames.push((o, si, out));
                        }
                        Err(_) => {
                            for r in &s.rel {
                                edge_to(&mut graph, node, aim(objects, &base, defs, arch, o, s, r));
                            }
                            rooted_frames.push(node);
                        }
                    }
                    continue;
                }
                for r in &s.rel {
                    edge_to(&mut graph, node, aim(objects, &base, defs, arch, o, s, r));
                }
            }
        }
    }
    for &f in &rooted_frames {
        graph.root(f);
    }
    (graph, base, frames)
}

/// An FDE of `__eh_frame` as `collect` reads it: its offset, its length with the length field,
/// its CIE's offset, the object address its function pointer holds, and the offset and address
/// of its LSDA pointer when it has one.
struct Fde {
    off: usize,
    len: usize,
    cie: usize,
    func: Option<u64>,
    lsda: Option<(usize, u64)>,
}

/// An FDE and the piece of the function it follows.
struct Follows {
    off: usize,
    len: usize,
    func: Option<usize>,
}

/// The records of one `__eh_frame`: each FDE, and each CIE (offset, length).
struct Records {
    fdes: Vec<Fde>,
    cies: Vec<(usize, usize)>,
}

fn fdes(s: &Section) -> Result<Records, String> {
    let data = s.data.unwrap_or(&[]);
    let (mut out, mut cies) = (Vec::new(), Vec::new());
    let mut info: HashMap<usize, (bool, bool, Option<bool>)> = HashMap::new();
    let read = |at: usize, wide: bool| -> Option<i64> { Some(if wide { i64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?) } else { i32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as i64 }) };
    let mut off = 0;
    while off + 4 <= data.len() {
        let len = read(off, false).ok_or("a cut record")? as u32 as usize;
        if len == 0 {
            break;
        }
        if len == 0xffff_ffff || off + 4 + len > data.len() {
            return Err("an `__eh_frame` record that does not fit".into());
        }
        let id = read(off + 4, false).ok_or("a cut record")? as u32 as usize;
        if id == 0 {
            info.insert(off, cie(&data[off..off + 4 + len])?);
            cies.push((off, 4 + len));
        } else {
            let c = (off + 4).checked_sub(id).ok_or("an FDE with a bad CIE pointer")?;
            let &(z, wide, lsda) = info.get(&c).ok_or("an FDE before its CIE")?;
            let place = |q: usize, wide: bool| read(q, wide).map(|v| (s.addr + q as u64).wrapping_add(v as u64));
            let ptr = place(off + 8, wide);
            let mut l = None;
            if let (true, Some(lw)) = (z, lsda) {
                let width = if wide { 8 } else { 4 };
                let aug = off + 8 + 2 * width;
                if *data.get(aug).ok_or("a cut FDE")? as usize >= if lw { 8 } else { 4 } && read(aug + 1, lw).is_some_and(|v| v != 0) {
                    l = place(aug + 1, lw).map(|a| (aug + 1, a));
                }
            }
            out.push(Fde { off, len: 4 + len, cie: c, func: ptr, lsda: l });
        }
        off += 4 + len;
    }
    Ok(Records { fdes: out, cies })
}

/// What a relocation names, once the objects are seen together.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Target {
    /// Object, section index (0-based), offset in the section.
    Here(usize, usize, u64),
    /// An index into the names to resolve outside.
    Outside(usize),
}

/// What the linker asks of the process it links into. The dry run answers with made-up values.
pub trait Host {
    /// The address of `name` (its C name: the leading underscore removed) outside the image, and
    /// whether the runtime library defines it.
    fn find(&mut self, name: &str) -> Option<(u64, bool)>;
    /// The address of the runtime's thread-local descriptor for `name` (a variable of std).
    fn tlv(&mut self, name: &str) -> Option<u64>;
    /// A name of the system class (`caps::system_import`) when the image has the system grant:
    /// its address in the libraries of the grant, or why it has none. None: not such a name, or
    /// no grant; the name then takes the runtime's path.
    fn granted(&mut self, _name: &str) -> Option<Result<u64, String>> {
        None
    }
    /// The Objective-C selector for `name` (`sel_registerName` of the grant's libobjc), for a
    /// slot of `__objc_selrefs`. None: the image has no library that registers selectors.
    fn selector(&mut self, _name: &str) -> Option<u64> {
        None
    }
}

/// Give `key` the next number of `map`, once.
fn add<K: std::hash::Hash + Eq>(map: &mut HashMap<K, usize>, key: K) {
    let n = map.len();
    map.entry(key).or_insert(n);
}

/// The parsed objects (split into pieces), their processor, and every global definition: name
/// to (object, symbol).
type Parsed<'a> = (Vec<Object<'a>>, Arch, HashMap<&'a str, (usize, usize)>);

fn parse_all<'a>(files: &[&'a [u8]]) -> Result<Parsed<'a>, String> {
    let mut arch = None;
    let mut objects = Vec::new();
    for f in files {
        let (o, a) = parse(f)?;
        if arch.is_some_and(|x| x != a) {
            return Err("the objects are for two processors".into());
        }
        arch = Some(a);
        objects.push(o);
    }
    let arch = arch.ok_or("no object")?;
    let mut defs: HashMap<&str, (usize, usize)> = HashMap::new();
    for (o, object) in objects.iter().enumerate() {
        for (i, s) in object.symbols.iter().enumerate() {
            if s.ext && s.kind == N_SECT {
                // r5/Z: a node and its dependencies are one image. A strong name defined
                // twice is two crates that claim one symbol: refused. A weak definition
                // (a linker keeps one) may repeat.
                match defs.get(s.name) {
                    Some(&(o2, i2)) if s.desc & N_WEAK_DEF == 0 && objects[o2].symbols[i2].desc & N_WEAK_DEF == 0 => {
                        return Err(format!("the symbol `{}` is defined twice (objects {o2} and {o})", crate::caps::readable(s.name)));
                    }
                    Some(_) => {}
                    None => {
                        defs.insert(s.name, (o, i));
                    }
                }
            }
        }
    }
    Ok((objects, arch, defs))
}

/// r8/L: the reach graph of a node's objects, read for a person (`reach::Why`): what the load
/// path builds and drops, with the name of each piece (atom) and the outside names it asks.
pub fn why(files: &[&[u8]]) -> Result<crate::reach::Why, String> {
    let (objects, arch, defs) = parse_all(files)?;
    let (graph, _, _) = graph(&objects, &defs, arch, true);
    let mut labels = Vec::new();
    for (o, object) in objects.iter().enumerate() {
        // The named symbols of each piece, in one pass.
        let mut by: Vec<Vec<&Symbol>> = vec![Vec::new(); object.sections.len()];
        for y in object.symbols.iter().filter(|y| y.kind == N_SECT && !y.stab && y.sect > 0 && !y.name.is_empty()) {
            if let Some(list) = by.get_mut(y.sect - 1) {
                list.push(y);
            }
        }
        for (p, s) in object.sections.iter().enumerate() {
            let own = || by[p].iter().copied();
            let temp = |y: &Symbol| y.name.starts_with('L') || y.name.starts_with('l');
            let symbol = own().min_by_key(|y| (y.value, temp(y), !y.ext)).map(|y| y.name.strip_prefix('_').unwrap_or(y.name).to_string());
            let mut starts: Vec<u64> = own().filter(|y| !temp(y)).map(|y| y.value).collect();
            starts.sort_unstable();
            starts.dedup();
            labels.push(crate::reach::Label { object: o, section: format!("{},{}", s.seg, s.name), symbol, functions: starts.len(), code: s.zone == Zone::Text });
        }
    }
    Ok(crate::reach::Why::new(graph, labels))
}

/// The parsed objects with every section placed: what the image needs before memory exists.
pub struct Plan<'a> {
    pub arch: Arch,
    objects: Vec<Object<'a>>,
    defs: HashMap<&'a str, (usize, usize)>,
    outside: Vec<(&'a str, bool)>,
    got: HashMap<(Target, bool), usize>,
    far: HashMap<usize, usize>,
    /// Each runtime thread-local an emulated-TLS object names (`__emutls_v.<std symbol>`), by
    /// its outside index: a control record the image makes, bridged to the runtime's descriptor.
    bridges: HashMap<usize, usize>,
    bridges_at: usize,
    pub text: usize,
    pub ro: usize,
    pub rw: usize,
    stubs_at: usize,
    got_at: usize,
    tls: Template,
    /// Set by `set_tls`: the thunk and key every descriptor of the image gets.
    tls_place: Option<(u64, u64)>,
    /// r7/H: the pieces `collect` dropped.
    dropped: usize,
}

/// The template of a node's thread-local block: where its initial bytes are in the image,
/// how many there are, the whole block's size (initial bytes, then zeroes), its alignment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Template {
    pub at: usize,
    pub data: usize,
    pub size: usize,
    pub align: usize,
}

/// The image after relocation.
pub struct Linked {
    pub exports: HashMap<String, u64>,
    /// Offsets (from the data base) of the FDEs to register.
    pub fdes: Vec<usize>,
    /// FDEs written from compact unwind encodings, with absolute addresses (a CIE first), and
    /// the offset of each FDE in it. They live outside the image; their owner registers them.
    pub synthetic: Synthetic,
    pub stats: Stats,
}

impl<'a> Plan<'a> {
    pub fn new(files: &[&'a [u8]]) -> Result<Plan<'a>, String> {
        let (mut objects, arch, defs) = parse_all(files)?;
        let dropped = collect(&mut objects, &defs, arch)?;
        let mut plan = Plan { arch, objects, defs, outside: Vec::new(), got: HashMap::new(), far: HashMap::new(), bridges: HashMap::new(), bridges_at: 0, text: 0, ro: 0, rw: 0, stubs_at: 0, got_at: 0, tls: Template::default(), tls_place: None, dropped };

        // What the relocations need beside the sections: offset table slots, stubs.
        let mut index: HashMap<&str, usize> = HashMap::new();
        for o in 0..plan.objects.len() {
            for s in 0..plan.objects[o].sections.len() {
                let section = &plan.objects[o].sections[s];
                if section.zone == Zone::Skip || section.zone == Zone::Tlv {
                    continue;
                }
                for r in section.rel.clone() {
                    if !r.external || matches!((arch, r.kind), (Arch::Aarch64, arm::ADDEND)) {
                        continue;
                    }
                    let sym = plan.objects[o].symbols.get(r.index).ok_or("a relocation names no symbol")?;
                    let target = if sym.kind == N_SECT {
                        Target::Here(o, sym.sect - 1, sym.value - plan.objects[o].sections[sym.sect - 1].addr)
                    } else if let Some(&(o2, i2)) = plan.defs.get(sym.name) {
                        let d = &plan.objects[o2].symbols[i2];
                        Target::Here(o2, d.sect - 1, d.value - plan.objects[o2].sections[d.sect - 1].addr)
                    } else if sym.kind == N_UNDF {
                        let n = plan.outside.len();
                        let at = *index.entry(sym.name).or_insert(n);
                        if at == n {
                            plan.outside.push((sym.name, sym.desc & N_WEAK_REF != 0));
                        }
                        Target::Outside(at)
                    } else {
                        continue;
                    };
                    match (arch, r.kind, target) {
                        (Arch::Aarch64, arm::GOT_LOAD_PAGE21 | arm::GOT_LOAD_PAGEOFF12 | arm::POINTER_TO_GOT, _) | (Arch::X86_64, x64::GOT_LOAD | x64::GOT, _) => add(&mut plan.got, (target, false)),
                        (Arch::Aarch64, arm::TLVP_LOAD_PAGE21 | arm::TLVP_LOAD_PAGEOFF12, _) | (Arch::X86_64, x64::TLV, _) => add(&mut plan.got, (target, true)),
                        (Arch::Aarch64, arm::BRANCH26, Target::Outside(n)) | (Arch::X86_64, x64::BRANCH, Target::Outside(n)) => add(&mut plan.far, n),
                        _ => {}
                    }
                }
            }
        }

        for (n, (name, _)) in plan.outside.iter().enumerate() {
            if name.strip_prefix('_').is_some_and(|c| c.starts_with(crate::elf::EMUTLS)) {
                add(&mut plan.bridges, n);
            }
        }

        // Layout: text, read-only data, writable data, each from its own page.
        let page = page(plan.arch);
        let mut cursor = 0;
        for zone in [Zone::Text, Zone::Ro, Zone::Rw] {
            for s in plan.objects.iter_mut().flat_map(|o| o.sections.iter_mut()).filter(|s| s.zone == zone || (zone == Zone::Rw && s.zone == Zone::Tlv)) {
                s.at = up(cursor, s.align);
                // A zero word after `__eh_frame`, as after any unwind section.
                cursor = s.at + s.size + if s.name == "__eh_frame" { 8 } else { 0 };
            }
            match zone {
                Zone::Text => {
                    plan.stubs_at = up(cursor, 16);
                    plan.text = up(plan.stubs_at + plan.far.len() * STUB, page);
                    cursor = plan.text;
                }
                Zone::Ro => {
                    // The thread-local template: the initial bytes side by side, then the
                    // zero-filled sections, whose offsets follow without bytes in the image.
                    let tls = plan.objects.iter_mut().flat_map(|o| o.sections.iter_mut()).filter(|s| s.zone == Zone::Tls);
                    let mut tls: Vec<&mut Section> = tls.collect();
                    tls.sort_by_key(|s| s.data.is_none());
                    let align = tls.iter().map(|s| s.align).max().unwrap_or(1);
                    let base = up(cursor, align);
                    let mut end = 0;
                    for s in tls {
                        s.tls = up(end, s.align);
                        end = s.tls + s.size;
                        if s.data.is_some() {
                            s.at = base + s.tls;
                            plan.tls.data = end;
                        }
                    }
                    plan.tls = Template { at: base, data: plan.tls.data, size: end, align };
                    cursor = base + plan.tls.data;
                    plan.got_at = up(cursor, 8);
                    plan.bridges_at = plan.got_at + plan.got.len() * 8;
                    plan.ro = up(plan.bridges_at + plan.bridges.len() * BRIDGE, page) - plan.text;
                    cursor = plan.text + plan.ro;
                }
                _ => plan.rw = up(cursor, page) - plan.text - plan.ro,
            }
        }
        Ok(plan)
    }

    /// The template of the node's own thread-local block (size 0: it declares none).
    pub fn tls(&self) -> Template {
        self.tls
    }

    /// Every thread-local descriptor of the image gets `thunk` and `key`; its third word is the
    /// variable's offset in the block (see `tls::mac`).
    pub fn set_tls(&mut self, thunk: u64, key: u64) {
        self.tls_place = Some((thunk, key));
    }

    /// Does the image have thread-local descriptors of its own.
    pub fn has_tlv(&self) -> bool {
        self.objects.iter().flat_map(|o| &o.sections).any(|s| s.zone == Zone::Tlv && s.size > 0)
    }

    /// Bytes of the whole image: text first, then data.
    pub fn size(&self) -> usize {
        (self.text + self.ro + self.rw).max(page(self.arch))
    }

    pub fn undefined(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.outside.iter().map(|o| o.0)
    }

    /// The names the capability gate reads: on Mach-O every outside name.
    pub fn asked(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.undefined()
    }

    /// Write the image into `image` (`size()` bytes, zeroed): the text at `text_base`, the data
    /// (everything from offset `self.text`) at `data_base`.
    pub fn write(&self, text_base: u64, data_base: u64, image: &mut [u8], host: &mut dyn Host) -> Result<Linked, String> {
        if image.len() != self.size() {
            return Err("the image buffer has the wrong length".into());
        }
        let addr = |off: usize| if off < self.text { text_base + off as u64 } else { data_base + (off - self.text) as u64 };
        let mut buf = Buf(image);
        let mut stats = Stats { text: self.text, ro: self.ro, rw: self.rw, got_slots: self.got.len(), tls: self.tls.size, ..Stats::default() };
        let tlv = match (self.has_tlv(), self.tls_place) {
            (true, None) => return Err("the node has thread-local data of its own and no thunk was set (`Plan::set_tls`)".into()),
            (_, place) => place,
        };
        for (o, object) in self.objects.iter().enumerate() {
            for s in object.sections.iter().filter(|s| s.zone != Zone::Skip) {
                if let Some(data) = s.data {
                    buf.put(s.at, data)?;
                }
            }
            // A section counts once, however many of its atoms are kept.
            stats.sections += object.ords.iter().filter(|p| p.iter().any(|p| self.objects[o].sections[*p].zone != Zone::Skip)).count();
        }
        stats.dropped = self.dropped;

        // The outside names.
        let mut values: Vec<u64> = Vec::with_capacity(self.outside.len());
        for (n, (name, weak)) in self.outside.iter().enumerate() {
            let c = name.strip_prefix('_').unwrap_or(name);
            if let Some(slot) = self.bridges.get(&n) {
                // size 0, align 0 (the mark no compiled record has), slot 0, the descriptor.
                let at = self.bridges_at + slot * BRIDGE;
                let var = &c[crate::elf::EMUTLS.len()..];
                buf.w64(at + 24, host.tlv(var).ok_or_else(|| format!("`{c}`: `{var}` is not a thread-local of the runtime library"))?)?;
                stats.from_runtime += 1;
                values.push(addr(at));
                continue;
            }
            if let Some(found) = host.granted(c) {
                stats.from_system += 1;
                values.push(match found {
                    Ok(a) => a,
                    Err(_) if *weak => 0,
                    Err(why) => return Err(why),
                });
                continue;
            }
            values.push(match host.find(c) {
                Some((a, true)) => {
                    stats.from_runtime += 1;
                    a
                }
                Some((a, false)) if crate::system_symbol(c, crate::System::Macos) => {
                    stats.from_system += 1;
                    a
                }
                Some(_) => return Err(format!("`{c}` is neither a symbol of the runtime library nor one of the C symbols a node may use")),
                None if *weak => 0,
                None => return Err(format!("`{c}` is neither a symbol of the runtime library nor one of the C symbols a node may use")),
            });
        }
        let value = |t: Target| -> u64 {
            match t {
                Target::Here(o, s, off) => addr(self.objects[o].sections[s].at) + off,
                Target::Outside(n) => values[n],
            }
        };
        let name_of = |t: Target| match t {
            Target::Here(..) => "a symbol of the image".to_string(),
            Target::Outside(n) => self.outside[n].0.to_string(),
        };
        for (&(target, tlv), &slot) in &self.got {
            let v = if tlv {
                // A descriptor of the image's own: the slot holds its address.
                let Target::Outside(n) = target else {
                    buf.w64(self.got_at + slot * 8, value(target))?;
                    continue;
                };
                let c = self.outside[n].0.strip_prefix('_').unwrap_or(self.outside[n].0);
                host.tlv(c).ok_or_else(|| format!("`{c}` is not a thread-local of the runtime library"))?
            } else {
                value(target)
            };
            buf.w64(self.got_at + slot * 8, v)?;
        }

        let mut stubs: HashMap<usize, u64> = HashMap::new();
        let mut explicit: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
        for (o, object) in self.objects.iter().enumerate() {
            for (si, section) in object.sections.iter().enumerate() {
                if section.zone == Zone::Skip || (section.zone == Zone::Tls && section.data.is_none()) {
                    continue;
                }
                let list = &section.rel;
                if section.zone == Zone::Tlv {
                    // Each descriptor: the loader's thunk, the image's key, and the variable's
                    // offset in the block (the relocation at +16 names its initial value).
                    let (thunk, key) = tlv.ok_or("thread-local descriptors without a thunk")?;
                    for d in (0..section.size).step_by(24) {
                        buf.w64(section.at + d, thunk)?;
                        buf.w64(section.at + d + 8, key)?;
                        buf.w64(section.at + d + 16, u64::MAX)?;
                    }
                    for r in list {
                        if r.offset % 24 == 0 {
                            continue;
                        }
                        if r.offset % 24 != 16 || r.length != 3 || !r.external {
                            return Err(format!("a relocation at {:#x} of the thread-local descriptors is not a variable's offset", r.offset));
                        }
                        let sym = object.symbols.get(r.index).ok_or("a relocation names no symbol")?;
                        let (o2, sym) = if sym.kind == N_SECT { (o, sym) } else { let &(o2, i2) = self.defs.get(sym.name).ok_or_else(|| format!("`{}` is not defined", sym.name))?; (o2, &self.objects[o2].symbols[i2]) };
                        let t = &self.objects[o2].sections[sym.sect - 1];
                        if t.zone != Zone::Tls {
                            return Err(format!("a thread-local descriptor whose variable `{}` is not thread-local data", sym.name));
                        }
                        let content = section.data.map_or(0, |d| u64::from_le_bytes(d[r.offset..r.offset + 8].try_into().unwrap()));
                        buf.w64(section.at + r.offset, (t.tls as u64 + sym.value - t.addr).wrapping_add(content))?;
                        stats.relocations += 1;
                    }
                    for d in (0..section.size).step_by(24) {
                        if buf.r64(section.at + d + 16)? == u64::MAX {
                            return Err("a thread-local descriptor with no variable".into());
                        }
                    }
                    continue;
                }
                let (mut addend, mut minus): (i64, Option<u64>) = (0, None);
                for r in list {
                    let width = 1usize << r.length;
                    if r.offset.checked_add(width).is_none_or(|end| end > section.size) || section.data.is_none() {
                        return Err(format!("a relocation of `{},{}` is outside the section", section.seg, section.name));
                    }
                    let site = section.at + r.offset;
                    let place = addr(site);
                    let old_place = section.addr + r.offset as u64;
                    // The target: an extern symbol, or a section whose old address is in the field.
                    let target0 = |content: i64, extra: i64| -> Result<Target, String> {
                        if r.external {
                            let sym = object.symbols.get(r.index).ok_or("a relocation names no symbol")?;
                            return Ok(if sym.kind == N_SECT {
                                Target::Here(o, sym.sect - 1, sym.value - object.sections[sym.sect - 1].addr)
                            } else if let Some(&(o2, i2)) = self.defs.get(sym.name) {
                                let d = &self.objects[o2].symbols[i2];
                                Target::Here(o2, d.sect - 1, d.value - self.objects[o2].sections[d.sect - 1].addr)
                            } else if sym.kind == N_ABS {
                                return Err(format!("a relocation against the absolute symbol `{}`", sym.name));
                            } else {
                                Target::Outside(self.outside.iter().position(|n| n.0 == sym.name).ok_or("an outside name the plan does not list")?)
                            });
                        }
                        let s = r.index.checked_sub(1).filter(|s| *s < object.ords.len()).ok_or("a relocation names no section")?;
                        // The field holds the target's old address (absolute), or its distance from
                        // the end of the field plus `extra` (pc-relative).
                        let old = if r.pcrel { old_place as i64 + width as i64 + extra + content } else { content } as u64;
                        let s = object.locate(s, old).ok_or("a section relocation points outside its section")?;
                        let off = old - object.sections[s].addr;
                        if object.sections[s].zone == Zone::Skip {
                            return Err(format!("a relocation into `{}`, which is not loaded", object.sections[s].name));
                        }
                        Ok(Target::Here(o, s, off))
                    };
                    // Thread-local data is reached through its descriptor alone: its address
                    // here would be the template's, not the thread's.
                    let target = |content: i64, extra: i64| -> Result<Target, String> {
                        let t = target0(content, extra)?;
                        if let Target::Here(o2, s2, _) = t {
                            // r7/H: `collect` keeps every target of a kept piece.
                            if self.objects[o2].sections[s2].zone == Zone::Skip {
                                return Err(format!("a relocation in `{},{}` names a piece that is not loaded", section.seg, section.name));
                            }
                            if self.objects[o2].sections[s2].zone == Zone::Tls {
                                return Err(format!("a relocation in `{},{}` names thread-local data directly", section.seg, section.name));
                            }
                        }
                        Ok(t)
                    };
                    let content = match r.length {
                        2 => buf.r32(site)? as i32 as i64,
                        3 => buf.r64(site)? as i64,
                        _ => return Err(format!("a relocation of length {}", r.length)),
                    };
                    let write = |buf: &mut Buf, v: i64| -> Result<(), String> {
                        match r.length {
                            2 => buf.w32(site, i32::try_from(v).or_else(|_| u32::try_from(v).map(|u| u as i32)).map_err(|_| "a 32-bit field out of range".to_string())? as u32),
                            _ => buf.w64(site, v as u64),
                        }
                    };
                    let mut stub = |t: Target, s: u64, buf: &mut Buf| -> Result<u64, String> {
                        let Target::Outside(n) = t else { return Err("a branch inside the image out of reach".into()) };
                        if let Some(at) = stubs.get(&n) {
                            return Ok(*at);
                        }
                        let at = self.stubs_at + self.far[&n] * STUB;
                        buf.put(at, if self.arch == Arch::Aarch64 { &a64::VENEER } else { &[0xff, 0x25, 2, 0, 0, 0, 0x0f, 0x0b] })?;
                        buf.w64(at + 8, s)?;
                        stubs.insert(n, addr(at));
                        Ok(addr(at))
                    };
                    let slot = |t: Target, tlv: bool| addr(self.got_at + self.got[&(t, tlv)] * 8);
                    let insn = |buf: &mut Buf, new: Option<u32>, what: &str, t: Target| -> Result<(), String> {
                        let new = new.ok_or_else(|| format!("`{}` is out of reach of the instruction ({what})", name_of(t)))?;
                        buf.w32(site, new)
                    };
                    explicit.entry((o, si)).or_default().push(r.offset);
                    stats.relocations += 1;
                    match (self.arch, r.kind) {
                        (Arch::Aarch64, arm::ADDEND) => {
                            addend = ((r.index as u32) << 8) as i32 as i64 >> 8;
                            continue;
                        }
                        (Arch::Aarch64, arm::SUBTRACTOR) | (Arch::X86_64, x64::SUBTRACTOR) => {
                            minus = Some(value(target(0, 0)?));
                            continue;
                        }
                        (Arch::Aarch64, arm::UNSIGNED) | (Arch::X86_64, x64::UNSIGNED) => {
                            // Alone, or after a SUBTRACTOR.
                            let t = target(content, 0)?;
                            let v = match t {
                                Target::Here(..) if !r.external => value(t) as i64,
                                _ => value(t) as i64 + content,
                            };
                            let v = match minus.take() {
                                // A difference of two symbols: the field holds the addend.
                                Some(m) if r.external => (value(t) as i64 + content).wrapping_sub(m as i64),
                                Some(_) => return Err("a difference whose minuend is a section".into()),
                                None => v,
                            };
                            write(&mut buf, v)?;
                        }
                        (Arch::Aarch64, arm::BRANCH26) => {
                            let t = target(0, 0)?;
                            let a = std::mem::take(&mut addend);
                            let mut s = value(t) as i64;
                            if a64::branch26(0, s + a - place as i64).is_none() {
                                s = stub(t, s as u64, &mut buf)? as i64;
                            }
                            let old = buf.r32(site)?;
                            insn(&mut buf, a64::branch26(old, s + a - place as i64), "branch", t)?;
                        }
                        (Arch::Aarch64, arm::PAGE21 | arm::PAGEOFF12) => {
                            let t = target(0, 0)?;
                            let s = (value(t) as i64 + std::mem::take(&mut addend)) as u64;
                            let old = buf.r32(site)?;
                            let new = if r.kind == arm::PAGE21 { a64::adrp(old, s, place) } else { a64::lo12(old, s) };
                            insn(&mut buf, new, "page address", t)?;
                        }
                        (Arch::Aarch64, arm::GOT_LOAD_PAGE21 | arm::GOT_LOAD_PAGEOFF12 | arm::TLVP_LOAD_PAGE21 | arm::TLVP_LOAD_PAGEOFF12) => {
                            let t = target(0, 0)?;
                            let s = slot(t, matches!(r.kind, arm::TLVP_LOAD_PAGE21 | arm::TLVP_LOAD_PAGEOFF12));
                            let old = buf.r32(site)?;
                            let new = if matches!(r.kind, arm::GOT_LOAD_PAGE21 | arm::TLVP_LOAD_PAGE21) { a64::adrp(old, s, place) } else { a64::lo12(old, s) };
                            insn(&mut buf, new, "offset table", t)?;
                        }
                        (Arch::Aarch64, arm::POINTER_TO_GOT) => {
                            let t = target(0, 0)?;
                            write(&mut buf, slot(t, false) as i64 - place as i64)?;
                        }
                        (Arch::X86_64, x64::SIGNED | x64::SIGNED_1 | x64::SIGNED_2 | x64::SIGNED_4 | x64::BRANCH) => {
                            let extra = match r.kind {
                                x64::SIGNED_1 => 1,
                                x64::SIGNED_2 => 2,
                                x64::SIGNED_4 => 4,
                                _ => 0,
                            };
                            let t = target(content, extra)?;
                            let end = place as i64 + 4 + extra;
                            let v = match t {
                                // A section target: the old field was relative; its offset is known.
                                Target::Here(..) if !r.external => value(t) as i64 - end,
                                _ => {
                                    let mut s = value(t) as i64;
                                    if r.kind == x64::BRANCH && i32::try_from(s + content + extra - end).is_err() {
                                        s = stub(t, s as u64, &mut buf)? as i64;
                                    }
                                    s + content + extra - end
                                }
                            };
                            write(&mut buf, v).map_err(|_| format!("`{}` is out of 32-bit reach", name_of(t)))?;
                        }
                        (Arch::X86_64, x64::GOT_LOAD | x64::GOT | x64::TLV) => {
                            let t = target(0, 0)?;
                            write(&mut buf, slot(t, r.kind == x64::TLV) as i64 + content - (place as i64 + 4))?;
                        }
                        (_, other) => return Err(format!("Mach-O relocation type {other} in `{},{}` is not supported", section.seg, section.name)),
                    }
                }
            }
        }
        stats.stubs = stubs.len();

        // `__objc_selrefs`: each slot points at a selector's name; the runtime wants the selector
        // the name registers to, as dyld writes it for a linked image.
        for s in self.objects.iter().flat_map(|o| &o.sections).filter(|s| s.name == "__objc_selrefs" && s.zone != Zone::Skip) {
            for at in (s.at..s.at + s.size).step_by(8) {
                let ptr = buf.r64(at)?;
                let off = ptr.checked_sub(data_base).map(|d| d as usize + self.text).ok_or("a selector reference outside the image's data")?;
                let tail = buf.0.get(off..).ok_or("a selector reference past the image")?;
                let name = std::str::from_utf8(&tail[..tail.iter().position(|b| *b == 0).ok_or("an unterminated selector name")?]).map_err(|e| e.to_string())?;
                let sel = host.selector(name).ok_or_else(|| format!("the object names the Objective-C selector `{name}`: the grant needs the library that registers selectors (/usr/lib/libobjc.A.dylib)"))?;
                buf.w64(at, sel)?;
                stats.selectors += 1;
            }
        }

        // `__eh_frame`: fix the pointers the assembler left as plain offsets (no relocation), and
        // find the FDEs to register.
        let mut fdes = Vec::new();
        let mut covered: Vec<u64> = Vec::new();
        for (o, object) in self.objects.iter().enumerate() {
            for (si, s) in object.sections.iter().enumerate().filter(|(_, s)| s.name == "__eh_frame" && s.zone != Zone::Skip) {
                let done = explicit.remove(&(o, si)).unwrap_or_default();
                for (fde, func) in eh_frame(&mut buf, object, s, &done, &addr)? {
                    fdes.push(fde - self.text);
                    covered.push(func);
                }
            }
        }
        stats.unwind_entries = fdes.len();
        let (synthetic, no_dwarf) = self.compact_fdes(&covered, &addr)?;
        stats.no_dwarf = no_dwarf;
        stats.unwind_entries += synthetic.1.len();

        let mut exports = HashMap::new();
        for (name, &(o, i)) in &self.defs {
            let d = &self.objects[o].symbols[i];
            let s = &self.objects[o].sections[d.sect - 1];
            if s.zone != Zone::Skip && s.zone != Zone::Tls {
                exports.insert(name.strip_prefix('_').unwrap_or(name).to_string(), addr(s.at) + d.value - s.addr);
            }
        }
        stats.pinned = self.outside.iter().filter_map(|n| crate::outlives(n.0.strip_prefix('_').unwrap_or(n.0))).min().map(str::to_string);
        Ok(Linked { exports, fdes, synthetic, stats })
    }

    /// The functions that `__compact_unwind` says need unwind info and that have no FDE: an FDE
    /// written from each one's compact encoding where the encoding says everything (ARM64 frame
    /// and frameless modes, no personality, no LSDA), and the count of those it cannot cover.
    fn compact_fdes(&self, covered: &[u64], addr: &dyn Fn(usize) -> u64) -> Result<(Synthetic, usize), String> {
        let mut out = (Vec::new(), Vec::new());
        let mut missing = 0;
        for object in &self.objects {
            for s in object.sections.iter().filter(|s| s.seg == "__LD" && s.name == "__compact_unwind") {
                let data = s.data.unwrap_or(&[]);
                let list = &s.rel;
                for r in list.iter().filter(|r| r.offset % 32 == 0) {
                    let at = r.offset;
                    let Some(entry) = data.get(at..at + 32) else { continue };
                    let len = u32::from_le_bytes(entry[8..12].try_into().unwrap());
                    let encoding = u32::from_le_bytes(entry[12..16].try_into().unwrap());
                    let mode = encoding & 0x0f00_0000;
                    let func = u64::from_le_bytes(entry[..8].try_into().unwrap());
                    // A frameless leaf with no stack needs nothing (ARM64 mode 2 with size 0).
                    if encoding == 0 || (self.arch == Arch::Aarch64 && mode == 0x0200_0000 && encoding & 0x00ff_f000 == 0) {
                        continue;
                    }
                    let target = if r.external {
                        let sym = &object.symbols[r.index];
                        if sym.kind != N_SECT {
                            continue;
                        }
                        (sym.sect - 1, sym.value + func)
                    } else {
                        let Some(p) = r.index.checked_sub(1).and_then(|k| object.locate(k, func)) else {
                            missing += 1;
                            continue;
                        };
                        (p, func)
                    };
                    let sec = &object.sections[target.0];
                    // r7/H: the entry of a dropped function.
                    if sec.zone == Zone::Skip {
                        continue;
                    }
                    let new = addr(sec.at) + target.1 - sec.addr;
                    if covered.contains(&new) {
                        continue;
                    }
                    // A personality or an LSDA (a field with a value or a relocation) needs an FDE
                    // with them: not written here.
                    let extra = entry[16..32].iter().any(|b| *b != 0) || list.iter().any(|q| q.offset == at + 16 || q.offset == at + 24);
                    match (self.arch, extra) {
                        (Arch::Aarch64, false) => match compact_fde(&mut out.0, encoding, new, len) {
                            Some(fde) => out.1.push(fde),
                            None => missing += 1,
                        },
                        _ => missing += 1,
                    }
                }
            }
        }
        Ok((out, missing))
    }
}

/// FDEs written from compact encodings, and the offset of each in the buffer.
type Synthetic = (Vec<u8>, Vec<usize>);

/// The CIE of the FDEs written from compact encodings: version 1, augmentation "zR" with
/// absolute 8-byte addresses, code alignment 1, data alignment -8, return address in x30,
/// and the frame at entry: CFA = sp.
const CIE_A64: [u8; 24] = [
    20, 0, 0, 0, // length
    0, 0, 0, 0, // CIE id
    1, b'z', b'R', 0, // version, augmentation
    1, 0x78, 30, // code alignment, data alignment -8 (SLEB), return address register
    1, 0x00, // augmentation data: the FDE pointer encoding, DW_EH_PE_absptr
    0x0c, 31, 0, // DW_CFA_def_cfa sp, 0
    0, 0, 0, 0, // DW_CFA_nop to 8 bytes
];

/// Append to `buf` an FDE equivalent to ARM64 compact encoding `encoding` for the function at
/// `start` of `len` bytes (and the CIE first, when `buf` is empty); answer the FDE's offset.
/// None for a mode that has no DWARF equivalent here.
///
/// The rules are those of libunwind's `CompactUnwinder_arm64` for the frame mode, and those
/// of the CFI LLVM encodes for the frameless mode (`AArch64AsmBackend`): the pairs it names are
/// saved downward from the frame's top, first register of a pair above the second, in register
/// order X19..X28, then D8..D15.
pub(crate) fn compact_fde(buf: &mut Vec<u8>, encoding: u32, start: u64, len: u32) -> Option<usize> {
    let mut program = Vec::new();
    // The registers the pair bits name, in their order of saving.
    let mut regs: Vec<u8> = Vec::new();
    for (bit, first) in [(0x1, 19), (0x2, 21), (0x4, 23), (0x8, 25), (0x10, 27)] {
        if encoding & bit != 0 {
            regs.extend([first, first + 1]);
        }
    }
    for (bit, first) in [(0x100, 72), (0x200, 74), (0x400, 76), (0x800, 78)] {
        if encoding & bit != 0 {
            regs.extend([first, first + 1]);
        }
    }
    // Unused bits, a personality, an LSDA, a range that is not a function's start: not here.
    if encoding & 0xf000_00e0 != 0 || encoding & 0xf000 != 0 && encoding & 0x0f00_0000 == 0x0400_0000 {
        return None;
    }
    let first = match encoding & 0x0f00_0000 {
        // Frame: CFA = x29 + 16, x30 at CFA-8, x29 at CFA-16, the pairs below.
        0x0400_0000 => {
            program.extend([0x0c, 29, 16, 0x80 | 30, 1, 0x80 | 29, 2]);
            3
        }
        // Frameless: CFA = sp + the stack size; the return address stays in x30.
        0x0200_0000 => {
            let size = 16 * ((encoding >> 12) & 0xfff) as u64;
            program.extend([0x0c, 31]);
            uleb(&mut program, size);
            1
        }
        _ => return None,
    };
    for (i, reg) in regs.iter().enumerate() {
        let factored = first + i as u64;
        if *reg < 64 {
            program.push(0x80 | reg);
        } else {
            // DW_CFA_offset_extended: the register number does not fit the opcode.
            program.extend([0x05, *reg]);
        }
        uleb(&mut program, factored);
    }
    if buf.is_empty() {
        buf.extend(CIE_A64);
    }
    let at = buf.len();
    // length, CIE pointer, pc begin, pc range, augmentation length 0, program, padding.
    let body = 4 + 8 + 8 + 1 + program.len();
    let total = (4 + body).next_multiple_of(8);
    buf.extend(((total - 4) as u32).to_le_bytes());
    buf.extend(((at + 4) as u32).to_le_bytes());
    buf.extend(start.to_le_bytes());
    buf.extend((len as u64).to_le_bytes());
    buf.push(0);
    buf.extend(program);
    buf.resize(at + total, 0);
    Some(at)
}

fn uleb(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// A CIE of `__eh_frame` (the record from its length field): whether its augmentation has 'z',
/// whether its FDEs' function pointers are 8 bytes wide, and the width of their LSDA pointers.
fn cie(rec: &[u8]) -> Result<(bool, bool, Option<bool>), String> {
    let mut p = 9;
    let aug_end = p + rec.get(p..).ok_or("a cut CIE")?.iter().position(|b| *b == 0).ok_or("a CIE without augmentation end")?;
    let aug: Vec<u8> = rec[p..aug_end].to_vec();
    p = aug_end + 1;
    for _ in 0..2 {
        while rec.get(p).ok_or("a cut CIE")? & 0x80 != 0 {
            p += 1;
        }
        p += 1;
    }
    // return address register (one byte in version 1, a ULEB in version 3)
    if *rec.get(8).ok_or("a cut CIE")? == 1 {
        p += 1;
    } else {
        while rec.get(p).ok_or("a cut CIE")? & 0x80 != 0 {
            p += 1;
        }
        p += 1;
    }
    let (mut lsda, mut fde_enc) = (None, None);
    if aug.first() == Some(&b'z') {
        while rec.get(p).ok_or("a cut CIE")? & 0x80 != 0 {
            p += 1;
        }
        p += 1;
        for c in &aug[1..] {
            match c {
                b'P' => {
                    let enc = *rec.get(p).ok_or("a cut CIE")?;
                    p += 1 + if enc & 0x0f == 0x0b { 4 } else { 8 };
                }
                b'L' => {
                    lsda = Some(*rec.get(p).ok_or("a cut CIE")?);
                    p += 1;
                }
                b'R' => {
                    fde_enc = Some(*rec.get(p).ok_or("a cut CIE")?);
                    p += 1;
                }
                _ => {}
            }
        }
    }
    // pc-relative, as 8 bytes (0x10: what LLVM writes for Darwin) or 4 (0x1b).
    let wide = |e: u8| match e & 0x7f {
        0x10 => Ok(true),
        0x1b => Ok(false),
        _ => Err(format!("an `__eh_frame` pointer encoding {e:#x}, not pc-relative")),
    };
    let fde_wide = wide(fde_enc.unwrap_or(0x10))?;
    let lsda = lsda.map(wide).transpose()?;
    Ok((aug.first() == Some(&b'z'), fde_wide, lsda))
}

/// Walk one `__eh_frame`: fix each FDE's function and LSDA pointers that have no explicit
/// relocation (x86-64 leaves them as offsets in the object's own address space), and answer each
/// FDE's offset in the image with its function's new address.
fn eh_frame(buf: &mut Buf, object: &Object, s: &Section, done: &[usize], addr: &dyn Fn(usize) -> u64) -> Result<Vec<(usize, u64)>, String> {
    let mut out = Vec::new();
    let mut cies: HashMap<usize, (bool, bool, Option<bool>)> = HashMap::new();
    let mut off = 0usize;
    let read = |buf: &mut Buf, at: usize| buf.r32(at);
    // Read a pc-relative pointer of `wide` (8) or 4 bytes.
    let get = |buf: &mut Buf, field: usize, wide: bool| -> Result<i64, String> { Ok(if wide { buf.r64(field)? as i64 } else { buf.r32(field)? as i32 as i64 }) };
    // Fix a pc-relative pointer at section offset `at`, unless a relocation did it; answer the
    // address it points to.
    let fix = |buf: &mut Buf, at: usize, wide: bool| -> Result<u64, String> {
        let field = s.at + at;
        if !done.contains(&at) {
            let old = (s.addr + at as u64).wrapping_add(get(buf, field, wide)? as u64);
            let t = object.sections.iter().find(|t| old >= t.addr && old < t.addr + t.size as u64 && t.zone != Zone::Skip).ok_or("an `__eh_frame` pointer into no loaded section")?;
            let new = addr(t.at) + (old - t.addr);
            let v = new as i64 - addr(field) as i64;
            if wide {
                buf.w64(field, v as u64)?;
            } else {
                buf.w32(field, i32::try_from(v).map_err(|_| "an `__eh_frame` pointer out of 32-bit reach")? as u32)?;
            }
        }
        Ok(addr(field).wrapping_add(get(buf, field, wide)? as u64))
    };
    while off + 4 <= s.size {
        let len = read(buf, s.at + off)? as usize;
        if len == 0 {
            break;
        }
        if len == 0xffff_ffff || off + 4 + len > s.size {
            return Err("an `__eh_frame` record that does not fit".into());
        }
        let id = read(buf, s.at + off + 4)? as usize;
        if id == 0 {
            cies.insert(off, cie(&buf.0[s.at + off..s.at + off + 4 + len])?);
        } else if s.dead.iter().any(|d| d.0 == off) {
            // r7/H: the FDE of a dropped function.
        } else {
            let cie = (off + 4).checked_sub(id).ok_or("an FDE with a bad CIE pointer")?;
            let &(z, fde_wide, lsda) = cies.get(&cie).ok_or("an FDE before its CIE")?;
            let func = fix(buf, off + 8, fde_wide)?;
            if let (true, Some(lsda_wide)) = (z, lsda) {
                // FDE: length, CIE pointer, pc begin, pc range, augmentation length, LSDA.
                let width = if fde_wide { 8 } else { 4 };
                let aug = off + 8 + 2 * width;
                let at = aug + 1;
                if *buf.0.get(s.at + aug).ok_or("a cut FDE")? as usize >= if lsda_wide { 8 } else { 4 } && get(buf, s.at + at, lsda_wide)? != 0 {
                    fix(buf, at, lsda_wide)?;
                }
            }
            out.push((s.at + off, func));
        }
        off += 4 + len;
    }
    Ok(out)
}

#[cfg(target_os = "macos")]
pub mod os {
    use super::{Host, Plan};
    use super::page;
    use crate::{Arch, Stats};
    use std::collections::HashMap;
    use std::ffi::{c_void, CString};
    use std::path::Path;

    extern "C" {
        // libunwind of macOS: register one FDE of code no image owns.
        fn __register_frame(fde: *const u8);
        fn __deregister_frame(fde: *const u8);
        fn sys_icache_invalidate(start: *mut c_void, len: usize);
    }

    #[cfg(target_arch = "aarch64")]
    extern "C" {
        fn pthread_jit_write_protect_np(enabled: i32);
    }

    /// The libraries a node object is linked against: files goofi ships, signed with it.
    pub struct Runtime {
        libraries: Vec<(*mut c_void, usize)>,
    }

    unsafe impl Send for Runtime {}
    unsafe impl Sync for Runtime {}

    #[repr(C)]
    struct DlInfo {
        fname: *const libc::c_char,
        fbase: *mut c_void,
        sname: *const libc::c_char,
        saddr: *mut c_void,
    }

    extern "C" {
        fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32;
        fn getsectiondata(header: *const c_void, seg: *const libc::c_char, sect: *const libc::c_char, size: *mut usize) -> *mut u8;
    }

    fn image_base(addr: usize) -> usize {
        let mut info = DlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
        // SAFETY: dladdr fills `info` for an address of a loaded image.
        if unsafe { dladdr(addr as *const c_void, &mut info) } == 0 {
            return 0;
        }
        info.fbase as usize
    }

    impl Runtime {
        pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
            let mut libraries = Vec::new();
            for path in paths {
                let path = path.as_ref();
                let c = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
                // SAFETY: a plain dlopen of a signed library goofi ships.
                let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
                if handle.is_null() {
                    let why = unsafe { std::ffi::CStr::from_ptr(libc::dlerror()) }.to_string_lossy().into_owned();
                    return Err(format!("{}: {why}", path.display()));
                }
                let probe = unsafe { libc::dlsym(handle, c"goofi_rt_c_symbol".as_ptr()) } as usize;
                if probe == 0 {
                    return Err(format!("{}: not a node runtime (no `goofi_rt_c_symbol`)", path.display()));
                }
                libraries.push((handle, image_base(probe)));
            }
            Ok(Runtime { libraries })
        }

        pub fn symbol(&self, name: &str) -> Option<*const u8> {
            self.find(name).filter(|f| f.1).map(|f| f.0 as *const u8)
        }

        /// r8/J: the address a C name of the loader's list binds to without the system grant:
        /// the runtime library's export, the C symbol it lends, or the process's own (`dlsym`).
        /// What `objhost names` checks.
        pub fn c_address(&self, name: &str) -> Option<usize> {
            self.find(name).map(|f| f.0)
        }

        fn find(&self, name: &str) -> Option<(usize, bool)> {
            let c = CString::new(name).ok()?;
            for (handle, base) in &self.libraries {
                let addr = unsafe { libc::dlsym(*handle, c.as_ptr()) } as usize;
                if addr != 0 {
                    return Some((addr, image_base(addr) == *base));
                }
            }
            for (handle, _) in &self.libraries {
                let lend = unsafe { libc::dlsym(*handle, c"goofi_rt_c_symbol".as_ptr()) };
                // SAFETY: the runtime's table of C symbols, which takes a NUL-terminated name.
                let lend = unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const libc::c_char) -> *const c_void>(lend) };
                let addr = unsafe { lend(c.as_ptr()) } as usize;
                if addr != 0 {
                    return Some((addr, false));
                }
            }
            let addr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) } as usize;
            (addr != 0).then_some((addr, false))
        }

        /// The thread-local descriptor of `name` in a runtime library: what `dlsym` answers when it
        /// is a descriptor of the library's `__thread_vars`, else the descriptor whose variable,
        /// for this thread, is at the address `dlsym` answered.
        fn tlv(&self, name: &str) -> Option<usize> {
            let (addr, true) = self.find(name)? else { return None };
            for (_, base) in &self.libraries {
                let mut size = 0usize;
                // SAFETY: `base` is the Mach-O header of a loaded library.
                let vars = unsafe { getsectiondata(*base as *const c_void, c"__DATA".as_ptr(), c"__thread_vars".as_ptr(), &mut size) } as usize;
                if vars == 0 {
                    continue;
                }
                if addr >= vars && addr < vars + size {
                    return Some(addr);
                }
                for d in (vars..vars + size).step_by(24) {
                    // SAFETY: a descriptor of the library: its thunk answers the variable's address.
                    let thunk = unsafe { *(d as *const unsafe extern "C" fn(usize) -> usize) };
                    if unsafe { thunk(d) } == addr {
                        return Some(d);
                    }
                }
            }
            None
        }
    }

    struct Live<'a>(&'a Runtime, Option<&'a crate::Libraries>);

    impl Host for Live<'_> {
        fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
            let libs = self.1?;
            crate::caps::system_import(name, crate::System::Macos).then(|| libs.find(name).ok_or_else(|| libs.refusal(name)))
        }
        fn selector(&mut self, name: &str) -> Option<u64> {
            let register = self.1?.find("sel_registerName")?;
            let c = std::ffi::CString::new(name).ok()?;
            // SAFETY: libobjc's `sel_registerName` takes a NUL-terminated name and answers the
            // process's one selector for it.
            Some(unsafe { std::mem::transmute::<u64, extern "C" fn(*const libc::c_char) -> *const c_void>(register)(c.as_ptr()) } as u64)
        }
        fn find(&mut self, name: &str) -> Option<(u64, bool)> {
            self.0.find(name).map(|(a, r)| (a as u64, r))
        }
        fn tlv(&mut self, name: &str) -> Option<u64> {
            self.0.tlv(name).map(|a| a as u64)
        }
    }

    /// One crate's objects, linked: code in `MAP_JIT` memory, data in a mapping beside it.
    pub struct Image {
        text: (usize, usize),
        data: (usize, usize),
        fdes: Vec<usize>,
        /// The FDEs written from compact encodings (registered from this buffer).
        synthetic: Vec<u8>,
        exports: HashMap<String, u64>,
        stats: Stats,
        /// The image's thread-local key, when it declares thread-locals of its own.
        tls: Option<crate::tls::mac::Key>,
    }

    unsafe impl Send for Image {}
    unsafe impl Sync for Image {}

    /// Make the calling thread's view of `MAP_JIT` memory writable (`true`) or executable.
    unsafe fn jit_writable(writable: bool) {
        #[cfg(target_arch = "aarch64")]
        pthread_jit_write_protect_np(if writable { 0 } else { 1 });
        let _ = writable;
    }

    impl Image {
        pub fn load(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
            Image::load_with(objects, rt, true)
        }

        pub fn load_with(objects: &[&[u8]], rt: &Runtime, unwind: bool) -> Result<Image, String> {
            Image::load_full(objects, rt, unwind, None)
        }

        /// `load` with the system grant: the system names come from `libs`.
        pub fn load_granted(objects: &[&[u8]], rt: &Runtime, libs: &crate::Libraries) -> Result<Image, String> {
            Image::load_full(objects, rt, true, Some(libs))
        }

        fn load_full(objects: &[&[u8]], rt: &Runtime, unwind: bool, libs: Option<&crate::Libraries>) -> Result<Image, String> {
            Image::load_plan(Plan::new(objects)?, rt, unwind, false, libs)
        }

        /// r8/M: map and link a plan that the capability gate has read (`caps::load`): one
        /// parse for the check and the link. (`_memfd`: an option of the ELF backend alone.)
        pub(crate) fn load_plan(mut plan: Plan, rt: &Runtime, unwind: bool, _memfd: bool, libs: Option<&crate::Libraries>) -> Result<Image, String> {
            let here = if cfg!(target_arch = "aarch64") { Arch::Aarch64 } else { Arch::X86_64 };
            if plan.arch != here {
                return Err(format!("the objects are for {:?}, this process is {here:?}", plan.arch));
            }
            let text_len = plan.text.max(page(plan.arch));
            let data_len = (plan.size() - plan.text).max(page(plan.arch));
            // SAFETY: fresh private anonymous mappings that only this function knows.
            unsafe {
                let text = libc::mmap(std::ptr::null_mut(), text_len, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT, -1, 0);
                if text == libc::MAP_FAILED {
                    return Err(format!("mmap(MAP_JIT) of {text_len} bytes: {} (a hardened runtime needs the allow-jit entitlement)", std::io::Error::last_os_error()));
                }
                let text = text as usize;
                let hint = text + text_len;
                let data = libc::mmap(hint as *mut c_void, data_len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0);
                if data == libc::MAP_FAILED {
                    libc::munmap(text as *mut c_void, text_len);
                    return Err(format!("mmap of {data_len} bytes: {}", std::io::Error::last_os_error()));
                }
                let data = data as usize;
                let mut image = Image { text: (text, text_len), data: (data, data_len), fdes: Vec::new(), synthetic: Vec::new(), exports: HashMap::new(), stats: Stats::default(), tls: None };
                // The node's own thread-locals: a key for the image, and the loader's thunk in
                // every descriptor. The template is in the data mapping once it is copied.
                if plan.has_tlv() {
                    let t = plan.tls();
                    let key = crate::tls::mac::Key::new(data + t.at - plan.text, t.data, t.size, t.align)?;
                    plan.set_tls(key.thunk() as u64, key.key() as u64);
                    image.tls = Some(key);
                }
                let mut bytes = vec![0u8; plan.size()];
                let linked = plan.write(text as u64, data as u64, &mut bytes, &mut Live(rt, libs))?;
                if unwind && linked.stats.no_dwarf > 0 {
                    return Err(format!("{} function(s) have no unwind information this loader can register: a panic through one could not be caught", linked.stats.no_dwarf));
                }
                jit_writable(true);
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), text as *mut u8, plan.text);
                jit_writable(false);
                sys_icache_invalidate(text as *mut c_void, text_len);
                std::ptr::copy_nonoverlapping(bytes[plan.text..].as_ptr(), data as *mut u8, plan.size() - plan.text);
                if plan.ro > 0 && libc::mprotect(data as *mut c_void, plan.ro, libc::PROT_READ) != 0 {
                    return Err(format!("mprotect: {}", std::io::Error::last_os_error()));
                }
                image.exports = linked.exports;
                image.stats = linked.stats;
                if unwind {
                    for fde in linked.fdes {
                        __register_frame((data + fde) as *const u8);
                        image.fdes.push(data + fde);
                    }
                    image.synthetic = linked.synthetic.0;
                    for fde in linked.synthetic.1 {
                        __register_frame(image.synthetic.as_ptr().add(fde));
                        image.fdes.push(image.synthetic.as_ptr() as usize + fde);
                    }
                }
                if let (Some(key), Some(_)) = (&mut image.tls, &image.stats.pinned) {
                    // A thread may run a destructor of this node at its exit: the key stays.
                    key.keep();
                }
                Ok(image)
            }
        }

        pub fn symbol(&self, name: &str) -> Option<*const u8> {
            self.exports.get(name).map(|a| *a as *const u8)
        }

        pub fn stats(&self) -> &Stats {
            &self.stats
        }

        /// The code mapping: where it starts and how long it is.
        pub fn range(&self) -> (usize, usize) {
            self.text
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            if self.stats.pinned.is_some() {
                // Registered FDEs point into this buffer for the life of the process.
                std::mem::forget(std::mem::take(&mut self.synthetic));
                return;
            }
            // SAFETY: the FDEs and mappings are what `load` made. The code range keeps no access,
            // so a stale pointer into it faults; the data range is replaced by an inaccessible one.
            unsafe {
                for fde in &self.fdes {
                    __deregister_frame(*fde as *const u8);
                }
                if libc::mprotect(self.text.0 as *mut c_void, self.text.1, libc::PROT_NONE) != 0 {
                    libc::munmap(self.text.0 as *mut c_void, self.text.1);
                }
                libc::mmap(self.data.0 as *mut c_void, self.data.1, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_FIXED, -1, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Host, Plan};
    use crate::directives::fixture;

    /// r7/H: rustc 1.97, `--crate-type lib --emit=obj -C opt-level=2 -C codegen-units=1` of: a
    /// `#[no_mangle] extern "C" fn probe_entry` that calls a helper and `kept_import`; a
    /// `pub fn unreached` (a Rust name, so no entry) that calls `dropped_import`; and a
    /// `#[used] static KEEP` that nothing names.
    /// On Mach-O, `#[used]` is `N_NO_DEAD_STRIP`, and the unit is the atom.
    #[test]
    fn keeps_what_the_entry_reaches() {
        for arch in ["x86_64", "aarch64"] {
            let mut bytes = fixture(&format!("reach-{arch}-apple-darwin.o"));
            let plan = Plan::new(&[&bytes]).unwrap();
            let names: Vec<&str> = plan.undefined().collect();
            assert_eq!(names, ["_kept_import"], "{arch}: an import of a dropped atom is no import");
            let o = &plan.objects[0];
            let home = |name: &str| o.symbols.iter().find(|s| s.name.ends_with(name) && s.kind == super::N_SECT).unwrap().sect - 1;
            let kept = |name: &str| o.sections[home(name)].zone != super::Zone::Skip;
            // `unreached` lies between `helper` and `probe_entry` in one `__text`.
            assert!(kept("_probe_entry") && kept("6helper") && kept("4KEEP") && !kept("9unreached"), "{arch}");
            let linked = plan.write(0x1_0000_0000, 0x1_0000_0000 + plan.text as u64, &mut vec![0u8; plan.size()], &mut Fake(Vec::new(), false)).unwrap();
            assert!(linked.exports.contains_key("probe_entry") && !linked.exports.keys().any(|k| k.ends_with("9unreached")), "{arch}");
            // Without `N_NO_DEAD_STRIP`, nothing keeps `KEEP`.
            let symtab = {
                let (mut at, mut found) = (32, None);
                for _ in 0..u32::from_le_bytes(bytes[16..20].try_into().unwrap()) {
                    let cmd = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                    if cmd == 2 {
                        found = Some(u32::from_le_bytes(bytes[at + 8..at + 12].try_into().unwrap()) as usize);
                    }
                    at += u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
                }
                found.unwrap()
            };
            let index = plan.objects[0].symbols.iter().position(|s| s.name.ends_with("4KEEP")).unwrap();
            let desc = symtab + index * 16 + 6;
            assert!(bytes[desc] & 0x20 != 0);
            bytes[desc] &= !0x20;
            let plan = Plan::new(&[&bytes]).unwrap();
            let o = &plan.objects[0];
            let s = o.symbols.iter().find(|s| s.name.ends_with("4KEEP")).unwrap();
            assert_eq!(o.sections[s.sect - 1].zone, super::Zone::Skip, "{arch}");
        }
    }

    /// Every Rust and base-list name in "the runtime", every system name in "the grant's
    /// libraries", and a made-up selector for each name `sel_registerName` would register.
    struct Fake(Vec<String>, bool);

    impl Host for Fake {
        fn find(&mut self, _name: &str) -> Option<(u64, bool)> {
            Some((0x7000_0000_0000, true))
        }
        fn tlv(&mut self, _name: &str) -> Option<u64> {
            None
        }
        fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
            crate::caps::system_import(name, crate::System::Macos).then(|| {
                self.0.push(name.to_string());
                Ok(0x7100_0000_0000)
            })
        }
        fn selector(&mut self, name: &str) -> Option<u64> {
            self.1.then(|| 0x5e1_0000 + name.len() as u64)
        }
    }

    /// rustc 1.97 for aarch64-apple-darwin, objc2 0.6 with `unstable-static-sel` and
    /// `unstable-static-class`: `class!(CBCentralManager)`, `sel!(new)`, `sel!(state)`,
    /// `sel!(description)` in one function. The object has `__objc_selrefs`, `__objc_classrefs`
    /// and `__objc_imageinfo`.
    #[test]
    fn objc_static_references() {
        // r7/H: the two functions have Rust names, so no entry reaches them and they are dropped.
        // The selector and class slots are `#[used]` (`N_NO_DEAD_STRIP`): kept, as by
        // `ld -dead_strip`, with the selector names they point at.
        let object = fixture("objc-static-macho.o");
        let plan = Plan::new(&[&object]).unwrap();
        let mut host = Fake(Vec::new(), true);
        let linked = plan.write(0x1_0000_0000, 0x1_0000_0000 + plan.text as u64, &mut vec![0u8; plan.size()], &mut host).unwrap();
        assert_eq!(linked.stats.selectors, 2);
        assert!(linked.stats.dropped > 0 && !host.0.iter().any(|n| n == "objc_msgSend"), "{:?}", host.0);
        assert!(!linked.exports.contains_key("_RNvCs33PhmKkeuaL_2oc5state"));
        // `state` renamed to an unmangled name (same length): an entry, which reaches the rest.
        let mut object = object.clone();
        let name = b"__RNvCs33PhmKkeuaL_2oc5state\0";
        let at = object.windows(name.len()).position(|w| w == name).unwrap();
        object[at + 1] = b'p';
        let plan = Plan::new(&[&object]).unwrap();
        let (text, data) = (0x1_0000_0000u64, 0x1_0000_0000u64 + plan.text as u64);
        let mut image = vec![0u8; plan.size()];
        let mut host = Fake(Vec::new(), true);
        let linked = plan.write(text, data, &mut image, &mut host).unwrap();
        assert_eq!(linked.stats.selectors, 2, "two selector slots (16 bytes of `__objc_selrefs`)");
        assert!(host.0.iter().any(|n| n == "OBJC_CLASS_$_CBCentralManager"), "the class reference is a system name: {:?}", host.0);
        assert!(host.0.iter().any(|n| n == "objc_msgSend"));
        // Without a library that registers selectors the image is refused, by name.
        let why = plan.write(text, data, &mut vec![0u8; plan.size()], &mut Fake(Vec::new(), false)).map(|_| ()).unwrap_err();
        assert!(why.contains("Objective-C selector") && why.contains("libobjc"), "{why}");
        // The same object with its selector section renamed `__objc_catlist` (same length): a
        // category written into the object, which only dyld's image registration reads.
        let mut catlist = object.clone();
        let at = catlist.windows(14).position(|w| w == b"__objc_selrefs").unwrap();
        catlist[at..at + 14].copy_from_slice(b"__objc_catlist");
        assert!(Plan::new(&[&catlist]).map(|_| ()).unwrap_err().contains("statically"));
    }
}
