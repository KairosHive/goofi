//! The objects of an rlib: rustc writes a dependency crate as an archive (its own writer, no
//! linker and no `ar` program) of one object for each codegen unit and its metadata. The loader
//! takes the objects out here, so no tool runs on the user's machine.
//!
//! Formats: the GNU form (`/` symbol table, `//` long names, `/<offset>` and `name/` names) that
//! rustc writes for ELF and COFF targets, and the BSD form (`#1/<len>` names, `__.SYMDEF`) that it
//! writes for Mach-O targets.
//!
//! Windows (r6/C): an archive can also hold import records, the short import format of the PE
//! specification: rustc writes one for each function a `raw-dylib` crate declares (`windows-link`,
//! `windows-sys` 0.60 and later), and an import library (`windows-targets` 0.52) is an archive of
//! them. Each says which DLL a symbol comes from; the loader reads them, as a linker would.

/// Each member whose name ends in `.o`, with its bytes, in archive order. `lib.rmeta` and the
/// symbol tables are skipped.
pub fn objects(bytes: &[u8]) -> Result<Vec<(String, &[u8])>, String> {
    Ok(members(bytes)?.into_iter().filter(|(name, _)| name.ends_with(".o")).collect())
}

/// r8/M: the bytes of each member of the archive file at `path` whose name ends in `.o`, in
/// archive order: the same members as [`objects`], read without the rest of the file. An rlib is
/// mostly its metadata (`lib.rmeta`, 136 of the 158 MB of the GPU bundle's rlibs), which the
/// loader never reads; this reads the member headers, the long-name table and the objects alone.
pub fn read_objects(path: &std::path::Path) -> Result<Vec<Vec<u8>>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic).map_err(|_| "not an archive (no `!<arch>` header)")?;
    if &magic != b"!<arch>\n" {
        return Err("not an archive (no `!<arch>` header)".into());
    }
    let (mut at, mut long_names, mut out) = (8u64, Vec::new(), Vec::new());
    let mut head = [0u8; 60];
    while at < len {
        file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
        file.read_exact(&mut head).map_err(|_| "an archive member header is cut short")?;
        if &head[58..60] != b"`\n" {
            return Err(format!("a bad archive member header at {:#x}", at - 8));
        }
        let field = |range: std::ops::Range<usize>| std::str::from_utf8(&head[range]).map(str::trim_end).map_err(|e| e.to_string());
        let size: u64 = field(48..58)?.parse().map_err(|_| "a bad archive member size")?;
        let start = at + 60;
        if start.checked_add(size).is_none_or(|end| end > len) {
            return Err("an archive member is cut short".into());
        }
        let raw = field(0..16)?.to_string();
        let mut take = |skip: u64, n: u64| -> Result<Vec<u8>, String> {
            // Into capacity that is not zeroed first: `read_to_end` writes each byte once.
            let mut data = Vec::with_capacity(usize::try_from(n).map_err(|_| "a member too large")?);
            file.seek(SeekFrom::Start(start + skip)).map_err(|e| e.to_string())?;
            (&mut file).take(n).read_to_end(&mut data).map_err(|e| e.to_string())?;
            if data.len() as u64 != n {
                return Err("an archive member is cut short".into());
            }
            Ok(data)
        };
        if let Some(n) = raw.strip_prefix("#1/") {
            let n: u64 = n.parse().map_err(|_| "a bad BSD name length")?;
            if n > size {
                return Err("a BSD name is cut short".into());
            }
            let name = take(0, n)?;
            if String::from_utf8_lossy(&name).trim_end_matches('\0').ends_with(".o") {
                out.push(take(n, size - n)?);
            }
        } else if raw == "//" {
            long_names = take(0, size)?;
        } else if raw == "/" || raw == "/SYM64/" || raw.starts_with("__.SYMDEF") || raw == "/<ECSYMBOLS>" || raw == "/<HYBRIDMAP>" {
        } else {
            let name = match raw.strip_prefix('/') {
                Some(offset) => {
                    let offset: usize = offset.parse().map_err(|_| format!("a bad long-name reference `{raw}`"))?;
                    let tail = long_names.get(offset..).ok_or("a long name past its table")?;
                    let end = tail.iter().position(|b| *b == b'\n' || *b == 0).unwrap_or(tail.len());
                    String::from_utf8_lossy(&tail[..end]).trim_end_matches('/').to_string()
                }
                None => raw.trim_end_matches('/').to_string(),
            };
            if name.ends_with(".o") {
                out.push(take(0, size)?);
            }
        }
        at = start + size + (size & 1);
    }
    Ok(out)
}

/// Every named member, with its bytes, in archive order; the symbol and long-name tables are
/// left out.
pub fn members(bytes: &[u8]) -> Result<Vec<(String, &[u8])>, String> {
    let body = bytes.strip_prefix(b"!<arch>\n").ok_or("not an archive (no `!<arch>` header)")?;
    let mut at = 0usize;
    let mut long_names: &[u8] = &[];
    let mut out = Vec::new();
    while at < body.len() {
        let head = body.get(at..at + 60).ok_or("an archive member header is cut short")?;
        if &head[58..60] != b"`\n" {
            return Err(format!("a bad archive member header at {at:#x}"));
        }
        let field = |range: std::ops::Range<usize>| std::str::from_utf8(&head[range]).map(str::trim_end).map_err(|e| e.to_string());
        let size: usize = field(48..58)?.parse().map_err(|_| "a bad archive member size")?;
        let start = at + 60;
        let data = body.get(start..start.checked_add(size).ok_or("size overflow")?).ok_or("an archive member is cut short")?;
        let raw = field(0..16)?;
        let (name, data) = if let Some(len) = raw.strip_prefix("#1/") {
            // BSD: the name is the first `len` bytes of the data.
            let len: usize = len.parse().map_err(|_| "a bad BSD name length")?;
            let name = data.get(..len).ok_or("a BSD name is cut short")?;
            (String::from_utf8_lossy(name).trim_end_matches('\0').to_string(), &data[len..])
        } else if raw == "//" {
            long_names = data;
            (String::new(), data)
        } else if raw == "/" || raw == "/SYM64/" || raw.starts_with("__.SYMDEF") || raw == "/<ECSYMBOLS>" || raw == "/<HYBRIDMAP>" {
            (String::new(), data)
        } else if let Some(offset) = raw.strip_prefix('/') {
            let offset: usize = offset.parse().map_err(|_| format!("a bad long-name reference `{raw}`"))?;
            let tail = long_names.get(offset..).ok_or("a long name past its table")?;
            let end = tail.iter().position(|b| *b == b'\n' || *b == 0).unwrap_or(tail.len());
            (String::from_utf8_lossy(&tail[..end]).trim_end_matches('/').to_string(), data)
        } else {
            (raw.trim_end_matches('/').to_string(), data)
        };
        if !name.is_empty() {
            out.push((name, data));
        }
        // Members start on an even offset.
        at = start + size + (size & 1);
    }
    Ok(out)
}

/// Where Windows takes the symbol of an import record from its DLL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Export {
    Name(String),
    Ordinal(u16),
}

/// One import record: the symbol an object names (`__imp_` removed), the DLL that has it, and the
/// export to look up there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub symbol: String,
    pub dll: String,
    pub export: Export,
}

/// The import record a member holds, if it is one (PE specification, "Import Library Format":
/// `Sig1` 0, `Sig2` 0xFFFF, version, machine, time stamp, size of the strings, ordinal or hint,
/// type; then the symbol and the DLL, each ending in NUL; for the name type `EXPORTAS` the export
/// name after them).
pub fn short_import(member: &[u8]) -> Result<Option<Import>, String> {
    if member.len() < 20 || member[..4] != [0, 0, 0xff, 0xff] {
        return Ok(None);
    }
    let u16_at = |at: usize| u16::from_le_bytes([member[at], member[at + 1]]);
    let size = u32::from_le_bytes(member[12..16].try_into().unwrap()) as usize;
    let (hint, kind) = (u16_at(16), u16_at(18));
    let strings = member.get(20..20 + size).ok_or("an import record is cut short")?;
    let mut parts = strings.split(|b| *b == 0).map(|p| std::str::from_utf8(p).map_err(|e| e.to_string()));
    let symbol = parts.next().ok_or("an import record has no symbol")??.to_string();
    let dll = parts.next().ok_or("an import record has no DLL")??.to_string();
    if symbol.is_empty() || dll.is_empty() {
        return Err("an import record has an empty symbol or DLL".into());
    }
    let bare = || symbol.trim_start_matches(['?', '@', '_']).to_string();
    let export = match (kind >> 2) & 7 {
        0 => Export::Ordinal(hint),
        1 => Export::Name(symbol.clone()),
        2 => Export::Name(bare()),
        3 => Export::Name(bare().split('@').next().unwrap_or_default().to_string()),
        4 => Export::Name(parts.next().ok_or("an import record of type EXPORTAS has no export name")??.to_string()),
        other => return Err(format!("an import record has name type {other}")),
    };
    Ok(Some(Import { symbol, dll, export }))
}

/// The import records of an archive (an rlib of a `raw-dylib` crate, or an import library).
pub fn imports(bytes: &[u8]) -> Result<Vec<Import>, String> {
    members(bytes)?.into_iter().filter_map(|(_, data)| short_import(data).transpose()).collect()
}

#[cfg(test)]
mod tests {
    use super::{imports, objects, short_import, Export, Import};

    fn member(name: &str, data: &[u8]) -> Vec<u8> {
        let mut m = format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 644, data.len()).into_bytes();
        m.extend_from_slice(data);
        if data.len() % 2 == 1 {
            m.push(b'\n');
        }
        m
    }

    #[test]
    fn gnu_and_bsd() {
        // GNU: a symbol table, a long-name table, a long name, a short name, the metadata.
        let long = b"zdep-local.zdep.0123456789abcdef-cgu.00.rcgu.o/\n";
        let mut gnu = b"!<arch>\n".to_vec();
        gnu.extend(member("/", b"\0\0\0\0"));
        gnu.extend(member("//", long));
        gnu.extend(member("/0", b"OBJ0"));
        gnu.extend(member("a.o/", b"OBJ1x"));
        gnu.extend(member("lib.rmeta/", b"META"));
        let got = objects(&gnu).unwrap();
        assert_eq!(got.iter().map(|(n, d)| (n.as_str(), *d)).collect::<Vec<_>>(), vec![("zdep-local.zdep.0123456789abcdef-cgu.00.rcgu.o", &b"OBJ0"[..]), ("a.o", &b"OBJ1x"[..])]);
        // BSD (Mach-O targets): the name leads the data.
        let mut bsd = b"!<arch>\n".to_vec();
        bsd.extend(member("__.SYMDEF", b"\0\0\0\0"));
        bsd.extend(member("#1/12", b"zdep.0.o\0\0\0\0OBJ2"));
        let got = objects(&bsd).unwrap();
        assert_eq!(got, vec![("zdep.0.o".to_string(), &b"OBJ2"[..])]);
        // r8/M: `read_objects` reads the same members from a file, the metadata unread.
        for (name, archive) in [("gnu", &gnu), ("bsd", &bsd)] {
            let path = std::env::temp_dir().join(format!("objload-r8m-{}-{name}.rlib", std::process::id()));
            std::fs::write(&path, archive).unwrap();
            let read = super::read_objects(&path);
            std::fs::remove_file(&path).unwrap();
            assert_eq!(read.unwrap(), objects(archive).unwrap().into_iter().map(|(_, d)| d.to_vec()).collect::<Vec<_>>(), "{name}");
        }
        assert!(objects(b"not an archive").is_err());
        assert!(objects(&gnu[..gnu.len() - 3]).is_err());
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn import_records() {
        // rustc 1.97 for x86_64-pc-windows-msvc, `windows-sys` 0.61 (`raw-dylib`): the member
        // `ws2_32.dll` of its rlib that declares `closesocket`.
        let raw_dylib = hex("0000ffff00006486000000001700000000000400636c6f7365736f636b6574007773325f33322e646c6c00");
        let want = Import { symbol: "closesocket".into(), dll: "ws2_32.dll".into(), export: Export::Name("closesocket".into()) };
        assert_eq!(short_import(&raw_dylib).unwrap(), Some(want.clone()));
        // `windows-targets` 0.52, its import library `windows.0.52.0.lib`: `midiInGetNumDevs`
        // of winmm.dll, with a hint.
        let import_lib = hex("0000ffff00006486000000001b000000350004006d696469496e4765744e756d446576730077696e6d6d2e646c6c00");
        assert_eq!(short_import(&import_lib).unwrap().map(|i| (i.dll, i.export)), Some(("winmm.dll".into(), Export::Name("midiInGetNumDevs".into()))));
        // The same record by ordinal 0x35 (name type 0), and cut short.
        let mut by_ordinal = import_lib.clone();
        by_ordinal[18] = 0;
        assert_eq!(short_import(&by_ordinal).unwrap().map(|i| i.export), Some(Export::Ordinal(0x35)));
        assert!(short_import(&import_lib[..30]).is_err());
        // A COFF object is not a record.
        assert_eq!(short_import(&hex("6486020000000000a1000000070000000000")).unwrap(), None);
        // In an archive, beside an object and the metadata.
        let mut lib = b"!<arch>\n".to_vec();
        lib.extend(member("/", b"\0\0\0\0"));
        lib.extend(member("ws2_32.dll/", &raw_dylib));
        lib.extend(member("a.o/", b"OBJ1x"));
        lib.extend(member("lib.rmeta/", b"META"));
        assert_eq!(imports(&lib).unwrap(), vec![want]);
        assert_eq!(objects(&lib).unwrap().len(), 1);
    }
}
