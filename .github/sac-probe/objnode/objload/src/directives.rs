//! Instructions to a linker that an object carries beside its code: one explicit rule for each
//! format, checked before any memory is mapped.
//!
//! - Refused: a request to link a library or to pass the linker an option. COFF keeps these in a
//!   `.drectve` section (`/DEFAULTLIB:m.lib`, `/MERGE`, ...), ELF in a `.deplibs` section
//!   (`SHT_LLVM_DEPENDENT_LIBRARIES`) or a `.linker-options` section (`SHT_LLVM_LINKER_OPTIONS`),
//!   Mach-O in an `LC_LINKER_OPTION` load command (`-lm`, `-framework`). This loader links
//!   against the runtime library and the C list alone, so such a request can only be refused or
//!   ignored; it is refused, because no object of a safe node file carries one (the 85 shipped
//!   nodes and a node with `#[link(name = "m")]` carry none on any of the six targets).
//! - Kept: `#[used]`, which keeps a static the compiler would drop. Its marks (ELF
//!   `SHF_GNU_RETAIN`, Mach-O `N_NO_DEAD_STRIP`, COFF `/INCLUDE:` for a global) ask a linker not
//!   to strip a section; the loader strips the sections no entry reaches (r7/H, `crate::reach`)
//!   and keeps a marked one as a root. A local `#[used]` static on COFF has no mark: it is kept
//!   only when a kept section names it.
//!
//! The backends' own parsers skip these sections silently (they are not loaded); this module is
//! the rule that names them.

use crate::Bytes;

const SHT_LLVM_LINKER_OPTIONS: u32 = 0x6fff_4c00;
const SHT_LLVM_DEPENDENT_LIBRARIES: u32 = 0x6fff_4c04;
const LC_LINKER_OPTION: u32 = 0x2d;

/// Refuse the objects of one node when one of them asks a linker for a library or an option.
pub fn check(objects: &[&[u8]]) -> Result<(), String> {
    for bytes in objects {
        let b = Bytes(bytes);
        let found = match b.at(0, 4)? {
            b"\x7fELF" => elf(b)?,
            [0xcf, 0xfa, 0xed, 0xfe] => macho(b)?,
            _ => coff(b)?,
        };
        if let Some(what) = found {
            return Err(format!("the object asks a linker for {what}: a node file names no library and passes no linker option"));
        }
    }
    Ok(())
}

/// A directive's text as a person reads it: printable, at most 80 characters.
fn shown(raw: &[u8]) -> String {
    let text: String = raw.iter().map(|b| if b.is_ascii_graphic() { *b as char } else { ' ' }).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect()
}

fn elf(b: Bytes) -> Result<Option<String>, String> {
    let shoff = b.u64(40)? as usize;
    let (shnum, shstrndx) = (b.u16(60)? as usize, b.u16(62)? as usize);
    let names = b.u64(shoff.checked_add(shstrndx.checked_mul(64).ok_or("section index overflow")?).ok_or("section table overflow")? + 24)? as usize;
    for i in 0..shnum {
        let h = shoff + i * 64;
        // r8/M: the name's bytes are compared in place; a text is made only for the refusal.
        let (at, kind) = (names + b.u32(h)? as usize, b.u32(h + 4)?);
        let raw = b.0.get(at..).ok_or("string offset past the end")?;
        if matches!(kind, SHT_LLVM_LINKER_OPTIONS | SHT_LLVM_DEPENDENT_LIBRARIES) || raw.starts_with(b".deplibs\0") || raw.starts_with(b".linker-options\0") {
            let name = b.cstr(at)?;
            let (off, size) = (b.u64(h + 24)? as usize, b.u64(h + 32)? as usize);
            return Ok(Some(format!("`{}` in section `{name}`", shown(b.at(off, size)?))));
        }
    }
    Ok(None)
}

fn coff(b: Bytes) -> Result<Option<String>, String> {
    let count = b.u16(2)? as usize;
    let strtab = (b.u32(8)? as usize).checked_add((b.u32(12)? as usize).checked_mul(18).ok_or("symbol count overflow")?).ok_or("symbol table overflow")?;
    for i in 0..count {
        let h = 20 + i * 40;
        let raw = b.at(h, 8)?;
        let end = raw.iter().position(|c| *c == 0).unwrap_or(8);
        let name = match raw.strip_prefix(b"/") {
            Some(digits) => b.cstr(strtab + std::str::from_utf8(&digits[..end - 1]).map_err(|e| e.to_string())?.parse::<usize>().map_err(|e| e.to_string())?)?,
            None => std::str::from_utf8(&raw[..end]).map_err(|e| e.to_string())?,
        };
        if name == ".drectve" {
            let (size, file) = (b.u32(h + 16)? as usize, b.u32(h + 20)? as usize);
            return Ok(Some(format!("`{}` in section `.drectve`", shown(b.at(file, size)?))));
        }
    }
    Ok(None)
}

fn macho(b: Bytes) -> Result<Option<String>, String> {
    let ncmds = b.u32(16)? as usize;
    let mut at = 32;
    for _ in 0..ncmds {
        let (cmd, size) = (b.u32(at)?, b.u32(at + 4)? as usize);
        if size < 8 {
            return Err("a load command of size 0".into());
        }
        if cmd == LC_LINKER_OPTION {
            return Ok(Some(format!("`{}` in a load command LC_LINKER_OPTION", shown(b.at(at + 12, size.saturating_sub(12))?))));
        }
        at += size;
    }
    Ok(None)
}

/// A fixture object of `tests/directives/`, kept as hex text (`xxd -p`) so that a text patch
/// carries it: for each format, an object that a C compiler made from `#pragma comment(lib, "m")`
/// (refused), and the objects rustc made from a node file with `#[link(name = "m")]` and one with
/// `#[used]` (accepted).
#[cfg(test)]
pub(crate) fn fixture(name: &str) -> Vec<u8> {
    let hex = std::fs::read_to_string(format!("{}/tests/directives/{name}.hex", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let digits: Vec<u8> = hex.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits.chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap()).collect()
}

#[cfg(test)]
mod tests {
    use super::fixture as object;

    #[test]
    fn refused() {
        for (name, says) in [("pragma-elf.o", ".deplibs"), ("pragma-coff.o", ".drectve"), ("pragma-macho.o", "LC_LINKER_OPTION")] {
            let why = super::check(&[&object(name)]).unwrap_err();
            assert!(why.contains(says) && why.contains('m'), "{name}: {why}");
        }
    }

    #[test]
    fn benign() {
        for format in ["elf", "elf-a64", "coff", "coff-a64", "macho", "macho-x64"] {
            for node in ["linkm", "used"] {
                assert_eq!(super::check(&[&object(&format!("{node}-{format}.o"))]), Ok(()), "{node}-{format}");
            }
        }
    }
}
