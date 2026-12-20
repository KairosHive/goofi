//! The reader of Mach-O objects (macOS, x86-64 and ARM64): the bytes to the model of
//! `model`. What Mach-O hides and the reader decodes: the unit a linker keeps or drops
//! is the atom, not the section (`split`); the addend of a relocation lies in the bytes it
//! patches or in a record before it; a relocation with no symbol names a place by its address
//! in the object's own address space; a thread-local is a descriptor whose third word is a
//! relocation to its initial value.

use crate::objload::model::{Def, Fix, Kind, Object, Reloc, Section, Symbol, Target, FUNC, GLOBAL, HIDDEN, KEEP, NAMELESS, NO, PART, REPEAT, RETAIN, WEAK};
use crate::objload::{Arch, Bytes};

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

fn name16(raw: &[u8]) -> Result<&str, String> {
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    std::str::from_utf8(&raw[..end]).map_err(|e| e.to_string())
}

pub(crate) fn read(bytes: &[u8]) -> Result<Object<'_>, String> {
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
    // The sections of the load commands, each with the type of its flags and its bytes.
    let mut whole: Vec<(Section, u32, Option<&[u8]>)> = Vec::new();
    let mut symtab = None;
    let (mut compact, mut runs) = (None, None);
    let mut at = 32;
    for _ in 0..ncmds {
        let (cmd, size) = (b.u32(at)?, b.u32(at + 4)? as usize);
        if size < 8 {
            return Err("a load command of size 0".into());
        }
        b.at(at, size)?;
        match cmd {
            LC_SEGMENT_64 => {
                for i in 0..b.u32(at + 64)? as usize {
                    let h = at + 72 + i * 80;
                    let (name, segment) = (name16(b.at(h, 16)?)?, name16(b.at(h + 16, 16)?)?);
                    let (addr, size) = (b.u64(h + 32)?, b.u64(h + 40)? as usize);
                    let (offset, align_log) = (b.u32(h + 48)? as usize, b.u32(h + 52)?);
                    let (reloff, nreloc, flags) = (b.u32(h + 56)? as usize, b.u32(h + 60)? as usize, b.u32(h + 64)?);
                    if align_log > 12 {
                        return Err(format!("section `{segment},{name}` asks for alignment 2^{align_log}"));
                    }
                    b.at(reloff, nreloc.checked_mul(8).ok_or("relocation count overflow")?)?;
                    let kind = flags & 0xff;
                    let unwind = segment == "__LD" && name == "__compact_unwind";
                    let marks = if flags & S_ATTR_NO_DEAD_STRIP != 0 { RETAIN } else { 0 };
                    let zone = if flags & S_ATTR_DEBUG != 0 || segment == "__DWARF" || unwind || name == "__objc_imageinfo" {
                        Kind::Skip
                    } else if matches!(name, "__objc_classlist" | "__objc_nlclslist" | "__objc_catlist" | "__objc_nlcatlist" | "__objc_protolist") {
                        // A class, category or protocol written into the object: only dyld's
                        // registration of an image (`_objc_map_images`) reads these, and it has
                        // no public entry. objc2 defines classes at run time (`define_class!`).
                        return Err(format!("the object defines Objective-C classes, categories or protocols statically (`{segment},{name}`): define them at run time"));
                    } else if name == "__objc_selrefs" {
                        // Each slot takes a selector from the Objective-C runtime, a library
                        // of the system that a node may not use.
                        return Err(format!("the object names Objective-C selectors (`{segment},{name}`)"));
                    } else if matches!(kind, S_MOD_INIT_FUNC_POINTERS | S_MOD_TERM_FUNC_POINTERS | S_THREAD_LOCAL_INIT_FUNCTION_POINTERS) {
                        runs.get_or_insert(whole.len());
                        Kind::Skip
                    } else if matches!(kind, S_THREAD_LOCAL_REGULAR | S_THREAD_LOCAL_ZEROFILL) {
                        Kind::Tls
                    } else if kind == S_THREAD_LOCAL_VARIABLES {
                        if size % 24 != 0 {
                            return Err(format!("section `{segment},{name}`: {size} bytes are not thread-local descriptors"));
                        }
                        Kind::Vars
                    } else if kind == S_THREAD_LOCAL_VARIABLE_POINTERS {
                        return Err(format!("the object has section `{segment},{name}`: a linked image's section, refused here"));
                    } else if flags & (S_ATTR_PURE_INSTRUCTIONS | S_ATTR_SOME_INSTRUCTIONS) != 0 {
                        Kind::Text
                    } else if name == "__eh_frame" {
                        Kind::Frames
                    } else if segment == "__TEXT" || (segment == "__DATA" && name == "__const") {
                        Kind::Ro
                    } else {
                        Kind::Rw
                    };
                    let data = if matches!(kind, S_ZEROFILL | S_THREAD_LOCAL_ZEROFILL) || size == 0 { None } else { Some(b.at(offset, size)?) };
                    if unwind {
                        compact = Some(whole.len());
                    }
                    // The relocations of a section that is not loaded are not read (debug
                    // sections), except the compact unwind entries.
                    let rel = if zone == Kind::Skip && !unwind { (0, 0) } else { (reloff, nreloc) };
                    whole.push((Section { name, segment, kind: zone, data: None, size, align: 1 << align_log, flags: marks, rel, addr, origin: whole.len() as u32, at: 0 }, kind, data));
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
    // (name, type and flags, section ordinal, description, value) of each symbol.
    let mut raw = Vec::with_capacity(nsyms);
    for i in 0..nsyms {
        let s = symoff + i * 16;
        let (strx, kind, sect, desc, value) = (b.u32(s)? as usize, b.u8(s + 4)?, b.u8(s + 5)? as usize, b.u16(s + 6)?, b.u64(s + 8)?);
        if strx >= strsize {
            return Err(format!("symbol {i} has a name outside the string table"));
        }
        if kind & N_STAB == 0 && kind & N_TYPE == N_SECT {
            let s = sect.checked_sub(1).and_then(|s| whole.get(s)).ok_or_else(|| format!("symbol {i} names section {sect} of {}", whole.len()))?;
            if value < s.0.addr || value > s.0.addr + s.0.size as u64 {
                return Err(format!("symbol {i} lies outside its section"));
            }
        }
        raw.push((b.cstr(stroff + strx)?, kind, sect, desc, value));
    }
    let defined = |kind: u8| kind & N_STAB == 0 && kind & N_TYPE == N_SECT;

    // An object with `MH_SUBSECTIONS_VIA_SYMBOLS` (LLVM sets it) promises that each section is
    // a run of atoms, one from each symbol to the next, and that no code falls through an
    // atom's end or refers into another atom without a relocation. Each atom becomes a section
    // of the model: the unit the plan keeps or drops, as `ld -dead_strip` does. Not split:
    // literal sections (C strings, 4-, 8- and 16-byte literals), `__eh_frame` (its FDEs follow
    // their functions), thread-local data and descriptors, sections that are not loaded. A
    // temporary label (`L...`) and an alternate entry (`N_ALT_ENTRY`) start no atom.
    let mut cuts: Vec<Vec<usize>> = vec![vec![0]; whole.len()];
    if b.u32(24)? & MH_SUBSECTIONS_VIA_SYMBOLS != 0 {
        for &(_, _, sect, _, value) in raw.iter().filter(|s| defined(s.1) && s.3 & N_ALT_ENTRY == 0 && !s.0.starts_with('L')) {
            let (s, kind) = (&whole[sect - 1].0, whole[sect - 1].1);
            let at = (value - s.addr) as usize;
            if at < s.size && matches!(s.kind, Kind::Text | Kind::Ro | Kind::Rw) && !matches!(kind, S_CSTRING_LITERALS | S_4BYTE_LITERALS | S_8BYTE_LITERALS | S_16BYTE_LITERALS) {
                cuts[sect - 1].push(at);
            }
        }
    }
    let mut sections = Vec::new();
    let (mut atoms, mut order) = (Vec::with_capacity(whole.len() + 1), Vec::new());
    for ((s, _, data), mut cuts) in whole.into_iter().zip(cuts) {
        cuts.sort_unstable();
        cuts.dedup();
        // The relocation records of each atom, in the object's order.
        let mut of: Vec<(u32, u32)> = Vec::with_capacity(s.rel.1);
        for i in 0..s.rel.1 {
            let record = s.rel.0 + i * 8;
            let address = b.u32(record)?;
            if address & 0x8000_0000 != 0 {
                return Err("a scattered relocation: not used on x86-64 or ARM64".into());
            }
            of.push(((cuts.partition_point(|a| *a <= address as usize) - 1) as u32, record as u32));
        }
        of.sort_by_key(|r| r.0);
        atoms.push(sections.len() as u32);
        let mut next = 0;
        for (j, &start) in cuts.iter().enumerate() {
            let end = cuts.get(j + 1).copied().unwrap_or(s.size);
            let count = of[next..].iter().take_while(|r| r.0 as usize == j).count();
            // The atom keeps the alignment its offset had in the section.
            let align = if start == 0 { s.align } else { s.align.min(1 << start.trailing_zeros()) };
            sections.push(Section { data: data.map(|d| d[start..end].into()), size: end - start, align, rel: (order.len() + next, count), addr: s.addr + start as u64, ..s });
            next += count;
        }
        order.extend(of.iter().map(|r| r.1));
    }
    atoms.push(sections.len() as u32);

    let mut symbols = Vec::with_capacity(nsyms);
    for (name, kind, sect, desc, value) in raw {
        let mut flags = if name.is_empty() { NAMELESS } else { 0 };
        let def = if kind & N_STAB != 0 {
            Def::None
        } else if kind & N_TYPE == N_SECT {
            // The last atom of its section that starts at or before it.
            let range = atoms[sect - 1] as usize..atoms[sect] as usize;
            let p = range.start + sections[range.clone()].partition_point(|t| t.addr <= value).max(1) - 1;
            if kind & N_EXT != 0 {
                flags |= GLOBAL;
            }
            // A private external (hidden visibility) is no entry.
            if kind & N_PEXT != 0 {
                flags |= HIDDEN;
            }
            if desc & N_WEAK_DEF != 0 {
                flags |= REPEAT;
            }
            if desc & N_NO_DEAD_STRIP != 0 {
                flags |= KEEP;
            }
            // Mach-O marks no symbol as a function: every name of code that is not an
            // assembler's label is one.
            if sections[p].kind == Kind::Text && !name.starts_with('L') && !name.starts_with("ltmp") {
                flags |= FUNC;
            }
            if name.starts_with('L') || name.starts_with('l') {
                flags |= PART;
            }
            Def::At(p as u32, value - sections[p].addr)
        } else if kind & N_TYPE == N_UNDF {
            if desc & N_WEAK_REF != 0 {
                flags |= WEAK;
            }
            Def::Undefined
        } else if kind & N_TYPE == N_ABS {
            Def::Absolute
        } else {
            Def::None
        };
        symbols.push(Symbol::new(name, def, flags, NO));
    }
    let (compact, runs) = (compact.map(|c| atoms[c]), runs.map(|r| atoms[r]));
    Ok(Object { format: crate::objload::model::Format::Macho, arch, bytes, sections, symbols, groups: Vec::new(), runs, compact, atoms, order })
}

/// The atom of load-command section `ord` (1-based, as a relocation names it) that holds the
/// object address `old`, and the offset in it. An address at an atom's end is its own when no
/// atom starts there.
fn locate(object: &Object, ord: u32, old: u64) -> Option<(u32, i64)> {
    let ord = (ord as usize).checked_sub(1).filter(|k| k + 1 < object.atoms.len())?;
    let range = object.atoms[ord] as usize..object.atoms[ord + 1] as usize;
    let p = range.start + object.sections[range].partition_point(|t| t.addr <= old).checked_sub(1)?;
    let t = &object.sections[p];
    (old <= t.addr + t.size as u64).then_some((p as u32, (old - t.addr) as i64))
}

pub(crate) fn relocs(object: &Object, section: usize, out: &mut Vec<Reloc>) -> Result<(), String> {
    let s = &object.sections[section];
    let b = Bytes(object.bytes);
    let data = s.data.as_deref().unwrap_or(&[]);
    // The offset of the atom in its section of the load commands.
    let start = s.addr - object.sections[object.atoms[s.origin as usize] as usize].addr;
    let unsupported = |kind: u32| format!("Mach-O relocation type {kind} in `{}` is not supported", s.title());
    let records = object.order.get(s.rel.0..s.rel.0 + s.rel.1).ok_or("relocation records out of range")?;
    out.reserve(records.len());
    // The addend an ARM64 `ADDEND` record holds for the record after it; was the record before
    // a `SUBTRACTOR`.
    let (mut pending, mut minus) = (0i64, false);
    let mut vars = 0;
    for &record in records {
        let (address, info) = (b.u32(record as usize)? as u64, b.u32(record as usize + 4)?);
        let (index, pcrel, length, external, kind) = (info & 0x00ff_ffff, info >> 24 & 1 != 0, info >> 25 & 3, info >> 27 & 1 != 0, info >> 28);
        let at = (address - start) as usize;
        if object.arch == Arch::Aarch64 && kind == 10 {
            pending = ((index << 8) as i32 >> 8) as i64;
            continue;
        }
        // The field: 4 or 8 bytes, read with its sign.
        let content = match (length, data.get(at..at + (1usize << length))) {
            (2, Some(f)) => i32::from_le_bytes(f.try_into().unwrap()) as i64,
            (3, Some(f)) => i64::from_le_bytes(f.try_into().unwrap()),
            (2 | 3, None) => return Err(format!("a relocation of `{}` is outside the section", s.title())),
            _ => return Err(format!("a relocation of length {length}")),
        };
        let symbol = |addend: i64| -> Result<(Target, i64), String> {
            if !external {
                return Err(format!("a section-relative relocation of type {kind} in `{}`: its target is not in the field", s.title()));
            }
            if index as usize >= object.symbols.len() {
                return Err("a relocation names no symbol".into());
            }
            Ok((Target::Symbol(index), addend))
        };
        // A relocation with no symbol: the field holds the target's address in the object
        // (`old`), which lies in the section the record names.
        let place = |old: u64, addend: i64| -> Result<(Target, i64), String> {
            let (p, off) = locate(object, index, old).ok_or("a section relocation points outside its section")?;
            Ok((Target::Section(p), off + addend))
        };
        if s.kind == Kind::Vars {
            // A descriptor: the loader writes its thunk and its key; the relocation at its
            // third word names the variable's initial value, and so its offset in the block.
            if at.is_multiple_of(24) {
                continue;
            }
            if at % 24 != 16 || length != 3 || !external || kind != 0 {
                return Err(format!("a relocation at {at:#x} of the thread-local descriptors is not a variable's offset"));
            }
            let (target, addend) = symbol(content)?;
            out.push(Reloc { at: at as u32, fix: Fix::TlsOff64, far: false, target, addend });
            vars += 1;
            continue;
        }
        let (fix, (target, addend)) = match (object.arch, kind) {
            // UNSIGNED: alone, or after a SUBTRACTOR (a difference of two symbols: the field
            // holds the addend).
            (_, 0) if !pcrel => {
                let to = match (external, minus) {
                    (true, _) => symbol(content)?,
                    (false, false) => place(content as u64, 0)?,
                    (false, true) => return Err("a difference whose minuend is a section".into()),
                };
                // A difference from a place in the field's own section is a distance from the
                // field: it holds wherever the field goes (a call frame record that moves).
                let near = match out.last() {
                    Some(Reloc { target: Target::Symbol(a), .. }) if minus => match object.symbols[*a as usize].def() {
                        Def::At(t, off) if t as usize == section => Some(off as i64),
                        _ => None,
                    },
                    _ => None,
                };
                match (near, length == 3) {
                    (Some(off), wide) => {
                        out.pop();
                        (if wide { Fix::Rel64 } else { Fix::Rel32 }, (to.0, to.1 + at as i64 - off))
                    }
                    (None, true) => (Fix::Abs64, to),
                    (None, false) => (Fix::Abs32, to),
                }
            }
            (Arch::Aarch64, 1) | (Arch::X86_64, 5) => (Fix::Minus, symbol(0)?),
            (Arch::Aarch64, 2) => (Fix::Call26, symbol(std::mem::take(&mut pending))?),
            (Arch::Aarch64, 3) => (Fix::Page21, symbol(std::mem::take(&mut pending))?),
            (Arch::Aarch64, 4) => (Fix::Lo12, symbol(std::mem::take(&mut pending))?),
            (Arch::Aarch64, 5) => (Fix::GotPage, symbol(0)?),
            (Arch::Aarch64, 6) => (Fix::GotLo12, symbol(0)?),
            (Arch::Aarch64, 7) => (Fix::Got32, symbol(0)?),
            (Arch::Aarch64, 8) => (Fix::TlvPage, symbol(0)?),
            (Arch::Aarch64, 9) => (Fix::TlvLo12, symbol(0)?),
            // SIGNED, BRANCH, SIGNED_1, SIGNED_2, SIGNED_4: the distance is from the end of the
            // field (and of the 1, 2 or 4 bytes after it, which the field's content allows for).
            (Arch::X86_64, 1 | 2 | 6 | 7 | 8) if length == 2 => {
                let extra = match kind {
                    6 => 1,
                    7 => 2,
                    8 => 4,
                    _ => 0,
                };
                let to = if external { symbol(content - 4)? } else { place((s.addr as i64 + at as i64 + 4 + extra + content) as u64, -4 - extra)? };
                (if kind == 2 { Fix::Call32 } else { Fix::Rel32 }, to)
            }
            (Arch::X86_64, 3 | 4) if length == 2 => (Fix::Got32, symbol(content - 4)?),
            (Arch::X86_64, 9) if length == 2 => (Fix::TlvGot32, symbol(content - 4)?),
            (_, other) => return Err(unsupported(other)),
        };
        minus = fix == Fix::Minus;
        out.push(Reloc { at: at as u32, fix, far: false, target, addend });
    }
    if s.kind == Kind::Vars && vars != s.size / 24 {
        return Err("a thread-local descriptor with no variable".into());
    }
    Ok(())
}
