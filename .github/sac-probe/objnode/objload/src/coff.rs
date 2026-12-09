//! The reader of COFF objects (Windows, x86-64 and ARM64): the bytes to the model of
//! `crate::model`. What COFF hides and the reader decodes: the addend of a relocation lies in
//! the bytes it patches (an instruction's own field on ARM64), a section says what it is by
//! its name, a COMDAT section says by an auxiliary record which section it lives with, and
//! only the bytes before a `rel32` field say whether it is a call.

use crate::model::{branch, Def, Fix, Kind, Object, Reloc, Section, Symbol, Target, FUNC, GLOBAL, NAMELESS, NO, PART, REPEAT};
use crate::{Arch, Bytes};

const MACHINE_AMD64: u16 = 0x8664;
const MACHINE_ARM64: u16 = 0xaa64;

const SCN_CODE: u32 = 0x20;
const SCN_LNK_COMDAT: u32 = 0x1000;
const SCN_BSS: u32 = 0x80;
const SCN_LNK_INFO: u32 = 0x200;
const SCN_LNK_REMOVE: u32 = 0x800;
const SCN_NRELOC_OVFL: u32 = 0x0100_0000;
const SCN_DISCARDABLE: u32 = 0x0200_0000;
const SCN_EXECUTE: u32 = 0x2000_0000;
const SCN_WRITE: u32 = 0x8000_0000;

const CLASS_EXTERNAL: u8 = 2;
const CLASS_STATIC: u8 = 3;
const CLASS_WEAK: u8 = 105;

fn short(raw: &[u8]) -> Result<&str, String> {
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    std::str::from_utf8(&raw[..end]).map_err(|e| e.to_string())
}

pub(crate) fn read(bytes: &[u8]) -> Result<Object<'_>, String> {
    let b = Bytes(bytes);
    let (machine, count) = (b.u16(0)?, b.u16(2)? as usize);
    if machine == 0 && count == 0xffff {
        return Err("a big-object COFF file: build the node with fewer sections for each unit".into());
    }
    let arch = match machine {
        MACHINE_AMD64 => Arch::X86_64,
        MACHINE_ARM64 => Arch::Aarch64,
        _ => return Err(format!("not a COFF object for x86-64 or ARM64 (machine {machine:#x})")),
    };
    // One function table entry: 12 bytes on x86-64, 8 on ARM64.
    let entry = if arch == Arch::X86_64 { 12 } else { 8 };
    if b.u16(16)? != 0 {
        return Err("the file has an optional header: an image, not a relocatable object".into());
    }
    let (symtab, nsyms) = (b.u32(8)? as usize, b.u32(12)? as usize);
    let strtab = symtab.checked_add(nsyms.checked_mul(18).ok_or("symbol count overflow")?).ok_or("symbol table overflow")?;

    let mut sections = Vec::with_capacity(count);
    let (mut conts, mut includes, mut comdat, mut runs) = (Vec::new(), Vec::new(), Vec::with_capacity(count), None);
    for i in 0..count {
        let h = 20 + i * 40;
        let raw = b.at(h, 8)?;
        let name = match raw.strip_prefix(b"/") {
            Some(digits) => b.cstr(strtab + short(digits)?.parse::<usize>().map_err(|e| format!("section name: {e}"))?)?,
            None => short(raw)?,
        };
        let (size, file, flags) = (b.u32(h + 16)? as usize, b.u32(h + 20)? as usize, b.u32(h + 36)?);
        let (mut reloc_at, mut reloc_count) = (b.u32(h + 24)? as usize, b.u16(h + 32)? as usize);
        if flags & SCN_NRELOC_OVFL != 0 && reloc_count == 0xffff {
            // More than 65534 relocations: the first record holds the real count, itself included.
            reloc_count = (b.u32(reloc_at)? as usize).checked_sub(1).ok_or("relocation count of zero")?;
            reloc_at += 10;
        }
        b.at(reloc_at, reloc_count.checked_mul(10).ok_or("relocation count overflow")?)?;
        if name == ".drectve" && file != 0 {
            // `/INCLUDE:name` keeps `name`. The directive rule (`directives`) refuses an object
            // that carries any `.drectve`; this reads it all the same, so a dry run that skips
            // that rule keeps what a linker keeps.
            let text = String::from_utf8_lossy(b.at(file, size)?);
            for word in text.split_whitespace() {
                let lower = word.to_ascii_lowercase();
                if lower.starts_with("/include:") || lower.starts_with("-include:") {
                    includes.push(word[9..].trim_matches('"').to_string());
                }
            }
        }
        let kind = if flags & (SCN_LNK_INFO | SCN_LNK_REMOVE | SCN_DISCARDABLE) != 0 {
            Kind::Skip
        } else if name == ".gehcont$y" {
            // A table for the linker, not data of the node: one symbol index for each address.
            conts.extend(b.at(file, size)?.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())));
            Kind::Skip
        } else if name.starts_with(".CRT$") || name.starts_with(".ctors") || name.starts_with(".dtors") {
            runs.get_or_insert(i as u32);
            Kind::Skip
        } else if name == ".tls" || name.starts_with(".tls$") {
            Kind::Tls
        } else if name == ".pdata" || name.starts_with(".pdata$") {
            Kind::Table
        } else if flags & (SCN_CODE | SCN_EXECUTE) != 0 {
            Kind::Text
        } else if flags & SCN_WRITE != 0 {
            Kind::Rw
        } else {
            Kind::Ro
        };
        let data = if flags & SCN_BSS != 0 || file == 0 { None } else { Some(b.at(file, size)?.into()) };
        let align = match (flags >> 20) & 0xf {
            0 => 16,
            n => 1usize << (n - 1),
        };
        if kind == Kind::Table && (size % entry != 0 || align > 4) {
            return Err(format!("section `{name}`: {size} bytes with alignment {align} is not an unwind table"));
        }
        comdat.push(flags & SCN_LNK_COMDAT != 0);
        sections.push(Section { name, segment: "", kind, data, size, align, flags: 0, rel: (reloc_at, reloc_count), addr: 0, origin: i as u32, at: 0 });
    }

    // By symbol table index; the auxiliary records of a symbol are no symbol.
    let mut symbols = Vec::with_capacity(nsyms);
    let mut groups = Vec::new();
    let mut i = 0;
    while i < nsyms {
        let raw = b.at(symtab + i * 18, 18)?;
        let name = if raw[..4] == [0; 4] { b.cstr(strtab + u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize)? } else { short(&raw[..8])? };
        let value = u32::from_le_bytes(raw[8..12].try_into().unwrap()) as u64;
        // 1-based section number; 0 undefined, -1 absolute, -2 debug.
        let section = i16::from_le_bytes(raw[12..14].try_into().unwrap()) as i32;
        if section > count as i32 {
            return Err(format!("symbol `{name}` names section {section} of {count}"));
        }
        let (class, aux) = (raw[16], raw[17] as usize);
        let mut flags = 0;
        let mut alt = NO;
        // A weak external's fallback: the symbol to use when no definition exists.
        if class == CLASS_WEAK && aux > 0 {
            alt = b.u32(symtab + (i + 1) * 18)?;
        }
        if section > 0 {
            let at = section as usize - 1;
            // A section's own symbol and its definition record: an associative COMDAT section
            // (selection 5: `.pdata`, `.xdata` of one function) names the section it follows.
            let own = class == CLASS_STATIC && sections[at].name == name;
            if own && aux > 0 && comdat[at] {
                let def = symtab + (i + 1) * 18;
                let leader = b.u16(def + 12)? as usize;
                if b.u8(def + 14)? == 5 && leader > 0 && leader <= count {
                    groups.push((leader as u32 - 1, at as u32));
                }
            }
            if class == CLASS_EXTERNAL {
                // A linker keeps one copy of a COMDAT section: a name it defines may repeat.
                flags |= GLOBAL | if comdat[at] { REPEAT } else { 0 };
            }
            if own && value == 0 {
                flags |= NAMELESS;
            }
        }
        if u16::from_le_bytes(raw[14..16].try_into().unwrap()) == 0x20 {
            flags |= FUNC;
        }
        // An MSVC funclet (`?catch$3@?0?<function>@4HA`, `?dtor$`) is a part of its function.
        if name.starts_with('?') && ["?catch$", "?dtor$", "?filt$", "?fin$"].iter().any(|p| name.starts_with(p)) {
            flags |= PART;
        }
        let def = match section {
            0 if matches!(class, CLASS_EXTERNAL | CLASS_WEAK) => Def::Undefined,
            -1 => Def::Absolute,
            n if n > 0 => Def::At(n as u32 - 1, value),
            _ => Def::None,
        };
        symbols.push(Symbol::new(name, def, flags, 0, alt));
        symbols.extend((0..aux).map(|_| Symbol::new("", Def::None, NAMELESS, 0, NO)));
        i += 1 + aux;
    }
    Ok(Object { format: crate::model::Format::Coff, arch, bytes, sections, symbols, groups, runs, includes, conts, compact: None, atoms: Vec::new(), order: Vec::new() })
}

/// The scale of an AArch64 load or store's 12-bit immediate.
fn scale(insn: u32) -> u32 {
    (insn >> 30) + if insn & 0x0480_0000 == 0x0480_0000 { 4 } else { 0 }
}

pub(crate) fn relocs(object: &Object, section: usize, out: &mut Vec<Reloc>) -> Result<(), String> {
    let s = &object.sections[section];
    let b = Bytes(object.bytes);
    let data = s.data.as_deref().unwrap_or(&[]);
    out.reserve(s.rel.1);
    // An unwind handler of the runtime is named relative to the image base: a far jump in
    // the image serves.
    let xdata = s.name.starts_with(".xdata");
    for record in b.at(s.rel.0, s.rel.1 * 10)?.chunks_exact(10) {
        let word = |at: usize| u32::from_le_bytes(record[at..at + 4].try_into().unwrap());
        let (at, index, kind) = (word(0), word(4), u16::from_le_bytes([record[8], record[9]]));
        // IMAGE_REL_*_ABSOLUTE writes nothing.
        if kind == 0 {
            continue;
        }
        let symbol = object.symbols.get(index as usize).ok_or("a relocation names no symbol")?;
        let field = |width: usize| data.get(at as usize..at as usize + width).ok_or_else(|| format!("a relocation of `{}` is outside the section", s.name));
        let word = || field(4).map(|f| u32::from_le_bytes(f.try_into().unwrap()));
        let handler = xdata || symbol.is(FUNC);
        let imm12 = |w: u32| ((w >> 10) & 0xfff) as i64;
        let (fix, addend, far) = match (object.arch, kind) {
            (Arch::X86_64, 1) => (Fix::Abs64, i64::from_le_bytes(field(8)?.try_into().unwrap()), false),
            (Arch::X86_64, 2) => (Fix::Abs32, word()? as i64, false),
            (Arch::X86_64, 3) => (Fix::Image32, word()? as i64, handler),
            // REL32 to REL32_5: the distance is from the end of the field, and of the 0 to 5
            // bytes after it. A call or a jump with no addend may go through a far jump; zig
            // marks no undefined name as a function, so the bytes before the field say it too.
            (Arch::X86_64, 4..=9) => {
                let a = word()? as i32 as i64;
                let call = kind == 4 && a == 0 && (symbol.is(FUNC) || branch(data, at as usize));
                (if call { Fix::Call32 } else { Fix::Rel32 }, a - 4 - (kind as i64 - 4), false)
            }
            // SECREL: the field holds the addend.
            (Arch::X86_64, 0xb) | (Arch::Aarch64, 8) => (Fix::TlsOff32, word()? as i64, false),
            (Arch::Aarch64, 1) => (Fix::Abs32, word()? as i64, false),
            (Arch::Aarch64, 2) => (Fix::Image32, word()? as i64, handler),
            // The addend of an instruction is its own field: in words for a branch, in bytes
            // for `adr` and `adrp`, the immediate (scaled for a load) for a page offset.
            (Arch::Aarch64, 3) => (Fix::Call26, (((word()? & 0x03ff_ffff) << 6) as i32 >> 4) as i64, false),
            (Arch::Aarch64, 4 | 5) => {
                let w = word()?;
                let a = (((((w >> 29) & 3) | ((w >> 3) & 0x1f_fffc)) << 11) as i32 >> 11) as i64;
                (if kind == 4 { Fix::Page21 } else { Fix::Adr21 }, a, false)
            }
            (Arch::Aarch64, 6) => (Fix::Lo12, imm12(word()?), false),
            (Arch::Aarch64, 7) => (Fix::Lo12, imm12(word()?) << scale(word()?), false),
            (Arch::Aarch64, 9) => (Fix::TlsOffLo12, imm12(word()?), false),
            (Arch::Aarch64, 0xa) => (Fix::TlsOffHi12, imm12(word()?), false),
            (Arch::Aarch64, 0xb) => (Fix::TlsOffLo12, imm12(word()?) << scale(word()?), false),
            (Arch::Aarch64, 0xe) => (Fix::Abs64, i64::from_le_bytes(field(8)?.try_into().unwrap()), false),
            (Arch::Aarch64, 0xf) => (Fix::Br19, 0, false),
            (Arch::Aarch64, 0x10) => (Fix::Br14, 0, false),
            (Arch::Aarch64, 0x11) => (Fix::Rel32, word()? as i32 as i64 - 4, false),
            (_, other) => return Err(format!("COFF relocation type {other:#x} in section `{}` is not supported", s.name)),
        };
        out.push(Reloc { at, fix, far, target: Target::Symbol(index), addend });
    }
    Ok(())
}
