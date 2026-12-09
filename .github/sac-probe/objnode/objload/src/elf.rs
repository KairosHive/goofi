//! The reader of ELF relocatable objects (Linux, x86-64 and AArch64): the bytes to the model
//! of `crate::model`. An ELF relocation spells its addend, a section says what it is by its
//! type and flags, and a group lists its members: the reader copies facts and decides nothing.

use crate::model::{Def, Fix, Kind, Object, Reloc, Section, Symbol, Target, FUNC, GLOBAL, HIDDEN, NAMELESS, NO, REPEAT, RETAIN, WEAK};
use crate::{Arch, Bytes, PAGE};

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

/// The fix of an x86-64 relocation type. `R_X86_64_PC32` is a call when the bytes before it
/// say so (`branch`): a compiler older than the `PLT32` rule writes it for one.
fn x64(kind: u32, branch: impl Fn() -> bool) -> Option<Fix> {
    Some(match kind {
        1 => Fix::Abs64,
        2 if branch() => Fix::Call32,
        2 => Fix::Rel32,
        4 => Fix::Call32,
        9 | 41 | 42 => Fix::Got32,
        10 => Fix::Abs32,
        11 => Fix::Abs32S,
        17 => Fix::TlsOff64,
        19 => Fix::TlsGd,
        20 => Fix::TlsLd,
        21 => Fix::TlsOff32,
        24 => Fix::Rel64,
        _ => return None,
    })
}

/// The fix of an AArch64 relocation type.
fn a64(kind: u32) -> Option<Fix> {
    Some(match kind {
        257 => Fix::Abs64,
        258 => Fix::Abs32,
        260 => Fix::Rel64,
        261 => Fix::Rel32,
        273 | 280 => Fix::Br19,
        274 => Fix::Adr21,
        275 => Fix::Page21,
        277 | 278 | 284 | 285 | 286 | 299 => Fix::Lo12,
        279 => Fix::Br14,
        282 | 283 => Fix::Call26,
        311 => Fix::GotPage,
        312 => Fix::GotLo12,
        528 => Fix::TlsOffHi12,
        530 => Fix::TlsOffLo12,
        562 => Fix::TlsDescPage,
        563 | 564 => Fix::TlsDescLo12,
        569 => Fix::TlsDescCall,
        _ => return None,
    })
}

pub(crate) fn read(bytes: &[u8]) -> Result<Object<'_>, String> {
    let b = Bytes(bytes);
    if b.at(0, 4)? != b"\x7fELF" || b.u8(4)? != 2 || b.u8(5)? != 1 {
        return Err("not a 64-bit little-endian ELF file".into());
    }
    if b.u16(16)? != 1 {
        return Err("not a relocatable object (a linked library is refused here)".into());
    }
    let arch = match b.u16(18)? {
        62 => Arch::X86_64,
        183 => Arch::Aarch64,
        m => return Err(format!("an ELF object for machine {m}, not x86-64 or AArch64")),
    };
    let shoff = b.u64(40)? as usize;
    let (shentsize, shnum, shstrndx) = (b.u16(58)? as usize, b.u16(60)? as usize, b.u16(62)? as usize);
    if shentsize != 64 || shnum == 0 || shstrndx >= shnum {
        return Err("an unusual section table (more than 65279 sections?)".into());
    }
    let names = b.u64(shoff + shstrndx * 64 + 24)? as usize;
    let mut sections: Vec<Section<'_>> = Vec::with_capacity(shnum);
    let (mut groups, mut runs_at) = (Vec::new(), None);
    // (type, file offset, size, link, info) of each section, for the tables read below.
    let mut heads = Vec::with_capacity(shnum);
    for i in 0..shnum {
        let h = shoff + i * 64;
        let (kind, flags) = (b.u32(h + 4)?, b.u64(h + 8)?);
        let (off, size) = (b.u64(h + 24)? as usize, b.u64(h + 32)? as usize);
        let (link, info) = (b.u32(h + 40)? as usize, b.u32(h + 44)? as usize);
        let mut s = Section { name: b.cstr(names + b.u32(h)? as usize)?, segment: "", kind: Kind::Skip, data: None, size, align: (b.u64(h + 48)? as usize).max(1), flags: 0, rel: (0, 0), addr: 0, origin: i as u32, at: 0 };
        if !s.align.is_power_of_two() || s.align > PAGE {
            return Err(format!("section `{}` asks for alignment {}", s.name, s.align));
        }
        // A note (gcc's `.note.gnu.property`: the CET marks of the object) is a word to a linker
        // that writes a program header; nothing reads it at run time, so it is not loaded.
        if flags & SHF_ALLOC != 0 && kind != SHT_NOTE {
            let runs = matches!(kind, SHT_INIT_ARRAY | SHT_FINI_ARRAY | SHT_PREINIT_ARRAY) || [".ctors", ".dtors", ".init", ".fini"].iter().any(|p| s.name.starts_with(p));
            if !runs && kind != SHT_PROGBITS && kind != SHT_NOBITS && kind != SHT_X86_64_UNWIND {
                return Err(format!("section `{}` has a type this linker does not load ({kind:#x})", s.name));
            }
            if kind != SHT_NOBITS && !runs {
                s.data = Some(b.at(off, size)?.into());
            }
            s.kind = if runs {
                runs_at.get_or_insert(i as u32);
                Kind::Skip
            } else if flags & SHF_TLS != 0 {
                Kind::Tls
            } else if flags & SHF_EXECINSTR != 0 {
                Kind::Text
            } else if s.name == ".eh_frame" {
                Kind::Frames
            } else if flags & SHF_WRITE != 0 && !s.name.starts_with(".data.rel.ro") {
                Kind::Rw
            } else {
                Kind::Ro
            };
            if flags & SHF_GNU_RETAIN != 0 {
                s.flags |= RETAIN;
            }
        }
        // An `SHF_LINK_ORDER` section follows the section it names.
        if flags & SHF_LINK_ORDER != 0 && link < shnum {
            groups.push((link as u32, i as u32));
        }
        heads.push((kind, off, size, link, info));
        sections.push(s);
    }
    let mut symtab = None;
    for (i, &(kind, off, size, _, info)) in heads.iter().enumerate() {
        match kind {
            SHT_SYMTAB if symtab.is_none() => symtab = Some(i),
            // A section group (COMDAT) lives or dies as one.
            SHT_GROUP => {
                let members: Vec<u32> = b.at(off, size)?.chunks_exact(4).skip(1).map(|w| u32::from_le_bytes(w.try_into().unwrap())).filter(|m| (*m as usize) < shnum).collect();
                groups.extend(members.iter().flat_map(|a| members.iter().filter(move |b| *b != a).map(move |b| (*a, *b))));
            }
            SHT_REL | SHT_RELA if sections.get(info).is_some_and(|t| t.kind != Kind::Skip) => {
                if kind == SHT_REL {
                    return Err(format!("`{}`: relocations without addends are not used on x86-64 or AArch64", sections[i].name));
                }
                b.at(off, size)?;
                if sections[info].rel.1 != 0 {
                    return Err(format!("section {info} has two relocation sections"));
                }
                sections[info].rel = (off, size / 24);
            }
            _ => {}
        }
    }
    let (_, symoff, symsize, strings, _) = heads[symtab.ok_or("the object has no symbol table")?];
    let strings = heads.get(strings).ok_or("a bad string table link")?.1;
    b.at(symoff, symsize)?;
    let mut symbols: Vec<Symbol<'_>> = Vec::with_capacity(symsize / 24);
    for i in 0..symsize / 24 {
        let s = symoff + i * 24;
        let (info, other, shndx) = (b.u8(s + 4)?, b.u8(s + 5)?, b.u16(s + 6)?);
        if (shndx >= 0xff00 && shndx != SHN_ABS) || (shndx < 0xff00 && shndx as usize >= shnum) {
            return Err(format!("symbol {i} lives in a section this linker does not know ({shndx:#x})"));
        }
        let name = b.cstr(strings + b.u32(s)? as usize)?;
        let (bind, kind) = (info >> 4, info & 0xf);
        let def = match shndx {
            SHN_UNDEF => Def::Undefined,
            SHN_ABS => Def::Absolute,
            n => Def::At(n as u32, b.u64(s + 8)?),
        };
        let mut flags = 0;
        if bind != STB_LOCAL && !name.is_empty() {
            flags |= GLOBAL;
        }
        if bind == STB_WEAK {
            flags |= if def == Def::Undefined { WEAK } else { REPEAT };
        }
        if kind == STT_FUNC {
            flags |= FUNC;
        }
        // The visibility: default and protected names may be entries.
        if other & 3 == 1 || other & 3 == 2 {
            flags |= HIDDEN;
        }
        if matches!(kind, STT_SECTION | STT_FILE) || name.is_empty() {
            flags |= NAMELESS;
        }
        symbols.push(Symbol { name, def, flags, size: b.u64(s + 16)?, alt: NO });
    }
    Ok(Object { format: crate::model::Format::Elf, arch, bytes, sections, symbols, groups, runs: runs_at, includes: Vec::new(), conts: Vec::new(), compact: None, atoms: Vec::new(), order: Vec::new() })
}

pub(crate) fn relocs(object: &Object, section: usize, out: &mut Vec<Reloc>) -> Result<(), String> {
    let s = &object.sections[section];
    let table = Bytes(object.bytes).at(s.rel.0, s.rel.1 * 24)?;
    let data = s.data.as_deref().unwrap_or(&[]);
    out.reserve(s.rel.1);
    for r in table.chunks_exact(24) {
        let word = |at: usize| u64::from_le_bytes(r[at..at + 8].try_into().unwrap());
        let (at, info) = (word(0), word(8));
        let (sym, kind) = ((info >> 32) as usize, info as u32);
        if sym >= object.symbols.len() {
            return Err("a relocation names no symbol".into());
        }
        let fix = match object.arch {
            Arch::X86_64 => x64(kind, || crate::model::branch(data, at as usize)),
            // R_AARCH64_NONE writes nothing.
            Arch::Aarch64 if kind == 0 => continue,
            Arch::Aarch64 => a64(kind),
        };
        let fix = fix.ok_or_else(|| format!("relocation type {kind} in `{}` is not one this linker applies", s.name))?;
        out.push(Reloc { at: u32::try_from(at).map_err(|_| "a relocation past 4 GiB")?, fix, far: false, target: Target::Symbol(sym as u32), addend: word(16) as i64 });
    }
    Ok(())
}
